import { invoke } from "@tauri-apps/api/core";
import type { GlassRenderer } from "../engine/renderer";
import { inTauri } from "./platform";
import { FULL_CROP, isFullCrop, type CropRect, type Rotation } from "./crop";
import type { Stroke } from "./strokes";

export interface ImageItem {
  id: string;
  /** File name without extension; editable from the title capsule. */
  name: string;
  ext: string;
  /** Absolute path when opened from disk through Tauri. */
  path?: string;
  /** Original pixel size (the texture may be downscaled to fit the GPU). */
  width: number;
  height: number;
  tex: WebGLTexture;
  texWidth: number;
  texHeight: number;
  thumb: string;
  /** Committed strokes, oldest first, and the redo stack (MosaicQueueItem). */
  strokes: Stroke[];
  redo: Stroke[];
  exported: boolean;
  /** Renamed by the user: export keeps the name instead of adding "_cathide". */
  customName: boolean;
  /** Non-destructive rotation (clockwise quarter turns) and crop of the rotated image. */
  rotation: Rotation;
  crop: CropRect;
}

/** Anything to export? (MosaicQueueItem.hasEdits) */
export const hasEdits = (p: ImageItem) => p.strokes.length > 0 || p.rotation !== 0 || !isFullCrop(p.crop);

export interface LoadResult {
  items: ImageItem[];
  failed: string[];
}

export const IMAGE_EXTENSIONS = ["png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff"];

let seq = 0;
const baseName = (p: string) => p.split(/[\\/]/).pop() || p;
function splitName(file: string) {
  const dot = file.lastIndexOf(".");
  return dot > 0 ? { name: file.slice(0, dot), ext: file.slice(dot + 1).toLowerCase() } : { name: file, ext: "" };
}

async function toItem(renderer: GlassRenderer, blob: Blob, fileName: string, path?: string): Promise<ImageItem> {
  const bmp = await createImageBitmap(blob, { imageOrientation: "from-image" });
  const { width, height } = bmp;
  const src = shrinkToFit(bmp, renderer.maxTextureSize);
  return {
    id: `img-${++seq}`,
    ...splitName(fileName),
    path,
    width,
    height,
    tex: renderer.createImageTexture(src),
    texWidth: src.width,
    texHeight: src.height,
    thumb: await thumbnail(src),
    strokes: [],
    redo: [],
    exported: false,
    customName: false,
    rotation: 0,
    crop: FULL_CROP,
  };
}

/** Load images from file paths (Tauri). Folders are expanded; files are read and decoded 4 at a time. */
export async function loadPaths(renderer: GlassRenderer, paths: string[]): Promise<LoadResult> {
  const files = await invoke<string[]>("expand_image_paths", { paths });
  if (!files.length) return { items: [], failed: paths.map(baseName) };
  const results: (ImageItem | null)[] = new Array(files.length).fill(null);
  let next = 0;
  const worker = async () => {
    while (next < files.length) {
      const i = next++;
      try {
        const bytes = await invoke<ArrayBuffer>("read_image", { path: files[i] });
        results[i] = await toItem(renderer, new Blob([bytes]), baseName(files[i]), files[i]);
      } catch {
        results[i] = null;
      }
    }
  };
  await Promise.all(Array.from({ length: Math.min(4, files.length) }, worker));
  return {
    items: results.filter((r): r is ImageItem => !!r),
    failed: files.filter((_, i) => !results[i]).map(baseName),
  };
}

/** Free an image's GPU texture and thumbnail URL when it leaves the list. */
export function releaseItem(renderer: GlassRenderer, item: ImageItem) {
  renderer.deleteTexture(item.tex);
  URL.revokeObjectURL(item.thumb);
}

/** Load images from File objects (browser dev mode, drag from a browser, or paste). */
export async function loadFiles(renderer: GlassRenderer, files: File[]): Promise<LoadResult> {
  const items: ImageItem[] = [];
  const failed: string[] = [];
  for (const f of files) {
    if (!f.type.startsWith("image/")) {
      failed.push(f.name);
      continue;
    }
    try {
      items.push(await toItem(renderer, f, f.name && f.name !== "image.png" ? f.name : pastedName()));
    } catch {
      failed.push(f.name);
    }
  }
  return { items, failed };
}

/** Read an image from the system clipboard. Returns null when the clipboard holds no image. */
export async function loadClipboard(renderer: GlassRenderer): Promise<ImageItem | null> {
  if (inTauri) {
    try {
      const { readImage } = await import("@tauri-apps/plugin-clipboard-manager");
      const img = await readImage();
      const { width, height } = await img.size();
      const rgba = await img.rgba();
      const c = new OffscreenCanvas(width, height);
      c.getContext("2d")!.putImageData(new ImageData(new Uint8ClampedArray(rgba), width, height), 0, 0);
      return await toItem(renderer, await c.convertToBlob({ type: "image/png" }), pastedName());
    } catch {
      return null;
    }
  }
  try {
    for (const entry of await navigator.clipboard.read()) {
      const type = entry.types.find((t) => t.startsWith("image/"));
      if (type) return await toItem(renderer, await entry.getType(type), pastedName());
    }
  } catch {
    /* no permission or no image */
  }
  return null;
}

function pastedName() {
  const d = new Date();
  const p = (n: number) => String(n).padStart(2, "0");
  return `粘贴的图片 ${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}.${p(d.getMinutes())}.${p(d.getSeconds())}.png`;
}

function shrinkToFit(bmp: ImageBitmap, max: number): ImageBitmap | OffscreenCanvas {
  const s = Math.min(1, max / Math.max(bmp.width, bmp.height));
  if (s === 1) return bmp;
  const c = new OffscreenCanvas(Math.round(bmp.width * s), Math.round(bmp.height * s));
  c.getContext("2d")!.drawImage(bmp, 0, 0, c.width, c.height);
  bmp.close();
  return c;
}

/** Square, centre-cropped thumbnail at 2× the 54pt tile. */
async function thumbnail(src: ImageBitmap | OffscreenCanvas): Promise<string> {
  const S = 108;
  const c = new OffscreenCanvas(S, S);
  const g = c.getContext("2d")!;
  g.imageSmoothingQuality = "high";
  const s = Math.max(S / src.width, S / src.height);
  g.drawImage(src, (S - src.width * s) / 2, (S - src.height * s) / 2, src.width * s, src.height * s);
  return URL.createObjectURL(await c.convertToBlob({ type: "image/jpeg", quality: 0.85 }));
}
