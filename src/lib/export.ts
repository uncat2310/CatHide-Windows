import { imageBlob } from "./imageEncoder";
import { renderPage } from "./pdf";
import { invoke } from "@tauri-apps/api/core";
import type { MaskCompositor } from "../engine/mask";
import { preferredFormat } from "./capture";
import type { GlassRenderer } from "../engine/renderer";
import { isFullCrop, pixelCrop } from "./crop";
import { blurRadius, blockSize, isInk, stripPlan } from "./strokes";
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
  try { return await encodeCanvas(out, format, exif); }
  finally { out.width = 0; }
}

/** Unmodified PDF pages already have a white background from Windows.Data.Pdf. */
export async function encodePlainPage(item: ImageItem) {
  const { doc, texWidth: w, texHeight: h } = item;
  if (!doc || item.strokes.length || item.rotation || !isFullCrop(item.crop)) throw new Error("页面已修改");
  requireTranslation(item.id, undefined);
  const bitmap = await renderPage(doc.pdf, doc.page, w, h);
  const out = new OffscreenCanvas(w, h);
  try {
    const renderer = out.getContext("bitmaprenderer");
    if (renderer) renderer.transferFromImageBitmap(bitmap);
    else out.getContext("2d")!.drawImage(bitmap, 0, 0);
    return await encodeCanvas(out, "jpeg", null);
  } finally {
    bitmap.close();
    out.width = 0;
  }
}

async function encodeCanvas(out: OffscreenCanvas, format: ExportFormat, exif: Uint8Array | null) {
  const blob = await imageBlob(out, format === "jpeg" ? { type: "image/jpeg", quality: 0.92 } : { type: "image/png" });
  const bytes = new Uint8Array(await blob.arrayBuffer());
  return exif ? embedExif(bytes, format, exif) : bytes;
}

type TexturedImage = ImageItem & { tex: WebGLTexture };

/** Read the masked selection, never the original pixels under a redaction.
 * Opaque, upright screenshots are already in IPC order after WebGL readback.
 * Keep canvas alpha normalization for transparent images (including hidden RGB). */
export function readOutput(c: MaskCompositor, item: TexturedImage, inPlace = false) {
  const pixels = c.renderFull(item, item.strokes);
  const { texWidth: width, texHeight: height } = item;
  if (!inPlace && !item.rotation) {
    const crop = pixelCrop(width, height, 0, item.crop);
    if (crop.width === width && crop.height === height) {
      // AND the alpha bytes in eight-pixel groups. Keep the canvas conversion
      // for any transparency so hidden RGB values never reach an OCR reader.
      const rgba = new Uint32Array(pixels.buffer, pixels.byteOffset, pixels.byteLength / 4);
      let i = 0, alpha = -1;
      for (; i + 7 < rgba.length && alpha >>> 24 === 255; i += 8) {
        alpha &= rgba[i] & rgba[i+1] & rgba[i+2] & rgba[i+3] & rgba[i+4] & rgba[i+5] & rgba[i+6] & rgba[i+7];
      }
      for (; i < rgba.length && alpha >>> 24 === 255; i++) alpha &= rgba[i];
      if (alpha >>> 24 === 255) return { pixels, width, height };
    }
  }
  const out = outputFromPixels(pixels, item, false, inPlace);
  try {
    const data = out.getContext("2d")!.getImageData(0, 0, out.width, out.height);
    return { pixels: new Uint8Array(data.data.buffer), width: out.width, height: out.height };
  } finally { out.width = 0; }
}

export function renderOutput(c: MaskCompositor, item: TexturedImage, white = false): OffscreenCanvas {
  return outputFromPixels(c.renderFull(item, item.strokes), item, white, true);
}

