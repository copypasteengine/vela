import { execFileSync, spawnSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

export function changelogSection(markdown, name) {
  const lines = markdown.split(/\r?\n/);
  const start = lines.findIndex(line => line.startsWith(`## [${name}]`));
  if (start < 0) return "";
  const next = lines.findIndex((line, index) => index > start && /^## /.test(line));
  return lines.slice(start + 1, next < 0 ? undefined : next).join("\n").trim();
}

/**
 * Parse `## [Unreleased]` into individual changelog entries while preserving
 * their `###` group headings and indented continuation lines.
 *
 * A release compares these entries with the same section in the previous
 * release tag. Historically the section was kept as a growing backlog, so
 * checking only `current !== previous` re-published every older bullet on each
 * release. Entry-level identity lets old entries stay archived in the file
 * without flooding the next GitHub Release.
 */
export function changelogEntries(markdown, name = "Unreleased") {
  const section = changelogSection(markdown, name);
  const entries = [];
  let heading = null;
  let current = null;
  for (const raw of section.split(/\r?\n/)) {
    const line = raw.trimEnd();
    const headingMatch = /^#{3,6}\s+/.exec(line);
    if (headingMatch) {
      current = null;
      heading = line.trim();
      continue;
    }
    if (line.startsWith("- ")) {
      current = { heading, lines: [line] };
      entries.push(current);
      continue;
    }
    if (current && line.trim() !== "") {
      // Wrapped prose and nested sub-bullets belong to the preceding entry.
      current.lines.push(line);
    }
  }
  return entries.map(entry => ({
    heading: entry.heading,
    text: entry.lines.join("\n").trim(),
  }));
}

function renderEntries(entries) {
  const blocks = [];
  let heading = null;
  let group = [];
  const flush = () => {
    if (!group.length) return;
    blocks.push((heading ? `${heading}\n\n` : "") + group.join("\n"));
    group = [];
  };
  for (const entry of entries) {
    if (entry.heading !== heading) {
      flush();
      heading = entry.heading;
    }
    group.push(entry.text);
  }
  flush();
  return blocks.join("\n\n");
}

/**
 * Return only bullets added to `## [Unreleased]` since the previous release.
 * Once the section is a clean pending list this is simply all of it; for the
 * legacy growing backlog it still yields just the release's own new entries.
 */
export function incrementalChangelog(changelog, previousChangelog = "") {
  const current = changelogSection(changelog, "Unreleased");
  if (!current) return "";
  if (!previousChangelog) return current;
  const previous = changelogSection(previousChangelog, "Unreleased");
  const currentEntries = changelogEntries(changelog);
  const previousEntries = changelogEntries(previousChangelog);
  if (!currentEntries.length) {
    // Free-form section without bullets: only show it when it actually changed.
    return previous.trim() === current ? "" : current;
  }
  const seen = new Set(previousEntries.map(entry => entry.text));
  const added = currentEntries.filter(entry => !seen.has(entry.text));
  if (!added.length) return "";
  return renderEntries(added);
}

const escapeMarkdown = value => value.replace(/[\\`*_{}[\]<>]/g, "\\$&");

export function renderReleaseNotes({ version, repository, commit, previousTag, runId, changelog, previousChangelog = "", commits = [] }) {
  if (!/^\d+\.\d+\.\d+$/.test(version)) throw new Error("Invalid release version");
  if (!/^[\w.-]+\/[\w.-]+$/.test(repository)) throw new Error("Invalid repository");
  if (!/^[a-f0-9]{40}$/.test(commit)) throw new Error("Invalid source commit");
  const base = `https://github.com/${repository}`;
  const tag = `v${version}`;
  // Keep historical asset URLs valid after the first Vela release.
  const [major, minor, patch] = version.split(".").map(Number);
  const product = major > 0 || minor > 1 || (minor === 1 && patch >= 48) ? "Vela" : "PinRoute";
  const usesVelaIdentity = major > 0 || minor > 1 || (minor === 1 && patch >= 50);
  const download = `${base}/releases/download/${tag}`;
  const explicit = changelogSection(changelog, version);
  // An explicit version section is authoritative (used by historical and
  // hand-curated releases). Otherwise diff entries against the previous tag.
  let changes = explicit || incrementalChangelog(changelog, previousChangelog);
  if (!changes) {
    changes = "### 本次提交\n\n" + (commits.length ? commits.slice(0, 200).map(({ sha, title }) =>
      `- ${escapeMarkdown(title)}（[${sha.slice(0, 7)}](${base}/commit/${sha})）`).join("\n")
      : "本次为同一份应用代码的重新构建。");
    if (commits.length > 200) changes += "\n\n完整提交列表见下方版本比较链接。";
  }
  return `# ${product} ${tag}

${changes}

## 下载

| 系统 | 安装包 |
| --- | --- |
| Windows 10 / 11 · x64 | [NSIS 安装程序](${download}/${product}-${version}-x64-windows-setup.exe) |
| macOS 12+ · Apple Silicon | [PKG 安装器（推荐）](${download}/${product}-${version}-aarch64-macos.pkg) · [DMG](${download}/${product}-${version}-aarch64-macos.dmg) · [ZIP](${download}/${product}-${version}-aarch64-macos.zip) |
| Linux · x64 | [AppImage](${download}/${product}-${version}-x64-linux.AppImage) · [DEB](${download}/${product}-${version}-x64-linux.deb) |

各安装包附带独立 SHA-256 文件，完整清单见 [SHA256SUMS.txt](${download}/SHA256SUMS.txt)。

## 安装与升级

${usesVelaIdentity ? "- 常规 Vela 升级（原版本 v0.1.50 及以上）：退出应用后覆盖安装，保留原配置与系统凭据，无需卸载、重新导入备份或重填密码。\n- 仅从 PinRoute 或 v0.1.50 之前的版本迁移：新版本使用独立的 Vela 配置目录及凭据。先导出备份，在旧版中断开连接、关闭登录自启并卸载旧 TUN 助手，再卸载旧应用；安装后导入备份并重新填写同步密码。\n- 新备份及云端版本使用 `.velabackup`，可读取旧 `.prbackup`。继续使用已有 iCloud 库时，直接选择包含版本文件的库目录；同步设备请统一更新。\n" : product === "Vela" ? "- Vela 原名 PinRoute。可先导出加密备份，卸载旧版后安装 Vela；原有 `.prbackup` 加密备份及云同步格式仍兼容。\n" : ""}- macOS 推荐使用 PKG 安装器，退出旧版后安装到“应用程序”，完成时自动登记启动台入口。DMG / ZIP 请放入“应用程序”并打开一次，首次启动会登记；卸载后重装同一版本也会重新处理。
- macOS 使用 ad-hoc 签名，Windows 尚未配置代码签名证书；首次启动可能出现系统安全提示。
- Linux 系统代理支持 GNOME；TUN 需要 systemd、Polkit 及授权代理。
- 升级前可在“设置 → 数据与同步”导出加密备份。已有同步密码留空会保留，配置加密密码需在各设备保持一致。

## 构建来源

- 源码：[${commit.slice(0, 7)}](${base}/commit/${commit})
${runId ? `- 自动构建：[运行 ${runId}](${base}/actions/runs/${runId})\n` : ""}${previousTag ? `- 版本比较：[${previousTag} → ${tag}](${base}/compare/${encodeURIComponent(previousTag)}...${tag})\n` : ""}- [项目说明](${base}/blob/${tag}/README.md) · [完整更新记录](${base}/blob/main/CHANGELOG.md)
`;
}

export function generateReleaseNotes({ root, version, repository, commit, runId, previousTag }) {
  const git = (...args) => execFileSync("git", args, { cwd: root, encoding: "utf8" }).trim();
  // Ignore this tag on reruns; notes still describe changes from its predecessor.
  // Only ancestors of the built commit qualify, including when an older run is retried.
  if (previousTag === undefined) {
    // Release bodies and asset metadata grow beyond spawnSync's buffer limit.
    // Only these three fields are needed to choose an ancestor release.
    const releases = JSON.parse(execFileSync("gh", ["api", `repos/${repository}/releases?per_page=100`,
      "--jq", "[.[] | {tag_name, draft, prerelease}]"], { encoding: "utf8" }));
    previousTag = releases.filter(release => !release.draft && !release.prerelease && release.tag_name !== `v${version}`)
      .find(release => spawnSync("git", ["merge-base", "--is-ancestor", `refs/tags/${release.tag_name}`, commit], { cwd: root, stdio: "ignore" }).status === 0)?.tag_name ?? null;
  }
  const changelog = readFileSync(resolve(root, "CHANGELOG.md"), "utf8");
  let previousChangelog = "";
  if (previousTag) {
    const previous = spawnSync("git", ["show", `refs/tags/${previousTag}:CHANGELOG.md`], { cwd: root, encoding: "utf8" });
    if (previous.status === 0) previousChangelog = previous.stdout;
  }
  const range = previousTag ? `refs/tags/${previousTag}..${commit}` : commit;
  const log = git("log", "--reverse", "--format=%H%x09%s", range);
  const commits = log ? log.split("\n").map(line => { const [sha, ...title] = line.split("\t"); return { sha, title: title.join("\t") }; }) : [];
  return renderReleaseNotes({ version, repository, commit, previousTag, runId, changelog, previousChangelog, commits });
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const output = process.argv[2];
  if (!output) throw new Error("Usage: node scripts/release-notes.mjs <output-file>");
  const body = generateReleaseNotes({ root: resolve(import.meta.dirname, ".."), version: process.env.VERSION,
    repository: process.env.GITHUB_REPOSITORY, commit: process.env.GITHUB_SHA, runId: process.env.GITHUB_RUN_ID });
  writeFileSync(output, body);
  console.log(`Release notes written to ${output}`);
}
