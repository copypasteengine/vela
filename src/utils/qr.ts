/**
 * Minimal ISO/IEC 18004 QR Code encoder (Byte mode, Error Correction Level L, Versions 1–20).
 * Zero runtime dependencies; produces a crisp boolean module matrix for SVG rendering.
 */

// [ecCodewordsPerBlock, numBlocks] for Error Correction Level L, Versions 1..=20
const ECC_L_TABLE: ReadonlyArray<readonly [number, number]> = [
  [0, 0], // placeholder for index 0
  [7, 1],
  [10, 1],
  [15, 1],
  [20, 1],
  [26, 1],
  [18, 2],
  [20, 2],
  [24, 2],
  [30, 2],
  [18, 4],
  [20, 4],
  [24, 4],
  [26, 4],
  [30, 4],
  [22, 6],
  [24, 6],
  [28, 6],
  [30, 6],
  [28, 7],
  [28, 8],
];

// ISO/IEC 18004 Annex E alignment center coordinates for Versions 1..=20
const ALIGNMENT_COORDS: ReadonlyArray<readonly number[]> = [
  [],
  [],
  [6, 18],
  [6, 22],
  [6, 26],
  [6, 30],
  [6, 34],
  [6, 22, 38],
  [6, 24, 42],
  [6, 26, 46],
  [6, 28, 50],
  [6, 30, 54],
  [6, 32, 58],
  [6, 34, 62],
  [6, 26, 46, 66],
  [6, 26, 48, 70],
  [6, 26, 50, 74],
  [6, 30, 54, 78],
  [6, 30, 56, 82],
  [6, 30, 58, 86],
  [6, 34, 62, 90],
];

export interface QrMatrix {
  version: number;
  size: number;
  modules: boolean[][];
}

function rawDataModulesCount(version: number): number {
  const size = version * 4 + 17;
  let count = size * size;
  count -= 192; // 3 finder patterns + separators (3 * 8 * 8)
  count -= 2 * (size - 16); // timing patterns
  count -= 31; // format info + dark module
  const align = ALIGNMENT_COORDS[version].length;
  if (align > 0) {
    count -= (align * align - 3) * 25;
    count += (align - 2) * 10; // overlap with timing strips
  }
  if (version >= 7) {
    count -= 36; // 2 * 18 version info modules
  }
  return count;
}

function gfMul(x: number, y: number): number {
  let z = 0;
  for (let i = 7; i >= 0; i--) {
    z = (z << 1) ^ ((z >>> 7) * 0x11d);
    z ^= ((y >>> i) & 1) * x;
  }
  return z;
}

function rsGeneratorPoly(degree: number): Uint8Array {
  const coeffs = new Uint8Array(degree);
  coeffs[degree - 1] = 1;
  let root = 1;
  for (let i = 0; i < degree; i++) {
    for (let j = 0; j < degree; j++) {
      coeffs[j] = gfMul(coeffs[j], root);
      if (j + 1 < degree) {
        coeffs[j] ^= coeffs[j + 1];
      }
    }
    root = gfMul(root, 0x02);
  }
  return coeffs;
}

function rsComputeRemainder(data: Uint8Array, divisor: Uint8Array): Uint8Array {
  const result = new Uint8Array(divisor.length);
  for (const b of data) {
    const factor = b ^ result[0];
    result.copyWithin(0, 1);
    result[result.length - 1] = 0;
    for (let i = 0; i < divisor.length; i++) {
      result[i] ^= gfMul(divisor[i], factor);
    }
  }
  return result;
}

function appendBits(out: number[], value: number, bitLen: number): void {
  for (let i = bitLen - 1; i >= 0; i--) {
    out.push((value >>> i) & 1);
  }
}

function maskCondition(mask: number, row: number, col: number): boolean {
  switch (mask) {
    case 0:
      return (row + col) % 2 === 0;
    case 1:
      return row % 2 === 0;
    case 2:
      return col % 3 === 0;
    case 3:
      return (row + col) % 3 === 0;
    case 4:
      return (Math.floor(row / 2) + Math.floor(col / 3)) % 2 === 0;
    case 5:
      return ((row * col) % 2) + ((row * col) % 3) === 0;
    case 6:
      return (((row * col) % 2) + ((row * col) % 3)) % 2 === 0;
    case 7:
      return (((row + col) % 2) + ((row * col) % 3)) % 2 === 0;
    default:
      return false;
  }
}

function formatBitsForMask(mask: number): number {
  // Error Correction Level L = 0b01
  const data = (0b01 << 3) | mask;
  let rem = data;
  for (let i = 0; i < 10; i++) {
    rem = (rem << 1) ^ ((rem >>> 9) * 0x537);
  }
  return ((data << 10) | rem) ^ 0x5412;
}

function versionBits(version: number): number {
  let rem = version;
  for (let i = 0; i < 12; i++) {
    rem = (rem << 1) ^ ((rem >>> 11) * 0x1f25);
  }
  return (version << 12) | rem;
}

