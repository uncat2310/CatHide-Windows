import { invoke } from "@tauri-apps/api/core";
import type { GlassRenderer } from "../engine/renderer";
import { inTauri } from "./platform";
import { FULL_CROP, isFullCrop, type CropRect, type Rotation } from "./crop";
import type { Stroke } from "./strokes";
import { closePdf, openPdf, pagePixels, PdfPasswordError, renderPage, type DocRef } from "./pdf";

export interface ImageItem {
  id: string;
  /** File name without extension; editable from the title capsule. */
  name: string;
  ext: string;
  /** Original PNG supplied by the native screenshot tool, never an arbitrary file. */
  capture?: boolean;
  scrollCapture?: boolean;
  /** Absolute path when opened from disk through Tauri. */
  path?: string;
  /** Original pixel size (the texture may be downscaled to fit the GPU). */
  width: number;
  height: number;
  /**
   * GPU copy at texWidth × texHeight, or null when not loaded: only the image on screen and its
   * neighbours are kept on the GPU (itemTexture loads it again from `source` or the PDF).
   */
  tex: WebGLTexture | null;
  /** The encoded file (a few MB at most), to decode again when needed. Not set for PDF pages. */
  source?: Blob;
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
  /** Set for the pages of a PDF (they share name, path and thumbnail). */
  doc?: DocRef;
}

/** Anything to export? (MosaicQueueItem.hasEdits) */
export const hasEdits = (p: ImageItem) => p.strokes.length > 0 || p.rotation !== 0 || !isFullCrop(p.crop);

export interface LoadResult {
  items: ImageItem[];
  failed: string[];
  /** PDFs that need a password (full paths). */
  locked?: string[];
}

const IMAGE_EXTENSIONS = ["png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff", "exr"];
export const OPEN_EXTENSIONS = [...IMAGE_EXTENSIONS, "pdf"];
const isPdf = (p: string) => /\.pdf$/i.test(p);

let docSeq = 0;

/** Every page of a PDF as list items. Pages stay unrendered (tex null) until they are shown. */
export async function loadPdf(renderer: GlassRenderer, path: string, password?: string): Promise<ImageItem[]> {
  const pdf = await openPdf(path, password);
  if (!pdf.pages.length) {
    closePdf(pdf.id);
    throw new Error("PDF 没有页面");
  }
  const docId = `doc-${++docSeq}`;
  const { name, ext } = splitName(baseName(path));
  const items = pdf.pages.map((pg, page): ImageItem => {
    const [w, h] = pagePixels(pg, renderer.maxTextureSize);
    return {
      id: `img-${++seq}`,
      name,
      ext,
      path,
      width: w,
      height: h,
      tex: null,
      texWidth: w,
      texHeight: h,
      // Page thumbnails are rendered when their Dock tile first shows (pageThumb).
      thumb: "",
      strokes: [],
      redo: [],
      exported: false,
      customName: false,
      rotation: 0,
      crop: FULL_CROP,
      doc: { id: docId, pdf: pdf.id, page, ptPerPx: ((pg.w * 72) / 96) / w },
    };
  });
  try {
    items[0].thumb = await pageThumb(items[0]);
  } catch (err) {
    closePdf(pdf.id);
    throw err;
  }
  return items;
}

/** A small rendering of a PDF page for its Dock tile (the top of the page, where the heading is). */
export async function pageThumb(item: ImageItem): Promise<string> {
  const k = 240 / Math.max(item.texWidth, item.texHeight);
  const small = await renderPage(item.doc!.pdf, item.doc!.page, Math.max(1, Math.round(item.texWidth * k)), Math.max(1, Math.round(item.texHeight * k)));
  try {
    return await thumbnail(small, "top");
  } finally {
    small.close();
  }
}

/** Decode an image (or render a PDF page) into a new texture; the caller owns it. */
export async function itemTexture(renderer: GlassRenderer, item: ImageItem): Promise<WebGLTexture> {
  const bmp = item.doc
    ? await renderPage(item.doc.pdf, item.doc.page, item.texWidth, item.texHeight)
    : shrinkToFit(await createImageBitmap(item.source!, { imageOrientation: "from-image" }), renderer.maxTextureSize);
  try {
    return renderer.createImageTexture(bmp);
  } finally {
    if ("close" in bmp) bmp.close();
  }
}



let seq = 0;
const baseName = (p: string) => p.split(/[\\/]/).pop() || p;
function splitName(file: string) {
  const dot = file.lastIndexOf(".");
  return dot > 0 ? { name: file.slice(0, dot), ext: file.slice(dot + 1).toLowerCase() } : { name: file, ext: "" };
}

