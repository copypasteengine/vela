// Execute the actual publishing step against a local gh fixture. No API writes.
import assert from "node:assert/strict";
import { readFile, writeFile, mkdtemp, mkdir, rm, chmod, copyFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { tmpdir } from "node:os";
import { execFileSync, spawnSync } from "node:child_process";
import { parse } from "yaml";
import { changelogEntries, incrementalChangelog, renderReleaseNotes } from "./release-notes.mjs";

const root = resolve(import.meta.dirname, "..");
const workflow = parse(await readFile(join(root, ".github/workflows/release.yml"), "utf8"));
assert.deepEqual(workflow.jobs.release.needs, ["build", "native"]);
assert.equal(workflow.jobs.release.steps.find(step => step.name === "Download build artifacts").with.pattern, "{macos-aarch64,windows-x64,linux-x64}");
const macInstallCheck = workflow.jobs.build.steps.findIndex(step => step.name === "Verify macOS clean install and reinstall");
assert(macInstallCheck >= 0 && macInstallCheck < workflow.jobs.build.steps.findIndex(step => step.name === "Upload build artifacts"));
assert(workflow.jobs.build.steps[macInstallCheck].run.includes("--system-install"));
const script = workflow.jobs.release.steps.find(step => step.name === "Publish GitHub Release").run;
const changelog = await readFile(join(root, "CHANGELOG.md"), "utf8");
const identity = { version: "0.1.999", repository: "fixture/repository", commit: "a".repeat(40), previousTag: "v0.1.37", runId: "123" };
const explicit = renderReleaseNotes({ ...identity, version: "0.1.38", changelog });
assert(explicit.includes('WebDAV “测试连接”'));
assert(!explicit.includes("重写 README"), "historical notes must not borrow newer changes");
assert(explicit.includes("PinRoute-0.1.38-x64-windows-setup.exe"));
const draftChangelog = "## [Unreleased]\n\n### 修复\n\n- 当前测试版本的新功能。\n";
const fresh = renderReleaseNotes({ ...identity, changelog: draftChangelog });
assert(fresh.includes("当前测试版本的新功能"));
assert(fresh.includes("Vela-0.1.999-aarch64-macos.pkg"));
assert(fresh.startsWith("# Vela "));
assert(fresh.includes(".velabackup") && fresh.includes("仅从 PinRoute 或 v0.1.50 之前的版本迁移"));
assert(fresh.includes("常规 Vela 升级") && fresh.includes("无需卸载、重新导入备份或重填密码"));
assert(!renderReleaseNotes({ ...identity, version: "0.1.49", changelog }).includes(".velabackup"));
assert(renderReleaseNotes({ ...identity, version: "0.1.47", changelog }).includes("PinRoute-0.1.47-aarch64-macos.pkg"));
assert(renderReleaseNotes({ ...identity, version: "0.1.48", changelog }).includes("Vela-0.1.48-x64-windows-setup.exe"));
assert(fresh.includes("/actions/runs/123") && fresh.includes("/compare/v0.1.37...v0.1.999"));
const stale = renderReleaseNotes({ ...identity, changelog: draftChangelog, previousChangelog: draftChangelog,
  commits: [{ sha: "b".repeat(40), title: "Fix current issue [details]" }] });
assert(stale.includes("Fix current issue \\[details\\]"));
assert(!stale.includes("当前测试版本的新功能"), "unchanged notes must not repeat old features");

// A growing Unreleased backlog must still yield an incremental release body:
// only entries absent from the previous release tag are published.
const olderBacklog = `# 更新记录

## [Unreleased]

- 旧功能 A：已经随上一版发布。
- 旧修复 B：已经随更早版本发布。

## [0.1.1] - 2026-01-01

- 历史内容。
`;
const growingBacklog = `# 更新记录

## [Unreleased]

- 本次新增 C：只应出现在这一版。
- 旧功能 A：已经随上一版发布。
- 旧修复 B：已经随更早版本发布。

## [0.1.1] - 2026-01-01

- 历史内容。
`;
const incremental = renderReleaseNotes({ ...identity, version: "0.1.998", changelog: growingBacklog, previousChangelog: olderBacklog });
assert(incremental.includes("本次新增 C"));
assert(!incremental.includes("旧功能 A") && !incremental.includes("旧修复 B"), "already released backlog entries must not be repeated");
assert(incremental.includes("/compare/v0.1.37...v0.1.998"));
assert(!incremental.includes("### 本次提交"), "new changelog entries take precedence over commit fallback");

const groupedBefore = `## [Unreleased]

### 修复

- 旧的修复条目。

### 新功能

- 旧的功能条目。
`;
const groupedAfter = `## [Unreleased]

### 新增

- 本次新增的分组条目。

### 修复

- 本次修复的分组条目。
- 旧的修复条目。

### 新增

- 另一个新增条目。

### 新功能

- 旧的功能条目。
`;
const groupedEntries = changelogEntries(groupedAfter);
assert.equal(groupedEntries.length, 5);
assert.equal(groupedEntries[1].heading, "### 修复");
const groupedDelta = incrementalChangelog(groupedAfter, groupedBefore);
assert.equal(groupedDelta, [
  "### 新增\n\n- 本次新增的分组条目。",
  "### 修复\n\n- 本次修复的分组条目。",
  "### 新增\n\n- 另一个新增条目。",
].join("\n\n"));
assert(!groupedDelta.includes("旧的修复条目") && !groupedDelta.includes("旧的功能条目"), "old grouped bullets stay archived");

const wrappedBefore = "## [Unreleased]\n\n- 旧条目第一行。\n  旧条目续行。\n";
const wrappedAfter = "## [Unreleased]\n\n- 新条目第一行。\n  新条目续行。\n- 旧条目第一行。\n  旧条目续行。\n";
assert.deepEqual(changelogEntries(wrappedAfter).map(entry => entry.text), [
  "- 新条目第一行。\n  新条目续行。",
  "- 旧条目第一行。\n  旧条目续行。",
]);
const wrappedDelta = incrementalChangelog(wrappedAfter, wrappedBefore);
assert(wrappedDelta.includes("新条目续行") && !wrappedDelta.includes("旧条目"));
assert.equal(incrementalChangelog(growingBacklog, growingBacklog), "", "an unchanged backlog has no new changelog delta");
assert.equal(incrementalChangelog("## [Unreleased]\n\n- 待发布条目。\n", ""), "- 待发布条目。", "first release keeps its full pending list");

const dir = await mkdtemp(join(tmpdir(), "vela-release-check-"));
try {
  await mkdir(join(dir, "artifacts"));
  await mkdir(join(dir, "scripts"));
  await writeFile(join(dir, "artifacts", "fixture.zip"), "fixture");
  await copyFile(join(root, "scripts/release-notes.mjs"), join(dir, "scripts/release-notes.mjs"));
  await writeFile(join(dir, "CHANGELOG.md"), "# Changes\n\n## [Unreleased]\n\n### 修复\n\n- 本次发布的详细功能说明。\n");
  await writeFile(join(dir, "gh"), `#!/usr/bin/env node
import { appendFileSync, writeFileSync, readFileSync, existsSync } from 'node:fs';
const args = process.argv.slice(2);
appendFileSync(process.env.AUDIT_GH_CALLS, JSON.stringify(args) + '\\n');
if (args[0] === 'release' && args[1] === 'view') process.exit(process.env.AUDIT_RELEASE_EXISTS === 'yes' ? 0 : 1);
if (args[0] === 'api' && args[1].includes('/releases?')) {
  // Without server-response projection, a realistic history exceeds Node's
  // default synchronous output buffer and prevents publication.
  process.stdout.write(args.includes('--jq') ? '[]' : JSON.stringify([{body:'x'.repeat(2 * 1024 * 1024)}]));
  process.exit(0);
}
if (args[0] === 'api' && args.includes('POST')) {
  if (process.env.AUDIT_TAG_EXISTS === 'yes') process.exit(1);
  writeFileSync(process.env.AUDIT_CREATED_TAG, args.find(arg => arg.startsWith('sha=')).slice(4));
} else if (args[0] === 'api') process.stdout.write((existsSync(process.env.AUDIT_CREATED_TAG) ? readFileSync(process.env.AUDIT_CREATED_TAG, 'utf8') : process.env.AUDIT_TAG_COMMIT) + '\\n');
`, "utf8");
  await writeFile(join(dir, "package.json"), '{"type":"module"}');
  await chmod(join(dir, "gh"), 0o700);
  const git = (...args) => execFileSync("git", args, { cwd: dir, encoding: "utf8" }).trim();
  git("init", "-q"); git("add", ".");
  git("-c", "user.name=Release fixture", "-c", "user.email=fixture@example.invalid", "-c", "commit.gpgsign=false", "commit", "-qm", "Release fixture");
  const builtCommit = git("rev-parse", "HEAD");
  for (const [exists, tagExists, tag, success] of [["no", "no", "new-main-commit", true], ["yes", "yes", builtCommit, true], ["yes", "yes", "different-commit", false], ["no", "yes", "different-commit", false]]) {
    const log = join(dir, "calls.jsonl");
    const createdTag = join(dir, "created-tag");
    await rm(createdTag, { force: true });
    await writeFile(log, "");
    const result = spawnSync("bash", ["-c", script], {
      cwd: dir, encoding: "utf8",
      env: { ...process.env, PATH: `${dir}:${process.env.PATH}`, RUNNER_TEMP: dir, GITHUB_REPOSITORY: "fixture/repository",
        GITHUB_SHA: builtCommit, GITHUB_RUN_ID: "123", TAG: "v0.1.999", VERSION: "0.1.999",
        AUDIT_GH_CALLS: log, AUDIT_RELEASE_EXISTS: exists, AUDIT_TAG_COMMIT: tag,
        AUDIT_TAG_EXISTS: tagExists, AUDIT_CREATED_TAG: createdTag },
    });
    const calls = (await readFile(log, "utf8")).trim().split("\n").map(JSON.parse);
    assert.equal(result.status === 0, success, result.stderr);
    if (exists === "no" && success) {
      const created = calls.find(args => args[0] === "release" && args[1] === "create");
      assert(created);
      assert.equal(created[created.indexOf("--target") + 1], builtCommit);
    } else {
      assert.equal(calls.some(args => args[0] === "release" && args[1] === "upload"), success);
      assert(!calls.some(args => args[0] === "release" && args[1] === "create"));
    }
    const publication = calls.find(args => args[0] === "release" && ["create", "edit"].includes(args[1]));
    assert.equal(Boolean(publication), success, "reruns must update notes; mismatched tags must not modify a release");
    if (publication) {
      assert(publication.includes("--notes-file")); assert(!publication.includes("--generate-notes"));
      const notes = await readFile(publication[publication.indexOf("--notes-file") + 1], "utf8");
      assert(notes.includes("本次发布的详细功能说明"));
      assert(notes.includes(builtCommit) && notes.includes("SHA256SUMS.txt"));
    }
  }
  console.log("PASS: incremental per-release notes, version-specific notes, no stale feature claims, grouped/wrapped entries, commit fallback, real note generation, native release gate, pinned tags, detailed create/rerun descriptions, mismatched-tag rejection.");
} finally {
  await rm(dir, { recursive: true, force: true });
}