function penaltyScore(modules: boolean[][]): number {
  const n = modules.length;
  let penalty = 0;

  // Rule 1: runs of 5+ same-colored modules in rows and columns
  for (let r = 0; r < n; r++) {
    let runColor = modules[r][0];
    let runLen = 1;
    for (let c = 1; c < n; c++) {
      if (modules[r][c] === runColor) {
        runLen++;
      } else {
        if (runLen >= 5) penalty += 3 + (runLen - 5);
        runColor = modules[r][c];
        runLen = 1;
      }
    }
    if (runLen >= 5) penalty += 3 + (runLen - 5);
  }
  for (let c = 0; c < n; c++) {
    let runColor = modules[0][c];
    let runLen = 1;
    for (let r = 1; r < n; r++) {
      if (modules[r][c] === runColor) {
        runLen++;
      } else {
        if (runLen >= 5) penalty += 3 + (runLen - 5);
        runColor = modules[r][c];
        runLen = 1;
      }
    }
    if (runLen >= 5) penalty += 3 + (runLen - 5);
  }

  // Rule 2: 2x2 blocks of same color
  for (let r = 0; r < n - 1; r++) {
    for (let c = 0; c < n - 1; c++) {
      const color = modules[r][c];
      if (
        modules[r][c + 1] === color &&
        modules[r + 1][c] === color &&
        modules[r + 1][c + 1] === color
      ) {
        penalty += 3;
      }
    }
  }

  // Rule 4: dark module balance
  let dark = 0;
  for (let r = 0; r < n; r++) {
    for (let c = 0; c < n; c++) {
      if (modules[r][c]) dark++;
    }
  }
  const k = Math.floor(Math.abs(dark * 20 - n * n * 10) / (n * n));
  penalty += k * 10;
  return penalty;
}

