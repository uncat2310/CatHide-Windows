// 智能压缩, as SmartCompressor.swift: picks the smallest file that still looks the same.
// Screenshots of apps and text stay PNG (lossless; a palette PNG when there are few colours),
// photos become JPEG at the lowest quality that keeps them visually unchanged.

export type CompressFormat = { kind: "png" } | { kind: "palette"; colors: number } | { kind: "jpeg"; quality: number };
export type CompressContent = "graphic" | "photo";

export interface CompressResult {
  bytes: Uint8Array;
  format: CompressFormat;
  content: CompressContent;
  width: number;
  height: number;
  /** Size of the plain lossless PNG of the input, for the before / after comparison. */
  originalBytes: number;
}

export const formatExt = (f: CompressFormat) => (f.kind === "jpeg" ? "jpg" : "png");
export const formatTitle = (f: CompressFormat) =>
  f.kind === "png" ? "PNG（无损）" : f.kind === "palette" ? `PNG · ${f.colors} 色（无损）` : `JPEG · 质量 ${Math.round(f.quality * 100)}%`;
export const contentTitle = (c: CompressContent) => (c === "graphic" ? "界面 / 文字截图" : "照片类图片");
/** Why this format was chosen; worded for what the image was recognised as. */
export const formatReason = (f: CompressFormat, c: CompressContent) =>
  f.kind === "palette"
    ? "图片颜色很少，换成调色板 PNG，画面完全不变。"
    : f.kind === "png"
      ? c === "graphic"
        ? "文字和界面用 JPEG 会出现毛边，所以保持无损 PNG。"
        : "换成 JPEG 省不了多少体积，所以保持无损 PNG。"
      : c === "graphic"
        ? "画面过渡平滑，用 JPEG 也看不出差别，体积小得多。"
        : "已选出看不出差别的最低质量；照片用 JPEG 体积小得多。";

/** Minimum PSNR (dB) a JPEG must keep. Text edges show artefacts first, so graphics need more. */
const PHOTO_PSNR = 37;
const GRAPHIC_PSNR = 42;
const JPEG_QUALITIES = [0.92, 0.86, 0.8, 0.74, 0.68, 0.6];

const tick = () => new Promise((r) => setTimeout(r, 0));

async function encode(c: OffscreenCanvas, type: "image/png" | "image/jpeg", quality?: number) {
  return new Uint8Array(await (await c.convertToBlob({ type, quality })).arrayBuffer());
}

function pixels(c: OffscreenCanvas) {
  const d = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
  return new Uint32Array(d.buffer, d.byteOffset, d.byteLength / 4);
}

/** Half size with good filtering (two 2× steps are no better than one at exactly 50 %). */
function halved(src: OffscreenCanvas) {
  const out = new OffscreenCanvas(Math.max(1, Math.floor(src.width / 2)), Math.max(1, Math.floor(src.height / 2)));
  const g = out.getContext("2d")!;
  g.imageSmoothingEnabled = true;
  g.imageSmoothingQuality = "high";
  g.drawImage(src, 0, 0, out.width, out.height);
  return out;
}

/** Share of pixels equal to their right-hand neighbour: about 0.7+ for app screenshots, well under 0.2 for photos. */
function flatRatio(px: Uint32Array, w: number, h: number) {
  let same = 0;
  let total = 0;
  const step = Math.max(1, Math.floor(h / 400));
  for (let y = 0; y < h; y += step) {
    const row = y * w;
    for (let x = 0; x < w - 1; x++) {
      if (px[row + x] === px[row + x + 1]) same++;
      total++;
    }
  }
  return total ? same / total : 1;
}

function psnr(a: Uint32Array, b: Uint32Array) {
  let sum = 0;
  for (let i = 0; i < a.length; i++) {
    const p = a[i];
    const q = b[i];
    const dr = (p & 0xff) - (q & 0xff);
    const dg = ((p >>> 8) & 0xff) - ((q >>> 8) & 0xff);
    const db = ((p >>> 16) & 0xff) - ((q >>> 16) & 0xff);
    sum += dr * dr + dg * dg + db * db;
  }
  const mse = sum / (a.length * 3);
  return mse === 0 ? 99 : 10 * Math.log10((255 * 255) / mse);
}

// ---- palette PNG (lossless, only when the image already has ≤ 256 colours) ----

const CRC = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c >>> 0;
  }
  return t;
})();

