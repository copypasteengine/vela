import { execFileSync } from "node:child_process";
import { copyFileSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { mirrorPng } from "./icon-png.mjs";

const root = resolve(import.meta.dirname, "..");
const icons = join(root, "src-tauri/icons");
const masterSvg = join(root, "assets/vela-icon.svg");
const master = join(root, "assets/vela-icon.png");
const work = mkdtempSync(join(tmpdir(), "vela-icons-"));
const sizes = [16, 24, 32, 48, 64, 128, 256, 512, 1024];
function render(source, output, extra = []) {
  execFileSync(process.execPath, [join(root, "node_modules/@tauri-apps/cli/tauri.js"), "icon", source, "--output", output, ...extra], { cwd: root, stdio: "pipe" });
}
function mirrorTree(directory) {
  for (const file of readdirSync(directory, { withFileTypes: true })) {
    const path = join(directory, file.name);
    if (file.isDirectory()) mirrorTree(path);
    else if (file.name.endsWith(".png")) writeFileSync(path, mirrorPng(readFileSync(path)));
  }
}
try {
  render(masterSvg, join(work, "master"), ["--png", "1024"]);
  writeFileSync(master, mirrorPng(readFileSync(join(work, "master", "1024x1024.png"))));
  render(master, icons);
  render(master, join(work, "sizes"), sizes.flatMap(size => ["--png", String(size)]));
  render(join(root, "assets/vela-tray.svg"), join(work, "tray"), ["--png", "72"]);
  mirrorTree(icons); mirrorTree(work);
  const png = size => readFileSync(join(work, "sizes", `${size}x${size}.png`));
  copyFileSync(master, join(icons, "icon.png"));
  writeFileSync(join(icons, "64x64.png"), png(64));
  copyFileSync(join(work, "tray/72x72.png"), join(icons, "tray-template.png"));
  writeFileSync(join(root, "assets/vela-icon-32.png"), png(32));

  const icoSizes = sizes.filter(size => size <= 256), entries = [];
  const icoHeader = Buffer.alloc(6 + icoSizes.length * 16);
  icoHeader.writeUInt16LE(1, 2); icoHeader.writeUInt16LE(icoSizes.length, 4);
  let offset = icoHeader.length;
  for (const [index, size] of icoSizes.entries()) {
    const bytes = png(size), at = 6 + index * 16;
    icoHeader[at] = icoHeader[at + 1] = size === 256 ? 0 : size;
    icoHeader.writeUInt16LE(1, at + 4); icoHeader.writeUInt16LE(32, at + 6);
    icoHeader.writeUInt32LE(bytes.length, at + 8); icoHeader.writeUInt32LE(offset, at + 12);
    entries.push(bytes); offset += bytes.length;
  }
  writeFileSync(join(icons, "icon.ico"), Buffer.concat([icoHeader, ...entries]));

  const icns = [["icp4", 16], ["icp5", 32], ["icp6", 64], ["ic07", 128], ["ic08", 256], ["ic09", 512], ["ic10", 1024],
    ["ic11", 32], ["ic12", 64], ["ic13", 256], ["ic14", 512]].map(([type, size]) => {
    const bytes = png(size), header = Buffer.alloc(8);
    header.write(type); header.writeUInt32BE(bytes.length + 8, 4);
    return Buffer.concat([header, bytes]);
  });
  const header = Buffer.alloc(8); header.write("icns");
  header.writeUInt32BE(8 + icns.reduce((sum, block) => sum + block.length, 0), 4);
  writeFileSync(join(icons, "icon.icns"), Buffer.concat([header, ...icns]));
  console.log("Generated Vela app, installer, tray and favicon assets with mirrored pixels.");
} finally {
  rmSync(work, { recursive: true, force: true });
}