function outputFromPixels(px: Uint8Array, item: ImageItem, white: boolean, inPlace: boolean) {
  const { texWidth: w, texHeight: h } = item;
  const full = new OffscreenCanvas(w, h);
  full.getContext("2d")!.putImageData(new ImageData(new Uint8ClampedArray(px.buffer as ArrayBuffer), w, h), 0, 0);
  const crop = pixelCrop(w, h, item.rotation, item.crop);
  let result = full;
  if (white || item.rotation || crop.width !== w || crop.height !== h) {
    const { out, g } = outputCanvas(full, item, white);
    g.drawImage(full, 0, 0);
    full.width = 0;
    result = out;
  }
  if (inPlace) bakeInPlace(result, item.id);
  return result;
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
function stripRenderer(
  renderer: GlassRenderer, compositor: MaskCompositor, item: ImageItem,
  bitmap: ImageBitmap,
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
  const select = stripPlan(strokes, height);
  let texture: WebGLTexture | undefined;
  let pixels: Uint8Array<ArrayBuffer> | undefined;
  let strip: OffscreenCanvas | undefined;
  return {
    async draw(out: OffscreenCanvasRenderingContext2D, first: number, end: number) {
      for (let row = first; row < end; row += step) {
        const count = Math.min(step, end - row);
        const top = Math.max(0, row - overlap);
        const rows = Math.min(height, row + count + overlap) - top;
        const layers = select(top, rows);
        if (!layers.masks.length && !layers.ink.length) {
          out.drawImage(bitmap, 0, row, width, count, 0, row, width, count);
          continue;
        }
        strip ??= new OffscreenCanvas(width, rows);
        if (strip.height !== rows) {
          strip.height = rows;
          if (texture) renderer.deleteTexture(texture);
          texture = pixels = undefined;
        }
        const ctx = strip.getContext("2d", { willReadFrequently: true });
        if (!ctx) throw new Error("无法绘制长图");
        ctx.globalCompositeOperation = "copy";
        ctx.drawImage(bitmap, 0, top, width, rows, 0, 0, width, rows);
        texture = renderer.createImageTexture(strip, false, texture);
        pixels ??= new Uint8Array(width * rows * 4);
        compositor.renderFull(
          { tex: texture, texWidth: width, texHeight: rows, width, height, stripTop: top }, layers, pixels,
        );
        ctx.putImageData(new ImageData(new Uint8ClampedArray(pixels.buffer), width, rows), 0, 0);
        out.drawImage(strip, 0, row - top, width, count, 0, row, width, count);
        if (row + step < end) await new Promise<void>(resolve => setTimeout(resolve, 0));
      }
    },
    close() {
      if (texture) renderer.deleteTexture(texture);
      if (strip) strip.width = 0;
    },
  };
}

/** One decode and one set of scratch textures per job. Both consumers see
 * the same rotated, cropped, redacted pixels, including strip boundaries. */
async function withSource<T>(
  renderer: GlassRenderer, compositor: MaskCompositor, item: ImageItem, source: Blob,
  consume: (draw: (white: boolean, tile?: Tile) => Promise<OffscreenCanvas>) => Promise<T>,
) {
  const bitmap = await createImageBitmap(source, { imageOrientation: "from-image" });
  let strips: ReturnType<typeof stripRenderer> | undefined;
  try {
    if (bitmap.width !== item.width || bitmap.height !== item.height) throw new Error("原图尺寸已变更");
    if (item.strokes.length) strips = stripRenderer(renderer, compositor, item, bitmap);
    return await consume(async (white, tile) => {
      const { out, g, first, end } = outputCanvas(bitmap, item, white, tile);
      try {
        if (strips) await strips.draw(g, first, end);
        else g.drawImage(bitmap, 0, 0);
        return out;
      } catch (e) {
        out.width = 0;
        throw e;
      }
    });
  } finally {
    strips?.close();
    bitmap.close();
  }
}

export async function readSourceTiles<T>(
  renderer: GlassRenderer, compositor: MaskCompositor, item: ImageItem, tiles: Tile[],
  active: () => boolean, read: (pixels: Uint8Array, tile: Tile) => Promise<T>,
) {
  if (!active()) throw new Error("翻译已取消");
  return withSource(renderer, compositor, item, item.source!, async draw => {
    const results: T[] = [];
    for (const tile of tiles) {
      if (!active()) throw new Error("翻译已取消");
      const out = await draw(false, tile);
      let pixels: Uint8Array;
      try {
        if (!active()) throw new Error("翻译已取消");
        pixels = new Uint8Array(out.getContext("2d")!.getImageData(0, 0, out.width, out.height).data.buffer);
      } finally { out.width = 0; }
      results.push(await read(pixels, tile));
    }
    return results;
  });
}

/** Keep original pixels while baking the same live translation the user saw. */
export async function encodeSourceCrop(
  renderer: GlassRenderer, compositor: MaskCompositor, item: ImageItem, source: Blob,
  format: ExportFormat, exif: Uint8Array | null, expected: InPlace | undefined,
) {
  requireTranslation(item.id, expected);
  return withSource(renderer, compositor, item, source, async draw => {
    const out = await draw(format === "jpeg");
    try {
      requireTranslation(item.id, expected);
      bakeInPlace(out, item.id);
      return await encodeCanvas(out, format, exif);
    } finally { out.width = 0; }
  });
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

