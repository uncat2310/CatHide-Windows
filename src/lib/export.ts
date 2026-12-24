import { invoke } from "@tauri-apps/api/core";
import type { MaskCompositor } from "../engine/mask";
import { preferredFormat } from "./capture";
import type { GlassRenderer } from "../engine/renderer";
import { pixelCrop } from "./crop";
import { blurRadius, blockSize, inStrip, isInk } from "./strokes";
import { embedExif } from "./exif";
import type { ImageItem } from "./images";
import { bakeInPlace, requireTranslation, type InPlace } from "./inplace";
import { sourceRows, type Region, type Tile } from "./overlayTiles";

/** Pixel size of an export: the texture after rotation and crop. */
export function outputSize(item: ImageItem): [number, number] {
  const { width, height } = pixelCrop(item.texWidth, item.texHeight, item.rotation, item.crop);
  return [width, height];
}

/** A PDF of page images (see write_pdf in lib.rs): page sizes keep the original paper size. */
export async function writePdf(path: string, pages: { jpeg: Uint8Array; w: number; h: number; ptPerPx: number }[]) {
  const meta = new TextEncoder().encode(JSON.stringify(pages.map((p) => ({ len: p.jpeg.length, w: p.w, h: p.h, pt_w: p.w * p.ptPerPx, pt_h: p.h * p.ptPerPx }))));
  const body = new Uint8Array(4 + meta.length + pages.reduce((n, p) => n + p.jpeg.length, 0));
  new DataView(body.buffer).setUint32(0, meta.length, true);
  body.set(meta, 4);
  let at = 4 + meta.length;
  for (const p of pages) {
    body.set(p.jpeg, at);
    at += p.jpeg.length;
  }
  await invoke("write_pdf", body, { headers: { "x-path": encodeURIComponent(path) } });
}

export type ExportFormat = "png" | "jpeg";
const FORMAT_KEY = "catHide.lastExportFormat";
const DIR_KEY = "catHide.lastExportDirectory";

export const extOf = (f: ExportFormat) => (f === "jpeg" ? "jpg" : "png");
export const formatOfPath = (path: string): ExportFormat => (/\.jpe?g$/i.test(path) ? "jpeg" : "png");
export const dirOf = (path: string) => path.replace(/[\\/][^\\/]*$/, "");

function load(key: string) {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}
function store(key: string, v: string) {
  try {
    localStorage.setItem(key, v);
  } catch {
    /* not persisted */
  }
}
export const lastFormat = (item: ImageItem): ExportFormat => preferredFormat(item.capture, load(FORMAT_KEY));
export const rememberFormat = (f: ExportFormat) => store(FORMAT_KEY, f);
export const lastDir = (item?: ImageItem) => load(DIR_KEY) || (item?.path ? dirOf(item.path) : null);
export const rememberDir = (d: string) => store(DIR_KEY, d);

/** "photo_cathide", or the user's own name when they renamed it (MosaicDocumentState). */
export function exportBaseName(item: ImageItem) {
  const stem = item.name.trim() || "cathide";
  return item.customName ? stem : `${stem}_cathide`;
}

/**
 * Render the masked image at full size and encode it. Re-encoding through a canvas writes only
 * pixels, so EXIF / GPS / camera metadata from the source never reaches the exported file.
 */
export async function renderAndEncode(c: MaskCompositor, item: ImageItem & { tex: WebGLTexture }, format: ExportFormat, exif: Uint8Array | null = null): Promise<Uint8Array> {
  const out = renderOutput(c, item, format === "jpeg");
  // Re-encoding through a canvas writes only pixels, so the source metadata is dropped unless
  // the user chose to keep it, in which case the (orientation-corrected) EXIF block is put back.
  return encodeCanvas(out, format, exif);
}

async function encodeCanvas(out: OffscreenCanvas, format: ExportFormat, exif: Uint8Array | null) {
  const blob = await out.convertToBlob(format === "jpeg" ? { type: "image/jpeg", quality: 0.92 } : { type: "image/png" });
  const bytes = new Uint8Array(await blob.arrayBuffer());
  return exif ? embedExif(bytes, format, exif) : bytes;
}

