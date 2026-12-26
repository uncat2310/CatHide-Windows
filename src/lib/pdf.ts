import { invoke } from "@tauri-apps/api/core";

// PDF pages are rendered to images by Windows (Windows.Data.Pdf, see pdf.rs) and masked like any
// picture. Pages render on demand: a 100-page scan would otherwise need gigabytes of textures.

/** Render resolution for pages: sharp text, still a modest file when exported. */
const PDF_DPI = 200;
/** Longest page side we render (posters and huge scans), in pixels. */
const MAX_SIDE = 6000;

/** The document a page belongs to. */
export interface DocRef {
  /** Unique per opened document (the same file opened twice is two documents). */
  id: string;
  /** Handle of the open PDF in the Rust side. */
  pdf: number;
  /** Page index in the original file. */
  page: number;
  /** Rendering rounds the two pixel dimensions independently. Preserve both scales. */
  ptPerPx: [number, number];
}

export interface OpenedPdf {
  id: number;
  /** Page sizes in device-independent pixels (inches × 96). */
  pages: { w: number; h: number }[];
}

export class PdfPasswordError extends Error {}

export async function openPdf(path: string, password?: string): Promise<OpenedPdf> {
  try {
    return await invoke<OpenedPdf>("pdf_open", { path, password: password ?? null });
  } catch (err) {
    if (err === "PASSWORD") throw new PdfPasswordError(password ? "密码不正确" : "需要密码");
    throw new Error(String(err));
  }
}

/** Pixel size a page is rendered at. */
export function pagePixels(p: { w: number; h: number }, maxTexture: number): [number, number] {
  const s = PDF_DPI / 96;
  const k = Math.min(1, Math.min(MAX_SIDE, maxTexture) / Math.max(p.w * s, p.h * s));
  return [Math.max(1, Math.round(p.w * s * k)), Math.max(1, Math.round(p.h * s * k))];
}

/** One page as a bitmap of exactly w × h (sent across as PNG). */
export async function renderPage(pdf: number, index: number, w: number, h: number): Promise<ImageBitmap> {
  const bytes = await invoke<ArrayBuffer>("pdf_render", { id: pdf, index, width: w, height: h });
  // Windows may round the page by a pixel. Match the texture and stroke coordinate system.
  return createImageBitmap(new Blob([bytes]), { resizeWidth: w, resizeHeight: h, resizeQuality: "high" });
}

export function closePdf(pdf: number) {
  invoke("pdf_close", { id: pdf }).catch(() => {});
}