/** Decoded once for its size and thumbnail; the pixels go to the GPU only when shown. */
async function toItem(renderer: GlassRenderer, blob: Blob, fileName: string, path?: string): Promise<ImageItem> {
  const bmp = await createImageBitmap(blob, { imageOrientation: "from-image" });
  const { width, height } = bmp;
  const s = fitScale(width, height, renderer.maxTextureSize);
  let thumb: string;
  try {
    thumb = await thumbnail(bmp);
  } finally {
    bmp.close();
  }
  return {
    id: `img-${++seq}`,
    ...splitName(fileName),
    path,
    width,
    height,
    tex: null,
    source: blob,
    texWidth: s === 1 ? width : Math.max(1, Math.round(width * s)),
    texHeight: s === 1 ? height : Math.max(1, Math.round(height * s)),
    thumb,
    strokes: [],
    redo: [],
    exported: false,
    customName: false,
    rotation: 0,
    crop: FULL_CROP,
  };
}

/** Load images and PDFs from file paths (Tauri). Folders are expanded; files are read 4 at a time. */
export async function loadPaths(renderer: GlassRenderer, paths: string[]): Promise<LoadResult> {
  const files = await invoke<string[]>("expand_image_paths", { paths });
  if (!files.length) return { items: [], failed: paths.map(baseName) };
  const results: (ImageItem[] | null | "locked")[] = new Array(files.length).fill(null);
  let next = 0;
  const worker = async () => {
    while (next < files.length) {
      const i = next++;
      try {
        if (isPdf(files[i])) results[i] = await loadPdf(renderer, files[i]);
        else {
          const bytes = await invoke<ArrayBuffer>("read_image", { path: files[i] });
          results[i] = [await toItem(renderer, new Blob([bytes]), baseName(files[i]), files[i])];
        }
      } catch (err) {
        results[i] = err instanceof PdfPasswordError ? "locked" : null;
      }
    }
  };
  await Promise.all(Array.from({ length: Math.min(4, files.length) }, worker));
  return {
    items: results.flatMap((r) => (Array.isArray(r) ? r : [])),
    failed: files.filter((_, i) => !results[i]).map(baseName),
    locked: files.filter((_, i) => results[i] === "locked"),
  };
}

/** Free an image's GPU texture and thumbnail URL when it leaves the list. */
export function releaseItem(renderer: GlassRenderer, item: ImageItem) {
  if (item.tex) renderer.deleteTexture(item.tex);
  if (item.thumb) URL.revokeObjectURL(item.thumb);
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
      items.push(await toItem(renderer, f, f.name && f.name !== "image.png" ? f.name : stampedName("粘贴的图片")));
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
      try {
        const { width, height } = await img.size();
        const rgba = await img.rgba();
        const c = new OffscreenCanvas(width, height);
        c.getContext("2d")!.putImageData(new ImageData(new Uint8ClampedArray(rgba), width, height), 0, 0);
        return await toItem(renderer, await c.convertToBlob({ type: "image/png" }), stampedName("粘贴的图片"));
      } finally {
        await img.close();
      }
    } catch {
      return null;
    }
  }
  try {
    for (const entry of await navigator.clipboard.read()) {
      const type = entry.types.find((t) => t.startsWith("image/"));
      if (type) return await toItem(renderer, await entry.getType(type), stampedName("粘贴的图片"));
    }
  } catch {
    /* no permission or no image */
  }
  return null;
}

/** "粘贴的图片 2026-11-30 14.05.09.png" */
export function stampedName(prefix: string) {
  const d = new Date();
  const p = (n: number) => String(n).padStart(2, "0");
  return `${prefix} ${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}.${p(d.getMinutes())}.${p(d.getSeconds())}.png`;
}

/** At most 8192 × 8192 pixels on the GPU (as before), but a side may run to `max`: long
 * screenshots stay sharp. */
const MAX_PIXELS = 8192 * 8192;
export function fitScale(width: number, height: number, max: number) {
  return Math.min(1, max / Math.max(width, height), Math.sqrt(MAX_PIXELS / Math.max(1, width * height)));
}

function shrinkToFit(bmp: ImageBitmap, max: number): ImageBitmap | OffscreenCanvas {
  const s = fitScale(bmp.width, bmp.height, max);
  if (s === 1) return bmp;
  const c = new OffscreenCanvas(Math.max(1, Math.round(bmp.width * s)), Math.max(1, Math.round(bmp.height * s)));
  c.getContext("2d")!.drawImage(bmp, 0, 0, c.width, c.height);
  bmp.close();
  return c;
}

/** Square thumbnail at 2× the 54pt tile, centre-cropped (pages: their top, where the heading is). */
async function thumbnail(src: ImageBitmap | OffscreenCanvas, align: "center" | "top" = "center"): Promise<string> {
  const S = 108;
  const c = new OffscreenCanvas(S, S);
  const g = c.getContext("2d")!;
  g.imageSmoothingQuality = "high";
  const s = Math.max(S / src.width, S / src.height);
  g.fillStyle = "#fff";
  g.fillRect(0, 0, S, S);
  g.drawImage(src, (S - src.width * s) / 2, align === "top" ? 0 : (S - src.height * s) / 2, src.width * s, src.height * s);
  return URL.createObjectURL(await c.convertToBlob({ type: "image/jpeg", quality: 0.85 }));
}
