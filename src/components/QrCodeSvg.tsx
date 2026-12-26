import { useMemo } from "react";

export type QrErrorCorrectionLevel = "L" | "M";

export interface QrMatrixResult {
  version: number;
  ecLevel: QrErrorCorrectionLevel;
  size: number;
  modules: boolean[][];
}

// ISO/IEC 18004 Table E.1 alignment pattern center coordinates (Versions 1..16)
const ALIGNMENT_CENTERS: readonly (readonly number[])[] = [
  [],
  [], // v1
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
];

// [ecCodewordsPerBlock, g1Blocks, g1DataCw, g2Blocks, g2DataCw]
type VersionEcSpec = readonly [number, number, number, number, number];

// ISO/IEC 18004 Table 9 for Versions 1..16
const EC_SPECS: Record<QrErrorCorrectionLevel, readonly VersionEcSpec[]> = {
  L: [
    [0, 0, 0, 0, 0],
    [7, 1, 19, 0, 0], // v1
    [10, 1, 34, 0, 0], // v2
    [15, 1, 55, 0, 0], // v3
    [20, 1, 80, 0, 0], // v4
    [26, 1, 108, 0, 0], // v5
    [18, 2, 68, 0, 0], // v6
    [20, 2, 78, 0, 0], // v7
    [24, 2, 97, 0, 0], // v8
    [30, 2, 116, 0, 0], // v9
    [18, 2, 68, 2, 69], // v10
    [20, 4, 81, 0, 0], // v11
    [24, 2, 92, 2, 93], // v12
    [26, 4, 107, 0, 0], // v13
    [30, 3, 115, 1, 116], // v14
    [22, 5, 87, 1, 88], // v15
    [24, 5, 98, 1, 99], // v16
  ],
  M: [
    [0, 0, 0, 0, 0],
    [10, 1, 16, 0, 0], // v1
    [16, 1, 28, 0, 0], // v2
    [26, 1, 44, 0, 0], // v3
    [18, 2, 32, 0, 0], // v4
    [24, 2, 43, 0, 0], // v5
    [16, 4, 27, 0, 0], // v6
    [18, 4, 31, 0, 0], // v7
    [22, 2, 38, 2, 39], // v8
    [22, 3, 36, 2, 37], // v9
    [26, 4, 43, 1, 44], // v10
    [30, 1, 50, 4, 51], // v11
    [22, 6, 36, 2, 37], // v12
    [22, 8, 37, 1, 38], // v13
    [24, 4, 40, 5, 41], // v14
    [24, 5, 41, 5, 42], // v15
    [28, 7, 45, 3, 46], // v16
  ],
};

// GF(256) with primitive polynomial x^8 + x^4 + x^3 + x^2 + 1 (0x11d)
const GF_EXP = new Uint8Array(512);
const GF_LOG = new Uint8Array(256);
(() => {
  let x = 1;
  for (let i = 0; i < 255; i++) {
    GF_EXP[i] = x;
    GF_LOG[x] = i;
    x <<= 1;
    if (x & 0x100) {
      x ^= 0x11d;
    }
  }
  for (let i = 255; i < 512; i++) {
    GF_EXP[i] = GF_EXP[i - 255];
  }
})();

function gfMul(a: number, b: number): number {
  if (a === 0 || b === 0) return 0;
  return GF_EXP[GF_LOG[a] + GF_LOG[b]];
}

function rsGeneratorPoly(degree: number): Uint8Array {
  let poly = new Uint8Array([1]);
  for (let i = 0; i < degree; i++) {
    const next = new Uint8Array(poly.length + 1);
    const factor = GF_EXP[i];
    for (let j = 0; j < poly.length; j++) {
      next[j] ^= poly[j];
      next[j + 1] ^= gfMul(poly[j], factor);
    }
    poly = next;
  }
  return poly;
}

function rsComputeRemainder(data: Uint8Array, ecLen: number): Uint8Array {
  const gen = rsGeneratorPoly(ecLen);
  const rem = new Uint8Array(ecLen);
  for (let i = 0; i < data.length; i++) {
    const factor = data[i] ^ rem[0];
    rem.copyWithin(0, 1);
    rem[ecLen - 1] = 0;
    if (factor !== 0) {
      for (let j = 0; j < ecLen; j++) {
        rem[j] ^= gfMul(gen[j + 1], factor);
      }
    }
  }
  return rem;
}

