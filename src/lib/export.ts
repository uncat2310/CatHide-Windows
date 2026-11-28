import { invoke } from "@tauri-apps/api/core";
import type { MaskCompositor } from "../engine/mask";
import { rotatedSize } from "./crop";
import { embedExif } from "./exif";
import type { ImageItem } from "./images";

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
export const lastFormat = (): ExportFormat => (load(FORMAT_KEY) === "jpeg" ? "jpeg" : "png");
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
export async function renderAndEncode(c: MaskCompositor, item: ImageItem, format: ExportFormat, exif: Uint8Array | null = null): Promise<Uint8Array> {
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
  const out = new OffscreenCanvas(cw, ch);
  const g = out.getContext("2d")!;
  if (format === "jpeg") {
    // JPEG has no alpha: flatten onto white instead of black.
    g.fillStyle = "#fff";
    g.fillRect(0, 0, cw, ch);
  }
  g.translate(-cx, -cy);
  g.rotate((item.rotation * Math.PI) / 2);
  const [ox, oy] = ([[0, 0], [0, -h], [-w, -h], [-w, 0]] as const)[item.rotation];
  g.drawImage(full, ox, oy);

  // Re-encoding through a canvas writes only pixels, so the source metadata is dropped unless
  // the user chose to keep it, in which case the (orientation-corrected) EXIF block is put back.
  const blob = await out.convertToBlob(format === "jpeg" ? { type: "image/jpeg", quality: 0.92 } : { type: "image/png" });
  const bytes = new Uint8Array(await blob.arrayBuffer());
  return exif ? embedExif(bytes, format, exif) : bytes;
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

