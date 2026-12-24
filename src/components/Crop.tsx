import { RotateCw } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useEngine } from "../engine/EngineContext";
import type { View } from "../engine/types";
import { adjustCrop, ASPECT_TITLE, isFullCrop, type AspectPreset, type CropRect, type Handle, type PageCrop } from "../lib/crop";
import { Divider, Glass } from "./Glass";
import { SegmentedControl, type SegmentOption } from "./SegmentedControl";

export interface CropDraft {
  rot: 0 | 1 | 2 | 3;
  draft: CropRect;
  preset: AspectPreset;
}

const HANDLES: Handle[] = ["tl", "t", "tr", "r", "br", "b", "bl", "l"];

/**
 * Crop box over the whole (rotated) image while cropping: dims the outside, shows thirds and
 * corner / edge grips; drag inside to move. Sizes in the rotated image's pixels (rw × rh).
 */
export function CropOverlay({ crop, rw, rh, original, ratio, onChange }: { crop: CropRect; original: readonly [number, number]; rw: number; rh: number; ratio: number | null; onChange: (c: CropRect) => void }) {
  const engine = useEngine();
  const [view, setView] = useState<View>(engine.view);
  const area = useRef<HTMLDivElement>(null);
  const drag = useRef<{ pointer: number; h: Handle; x: number; y: number; start: CropRect; clientX: number; clientY: number } | null>(null);
  useEffect(() => engine.onView((v) => setView({ ...v })), [engine]);

  const W = rw * view.zoom;
  const H = rh * view.zoom;
  const box = { left: crop.x * W, top: crop.y * H, width: crop.w * W, height: crop.h * H };
  // Keep the handle on the visible part of an edge, even on a very tall image.
  const top = view.y + box.top;
  const bounds = engine.pageBounds;
  const handleY = (Math.max(0, bounds.top - top) + Math.min(box.height, bounds.bottom - top)) / 2;
  const update = () => {
    const d = drag.current;
    if (!d) return;
    // Document-space anchors also account for scrolling during a drag.
    const v = engine.view;
    const dx = (d.clientX - v.x) / (rw * v.zoom) - d.x;
    const dy = (d.clientY - v.y) / (rh * v.zoom) - d.y;
    onChange(adjustCrop(d.start, d.h, dx, dy, ratio, ...original));
  };
  const latest = useRef(update);
  latest.current = update;
  useEffect(() => {
    const root = area.current!;
    // Leaving focus on the title bar lets its roving-focus handler consume Home/End.
    root.focus({ preventScroll: true });
    const wheel = (e: WheelEvent) => {
      if (drag.current && (e.ctrlKey || e.metaKey || !engine.isLong())) return e.preventDefault();
      engine.handleWheel(e);
      latest.current();
    };
    root.addEventListener("wheel", wheel, { passive: false });
    return () => root.removeEventListener("wheel", wheel);
  }, [engine]);
  const frame = useRef(0);
  useEffect(() => () => cancelAnimationFrame(frame.current), []);
  const follow = () => {
    frame.current = 0;
    const d = drag.current;
    if (!d || !engine.isLong() || d.h === "l" || d.h === "r" || (d.h === "move" && d.start.h === 1)) return;
    const { top, bottom } = engine.pageBounds;
    const dy = Math.max(-24, Math.min(24, (Math.max(top + 10, Math.min(bottom - 10, d.clientY)) - d.clientY) / 2));
    if (!dy) return;
    const y = engine.view.y;
    engine.panBy(0, dy);
    if (engine.view.y === y) return;
    latest.current();
    frame.current = requestAnimationFrame(follow);
  };
  const down = (h: Handle) => (e: React.PointerEvent) => {
    if (e.button !== 0 || drag.current) return;
    e.preventDefault();
    e.stopPropagation();
    area.current?.focus({ preventScroll: true });
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    drag.current = { pointer: e.pointerId, h, x: (e.clientX - view.x) / W, y: (e.clientY - view.y) / H,
      clientX: e.clientX, clientY: e.clientY, start: crop };
  };
  const move = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d || d.pointer !== e.pointerId) return;
    d.clientX = e.clientX;
    d.clientY = e.clientY;
    update();
    if (!frame.current && e.type === "pointermove") frame.current = requestAnimationFrame(follow);
  };
  const up = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d || d.pointer !== e.pointerId) return;
    if (e.type === "pointerup") move(e);
    else onChange(d.start);
    drag.current = null;
    cancelAnimationFrame(frame.current);
    frame.current = 0;
  };

  return (
    <div ref={area} tabIndex={-1} className="crop-area" style={{ left: view.x, top: view.y, width: W, height: H }} onPointerMove={move} onPointerUp={up} onPointerCancel={up} onLostPointerCapture={up}>
      <div className="crop-shade"><i style={box} /></div>
      <div
        className="crop-box"
        style={box}
        onPointerDown={down("move")}
        role="group"
        aria-label="拖动裁剪框移动，拖动四边或四角调整大小"
      >
        <i className="third v1" />
        <i className="third v2" />
        <i className="third h1" />
        <i className="third h2" />
        {HANDLES.map((h) => (
          <span key={h} className={`grip ${h}`} onPointerDown={down(h)}>
            {(h === "l" || h === "r") && <i style={{ top: handleY }} />}
          </span>
        ))}
      </div>
    </div>
  );
}

const PRESETS: readonly SegmentOption<AspectPreset>[] = (Object.keys(ASPECT_TITLE) as AspectPreset[]).map((p) => ({ value: p, label: ASPECT_TITLE[p] }));

/** Bottom bar while cropping (floatingCropPill). */
export function CropPill(p: { draft: CropDraft; onPage?: (action: PageCrop) => void; onPreset: (a: AspectPreset) => void; onRotate: () => void; onReset: () => void; onCancel: () => void; onApply: () => void }) {
  return (
    <Glass className="pill crop-pill" role="toolbar" aria-label="裁剪与旋转">
      {p.onPage ? <>
        <button className="pill-btn" onClick={() => p.onPage?.("above")} data-tip="从当前视图顶部开始保留">裁掉上方</button>
        <button className="pill-btn" onClick={() => p.onPage?.("below")} data-tip="保留到当前视图底部">裁掉下方</button>
        <button className="pill-btn" onClick={() => p.onPage?.("screen")} data-tip="选中当前可见区域">只留此屏</button>
        <select className="crop-ratio" aria-label="裁剪比例" value={p.draft.preset} onChange={(e) => { p.onPreset(e.target.value as AspectPreset); e.target.blur(); }}>
          {PRESETS.map(({ value, label }) => <option key={value} value={value}>{value === "free" && p.draft.preset === "free" ? "比例" : label}</option>)}
        </select>
      </> : <SegmentedControl options={PRESETS} value={p.draft.preset} onChange={p.onPreset} ariaLabel="裁剪比例" segment={50} />}
      <Divider />
      <button className="pill-btn" onClick={p.onRotate} aria-label="旋转 90°" data-tip="顺时针旋转 90°">
        <RotateCw size={14} strokeWidth={2.1} />
        {!p.onPage && <span>旋转 90°</span>}
      </button>
      <button className="pill-btn" onClick={p.onReset} disabled={isFullCrop(p.draft.draft) && p.draft.preset === "free"}>
        还原
      </button>
      <Divider />
      <button className="pill-btn muted" onClick={p.onCancel} data-tip="取消 (Esc)">
        取消
      </button>
      <button className="pill-btn primary" onClick={p.onApply} data-tip="完成 (Enter)">
        完成
      </button>
    </Glass>
  );
}
