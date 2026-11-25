#!/usr/bin/env node
/**
 * Standard Vela release pipeline:
 * 1. Verify clean main branch & GitHub CLI auth (ignoring untracked `apps/`).
 * 2. Switch private repository temporarily to PUBLIC so hosted runners execute cleanly.
 * 3. Push `main` (or dispatch `release.yml` if `HEAD` is already at `origin/main`).
 * 4. Poll the triggered `release.yml` workflow until all jobs complete successfully.
 * 5. Verify the published GitHub Release tag, commit SHA, and uploaded installers + SHA256SUMS.txt.
 * 6. Unconditionally restore repository visibility back to PRIVATE in `finally` / signal handlers.
 */
import { execFileSync, spawnSync } from "node:child_process";
import { resolve } from "node:path";

const ROOT = resolve(import.meta.dirname, "..");
const WORKFLOW_FILE = "release.yml";
const DEFAULT_TIMEOUT_MINUTES = 45;

function parseArgs(argv) {
  let dryRun = false;
  let timeoutMinutes = DEFAULT_TIMEOUT_MINUTES;
  let repo = null;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--dry-run") {
      dryRun = true;
    } else if (arg === "--timeout") {
      const next = Number(argv[i + 1]);
      if (!Number.isFinite(next) || next <= 0) {
        throw new Error(`Invalid --timeout value: ${argv[i + 1] ?? ""}`);
      }
      timeoutMinutes = next;
      i += 1;
    } else if (arg === "--repo") {
      const next = argv[i + 1];
      if (!next || !/^[\w.-]+\/[\w.-]+$/.test(next)) {
        throw new Error(`Invalid --repo value: ${next ?? ""}`);
      }
      repo = next;
      i += 1;
    } else if (arg === "--help" || arg === "-h") {
      console.log(
        "Usage: node scripts/publish-via-public.mjs [--dry-run] [--timeout <minutes>] [--repo <owner/name>]",
      );
      process.exit(0);
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }

  return { dryRun, timeoutMinutes, repo };
}

function run(cmd, args, { allowFailure = false } = {}) {
  const res = spawnSync(cmd, args, {
    cwd: ROOT,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });
  if (res.status !== 0 && !allowFailure) {
    const detail = (res.stderr || res.stdout || "").trim();
    throw new Error(`${cmd} ${args.join(" ")} failed (exit ${res.status}): ${detail}`);
  }
  return res;
}

function runJson(cmd, args) {
  const res = run(cmd, args);
  return JSON.parse(res.stdout);
}

function sleepSync(ms) {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
}

async function sleep(ms) {
  await new Promise((r) => setTimeout(r, ms));
}

function getRepoView(repo) {
  return runJson("gh", ["repo", "view", repo, "--json", "nameWithOwner,visibility,isPrivate"]);
}

function ensureMainClean() {
  const branch = run("git", ["rev-parse", "--abbrev-ref", "HEAD"]).stdout.trim();
  if (branch !== "main") {
    throw new Error(`Current branch is '${branch}'; releases must run from 'main'.`);
  }

  const unstaged = run("git", ["diff", "--quiet"], { allowFailure: true }).status !== 0;
  const staged = run("git", ["diff", "--cached", "--quiet"], { allowFailure: true }).status !== 0;
  if (unstaged || staged) {
    const dirty = run("git", ["status", "--short"]).stdout.trim();
    throw new Error(`Working tree has uncommitted tracked changes:\n${dirty}`);
  }

  const untracked = run("git", ["ls-files", "--others", "--exclude-standard"]).stdout
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line && !line.startsWith("apps/"));
  if (untracked.length > 0) {
    console.warn(`Note: untracked non-apps paths present locally: ${untracked.join(", ")}`);
  }
}

function setVisibility(repo, targetVisibility) {
  run("gh", [
    "repo",
    "edit",
    repo,
    "--visibility",
    targetVisibility,
    "--accept-visibility-change-consequences",
  ]);
}

function formatJobsSummary(jobs = []) {
  if (!jobs.length) return "no jobs scheduled yet";
  return jobs
    .map((job) => {
      const result = job.conclusion || job.status || "unknown";
      return `${job.name}=${result}`;
    })
    .join(" | ");
}

