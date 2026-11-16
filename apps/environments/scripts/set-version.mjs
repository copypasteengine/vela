import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
const version = process.argv[2]?.replace(/^environments-v/, "");
if (!/^\d+\.\d+\.\d+$/.test(version || ""))
  throw new Error("Expected environments-vX.Y.Z");
const root = resolve(import.meta.dirname, "..");
for (const name of [
  "package.json",
  "package-lock.json",
  "src-tauri/tauri.conf.json",
]) {
  const path = resolve(root, name);
  const value = JSON.parse(readFileSync(path, "utf8"));
  value.version = version;
  if (value.packages?.[""]) value.packages[""].version = version;
  writeFileSync(path, JSON.stringify(value, null, 2) + "\n");
}
for (const name of ["src-tauri/Cargo.toml", "src-tauri/Cargo.lock"]) {
  const path = resolve(root, name);
  const value = readFileSync(path, "utf8").replace(
    /(name = "vela-environments"\nversion = ")[^"]+"/,
    `$1${version}"`,
  );
  writeFileSync(path, value);
}
