import { useEffect, useRef } from "react";
import { useEngine } from "../engine/EngineContext";
import { longDetail } from "../engine/longDetail";
import { longBrush } from "../lib/long";
import { MaskCompositor } from "../engine/mask";
import type { ImageItem } from "../lib/images";
import { isInkTool, type Effect, type Granularity, type InkColor, type Tool } from "../lib/model";
import { sampleBounds, type CropRect, type Rotation } from "../lib/crop";
import { arrowGesture, type Stroke } from "../lib/strokes";

interface Props {
  item: ImageItem | null;
  tool: Tool;
  effect: Effect;
  granularity: Granularity;
  inkColor: InkColor;
  inkWidth: number;
  curved: boolean;
  comparing: boolean;
  /** Rotation and crop to show (while cropping: the draft rotation and the full image). */
  rot: Rotation;
  crop: CropRect;
  /** Cropping: no drawing, no brush ring. */
  disabled: boolean;
  /** A stroke was finished: the new full stroke list for the current image. */
  onCommit: (strokes: Stroke[]) => void;
  compositorRef: React.MutableRefObject<MaskCompositor | null>;
}

/**
 * Connects canvas input to the GPU compositor: brush and eraser strokes, rectangle selection,
 * pen and arrow ink, live preview while drawing, and the brush ring that follows the pointer.
 */
