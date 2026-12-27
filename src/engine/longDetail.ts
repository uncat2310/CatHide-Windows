import { stripPlan, type Stroke } from "../lib/strokes";
import { hasLongDetail, type ImageItem } from "../lib/images";
import { acquireBitmap } from "../lib/bitmap";
import { visibleRows } from "../lib/long";
import type { Frame, GlassRenderer } from "./renderer";
import { MaskCompositor } from "./mask";

/** Use a bounded, original-resolution strip for the viewport of an oversized screenshot.
 * The overview remains available during loading, rotation and extreme zoom-out. */
export function longDetail(renderer: GlassRenderer, item: ImageItem, main: MaskCompositor, redraw: () => void) {
  const { width, height, texHeight, source } = item;
  if (!source || !hasLongDetail(item, renderer.maxTextureSize)) return;
  let closed = false;
  let decoded: Awaited<ReturnType<typeof acquireBitmap>> | undefined;
  let strip: WebGLTexture | null = null;
  let top = 0, rows = 0;
  let committed: Stroke[] | null = null;
  let live: Stroke | null = null;
  let indexed: Stroke[] | null = null;
  let select: ReturnType<typeof stripPlan> | undefined;
  let painter: MaskCompositor | null = null;
  let canvas: OffscreenCanvas | null = null;
  // Keep the decoded source only for the active item, never the entire filmstrip.
  void acquireBitmap(source).then((image) => {
    if (closed) return image.release();
    decoded = image;
    redraw();
  }).catch(() => { /* The overview remains usable if the source is unavailable. */ });

  renderer.detail = ({ image, view }: Frame, viewport: number) => {
    // Clearing the last mark bypasses the painter below. Release the composite
    // and its stroke index, keeping the clean strip and shader programs ready.
    if (!main.strokes.length && !main.drawing && (indexed || live)) {
      painter?.renderAll([]);
      committed = indexed = null;
      select = undefined;
      live = null;
    }
    if (!image || !decoded || image.rot !== 0 || (image.tex !== main.display && image.tex !== item.tex)) return null;
    const range = visibleRows(height, texHeight, image.crop.y, view.y, view.zoom, viewport);
    // Keep a margin for panning without allocating a full-width 16K texture per layer.
    const wanted = Math.max(1536, (range.last - range.first) * 2);
    const length = Math.min(wanted, renderer.maxTextureSize, Math.floor(16_000_000 / width), height);
    if (range.last <= range.first || range.last - range.first > length) return null;
    if (!strip || range.first < top || range.last > top + rows) {
      const offset = Math.max(0, Math.min(height - length, Math.floor((range.first + range.last - length) / 2)));
      canvas ??= new OffscreenCanvas(width, length);
      if (canvas.height !== length) canvas.height = length;
      const g = canvas.getContext("2d");
      if (!g) return null;
      g.globalCompositeOperation = "copy";
      g.drawImage(decoded.bitmap, 0, offset, width, length, 0, 0, width, length);
      if (strip && rows !== length) renderer.deleteTexture(strip);
      strip = renderer.createImageTexture(canvas, true, rows === length ? strip ?? undefined : undefined);
      top = offset;
      rows = length;
      painter?.setSource(strip, width, rows, width, height, rows, top);
      committed = null;
      live = null;
    }
    let tex = strip;
    if (image.tex !== item.tex && (main.strokes.length || main.drawing)) {
      if (!painter) {
        painter = new MaskCompositor(renderer.gl);
        painter.setSource(strip, width, rows, width, height, rows, top);
      }
      if (committed !== main.strokes) {
        if (!select || indexed !== main.strokes) {
          indexed = main.strokes;
          select = stripPlan(indexed, height);
        }
        painter.renderAll(main.strokes, select(top, rows));
        committed = main.strokes;
        live = null;
      }
      if (live !== main.drawing) {
        painter.renderLive(main.drawing);
        live = main.drawing;
      }
      tex = painter.display!;
    }
    return { tex, start: top / height, span: rows / height };
  };
  return () => {
    closed = true;
    renderer.detail = undefined;
    renderer.visibleStrip = null;
    decoded?.release();
    if (strip) renderer.deleteTexture(strip);
    painter?.dispose();
    if (canvas) canvas.width = 0;
  };
}
