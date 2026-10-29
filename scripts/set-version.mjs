import { readFileSync, writeFileSync } from "node:fs";
import { relative, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const version = process.argv[2];
const buildNumber = process.argv[3];

if (!version || !/^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$/.test(version)) {
  console.error("Usage: node scripts/set-version.mjs <semver> [numeric-build-number]");
  process.exit(1);
}

if (buildNumber && !/^\d+$/.test(buildNumber)) {
  console.error("Build number must be a positive integer.");
  process.exit(1);
}

const changed = new Set();
const read = (path) => readFileSync(resolve(root, path), "utf8");
const write = (path, contents) => {
  if (read(path) === contents) return;
  writeFileSync(resolve(root, path), contents);
  changed.add(path);
};

function updateJson(path, updater) {
  const data = JSON.parse(read(path));
  if (updater(data) === false) {
    throw new Error(`Unable to update version in ${path}`);
  }
  write(path, `${JSON.stringify(data, null, 2)}\n`);
}

function updateCargoManifest(path) {
  const source = read(path);
  const packageHeader = source.indexOf("[package]");
  if (packageHeader === -1) {
    throw new Error(`Missing [package] section in ${path}`);
  }

  const versionPattern = /^version\s*=\s*"[^"]+"/m;
  const body = source.slice(packageHeader);
  if (!versionPattern.test(body)) {
    throw new Error(`Missing package version in ${path}`);
  }
  const updatedBody = body.replace(versionPattern, `version = "${version}"`);
  write(path, source.slice(0, packageHeader) + updatedBody);
}

function updateCargoLock(path, packageNames) {
  let source = read(path);
  for (const name of packageNames) {
    const pattern = new RegExp(
      `(\\[\\[package\\]\\]\\r?\\nname = "${name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}"\\r?\\nversion = ")[^"]+(")`,
    );
    if (!pattern.test(source)) {
      throw new Error(`Missing ${name} in ${path}`);
    }
    source = source.replace(pattern, `$1${version}$2`);
  }
  write(path, source);
}

updateJson("package.json", (data) => {
  data.version = version;
});

updateJson("package-lock.json", (data) => {
  data.version = version;
  if (!data.packages?.[""]) return false;
  data.packages[""].version = version;
});

updateJson("src-tauri/tauri.conf.json", (data) => {
  data.version = version;
  if (buildNumber && data.bundle?.macOS) {
    data.bundle.macOS.bundleVersion = buildNumber;
  }
});

for (const path of [
  "src-tauri/Cargo.toml",
  "helper/Cargo.toml",
  "crates/ipc/Cargo.toml",
]) {
  updateCargoManifest(path);
}

updateCargoLock("Cargo.lock", ["pinroute", "pinroute-helper", "pinroute-ipc"]);

console.log(`SwanRoute version set to ${version}${buildNumber ? ` (build ${buildNumber})` : ""}.`);
for (const path of sortedRelativePaths()) {
  console.log(`  ${path}`);
}

function sortedRelativePaths() {
  return [...changed].sort().map((path) => relative(root, resolve(root, path)));
}