export function MaskTools(p: Props) {
  const engine = useEngine();
  const ring = useRef<HTMLDivElement>(null);
  const latest = useRef(p);
  latest.current = p;
  const shown = useRef<{ id: string | null; strokes: Stroke[] | null }>({ id: null, strokes: null });
  const committed = useRef<Stroke[] | null>(null);

  // One compositor for the app's lifetime.
  useEffect(() => {
    const c = new MaskCompositor(engine.renderer.gl);
    p.compositorRef.current = c;
    return () => {
      c.dispose();
      p.compositorRef.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [engine]);

  const show = () => {
    const { item, comparing } = latest.current;
    const c = p.compositorRef.current;
    if (!item?.tex || !c) return;
    engine.setSceneTexture(comparing ? item.tex : (c.display ?? item.tex));
  };

  // Clear the previous page while decoding, including a failed or cancelled load.
  useEffect(() => {
    const c = p.compositorRef.current;
    const item = p.item;
    if (!c) return;
    if (!item?.tex) {
      if (shown.current.id === null) return;
      c.setSource(null, 1, 1, 1, 1);
      engine.setImage(null);
      shown.current = { id: null, strokes: null };
      return;
    }
    c.setSource(item.tex, item.texWidth, item.texHeight, item.width, item.height);
    c.renderAll(item.strokes);
    shown.current = { id: item.id, strokes: item.strokes };
    const tall = item.scrollCapture || item.height > item.width * 2.5;
    engine.setImage({ tex: p.comparing ? item.tex : c.display!, width: item.texWidth, height: item.texHeight,
      scrollCapture: item.scrollCapture, originalPerTexel: tall ? item.width / item.texWidth : 1, rot: p.rot, crop: p.crop });
    return longDetail(engine.renderer, item, c, show);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [engine, p.item?.id, !!p.item?.tex]);

  // Undo / redo / clear (and the commit that just happened).
  useEffect(() => {
    const c = p.compositorRef.current;
    const item = p.item;
    if (!c || !item || shown.current.id !== item.id || shown.current.strokes === item.strokes) return;
    if (committed.current === item.strokes) committed.current = null; // live result already committed
    else c.renderAll(item.strokes);
    shown.current.strokes = item.strokes;
    show();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [p.item?.strokes]);

  useEffect(show, [p.comparing]); // eslint-disable-line react-hooks/exhaustive-deps

  // Rotation / crop changed (applied, or entering / leaving crop mode): refit.
  useEffect(() => {
    if (p.item?.tex && shown.current.id === p.item.id) engine.setTransform(p.rot, p.crop);
  }, [engine, p.item, p.rot, p.crop]);

  // Pointer → strokes.
  useEffect(() => {
    const owner = p.item?.id;
    let stroke: Stroke | null = null;
    let start: [number, number] | null = null;
    let arrow: ReturnType<typeof arrowGesture> | null = null;
    let dirty = false;

    const toImage = (e: PointerEvent): [number, number] | null => {
      const item = latest.current.item;
      if (!item) return null;
      const q = engine.viewToImage(e.clientX, e.clientY);
      const k = item.width / item.texWidth;
      return [q.x * k, q.y * (item.height / item.texHeight)];
    };
    const zoom = (item: ImageItem) => engine.view.zoom * item.texWidth / item.width;
    const diameter = (item: ImageItem) => {
      const { tool, inkWidth } = latest.current;
      if (tool === "mosaic" && engine.isLong()) return longBrush(inkWidth, zoom(item));
      return inkWidth;
    };
    const placeRing = (e: PointerEvent | null) => {
      const el = ring.current;
      if (!el) return;
      const { item, tool, disabled } = latest.current;
      if (!e || !item || tool === "rectangle" || isInkTool(tool) || disabled) {
        el.style.opacity = "0";
        return;
      }
      const d = Math.max(6, diameter(item) * zoom(item));
      el.style.opacity = "1";
      el.style.width = el.style.height = `${d}px`;
      el.style.transform = `translate(${e.clientX - d / 2}px, ${e.clientY - d / 2}px)`;
      el.classList.toggle("eraser", tool === "eraser");
    };

    const flush = () => {
      if (!dirty || owner !== latest.current.item?.id || latest.current.disabled) return;
      dirty = false;
      const c = latest.current.compositorRef.current;
      if (!c) return;
      c.renderLive(stroke);
      show();
    };
    const stopTicker = engine.addTicker(flush);

    const updateStroke = (e: PointerEvent, released = false) => {
      const item = latest.current.item;
      const pt = toImage(e);
      if (!stroke || !pt || !item) return;
      if (stroke.tool === "arrow" && arrow) {
        stroke = { ...stroke, points: arrow(pt) };
      } else if (stroke.rect && start) {
        const x = Math.min(Math.max(pt[0], 0), item.width);
        const y = Math.min(Math.max(pt[1], 0), item.height);
        stroke = { ...stroke, rect: { x: Math.min(start[0], x), y: Math.min(start[1], y), w: Math.abs(x - start[0]), h: Math.abs(y - start[1]) } };
      } else {
        const last = stroke.points[stroke.points.length - 1];
        const distance = Math.hypot(pt[0] - last[0], pt[1] - last[1]);
        if (released ? !distance : distance < Math.max(1, stroke.diameter * 0.06)) return;
        // This point list belongs only to the ongoing gesture. The wrapper changes
        // so long-detail rendering can detect new input without copying the whole line.
        stroke.points.push(pt);
        stroke = { ...stroke };
      }
      dirty = true;
    };

    engine.setTool({
      down(e) {
        const { item, tool, effect, granularity, inkColor, disabled } = latest.current;
        const pt = toImage(e);
        if (!item?.tex || owner !== item.id || !pt || disabled) return false;
        const d = diameter(item);
        const pad = tool === "rectangle" ? 0 : d / 2;
        if (pt[0] < -pad || pt[1] < -pad || pt[0] > item.width + pad || pt[1] > item.height + pad) return false;
        if (tool === "arrow") {
          const { curved, rot, crop } = latest.current;
          const bounds = sampleBounds(item.width, item.height, rot, crop);
          if (pt[0] < bounds.x || pt[1] < bounds.y || pt[0] > bounds.right || pt[1] > bounds.bottom) return false;
          arrow = arrowGesture(pt, curved !== e.shiftKey, bounds);
          stroke = { tool, diameter: d, points: [pt, pt], effect, granularity, color: inkColor };
        } else if (tool === "pen") {
          stroke = { tool, diameter: d, points: [pt], effect, granularity, color: inkColor };
          dirty = true;
        } else if (tool === "rectangle") {
          start = [Math.min(Math.max(pt[0], 0), item.width), Math.min(Math.max(pt[1], 0), item.height)];
          stroke = { tool, diameter: 0, points: [], rect: { x: start[0], y: start[1], w: 0, h: 0 }, effect, granularity };
        } else {
          stroke = { tool, diameter: d, points: [pt], effect, granularity };
          dirty = true;
        }
        return true;
      },
      move(e) { updateStroke(e); },
      up(e) {
        // A fast drag may send just down and up, especially on a tablet.
        const { item, disabled } = latest.current;
        if (e) updateStroke(e, true);
        arrow = null;
        const s = stroke;
        dirty = false;
        stroke = null;
        start = null;
        const c = latest.current.compositorRef.current;
        if (!s || !c) return;
        const tip = s.points[s.points.length - 1];
        const tooShortArrow = s.tool === "arrow" && Math.hypot(tip[0] - s.points[0][0], tip[1] - s.points[0][1]) <= 4;
        if (!e || disabled || !item?.tex || item.id !== owner || tooShortArrow ||
            (s.rect && (s.rect.w < 2 || s.rect.h < 2)) || (s.tool === "eraser" && !item.strokes.length)) {
          c.renderLive(null);
          show();
          return;
        }
        const next = [...item.strokes, s];
        if (c.canCommitLive(s)) {
          if (c.drawing !== s) c.renderLive(s);
          c.commitLive(next);
          show();
        } else {
          // Ink has to stay above all masking: rebuild the whole stack.
          c.renderAll(next);
          show();
        }
        committed.current = next;
        latest.current.onCommit(next);
      },
      hover: placeRing,
    });

    return () => {
      stopTicker();
      engine.setTool(null);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [engine, p.item?.id, p.item?.tex, p.disabled]);

  // Cursor over the canvas: ring for brushes, crosshair for rectangles.
  useEffect(() => {
    const c = engine.canvasEl;
    const precise = p.tool === "rectangle" || isInkTool(p.tool);
    c.classList.toggle("tool-brush", !!p.item && !p.disabled && !precise);
    c.classList.toggle("tool-rect", !!p.item && !p.disabled && precise);
    if ((precise || p.disabled || !p.item) && ring.current) ring.current.style.opacity = "0";
  }, [engine, p.tool, p.item, p.disabled]);

  return <div className="brush-ring" ref={ring} aria-hidden="true" />;
}
