// Execute the actual publishing step against a local gh fixture. No API writes.
import assert from "node:assert/strict";
import { readFile, writeFile, mkdtemp, mkdir, rm, chmod } from "node:fs/promises";
import { join, resolve } from "node:path";
import { tmpdir } from "node:os";
import { spawnSync } from "node:child_process";
import { parse } from "yaml";

const root = resolve(import.meta.dirname, "..");
const workflow = parse(await readFile(join(root, ".github/workflows/release.yml"), "utf8"));
const script = workflow.jobs.release.steps.find((step) => step.name === "Publish GitHub Release").run;
const dir = await mkdtemp(join(tmpdir(), "pinroute-release-check-"));
try {
  await mkdir(join(dir, "artifacts"));
  await writeFile(join(dir, "artifacts", "fixture.zip"), "fixture");
  await writeFile(join(dir, "gh"), `#!/usr/bin/env node
import { appendFileSync, writeFileSync, readFileSync, existsSync } from 'node:fs';
const args = process.argv.slice(2);
appendFileSync(process.env.AUDIT_GH_CALLS, JSON.stringify(args) + '\\n');
if (args[0] === 'release' && args[1] === 'view') process.exit(process.env.AUDIT_RELEASE_EXISTS === 'yes' ? 0 : 1);
if (args[0] === 'api' && args.includes('POST')) {
  if (process.env.AUDIT_TAG_EXISTS === 'yes') process.exit(1);
  writeFileSync(process.env.AUDIT_CREATED_TAG, args.find(arg => arg.startsWith('sha=')).slice(4));
} else if (args[0] === 'api') process.stdout.write((existsSync(process.env.AUDIT_CREATED_TAG) ? readFileSync(process.env.AUDIT_CREATED_TAG, 'utf8') : process.env.AUDIT_TAG_COMMIT) + '\\n');
`, "utf8");
  await writeFile(join(dir, "package.json"), '{"type":"module"}');
  await chmod(join(dir, "gh"), 0o700);
  for (const [exists, tagExists, tag, success] of [["no", "no", "new-main-commit", true], ["yes", "yes", "built-commit", true], ["yes", "yes", "different-commit", false], ["no", "yes", "different-commit", false]]) {
    const log = join(dir, "calls.jsonl");
    const createdTag = join(dir, "created-tag");
    await rm(createdTag, { force: true });
    await writeFile(log, "");
    const result = spawnSync("bash", ["-c", script], {
      cwd: dir, encoding: "utf8",
      env: { ...process.env, PATH: `${dir}:${process.env.PATH}`, GITHUB_REPOSITORY: "fixture/repository",
        GITHUB_SHA: "built-commit", TAG: "v0.1.999", VERSION: "0.1.999",
        AUDIT_GH_CALLS: log, AUDIT_RELEASE_EXISTS: exists, AUDIT_TAG_COMMIT: tag,
        AUDIT_TAG_EXISTS: tagExists, AUDIT_CREATED_TAG: createdTag },
    });
    const calls = (await readFile(log, "utf8")).trim().split("\n").map(JSON.parse);
    assert.equal(result.status === 0, success, result.stderr);
    if (exists === "no" && success) {
      const created = calls.find((args) => args[0] === "release" && args[1] === "create");
      assert(created);
      assert.equal(created[created.indexOf("--target") + 1], "built-commit");
    } else {
      assert.equal(calls.some((args) => args[0] === "release" && args[1] === "upload"), success);
      assert(!calls.some((args) => args[0] === "release" && args[1] === "create"));
    }
  }
  console.log("PASS: actual release workflow pins new tags, accepts matching reruns, refuses mismatched asset replacement.");
} finally {
  await rm(dir, { recursive: true, force: true });
}