function totalDataCodewords(spec: VersionEcSpec): number {
  return spec[1] * spec[2] + spec[3] * spec[4];
}

function byteModeRequiredBits(version: number, byteLen: number): number {
  const countBits = version <= 9 ? 8 : 16;
  return 4 + countBits + byteLen * 8;
}

function selectVersionAndEc(
  byteLen: number,
  preferredEc: QrErrorCorrectionLevel,
): { version: number; ecLevel: QrErrorCorrectionLevel } {
  const levels: QrErrorCorrectionLevel[] =
    preferredEc === "M" ? ["M", "L"] : ["L"];
  for (const ec of levels) {
    const specs = EC_SPECS[ec];
    for (let v = 1; v <= 16; v++) {
      const capBits = totalDataCodewords(specs[v]) * 8;
      if (byteModeRequiredBits(v, byteLen) <= capBits) {
        return { version: v, ecLevel: ec };
      }
    }
  }
  throw new Error(
    `QR payload too large (${byteLen} bytes exceeds QR Version 16 capacity)`,
  );
}

function buildDataCodewords(
  bytes: Uint8Array,
  version: number,
  totalDataCw: number,
): Uint8Array {
  const bits: number[] = [];
  const pushBits = (val: number, len: number) => {
    for (let i = len - 1; i >= 0; i--) {
      bits.push((val >>> i) & 1);
    }
  };

  // Mode indicator: Byte mode = 0100
  pushBits(0b0100, 4);
  // Character count indicator
  pushBits(bytes.length, version <= 9 ? 8 : 16);
  // Payload bytes
  for (let i = 0; i < bytes.length; i++) {
    pushBits(bytes[i], 8);
  }

  const maxBits = totalDataCw * 8;
  // Terminator (up to 4 zero bits)
  const termLen = Math.min(4, maxBits - bits.length);
  for (let i = 0; i < termLen; i++) bits.push(0);
  // Pad to byte boundary
  while (bits.length % 8 !== 0) bits.push(0);

  const out = new Uint8Array(totalDataCw);
  let byteIdx = 0;
  for (let i = 0; i < bits.length; i += 8) {
    let b = 0;
    for (let j = 0; j < 8; j++) {
      b = (b << 1) | bits[i + j];
    }
    out[byteIdx++] = b;
  }

  // Pad codewords alternating 0xEC, 0x11
  let padToggle = 0;
  while (byteIdx < totalDataCw) {
    out[byteIdx++] = padToggle === 0 ? 0xec : 0x11;
    padToggle ^= 1;
  }
  return out;
}

function interleaveCodewords(
  dataCw: Uint8Array,
  spec: VersionEcSpec,
): Uint8Array {
  const [ecLen, g1Blocks, g1DataCw, g2Blocks, g2DataCw] = spec;
  const dataBlocks: Uint8Array[] = [];
  const ecBlocks: Uint8Array[] = [];
  let offset = 0;

  for (let i = 0; i < g1Blocks; i++) {
    const block = dataCw.subarray(offset, offset + g1DataCw);
    dataBlocks.push(block);
    ecBlocks.push(rsComputeRemainder(block, ecLen));
    offset += g1DataCw;
  }
  for (let i = 0; i < g2Blocks; i++) {
    const block = dataCw.subarray(offset, offset + g2DataCw);
    dataBlocks.push(block);
    ecBlocks.push(rsComputeRemainder(block, ecLen));
    offset += g2DataCw;
  }

  const maxDataLen = Math.max(g1DataCw, g2DataCw);
  const totalOut =
    dataCw.length + (g1Blocks + g2Blocks) * ecLen;
  const result = new Uint8Array(totalOut);
  let idx = 0;

  for (let col = 0; col < maxDataLen; col++) {
    for (const block of dataBlocks) {
      if (col < block.length) {
        result[idx++] = block[col];
      }
    }
  }
  for (let col = 0; col < ecLen; col++) {
    for (const ec of ecBlocks) {
      result[idx++] = ec[col];
    }
  }
  return result;
}