/** The masked image at full size, rotated and cropped, on a canvas (`white`: no transparency). */
/** `inPlace`: with the 原位翻译 translations shown on it (not when reading the text to translate). */
export function renderOutput(c: MaskCompositor, item: ImageItem & { tex: WebGLTexture }, white = false, inPlace = true): OffscreenCanvas {
  const w = item.texWidth;
  const h = item.texHeight;
  const px = c.renderFull(item, item.strokes);
  const full = new OffscreenCanvas(w, h);
  full.getContext("2d")!.putImageData(new ImageData(new Uint8ClampedArray(px.buffer as ArrayBuffer), w, h), 0, 0);

  // Rotate, then crop (both non-destructive until here).
  return cropCanvas(full, item, white, inPlace);
}

/** Limit extra decoding to images within the long-capture budget. */
export function canUseSourcePixels(item: ImageItem, maxTextureSize: number) {
  if (!item.source || item.doc || item.width * item.height > 134_217_728) return false;
  if (item.width === item.texWidth && item.height === item.texHeight) return false;
  return !item.strokes.length || (item.width <= maxTextureSize && (item.scrollCapture || item.height > item.width * 2.5));
}

/** A long page can exceed the GPU limit even when only a few rows are kept.
 * Composite overlapping strips at original resolution. The overlap feeds the
 * Gaussian kernel and mosaic samples, but is never written to the result. */
async function drawStrips(
  renderer: GlassRenderer, compositor: MaskCompositor, item: ImageItem,
  bitmap: ImageBitmap, out: OffscreenCanvasRenderingContext2D, first: number, end: number,
) {
  const { width, height, strokes } = item;
  let overlap = 0;
  for (const s of strokes) {
    if (isInk(s) || s.tool === "eraser") continue;
    if (s.effect === "blur") overlap = Math.max(overlap, 3 * blurRadius(s.granularity, width, height) + 1);
    if (s.effect === "mosaic") overlap = Math.max(overlap, blockSize(s.granularity, width, height));
  }
  const step = Math.min(2048, renderer.maxTextureSize - 2 * overlap, Math.floor(4_000_000 / width));
  if (step < 1) throw new Error("图片超出显卡限制");
  const strip = new OffscreenCanvas(width, Math.min(height, step + 2 * overlap));
  const ctx = strip.getContext("2d", { willReadFrequently: true });
  if (!ctx) throw new Error("无法绘制长图");
  const gl = renderer.gl;
  try {
    for (let row = first; row < end; row += step) {
      const count = Math.min(step, end - row);
      const top = Math.max(0, row - overlap);
      const rows = Math.min(height, row + count + overlap) - top;
      if (strip.height !== rows) strip.height = rows;
      ctx.globalCompositeOperation = "copy";
      ctx.drawImage(bitmap, 0, top, width, rows, 0, 0, width, rows);
      const tex = renderer.createImageTexture(strip);
      try {
        const px = compositor.renderFull(
          { tex, texWidth: width, texHeight: rows, width, height, stripTop: top },
          strokes.map(s => inStrip(s, top)),
        );
        // A graphics error must not produce a partly redacted export.
        if (gl.isContextLost() || gl.getError() !== gl.NO_ERROR) throw new Error("长图合成失败，请重试");
        ctx.putImageData(new ImageData(new Uint8ClampedArray(px.buffer as ArrayBuffer), width, rows), 0, 0);
        out.drawImage(strip, 0, row - top, width, count, 0, row, width, count);
      } finally {
        renderer.deleteTexture(tex);
      }
      if (row + step < end) await new Promise<void>(resolve => setTimeout(resolve, 0));
    }
  } finally {
    strip.width = 0;
  }
}

/** Decode once. Only masked, cropped pixels are handed to the OCR reader.
 * The overlap for OCR is independent of the blur/mosaic kernel overlap. */