function crc32(bytes: Uint8Array) {
  let c = 0xffffffff;
  for (const b of bytes) c = CRC[(c ^ b) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

function chunk(type: string, data: Uint8Array) {
  const out = new Uint8Array(12 + data.length);
  const v = new DataView(out.buffer);
  v.setUint32(0, data.length);
  for (let i = 0; i < 4; i++) out[4 + i] = type.charCodeAt(i);
  out.set(data, 8);
  v.setUint32(8 + data.length, crc32(out.subarray(4, 8 + data.length)));
  return out;
}

async function zlib(data: Uint8Array) {
  const stream = new Blob([data as BlobPart]).stream().pipeThrough(new CompressionStream("deflate"));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}

async function palettePng(px: Uint32Array, w: number, h: number): Promise<{ bytes: Uint8Array; colors: number } | null> {
  const index = new Map<number, number>();
  const table: number[] = [];
  // One filter byte (0 = none) per row, then the row's indices.
  const raw = new Uint8Array(h * (w + 1));
  for (let y = 0; y < h; y++) {
    const at = y * (w + 1);
    for (let x = 0; x < w; x++) {
      const c = px[y * w + x];
      let i = index.get(c);
      if (i === undefined) {
        if (table.length >= 256) return null;
        i = table.length;
        index.set(c, i);
        table.push(c);
      }
      raw[at + 1 + x] = i;
    }
    if (y % 256 === 255) await tick();
  }
  const ihdr = new Uint8Array(13);
  const v = new DataView(ihdr.buffer);
  v.setUint32(0, w);
  v.setUint32(4, h);
  ihdr.set([8, 3, 0, 0, 0], 8); // 8-bit indexed
  const plte = new Uint8Array(table.length * 3);
  table.forEach((c, i) => plte.set([c & 0xff, (c >>> 8) & 0xff, (c >>> 16) & 0xff], i * 3));
  const parts = [new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", ihdr), chunk("PLTE", plte), chunk("IDAT", await zlib(raw)), chunk("IEND", new Uint8Array())];
  const bytes = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    bytes.set(p, at);
    at += p.length;
  }
  return { bytes, colors: table.length };
}

// ---- JPEG search ----

async function bestJpeg(c: OffscreenCanvas, px: Uint32Array, content: CompressContent) {
  const target = content === "photo" ? PHOTO_PSNR : GRAPHIC_PSNR;
  const back = new OffscreenCanvas(c.width, c.height);
  const g = back.getContext("2d", { willReadFrequently: true })!;
  let chosen: { bytes: Uint8Array; quality: number } | null = null;
  for (const q of JPEG_QUALITIES) {
    const bytes = await encode(c, "image/jpeg", q);
    const bmp = await createImageBitmap(new Blob([bytes as BlobPart], { type: "image/jpeg" }));
    g.clearRect(0, 0, back.width, back.height);
    g.drawImage(bmp, 0, 0);
    bmp.close();
    if (psnr(px, pixels(back)) < target) break;
    chosen = { bytes, quality: q };
    await tick();
  }
  return chosen;
}

/** `halve`: also scale to half the pixel size, e.g. a high-DPI screenshot to 1×. */
export async function smartCompress(input: OffscreenCanvas, halve: boolean): Promise<CompressResult> {
  const original = await encode(input, "image/png");
  const image = halve && input.width >= 2 && input.height >= 2 ? halved(input) : input;
  const px = pixels(image);
  const { width: w, height: h } = image;
  let opaque = true;
  for (let i = 0; i < px.length; i++) {
    if (px[i] >>> 24 !== 0xff) {
      opaque = false;
      break;
    }
  }
  const content: CompressContent = flatRatio(px, w, h) >= 0.45 ? "graphic" : "photo";
  let best: { bytes: Uint8Array; format: CompressFormat } = { bytes: image === input ? original : await encode(image, "image/png"), format: { kind: "png" } };
  await tick();

  if (opaque) {
    const palette = await palettePng(px, w, h);
    if (palette && palette.bytes.length < best.bytes.length) best = { bytes: palette.bytes, format: { kind: "palette", colors: palette.colors } };
  }
  // JPEG has no transparency, and a palette PNG is already tiny.
  if (opaque && best.format.kind === "png") {
    const jpeg = await bestJpeg(image, px, content);
    const worthIt = content === "photo" ? 0.9 : 0.5;
    if (jpeg && jpeg.bytes.length < best.bytes.length * worthIt) best = { bytes: jpeg.bytes, format: { kind: "jpeg", quality: jpeg.quality } };
  }
  return { ...best, content, width: w, height: h, originalBytes: original.length };
}

export function formatBytes(n: number) {
  return n < 1024 * 1024 ? `${Math.max(1, Math.round(n / 1024))} KB` : `${(n / 1024 / 1024).toFixed(n < 10 * 1024 * 1024 ? 2 : 1)} MB`;
}
