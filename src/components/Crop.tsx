import { RotateCw } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useEngine } from "../engine/EngineContext";
import type { View } from "../engine/types";
import { adjustCrop, ASPECT_TITLE, isFullCrop, type AspectPreset, type CropRect, type Handle } from "../lib/crop";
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
export function CropOverlay({ crop, rw, rh, ratio, onChange }: { crop: CropRect; rw: number; rh: number; ratio: number | null; onChange: (c: CropRect) => void }) {
  const engine = useEngine();
  const [view, setView] = useState<View>(engine.view);
  const drag = useRef<{ pointer: number; h: Handle; x: number; y: number; start: CropRect } | null>(null);
  useEffect(() => engine.onView((v) => setView({ ...v })), [engine]);

  const W = rw * view.zoom;
  const H = rh * view.zoom;
  const box = { left: crop.x * W, top: crop.y * H, width: crop.w * W, height: crop.h * H };
  // Keep the handle on the visible part of an edge, even on a very tall image.
  const top = view.y + box.top;
  const handleY = (Math.max(0, -top) + Math.min(box.height, window.innerHeight - top)) / 2;
  const down = (h: Handle) => (e: React.PointerEvent) => {
    if (e.button !== 0 || drag.current) return;
    e.preventDefault();
    e.stopPropagation();
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    drag.current = { pointer: e.pointerId, h, x: e.clientX, y: e.clientY, start: crop };
  };
  const move = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d || d.pointer !== e.pointerId) return;
    onChange(adjustCrop(d.start, d.h, (e.clientX - d.x) / W, (e.clientY - d.y) / H, ratio, rw, rh));
  };
  const up = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d || d.pointer !== e.pointerId) return;
    if (e.type === "pointerup") move(e);
    else onChange(d.start);
    drag.current = null;
  };

  return (
    <div className="crop-area" style={{ left: view.x, top: view.y, width: W, height: H }} onPointerMove={move} onPointerUp={up} onPointerCancel={up} onLostPointerCapture={up}>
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
export function CropPill(p: { draft: CropDraft; onPreset: (a: AspectPreset) => void; onRotate: () => void; onReset: () => void; onCancel: () => void; onApply: () => void }) {
  return (
    <Glass className="pill crop-pill" role="toolbar" aria-label="裁剪与旋转">
      <SegmentedControl options={PRESETS} value={p.draft.preset} onChange={p.onPreset} ariaLabel="裁剪比例" segment={50} />
      <Divider />
      <button className="pill-btn" onClick={p.onRotate} data-tip="顺时针旋转 90°">
        <RotateCw size={14} strokeWidth={2.1} />
        <span>旋转 90°</span>
      </button>
      <button className="pill-btn" onClick={p.onReset} disabled={isFullCrop(p.draft.draft)}>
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
