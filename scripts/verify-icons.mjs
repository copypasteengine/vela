import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { decodePng, isMirrored } from "./icon-png.mjs";

const root = resolve(import.meta.dirname, "..");
const icons = join(root, "src-tauri/icons");
let checked = 0;
function verify(bytes, label, size) {
  const image = decodePng(bytes);
  assert.equal(image.width, image.height, `${label}: square image required`);
  if (size) assert.equal(image.width, size, `${label}: wrong size`);
  assert(isMirrored(image), `${label}: left/right raster pixels differ`);
  assert(image.rgba.some((value, index) => index % 4 === 3 && value > 0), `${label}: empty icon`);
  checked++;
  return image;
}
function walk(directory) {
  for (const file of readdirSync(directory, { withFileTypes: true })) {
    const path = join(directory, file.name);
    if (file.isDirectory()) walk(path);
    else if (file.name.endsWith(".png")) verify(readFileSync(path), file.name);
  }
}
walk(icons);
const master = readFileSync(join(root, "assets/vela-icon.png"));
assert(readFileSync(join(icons, "icon.png")).equals(master), "Packaged main icon differs from the approved master");
verify(master, "approved master", 1024);
verify(readFileSync(join(root, "assets/vela-icon-32.png")), "favicon", 32);
const tray = verify(readFileSync(join(icons, "tray-template.png")), "tray", 72);
for (let i = 0; i < tray.rgba.length; i += 4) {
  assert.equal(tray.rgba[i] + tray.rgba[i + 1] + tray.rgba[i + 2], 0, "Tray must use a monochrome template");
}
const ico = readFileSync(join(icons, "icon.ico"));
assert.equal(ico.readUInt16LE(0), 0); assert.equal(ico.readUInt16LE(2), 1);
assert.equal(ico.readUInt16LE(4), 7);
for (let i = 0; i < ico.readUInt16LE(4); i++) {
  const at = 6 + i * 16, size = ico[at] || 256;
  const length = ico.readUInt32LE(at + 8), start = ico.readUInt32LE(at + 12);
  assert(start + length <= ico.length, "Truncated ICO");
  verify(ico.subarray(start, start + length), `ICO ${size}`, size);
}
const icns = readFileSync(join(icons, "icon.icns"));
assert.equal(icns.toString("ascii", 0, 4), "icns"); assert.equal(icns.readUInt32BE(4), icns.length);
const types = { icp4: 16, icp5: 32, icp6: 64, ic07: 128, ic08: 256, ic09: 512, ic10: 1024, ic11: 32, ic12: 64, ic13: 256, ic14: 512 };
const seen = new Set();
for (let at = 8; at < icns.length;) {
  const type = icns.toString("ascii", at, at + 4), length = icns.readUInt32BE(at + 4);
  assert(length > 8 && at + length <= icns.length && types[type], `Invalid ICNS chunk ${type}`);
  verify(icns.subarray(at + 8, at + length), `ICNS ${type}`, types[type]);
  seen.add(type); at += length;
}
assert.equal(seen.size, Object.keys(types).length, "Missing ICNS density");
console.log(`PASS: ${checked} images, approved master, mirrored pixels, monochrome tray, ICO and ICNS payloads.`);