async function main() {
  const { dryRun, timeoutMinutes, repo: explicitRepo } = parseArgs(process.argv.slice(2));

  console.log("[1/6] Running pre-flight checks...");
  ensureMainClean();
  run("gh", ["auth", "status"]);

  const repo =
    explicitRepo ??
    run("gh", ["repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner"]).stdout.trim();
  const initialView = getRepoView(repo);
  const initiallyPrivate = Boolean(initialView.isPrivate || initialView.visibility === "PRIVATE");

  // Make sure remote tracking ref reflects latest remote tip before comparing commits.
  run("git", ["fetch", "origin", "main", "--quiet"], { allowFailure: true });
  const headSha = run("git", ["rev-parse", "HEAD"]).stdout.trim();
  const originMainSha = run("git", ["rev-parse", "origin/main"]).stdout.trim();

  const existingRuns = runJson("gh", [
    "run",
    "list",
    "-R",
    repo,
    "--workflow",
    WORKFLOW_FILE,
    "--limit",
    "1",
    "--json",
    "databaseId,number,status,conclusion,headSha",
  ]);
  const previousRunId = existingRuns[0]?.databaseId ?? null;

  console.log(
    `Repo: ${repo} (visibility=${initialView.visibility}), HEAD=${headSha.slice(0, 7)}, origin/main=${originMainSha.slice(0, 7)}, pushNeeded=${headSha !== originMainSha}`,
  );

  if (dryRun) {
    console.log(
      "[dry-run] Pre-flight passed. Sequence would be: switch to PUBLIC (if PRIVATE) -> " +
        (headSha !== originMainSha ? "git push origin main" : `gh workflow run ${WORKFLOW_FILE}`) +
        " -> poll workflow completion -> verify GitHub Release -> restore PRIVATE.",
    );
    return;
  }

  let switchedToPublic = false;
  let restored = false;

  function restorePrivate() {
    if (!initiallyPrivate || !switchedToPublic || restored) return;
    restored = true;
    console.log(`\n[6/6] Restoring ${repo} visibility back to PRIVATE...`);
    let lastError = null;
    for (let attempt = 1; attempt <= 3; attempt += 1) {
      try {
        setVisibility(repo, "private");
        sleepSync(1500);
        const check = getRepoView(repo);
        if (check.visibility === "PRIVATE" && check.isPrivate === true) {
          console.log(`Verified: ${repo} is back to PRIVATE (isPrivate=true).`);
          return;
        }
        lastError = new Error(`Unexpected state after restore: ${JSON.stringify(check)}`);
      } catch (err) {
        lastError = err;
      }
      if (attempt < 3) sleepSync(2000);
    }
    console.error(
      `CRITICAL: Failed to automatically restore ${repo} to PRIVATE!\nRun manually:\n  gh repo edit ${repo} --visibility private --accept-visibility-change-consequences\nError: ${lastError?.message}`,
    );
    process.exitCode = 1;
  }

  const onSignal = (signal) => {
    console.error(`\nReceived ${signal}; restoring repository visibility before exit...`);
    restorePrivate();
    process.exit(signal === "SIGINT" ? 130 : 143);
  };
  process.on("SIGINT", onSignal);
  process.on("SIGTERM", onSignal);

  try {
    if (initiallyPrivate) {
      console.log(`[2/6] Switching ${repo} temporarily to PUBLIC...`);
      let lastSwitchErr = null;
      for (let attempt = 1; attempt <= 3; attempt += 1) {
        try {
          setVisibility(repo, "public");
        } catch (err) {
          lastSwitchErr = err;
        }
        await sleep(2000);
        try {
          const check = getRepoView(repo);
          if (check.visibility === "PUBLIC" && check.isPrivate === false) {
            switchedToPublic = true;
            lastSwitchErr = null;
            break;
          }
        } catch (err) {
          lastSwitchErr = err;
        }
        if (attempt < 3) {
          console.warn(
            `Visibility switch attempt ${attempt}/3 failed (${lastSwitchErr?.message || "unknown"}); retrying in 3s...`,
          );
          await sleep(3000);
        }
      }
      if (!switchedToPublic) {
        throw lastSwitchErr || new Error(`Failed to switch ${repo} to PUBLIC`);
      }
      console.log(`Confirmed ${repo} visibility=PUBLIC. Waiting for Git endpoint readiness...`);
      let gitReady = false;
      for (let i = 1; i <= 12; i += 1) {
        if (run("git", ["ls-remote", "origin", "refs/heads/main"], { allowFailure: true }).status === 0) {
          gitReady = true;
          break;
        }
        await sleep(4000);
      }
      if (!gitReady) {
        throw new Error(`Repository Git endpoint remained unavailable while PUBLIC after ~48s`);
      }
    } else {
      console.log(`[2/6] ${repo} is already PUBLIC; continuing.`);
    }

    const triggerStart = Date.now() - 60_000;
    if (headSha !== originMainSha) {
      console.log(`[3/6] Pushing main (${headSha.slice(0, 7)}) to origin...`);
      let pushRes = spawnSync("git", ["push", "origin", "main"], {
        cwd: ROOT,
        stdio: "inherit",
      });
      if (pushRes.status !== 0) {
        console.warn("First git push failed; retrying once in 6s...");
        await sleep(6000);
        pushRes = spawnSync("git", ["push", "origin", "main"], {
          cwd: ROOT,
          stdio: "inherit",
        });
      }
      if (pushRes.status !== 0) {
        throw new Error(`git push origin main failed with exit code ${pushRes.status}`);
      }
    } else {
      console.log(`[3/6] origin/main already at ${headSha.slice(0, 7)}; triggering ${WORKFLOW_FILE} via workflow_dispatch...`);
      run("gh", ["workflow", "run", WORKFLOW_FILE, "-R", repo, "--ref", "main"]);
    }

    console.log(`[4/6] Waiting for ${WORKFLOW_FILE} run to appear for ${headSha.slice(0, 7)}...`);
    let runInfo = null;
    const findDeadline = Date.now() + 120_000;
    while (Date.now() < findDeadline) {
      const runs = runJson("gh", [
        "run",
        "list",
        "-R",
        repo,
        "--workflow",
        WORKFLOW_FILE,
        "--limit",
        "10",
        "--json",
        "databaseId,number,headSha,status,conclusion,createdAt,url,event",
      ]);
      const match = runs.find(
        (r) =>
          r.headSha === headSha &&
          r.databaseId !== previousRunId &&
          Date.parse(r.createdAt) >= triggerStart,
      );
      if (match) {
        runInfo = match;
        break;
      }
      await sleep(5000);
    }

    if (!runInfo) {
      throw new Error(`Timed out waiting for ${WORKFLOW_FILE} workflow run for commit ${headSha}`);
    }

    const runId = String(runInfo.databaseId);
    const expectedTag = `v0.1.${runInfo.number}`;
    console.log(`Triggered run #${runInfo.number} (id=${runId}, expected tag=${expectedTag}): ${runInfo.url}`);

    const buildDeadline = Date.now() + timeoutMinutes * 60_000;
    let lastSummary = "";
    let finalView = null;
    while (Date.now() < buildDeadline) {
      const view = runJson("gh", [
        "run",
        "view",
        runId,
        "-R",
        repo,
        "--json",
        "status,conclusion,jobs,url,number,headSha",
      ]);
      const summary = `${view.status} :: ${formatJobsSummary(view.jobs)}`;
      if (summary !== lastSummary) {
        console.log(`[${new Date().toLocaleTimeString()}] ${summary}`);
        lastSummary = summary;
      }
      if (view.status === "completed") {
        finalView = view;
        break;
      }
      await sleep(20_000);
    }

    if (!finalView) {
      throw new Error(`Timed out after ${timeoutMinutes}m waiting for run ${runId} (${runInfo.url})`);
    }

    if (finalView.conclusion !== "success") {
      const failedJobs = (finalView.jobs || [])
        .filter((j) => j.conclusion && j.conclusion !== "success" && j.conclusion !== "skipped")
        .map((j) => `${j.name} (${j.conclusion})`)
        .join(", ");
      throw new Error(
        `Workflow run ${runId} finished with conclusion='${finalView.conclusion}'${failedJobs ? `; failed jobs: ${failedJobs}` : ""}\nRun URL: ${finalView.url}`,
      );
    }

    console.log(`[5/6] Verifying published GitHub Release ${expectedTag}...`);
    const tagSha = execFileSync("gh", ["api", `repos/${repo}/commits/${expectedTag}`, "--jq", ".sha"], {
      cwd: ROOT,
      encoding: "utf8",
    }).trim();
    if (tagSha !== headSha) {
      throw new Error(`Tag ${expectedTag} points to ${tagSha}, expected ${headSha}`);
    }

    const release = runJson("gh", [
      "release",
      "view",
      expectedTag,
      "-R",
      repo,
      "--json",
      "tagName,name,url,assets",
    ]);
    const assetNames = (release.assets || []).map((a) => a.name);
    if (!assetNames.includes("SHA256SUMS.txt") || assetNames.length < 6) {
      throw new Error(`Unexpected release assets for ${expectedTag}: ${assetNames.join(", ")}`);
    }

    console.log(`Release verified: ${release.tagName} (${release.name}) -> ${release.url}`);
    console.log(`Assets (${assetNames.length}): ${assetNames.join(", ")}`);
  } finally {
    process.off("SIGINT", onSignal);
    process.off("SIGTERM", onSignal);
    restorePrivate();
  }
}

main().catch((err) => {
  console.error(err?.stack || String(err));
  process.exit(1);
});
