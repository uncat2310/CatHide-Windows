import { invoke } from "@tauri-apps/api/core";
import type { MaskCompositor } from "../engine/mask";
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
export async function renderAndEncode(c: MaskCompositor, item: ImageItem, format: ExportFormat): Promise<Uint8Array> {
  const w = item.texWidth;
  const h = item.texHeight;
  const px = c.renderFull(item, item.strokes);
  const canvas = new OffscreenCanvas(w, h);
  canvas.getContext("2d")!.putImageData(new ImageData(new Uint8ClampedArray(px.buffer as ArrayBuffer), w, h), 0, 0);
  let out: OffscreenCanvas = canvas;
  if (format === "jpeg") {
    // JPEG has no alpha: flatten onto white instead of black.
    out = new OffscreenCanvas(w, h);
    const g = out.getContext("2d")!;
    g.fillStyle = "#fff";
    g.fillRect(0, 0, w, h);
    g.drawImage(canvas, 0, 0);
  }
  const blob = await out.convertToBlob(format === "jpeg" ? { type: "image/jpeg", quality: 0.92 } : { type: "image/png" });
  return new Uint8Array(await blob.arrayBuffer());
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

