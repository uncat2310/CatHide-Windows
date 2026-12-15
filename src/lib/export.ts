import { invoke } from "@tauri-apps/api/core";
import type { MaskCompositor } from "../engine/mask";
import { preferredFormat } from "./capture";
import { rotatedSize } from "./crop";
import { embedExif } from "./exif";
import type { ImageItem } from "./images";
import { bakeInPlace } from "./inplace";

/** Pixel size of an export: the texture after rotation and crop. */
export function outputSize(item: ImageItem): [number, number] {
  const [rw, rh] = rotatedSize(item.texWidth, item.texHeight, item.rotation);
  const cx = Math.round(item.crop.x * rw);
  const cy = Math.round(item.crop.y * rh);
  return [Math.max(1, Math.min(rw - cx, Math.round(item.crop.w * rw))), Math.max(1, Math.min(rh - cy, Math.round(item.crop.h * rh)))];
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
  const [rw, rh] = rotatedSize(w, h, item.rotation);
  const cx = Math.round(item.crop.x * rw);
  const cy = Math.round(item.crop.y * rh);
  const cw = Math.max(1, Math.min(rw - cx, Math.round(item.crop.w * rw)));
  const ch = Math.max(1, Math.min(rh - cy, Math.round(item.crop.h * rh)));
  if (!white && item.rotation === 0 && cx === 0 && cy === 0 && cw === w && ch === h) {
    if (inPlace) bakeInPlace(full, item.id);
    return full;
  }
  const out = new OffscreenCanvas(cw, ch);
  const g = out.getContext("2d")!;
  if (white) {
    // JPEG has no alpha: flatten onto white instead of black.
    g.fillStyle = "#fff";
    g.fillRect(0, 0, cw, ch);
  }
  g.translate(-cx, -cy);
  g.rotate((item.rotation * Math.PI) / 2);
  const [ox, oy] = ([[0, 0], [0, -h], [-w, -h], [-w, 0]] as const)[item.rotation];
  g.drawImage(full, ox, oy);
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

