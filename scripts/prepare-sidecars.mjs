import { execFileSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  createWriteStream,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { delimiter, join, resolve } from "node:path";
import { createHash, randomUUID } from "node:crypto";
import { gunzipSync } from "node:zlib";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";

const root = resolve(import.meta.dirname, "..");
const version = process.env.MIHOMO_VERSION || "v1.19.33";
const target = process.env.TAURI_ENV_TARGET_TRIPLE || hostTriple();
const platform = target.includes("windows") ? "windows" : target.includes("apple-darwin") ? "darwin" : "linux";
const arch = target.startsWith("aarch64") ? "arm64" : target.startsWith("x86_64") ? "amd64" : null;
const isWindows = platform === "windows";
if (!arch) throw new Error(`Unsupported target architecture: ${target}`);
if (!/^v[0-9]+(?:\.[0-9]+)+(?:[-.][A-Za-z0-9]+)*$/.test(version)) throw new Error(`Invalid Mihomo version: ${version}`);
const coreDir = join(root, "resources", "core", target, version);
const binDir = join(root, "src-tauri", "resources", "bin");
mkdirSync(coreDir, { recursive: true });
mkdirSync(binDir, { recursive: true });

const assetArch = platform === "windows" ? arch : arch === "amd64" ? "amd64" : "arm64";
const fileName = platform === "darwin"
  ? `mihomo-darwin-${assetArch}-${version}.gz`
  : platform === "windows"
    ? `mihomo-windows-${assetArch}-${version}.zip`
    : `mihomo-linux-${assetArch}-${version}.gz`;
const coreUrl = `https://github.com/MetaCubeX/mihomo/releases/download/${version}/${fileName}`;
// Release asset digests published by GitHub for the default version. Builds
// with a different MIHOMO_VERSION must provide MIHOMO_SHA256 explicitly.
const MIHOMO_SHA256 = {
  "mihomo-darwin-amd64-v1.19.33.gz": "551ae54ef8d77a5e21f7a8185a59b441fb13a0fb0514fcdef5ca2816f6f50015",
  "mihomo-darwin-arm64-v1.19.33.gz": "060b64b0f2c9a310831db0fe4adb2878de67bfa606c311813c1f13966aa504b6",
  "mihomo-linux-amd64-v1.19.33.gz": "132f6f3edf9a65e62f04853aed3358472e0b2b7666daa8419edfa2ddf5bb6323",
  "mihomo-linux-arm64-v1.19.33.gz": "ba408b317080ee265c46cb923a50018c1b82cbd708551cdd46a1e3e307396187",
  "mihomo-windows-amd64-v1.19.33.zip": "6ab2180875f9f6fff8b19386d760daec257f66b45f72b3afc650634272fa837a",
  "mihomo-windows-arm64-v1.19.33.zip": "a2a26869a14634c49f3fbcecc593b498ed8591fbdd7616b24475b3d60b148da3",
};
const WINTUN_VERSION = "0.14.1";
const WINTUN_SHA256 = "07c256185d6ee3652e09fa55c0b673e2624b565e02c4b9091c79ca7d2f24ef51";
const corePath = join(coreDir, isWindows ? "mihomo.exe" : "mihomo");

if (!existsSync(corePath)) {
  const expected = MIHOMO_SHA256[fileName] ?? process.env.MIHOMO_SHA256;
  if (!expected) {
    throw new Error(`No SHA-256 recorded for ${fileName}; set MIHOMO_SHA256 to verify this custom version`);
  }
  console.log(`Downloading Mihomo ${version} for ${target}...`);
  const workDir = mkdtempSync(join(coreDir, ".download-"));
  const archivePath = join(workDir, fileName);
  const stagedCore = join(workDir, isWindows ? "mihomo.exe" : "mihomo");
  try {
    await download(coreUrl, archivePath, expected);
    if (fileName.endsWith(".gz")) {
      writeFileSync(stagedCore, gunzipSync(readFileSync(archivePath), { maxOutputLength: 256 * 1024 * 1024 }));
    } else {
      const extractDir = join(workDir, "extracted");
      mkdirSync(extractDir);
      extractZip(archivePath, extractDir);
      const extracted = findFile(extractDir, (name) => {
        const lower = name.toLowerCase();
        return lower.startsWith("mihomo") && lower.endsWith(".exe");
      });
      if (!extracted) throw new Error("Mihomo archive did not contain the core binary");
      copyFileSync(extracted, stagedCore);
    }
    if (statSync(stagedCore).size < 1_000_000) throw new Error("Extracted Mihomo binary is unexpectedly small");
    chmodSync(stagedCore, 0o755);
    renameSync(stagedCore, corePath);
  } finally {
    rmSync(workDir, { recursive: true, force: true });
  }
}
copyRuntimeBinary(corePath, join(binDir, isWindows ? "mihomo.exe" : "mihomo"));
chmodSync(join(binDir, isWindows ? "mihomo.exe" : "mihomo"), 0o755);

// The companion bundles only Mihomo, never the system TUN helper.
if (process.argv.includes("--core-only")) process.exit(0);

if (isWindows) {
  const wintunPath = join(coreDir, "wintun.dll");
  if (!existsSync(wintunPath)) {
    console.log(`Downloading Wintun ${WINTUN_VERSION}...`);
    const workDir = mkdtempSync(join(coreDir, ".wintun-"));
    const archivePath = join(workDir, "wintun.zip");
    const extractDir = join(workDir, "extracted");
    try {
      await download(`https://www.wintun.net/builds/wintun-${WINTUN_VERSION}.zip`, archivePath, WINTUN_SHA256);
      mkdirSync(extractDir);
      extractZip(archivePath, extractDir);
      const extracted = findFile(
        extractDir,
        (name) => name.toLowerCase() === "wintun.dll",
        (path) => path.replaceAll("\\", "/").includes(`/wintun/bin/${assetArch}/`),
      );
      if (!extracted) throw new Error("Wintun archive did not contain wintun.dll");
      copyRuntimeBinary(extracted, wintunPath);
    } finally {
      rmSync(workDir, { recursive: true, force: true });
    }
  }
  copyRuntimeBinary(wintunPath, join(binDir, "wintun.dll"));
}

const debug = process.env.TAURI_ENV_DEBUG === "true";
const profile = debug ? "debug" : "release";
const cargoArgs = ["build", "--locked", "-p", "vela-helper", "--target", target];
if (!debug) cargoArgs.push("--release");
const cargoEnv = { ...process.env };
const cargoBin = process.env.HOME
  ? join(process.env.HOME, ".cargo", "bin")
  : process.env.USERPROFILE
    ? join(process.env.USERPROFILE, ".cargo", "bin")
    : null;
if (cargoBin) cargoEnv.PATH = `${cargoBin}${delimiter}${cargoEnv.PATH || ""}`;
console.log(`Building privileged helper for ${target} (${profile})...`);
execFileSync("cargo", cargoArgs, { cwd: root, stdio: "inherit", env: cargoEnv });
const helperName = isWindows ? "vela-helper.exe" : "vela-helper";
const helperPath = join(root, "target", target, profile, helperName);
copyRuntimeBinary(helperPath, join(binDir, helperName));
chmodSync(join(binDir, helperName), 0o755);
// This directory is generated exclusively by this script. Do not bundle stale
// binaries left by a previous target or application name.
const runtimeNames = new Set([isWindows ? "mihomo.exe" : "mihomo", helperName, ...(isWindows ? ["wintun.dll"] : [])]);
for (const file of readdirSync(binDir)) {
  if (!runtimeNames.has(file)) rmSync(join(binDir, file), { force: true });
}
console.log(`Prepared ${join(binDir, isWindows ? "mihomo.exe" : "mihomo")}`);
console.log(`Prepared ${join(binDir, helperName)}`);

function hostTriple() {
  const output = execFileSync("rustc", ["-vV"], { encoding: "utf8" });
  return output.match(/^host: (.+)$/m)?.[1] || `${process.platform}-${process.arch}`;
}

function copyRuntimeBinary(source, destination) {
  // Replacing the inode avoids stale executable signature caches on macOS.
  const staging = `${destination}.${randomUUID()}.staging`;
  try {
    copyFileSync(source, staging);
    chmodSync(staging, 0o755);
    renameSync(staging, destination);
  } finally {
    rmSync(staging, { force: true });
  }
}

async function download(url, destination, expectedSha256) {
  const response = await fetch(url, { redirect: "follow", signal: AbortSignal.timeout(180_000) });
  if (!response.ok || !response.body) throw new Error(`Download failed ${response.status}: ${url}`);
  try {
    await pipeline(Readable.fromWeb(response.body), createWriteStream(destination, { flags: "wx" }));
  } catch (error) {
    rmSync(destination, { force: true });
    throw error;
  }
  const size = readFileSync(destination).length;
  if (size < 100_000) throw new Error(`Downloaded file is unexpectedly small: ${url}`);
  const digest = createHash("sha256").update(readFileSync(destination)).digest("hex");
  if (digest !== expectedSha256.toLowerCase()) {
    rmSync(destination, { force: true });
    throw new Error(`SHA-256 mismatch for ${url}: expected ${expectedSha256}, got ${digest}`);
  }
  console.log(`  ${(size / 1024 / 1024).toFixed(1)} MB  sha256=${digest.slice(0, 12)} (verified)`);
}

function extractZip(archive, destination) {
  if (process.platform === "win32") {
    const command = `Expand-Archive -LiteralPath '${archive.replaceAll("'", "''")}' -DestinationPath '${destination.replaceAll("'", "''")}' -Force`;
    execFileSync("powershell.exe", ["-NoProfile", "-Command", command], { stdio: "inherit" });
  } else {
    execFileSync("unzip", ["-o", archive, "-d", destination], { stdio: "inherit" });
  }
}

function findFile(directory, matches, pathFilter = () => true) {
  for (const entry of readdirSafe(directory)) {
    const path = join(directory, entry);
    if (matches(entry) && pathFilter(path)) return path;
    if (statSafe(path)?.isDirectory()) {
      const nested = findFile(path, matches, pathFilter);
      if (nested) return nested;
    }
  }
  return null;
}

function readdirSafe(path) {
  try {
    return readdirSync(path);
  } catch {
    return [];
  }
}

function statSafe(path) {
  try {
    return statSync(path);
  } catch {
    return null;
  }
}