export async function readSourceTiles<T>(
  renderer: GlassRenderer, compositor: MaskCompositor, item: ImageItem, tiles: Tile[],
  active: () => boolean, read: (pixels: Uint8Array, tile: Tile) => Promise<T>,
) {
  const bitmap = await createImageBitmap(item.source!, { imageOrientation: "from-image" });
  try {
    if (bitmap.width !== item.width || bitmap.height !== item.height) throw new Error("原图尺寸已变更");
    const results: T[] = [];
    for (const tile of tiles) {
      if (!active()) throw new Error("翻译已取消");
      const { out, g, first, end } = outputCanvas(bitmap, item, false, tile);
      try {
        if (item.strokes.length) await drawStrips(renderer, compositor, item, bitmap, g, first, end);
        else g.drawImage(bitmap, 0, 0);
        const { data } = g.getImageData(0, 0, out.width, out.height);
        out.width = 0;
        if (!active()) throw new Error("翻译已取消");
        results.push(await read(new Uint8Array(data.buffer), tile));
      } finally {
        out.width = 0;
      }
    }
    return results;
  } finally {
    bitmap.close();
  }
}

/** Keep original pixels while baking the same live translation the user saw. */
export async function encodeSourceCrop(
  renderer: GlassRenderer, compositor: MaskCompositor, item: ImageItem, source: Blob,
  format: ExportFormat, exif: Uint8Array | null, expected: InPlace | undefined,
) {
  requireTranslation(item.id, expected);
  const bitmap = await createImageBitmap(source, { imageOrientation: "from-image" });
  try {
    if (bitmap.width !== item.width || bitmap.height !== item.height) throw new Error("原图尺寸已变更");
    const { out, g, first, end } = outputCanvas(bitmap, item, format === "jpeg");
    try {
      if (item.strokes.length) await drawStrips(renderer, compositor, item, bitmap, g, first, end);
      else g.drawImage(bitmap, 0, 0);
      requireTranslation(item.id, expected);
      bakeInPlace(out, item.id);
      return await encodeCanvas(out, format, exif);
    } finally {
      out.width = 0;
    }
  } finally {
    bitmap.close();
  }
}

function outputCanvas(full: OffscreenCanvas | ImageBitmap, item: ImageItem, white: boolean, tile?: Region) {
  const { width: w, height: h } = full;
  const crop = pixelCrop(w, h, item.rotation, item.crop);
  const { width, height } = tile ?? crop;
  const x = crop.x + (tile?.x ?? 0), y = crop.y + (tile?.y ?? 0);
  const { first, end } = sourceRows(h, item.rotation, { x, y, width, height });
  const out = new OffscreenCanvas(width, height);
  const g = out.getContext("2d");
  if (!g) throw new Error("无法绘制图片");
  if (white) {
    g.fillStyle = "#fff";
    g.fillRect(0, 0, width, height);
  }
  // Integer quarter turns keep source pixel centres on the grid.
  const transforms = [[1, 0, 0, 1, 0, 0], [0, 1, -1, 0, h, 0], [-1, 0, 0, -1, w, h], [0, -1, 1, 0, 0, w]];
  const [a, b, c, d, tx, ty] = transforms[item.rotation];
  g.setTransform(a, b, c, d, tx - x, ty - y);
  return { out, g, first, end };
}

function cropCanvas(full: OffscreenCanvas, item: ImageItem, white: boolean, inPlace: boolean) {
  const { x, y, width, height } = pixelCrop(full.width, full.height, item.rotation, item.crop);
  if (!white && !item.rotation && !x && !y && width === full.width && height === full.height) {
    if (inPlace) bakeInPlace(full, item.id);
    return full;
  }
  const { out, g } = outputCanvas(full, item, white);
  g.drawImage(full, 0, 0);
  if (inPlace) bakeInPlace(out, item.id);
  return out;
}

export async function writeFile(path: string, bytes: Uint8Array) {
  await invoke("write_file", bytes, { headers: { "x-path": encodeURIComponent(path) } });
}

/** A path in `dir` that doesn't overwrite an existing file ("name.png", "name-2.png", …). */
export async function uniquePath(dir: string, base: string, ext: string) {
  return invoke<string>("unique_path", { dir, base, ext });
}

/** Browser dev mode: hand the file to the browser's download. */
export function download(bytes: Uint8Array, name: string, format: ExportFormat) {
  const url = URL.createObjectURL(new Blob([bytes as BlobPart], { type: format === "jpeg" ? "image/jpeg" : "image/png" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 5000);
}