export function encodeQr(text: string): QrMatrix | null {
  const bytes = new TextEncoder().encode(text);

  let version = 0;
  let totalCodewords = 0;
  let dataCapacity = 0;
  for (let v = 1; v <= 20; v++) {
    const [ecPerBlock, numBlocks] = ECC_L_TABLE[v];
    const totalCw = rawDataModulesCount(v) >> 3;
    const dataCw = totalCw - ecPerBlock * numBlocks;
    const countBits = v <= 9 ? 8 : 16;
    const neededBits = 4 + countBits + bytes.length * 8;
    if (neededBits <= dataCw * 8) {
      version = v;
      totalCodewords = totalCw;
      dataCapacity = dataCw;
      break;
    }
  }
  if (version === 0) return null;

  // Build byte-mode bit stream
  const bits: number[] = [];
  appendBits(bits, 0b0100, 4); // Byte mode indicator
  appendBits(bits, bytes.length, version <= 9 ? 8 : 16);
  for (const byte of bytes) {
    appendBits(bits, byte, 8);
  }
  const capacityBits = dataCapacity * 8;
  appendBits(bits, 0, Math.min(4, capacityBits - bits.length));
  while (bits.length % 8 !== 0) bits.push(0);

  const dataCodewords = new Uint8Array(dataCapacity);
  let cwIndex = 0;
  for (let i = 0; i < bits.length; i += 8) {
    let value = 0;
    for (let b = 0; b < 8; b++) {
      value = (value << 1) | bits[i + b];
    }
    dataCodewords[cwIndex++] = value;
  }
  for (let pad = 0; cwIndex < dataCapacity; pad++) {
    dataCodewords[cwIndex++] = pad % 2 === 0 ? 0xec : 0x11;
  }

  // Split into RS blocks & interleave
  const [ecPerBlock, numBlocks] = ECC_L_TABLE[version];
  const numShortBlocks = numBlocks - (totalCodewords % numBlocks);
  const shortBlockDataLen = Math.floor(totalCodewords / numBlocks) - ecPerBlock;
  const divisor = rsGeneratorPoly(ecPerBlock);

  const dataBlocks: Uint8Array[] = [];
  const eccBlocks: Uint8Array[] = [];
  let offset = 0;
  for (let i = 0; i < numBlocks; i++) {
    const len = shortBlockDataLen + (i < numShortBlocks ? 0 : 1);
    const block = dataCodewords.subarray(offset, offset + len);
    offset += len;
    dataBlocks.push(block);
    eccBlocks.push(rsComputeRemainder(block, divisor));
  }

  const finalCodewords: number[] = [];
  const maxDataLen = shortBlockDataLen + (numShortBlocks < numBlocks ? 1 : 0);
  for (let i = 0; i < maxDataLen; i++) {
    for (const block of dataBlocks) {
      if (i < block.length) finalCodewords.push(block[i]);
    }
  }
  for (let i = 0; i < ecPerBlock; i++) {
    for (const block of eccBlocks) {
      finalCodewords.push(block[i]);
    }
  }

  // Draw function patterns
  const size = version * 4 + 17;
  const modules: boolean[][] = Array.from({ length: size }, () =>
    Array<boolean>(size).fill(false),
  );
  const isFunc: boolean[][] = Array.from({ length: size }, () =>
    Array<boolean>(size).fill(false),
  );

  const setFunc = (r: number, c: number, dark: boolean) => {
    modules[r][c] = dark;
    isFunc[r][c] = true;
  };

  // Timing patterns
  for (let i = 0; i < size; i++) {
    setFunc(6, i, i % 2 === 0);
    setFunc(i, 6, i % 2 === 0);
  }

  // Finder patterns + separators
  const drawFinder = (centerR: number, centerC: number) => {
    for (let dy = -4; dy <= 4; dy++) {
      for (let dx = -4; dx <= 4; dx++) {
        const r = centerR + dy;
        const c = centerC + dx;
        if (r < 0 || r >= size || c < 0 || c >= size) continue;
        const dist = Math.max(Math.abs(dx), Math.abs(dy));
        setFunc(r, c, dist !== 2 && dist !== 4);
      }
    }
  };
  drawFinder(3, 3);
  drawFinder(3, size - 4);
  drawFinder(size - 4, 3);

  // Alignment patterns
  const centers = ALIGNMENT_COORDS[version];
  for (let i = 0; i < centers.length; i++) {
    for (let j = 0; j < centers.length; j++) {
      if (
        (i === 0 && j === 0) ||
        (i === 0 && j === centers.length - 1) ||
        (i === centers.length - 1 && j === 0)
      ) {
        continue;
      }
      const cr = centers[i];
      const cc = centers[j];
      for (let dy = -2; dy <= 2; dy++) {
        for (let dx = -2; dx <= 2; dx++) {
          const dist = Math.max(Math.abs(dx), Math.abs(dy));
          setFunc(cr + dy, cc + dx, dist !== 1);
        }
      }
    }
  }

  // Reserve format info + dark module (ISO/IEC 18004 Figure 25, coordinates are [row][col])
  const writeFormat = (target: boolean[][], bitsVal: number, markFunc: boolean) => {
    const put = (r: number, c: number, dark: boolean) => {
      target[r][c] = dark;
      if (markFunc) isFunc[r][c] = true;
    };
    // First copy around top-left finder: bits 0..5 down col 8, bit 6 at (7,8), bit 7 at (8,8),
    // bit 8 at (8,7), bits 9..14 left along row 8 to (8,0)
    for (let i = 0; i <= 5; i++) put(i, 8, ((bitsVal >>> i) & 1) !== 0);
    put(7, 8, ((bitsVal >>> 6) & 1) !== 0);
    put(8, 8, ((bitsVal >>> 7) & 1) !== 0);
    put(8, 7, ((bitsVal >>> 8) & 1) !== 0);
    for (let i = 9; i < 15; i++) put(8, 14 - i, ((bitsVal >>> i) & 1) !== 0);

    // Second copy: bits 0..7 along row 8 from right edge, bits 8..14 down col 8 at bottom-left
    for (let i = 0; i < 8; i++) put(8, size - 1 - i, ((bitsVal >>> i) & 1) !== 0);
    for (let i = 8; i < 15; i++) put(size - 15 + i, 8, ((bitsVal >>> i) & 1) !== 0);
    put(size - 8, 8, true); // always-dark module
  };
  writeFormat(modules, 0, true);

  // Version info for v >= 7
  if (version >= 7) {
    const vBits = versionBits(version);
    for (let i = 0; i < 18; i++) {
      const dark = ((vBits >>> i) & 1) !== 0;
      const a = size - 11 + (i % 3);
      const b = Math.floor(i / 3);
      setFunc(b, a, dark);
      setFunc(a, b, dark);
    }
  }

  // Place data bits in zigzag pattern
  let bitIdx = 0;
  const totalDataBits = finalCodewords.length * 8;
  for (let right = size - 1; right >= 1; right -= 2) {
    if (right === 6) right = 5;
    for (let vert = 0; vert < size; vert++) {
      for (let j = 0; j < 2; j++) {
        const col = right - j;
        const upward = ((right + 1) & 2) === 0;
        const row = upward ? size - 1 - vert : vert;
        if (!isFunc[row][col]) {
          let dark = false;
          if (bitIdx < totalDataBits) {
            dark = ((finalCodewords[bitIdx >>> 3] >>> (7 - (bitIdx & 7))) & 1) !== 0;
            bitIdx++;
          }
          modules[row][col] = dark;
        }
      }
    }
  }

  // Pick mask with lowest penalty score
  let bestMask = 0;
  let bestPenalty = Number.MAX_SAFE_INTEGER;
  let bestModules: boolean[][] = modules;

  for (let mask = 0; mask < 8; mask++) {
    const candidate = modules.map((row, r) =>
      row.map((val, c) => (!isFunc[r][c] && maskCondition(mask, r, c) ? !val : val)),
    );
    const fmt = formatBitsForMask(mask);
    // Write format info onto candidate
    writeFormat(candidate, fmt, false);

    const score = penaltyScore(candidate);
    if (score < bestPenalty) {
      bestPenalty = score;
      bestMask = mask;
      bestModules = candidate;
    }
  }

  void bestMask;
  return { version, size, modules: bestModules };
}