function computeFormatBits(ecLevel: QrErrorCorrectionLevel, mask: number): number {
  // EC indicator: L = 01, M = 00
  const ecBits = ecLevel === "L" ? 0b01 : 0b00;
  const data = (ecBits << 3) | (mask & 0b111);
  let rem = data << 10;
  for (let i = 4; i >= 0; i--) {
    if (rem & (1 << (i + 10))) {
      rem ^= 0x537 << i;
    }
  }
  return ((data << 10) | rem) ^ 0x5412;
}

function computeVersionBits(version: number): number {
  let rem = version << 12;
  for (let i = 5; i >= 0; i--) {
    if (rem & (1 << (i + 12))) {
      rem ^= 0x1f25 << i;
    }
  }
  return (version << 12) | rem;
}

function buildBaseMatrix(version: number): {
  size: number;
  modules: boolean[][];
  isFunction: boolean[][];
} {
  const size = 17 + 4 * version;
  const modules: boolean[][] = Array.from({ length: size }, () =>
    Array<boolean>(size).fill(false),
  );
  const isFunction: boolean[][] = Array.from({ length: size }, () =>
    Array<boolean>(size).fill(false),
  );

  const setFn = (r: number, c: number, dark: boolean) => {
    if (r < 0 || r >= size || c < 0 || c >= size) return;
    modules[r][c] = dark;
    isFunction[r][c] = true;
  };

  // Finder patterns + 1-module white separators
  const drawFinder = (top: number, left: number) => {
    for (let dr = -1; dr <= 7; dr++) {
      for (let dc = -1; dc <= 7; dc++) {
        const r = top + dr;
        const c = left + dc;
        if (r < 0 || r >= size || c < 0 || c >= size) continue;
        const dist = Math.max(Math.abs(dr - 3), Math.abs(dc - 3));
        const dark = dist !== 2 && dist !== 4;
        setFn(r, c, dark);
      }
    }
  };
  drawFinder(0, 0);
  drawFinder(0, size - 7);
  drawFinder(size - 7, 0);

  // Timing patterns
  for (let i = 8; i < size - 8; i++) {
    setFn(6, i, i % 2 === 0);
    setFn(i, 6, i % 2 === 0);
  }

  // Alignment patterns
  const centers = ALIGNMENT_CENTERS[version];
  for (let i = 0; i < centers.length; i++) {
    for (let j = 0; j < centers.length; j++) {
      const cr = centers[i];
      const cc = centers[j];
      // Skip corners overlapping the 3 finder patterns
      const isTopLeft = i === 0 && j === 0;
      const isTopRight = i === 0 && j === centers.length - 1;
      const isBottomLeft = i === centers.length - 1 && j === 0;
      if (isTopLeft || isTopRight || isBottomLeft) continue;
      for (let dr = -2; dr <= 2; dr++) {
        for (let dc = -2; dc <= 2; dc++) {
          const dist = Math.max(Math.abs(dr), Math.abs(dc));
          setFn(cr + dr, cc + dc, dist !== 1);
        }
      }
    }
  }

  // Reserve format info cells & dark module
  for (let i = 0; i <= 8; i++) {
    if (i !== 6) {
      setFn(8, i, false);
      setFn(i, 8, false);
    }
  }
  for (let i = size - 8; i < size; i++) {
    setFn(8, i, false);
  }
  for (let i = size - 7; i < size; i++) {
    setFn(i, 8, false);
  }
  // Fixed dark module
  setFn(size - 8, 8, true);

  // Version info blocks (Versions 7+)
  if (version >= 7) {
    const vBits = computeVersionBits(version);
    for (let i = 0; i < 18; i++) {
      const dark = ((vBits >>> i) & 1) === 1;
      const a = size - 11 + (i % 3);
      const b = Math.floor(i / 3);
      setFn(a, b, dark);
      setFn(b, a, dark);
    }
  }

  return { size, modules, isFunction };
}

