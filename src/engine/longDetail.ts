import type { Stroke } from "../lib/strokes";
import type { ImageItem } from "../lib/images";
import { visibleRows } from "../lib/long";
import type { Frame, GlassRenderer } from "./renderer";
import { MaskCompositor } from "./mask";

/** Use a bounded, original-resolution strip for the viewport of an oversized screenshot.
 * The overview remains available during loading, rotation and extreme zoom-out. */
export function longDetail(renderer: GlassRenderer, item: ImageItem, main: MaskCompositor, redraw: () => void) {
  const { width, height, texHeight, source } = item;
  if (!source || height <= width * 2.5 || height === texHeight || width > renderer.maxTextureSize) return;
  let closed = false;
  let bitmap: ImageBitmap | null = null;
  let strip: WebGLTexture | null = null;
  let top = 0, rows = 0;
  let committed: Stroke[] | null = null;
  let live: Stroke | null = null;
  let painter: MaskCompositor | null = null;
  let canvas: OffscreenCanvas | null = null;
  const local = (s: Stroke): Stroke => ({
    ...s,
    points: s.points.map(([x, y]) => [x, y - top]),
    rect: s.rect && { ...s.rect, y: s.rect.y - top },
  });

  // Keep the decoded source only for the active item, never the entire filmstrip.
  void createImageBitmap(source).then((image) => {
    if (closed) return image.close();
    bitmap = image;
    redraw();
  }).catch(() => { /* The overview is still usable if a second decode is unavailable. */ });

  renderer.detail = ({ image, view }: Frame, viewport: number) => {
    if (!image || !bitmap || image.rot !== 0 || (image.tex !== main.display && image.tex !== item.tex)) return null;
    const range = visibleRows(height, texHeight, image.crop.y, view.y, view.zoom, viewport);
    // Keep a margin for panning without allocating a full-width 16K texture per layer.
    const wanted = Math.max(1536, (range.last - range.first) * 2);
    const length = Math.min(wanted, renderer.maxTextureSize, Math.floor(16_000_000 / width), height);
    if (range.last <= range.first || range.last - range.first > length) return null;
    if (!strip || range.first < top || range.last > top + rows) {
      const offset = Math.max(0, Math.min(height - length, Math.floor((range.first + range.last - length) / 2)));
      if (!canvas || canvas.height !== length) canvas = new OffscreenCanvas(width, length);
      const g = canvas.getContext("2d");
      if (!g) return null;
      g.globalCompositeOperation = "copy";
      g.drawImage(bitmap, 0, offset, width, length, 0, 0, width, length);
      if (strip && rows === length) {
        const gl = renderer.gl;
        gl.bindTexture(gl.TEXTURE_2D, strip);
        gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
        gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, canvas);
        gl.generateMipmap(gl.TEXTURE_2D);
      } else {
        if (strip) renderer.deleteTexture(strip);
        strip = renderer.createImageTexture(canvas);
      }
      top = offset;
      rows = length;
      painter?.setSource(strip, width, rows, width, height, rows);
      committed = null;
      live = null;
    }
    let tex = strip;
    if (image.tex !== item.tex && (main.strokes.length || main.drawing)) {
      if (!painter) {
        painter = new MaskCompositor(renderer.gl);
        painter.setSource(strip, width, rows, width, height, rows);
      }
      if (committed !== main.strokes) {
        painter.renderAll(main.strokes.map(local));
        committed = main.strokes;
        live = null;
      }
      if (live !== main.drawing) {
        painter.renderLive(main.drawing && local(main.drawing));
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
    bitmap?.close();
    if (strip) renderer.deleteTexture(strip);
    painter?.dispose();
    if (canvas) canvas.width = 0;
  };
}
