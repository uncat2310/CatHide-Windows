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
  const drag = useRef<{ h: Handle; x: number; y: number; start: CropRect } | null>(null);
  useEffect(() => engine.onView((v) => setView({ ...v })), [engine]);

  const W = rw * view.zoom;
  const H = rh * view.zoom;
  const down = (h: Handle) => (e: React.PointerEvent) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    drag.current = { h, x: e.clientX, y: e.clientY, start: crop };
  };
  const move = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d) return;
    onChange(adjustCrop(d.start, d.h, (e.clientX - d.x) / W, (e.clientY - d.y) / H, ratio, rw, rh));
  };
  const up = () => (drag.current = null);

  return (
    <div className="crop-area" style={{ left: view.x, top: view.y, width: W, height: H }} onPointerMove={move} onPointerUp={up} onPointerCancel={up}>
      <div
        className="crop-box"
        style={{ left: crop.x * W, top: crop.y * H, width: crop.w * W, height: crop.h * H }}
        onPointerDown={down("move")}
        role="group"
        aria-label="裁剪区域，拖动移动，拖动边角调整大小"
      >
        <i className="third v1" />
        <i className="third v2" />
        <i className="third h1" />
        <i className="third h2" />
        {HANDLES.map((h) => (
          <span key={h} className={`grip ${h}`} onPointerDown={down(h)} />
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