function drawFormatBits(
  modules: boolean[][],
  ecLevel: QrErrorCorrectionLevel,
  mask: number,
): void {
  const size = modules.length;
  const bits = computeFormatBits(ecLevel, mask);
  const bitAt = (i: number) => ((bits >>> i) & 1) === 1;

  // Copy 1 around top-left finder
  const coords1: Array<[number, number]> = [
    [0, 8],
    [1, 8],
    [2, 8],
    [3, 8],
    [4, 8],
    [5, 8],
    [7, 8],
    [8, 8],
    [8, 7],
    [8, 5],
    [8, 4],
    [8, 3],
    [8, 2],
    [8, 1],
    [8, 0],
  ];
  for (let i = 0; i < 15; i++) {
    const [r, c] = coords1[i];
    modules[r][c] = bitAt(i);
  }

  // Copy 2 along top-right and bottom-left finders
  for (let i = 0; i < 8; i++) {
    modules[8][size - 1 - i] = bitAt(i);
  }
  for (let i = 8; i < 15; i++) {
    modules[size - 15 + i][8] = bitAt(i);
  }
  modules[size - 8][8] = true;
}

function placeDataModules(
  modules: boolean[][],
  isFunction: boolean[][],
  codewords: Uint8Array,
): void {
  const size = modules.length;
  let bitIdx = 0;
  const totalBits = codewords.length * 8;
  let upward = true;

  for (let rightCol = size - 1; rightCol >= 1; rightCol -= 2) {
    if (rightCol === 6) rightCol = 5; // Skip vertical timing column
    for (let step = 0; step < size; step++) {
      const r = upward ? size - 1 - step : step;
      for (let dc = 0; dc < 2; dc++) {
        const c = rightCol - dc;
        if (isFunction[r][c]) continue;
        let dark = false;
        if (bitIdx < totalBits) {
          dark = ((codewords[bitIdx >>> 3] >>> (7 - (bitIdx & 7))) & 1) === 1;
          bitIdx++;
        }
        modules[r][c] = dark;
      }
    }
    upward = !upward;
  }
}

function maskCondition(mask: number, r: number, c: number): boolean {
  switch (mask) {
    case 0:
      return (r + c) % 2 === 0;
    case 1:
      return r % 2 === 0;
    case 2:
      return c % 3 === 0;
    case 3:
      return (r + c) % 3 === 0;
    case 4:
      return (Math.floor(r / 2) + Math.floor(c / 3)) % 2 === 0;
    case 5:
      return ((r * c) % 2) + ((r * c) % 3) === 0;
    case 6:
      return (((r * c) % 2) + ((r * c) % 3)) % 2 === 0;
    case 7:
      return (((r + c) % 2) + ((r * c) % 3)) % 2 === 0;
    default:
      return false;
  }
}

function evaluatePenalty(modules: boolean[][]): number {
  const n = modules.length;
  let penalty = 0;

  // Rule 1: 5+ consecutive same-color modules in rows & columns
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
      const v = modules[r][c];
      if (
        v === modules[r][c + 1] &&
        v === modules[r + 1][c] &&
        v === modules[r + 1][c + 1]
      ) {
        penalty += 3;
      }
    }
  }

  // Rule 3: Finder-like 1:1:3:1:1 patterns with 4 light modules on either side
  const isFinderLike = (arr: boolean[], start: number): boolean => {
    // 10111010000 or 00001011101
    const p1 =
      arr[start] &&
      !arr[start + 1] &&
      arr[start + 2] &&
      arr[start + 3] &&
      arr[start + 4] &&
      !arr[start + 5] &&
      arr[start + 6] &&
      !arr[start + 7] &&
      !arr[start + 8] &&
      !arr[start + 9] &&
      !arr[start + 10];
    const p2 =
      !arr[start] &&
      !arr[start + 1] &&
      !arr[start + 2] &&
      !arr[start + 3] &&
      arr[start + 4] &&
      !arr[start + 5] &&
      arr[start + 6] &&
      arr[start + 7] &&
      arr[start + 8] &&
      !arr[start + 9] &&
      arr[start + 10];
    return p1 || p2;
  };
  for (let r = 0; r < n; r++) {
    for (let c = 0; c <= n - 11; c++) {
      if (isFinderLike(modules[r], c)) penalty += 40;
    }
  }
  const colBuf = new Array<boolean>(n);
  for (let c = 0; c < n; c++) {
    for (let r = 0; r < n; r++) colBuf[r] = modules[r][c];
    for (let r = 0; r <= n - 11; r++) {
      if (isFinderLike(colBuf, r)) penalty += 40;
    }
  }

  // Rule 4: Dark/light balance deviation from 50%
  let darkCount = 0;
  for (let r = 0; r < n; r++) {
    for (let c = 0; c < n; c++) {
      if (modules[r][c]) darkCount++;
    }
  }
  const total = n * n;
  const k = Math.floor(Math.abs(darkCount * 20 - total * 10) / total);
  penalty += k * 10;

  return penalty;
}

