// Small lossless codec for the non-interlaced RGBA PNGs produced by Tauri.
// Keeping the mirrored pixels intact also matters in the ICO/ICNS containers.
import { deflateSync, inflateSync } from "node:zlib";

const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
function crc32(bytes) {
  let crc = 0xffffffff;
  for (const byte of bytes) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
  }
  return (crc ^ 0xffffffff) >>> 0;
}
function chunk(type, data) {
  const result = Buffer.alloc(data.length + 12);
  result.writeUInt32BE(data.length);
  result.write(type, 4, 4, "ascii");
  data.copy(result, 8);
  result.writeUInt32BE(crc32(result.subarray(4, -4)), result.length - 4);
  return result;
}
function paeth(a, b, c) {
  const p = a + b - c, x = Math.abs(p - a), y = Math.abs(p - b), z = Math.abs(p - c);
  return x <= y && x <= z ? a : y <= z ? b : c;
}
export function decodePng(bytes) {
  if (!bytes.subarray(0, 8).equals(signature)) throw new Error("Invalid PNG signature");
  let header;
  const blocks = [];
  for (let offset = 8; offset < bytes.length;) {
    const length = bytes.readUInt32BE(offset), end = offset + length + 12;
    if (end > bytes.length) throw new Error("Truncated PNG chunk");
    const type = bytes.toString("ascii", offset + 4, offset + 8);
    const data = bytes.subarray(offset + 8, end - 4);
    if (crc32(bytes.subarray(offset + 4, end - 4)) !== bytes.readUInt32BE(end - 4)) throw new Error("Invalid PNG checksum");
    if (type === "IHDR") header = data;
    if (type === "IDAT") blocks.push(data);
    offset = end;
  }
  if (!header || header[8] !== 8 || header[9] !== 6 || header[12] !== 0) throw new Error("Expected non-interlaced 8-bit RGBA PNG");
  const width = header.readUInt32BE(0), height = header.readUInt32BE(4), stride = width * 4;
  if (width < 1 || height < 1 || width > 4096 || height > 4096) throw new Error("Unsupported icon dimensions");
  const scanlines = inflateSync(Buffer.concat(blocks), { maxOutputLength: (stride + 1) * height });
  if (scanlines.length !== (stride + 1) * height) throw new Error("Invalid PNG scanline length");
  const rgba = Buffer.alloc(stride * height);
  for (let y = 0; y < height; y++) {
    const filter = scanlines[y * (stride + 1)];
    if (filter > 4) throw new Error("Unknown PNG filter");
    for (let x = 0; x < stride; x++) {
      const at = y * stride + x, a = x >= 4 ? rgba[at - 4] : 0;
      const b = y ? rgba[at - stride] : 0, c = y && x >= 4 ? rgba[at - stride - 4] : 0;
      const prediction = [0, a, b, Math.floor((a + b) / 2), paeth(a, b, c)][filter];
      rgba[at] = (scanlines[y * (stride + 1) + x + 1] + prediction) & 255;
    }
  }
  return { width, height, rgba };
}
export function encodePng({ width, height, rgba }) {
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width); header.writeUInt32BE(height, 4);
  header[8] = 8; header[9] = 6;
  const stride = width * 4, lines = Buffer.alloc((stride + 1) * height);
  for (let y = 0; y < height; y++) rgba.copy(lines, y * (stride + 1) + 1, y * stride, (y + 1) * stride);
  return Buffer.concat([signature, chunk("IHDR", header), chunk("IDAT", deflateSync(lines, { level: 9 })), chunk("IEND", Buffer.alloc(0))]);
}
export function mirrorPng(bytes) {
  const image = decodePng(bytes), { width, height, rgba } = image;
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < Math.floor(width / 2); x++) {
      const from = (y * width + x) * 4, to = (y * width + width - 1 - x) * 4;
      rgba.copy(rgba, to, from, from + 4);
    }
  }
  return encodePng(image);
}
export function isMirrored({ width, height, rgba }) {
  for (let y = 0; y < height; y++) for (let x = 0; x < Math.floor(width / 2); x++) {
    const a = (y * width + x) * 4, b = (y * width + width - 1 - x) * 4;
    if (!rgba.subarray(a, a + 4).equals(rgba.subarray(b, b + 4))) return false;
  }
  return true;
}