/**
 * Pure TypeScript ISO/IEC 18004 Byte-mode QR code encoder (Versions 1–16, EC L/M).
 */
export function encodeQrCode(
  text: string,
  preferredEcLevel: QrErrorCorrectionLevel = "M",
): QrMatrixResult {
  const utf8Bytes = new TextEncoder().encode(text);
  const { version, ecLevel } = selectVersionAndEc(
    utf8Bytes.length,
    preferredEcLevel,
  );
  const spec = EC_SPECS[ecLevel][version];
  const dataCw = buildDataCodewords(utf8Bytes, version, totalDataCodewords(spec));
  const fullCodewords = interleaveCodewords(dataCw, spec);

  const { size, modules: base, isFunction } = buildBaseMatrix(version);
  placeDataModules(base, isFunction, fullCodewords);

  let bestMask = 0;
  let bestPenalty = Number.POSITIVE_INFINITY;
  let bestModules: boolean[][] = base;

  for (let mask = 0; mask < 8; mask++) {
    const candidate = base.map((row, r) =>
      row.map((val, c) =>
        isFunction[r][c] ? val : maskCondition(mask, r, c) ? !val : val,
      ),
    );
    drawFormatBits(candidate, ecLevel, mask);
    const penalty = evaluatePenalty(candidate);
    if (penalty < bestPenalty) {
      bestPenalty = penalty;
      bestMask = mask;
      bestModules = candidate;
    }
  }

  void bestMask;
  return {
    version,
    ecLevel,
    size,
    modules: bestModules,
  };
}

export interface QrCodeSvgProps {
  value: string;
  size?: number;
  ecLevel?: QrErrorCorrectionLevel;
  quietZone?: number;
  label?: string;
  className?: string;
}

export function QrCodeSvg({
  value,
  size = 208,
  ecLevel = "M",
  quietZone = 4,
  label = "Pairing QR code",
  className = "",
}: QrCodeSvgProps) {
  const qr = useMemo(() => {
    try {
      return { ok: true as const, matrix: encodeQrCode(value, ecLevel) };
    } catch (err) {
      return {
        ok: false as const,
        error: err instanceof Error ? err.message : String(err),
      };
    }
  }, [value, ecLevel]);

  if (!qr.ok) {
    return (
      <div
        role="alert"
        className={`flex items-center justify-center rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] p-4 text-center text-xs text-[var(--danger)] ${className}`}
        style={{ width: size, height: size }}
      >
        {qr.error}
      </div>
    );
  }

  const { size: matrixSize, modules } = qr.matrix;
  const totalDim = matrixSize + quietZone * 2;
  const pathParts: string[] = [];
  for (let r = 0; r < matrixSize; r++) {
    const row = modules[r];
    let c = 0;
    while (c < matrixSize) {
      if (!row[c]) {
        c++;
        continue;
      }
      const start = c;
      while (c < matrixSize && row[c]) c++;
      const runWidth = c - start;
      pathParts.push(`M${start + quietZone},${r + quietZone}h${runWidth}v1h-${runWidth}z`);
    }
  }

  return (
    <svg
      role="img"
      aria-label={label}
      data-qr-version={qr.matrix.version}
      data-qr-size={matrixSize}
      viewBox={`0 0 ${totalDim} ${totalDim}`}
      width={size}
      height={size}
      shapeRendering="crispEdges"
      className={`block rounded-xl border border-[var(--border-subtle)] bg-white ${className}`}
    >
      <rect width={totalDim} height={totalDim} fill="#ffffff" />
      <path d={pathParts.join("")} fill="#111111" />
    </svg>
  );
}
