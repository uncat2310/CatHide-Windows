import { Glass } from "glisse";
import { ZoomIn, ZoomOut } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useEngine } from "../engine/EngineContext";

// Geometry of LiquidGlassZoomControl.swift.
const PAD = 2;
const SIDE = 28;
const LENS_W = 34;
const DRAG_START = 4;
const SENSITIVITY = 0.014; // CanvasNavigationMath.zoomScaleForDrag

type Zone = "minus" | "fit" | "plus";

/**
 * "−  适应  +": click the ends to step zoom, the middle to fit; press and drag sideways to scrub
 * zoom continuously, while a small glisse glass lens follows the pointer.
 */
export function ZoomScrub() {
  const engine = useEngine();
  const el = useRef<HTMLDivElement>(null);
  const press = useRef<{ x: number; base: number; dragging: boolean } | null>(null);
  const [label, setLabel] = useState("适应");
  const [pressed, setPressed] = useState<Zone | null>(null);
  // Where the lens stands, and whether it shows (it fades out where it was let go).
  const [lens, setLens] = useState({ x: 0, on: false });
  useEffect(() => engine.onView((v) => setLabel(v.mode === "fit" ? "适应" : `${Math.round((v.zoom / (engine.image?.originalPerTexel ?? 1)) * 100)}%`)), [engine]);

  const zoneAt = (clientX: number): Zone => {
    const r = el.current!.getBoundingClientRect();
    const x = clientX - r.left;
    return x < PAD + SIDE ? "minus" : x > r.width - PAD - SIDE ? "plus" : "fit";
  };
  const lensX = (clientX: number) => {
    const r = el.current!.getBoundingClientRect();
    return Math.min(Math.max(clientX - r.left - PAD - LENS_W / 2, 0), r.width - PAD * 2 - LENS_W);
  };
  const end = (e: React.PointerEvent) => {
    const p = press.current;
    if (!p) return;
    press.current = null;
    setPressed(null);
    setLens((l) => ({ ...l, on: false }));
    if (p.dragging || e.type !== "pointerup") return;
    const z = zoneAt(e.clientX);
    if (z === "minus") engine.zoomOut();
    else if (z === "plus") engine.zoomIn();
    else engine.fit();
  };

  return (
    <div
      ref={el}
      className="zscrub"
      role="group"
      aria-label="缩放"
      data-tip="点击 - / + 缩放，点击中间适应窗口，或按住左右拖动无极缩放"
      onPointerDown={(e) => {
        if (e.button > 0 || !engine.image) return;
        e.preventDefault();
        e.currentTarget.setPointerCapture(e.pointerId);
        press.current = { x: e.clientX, base: engine.view.zoom, dragging: false };
        setPressed(zoneAt(e.clientX));
      }}
      onPointerMove={(e) => {
        const p = press.current;
        if (!p) return;
        const dx = e.clientX - p.x;
        if (!p.dragging && Math.abs(dx) >= DRAG_START) {
          p.dragging = true;
          p.base = engine.view.zoom;
          setPressed(null);
        }
        if (!p.dragging) return;
        setLens({ x: lensX(e.clientX), on: true });
        engine.zoomAt(p.base * Math.exp(dx * SENSITIVITY)); // zoomAt clamps to 10%–800%
      }}
      onPointerUp={end}
      onPointerCancel={end}
    >
      <div className="zs-zones">
        <span className={pressed === "minus" ? "zs-zone pressed" : "zs-zone"} data-tip="缩小">
          <ZoomOut size={13} strokeWidth={2.1} />
        </span>
        <span className={pressed === "fit" ? "zs-zone zs-mid pressed" : "zs-zone zs-mid"} data-tip="适应窗口">
          {label}
        </span>
        <span className={pressed === "plus" ? "zs-zone pressed" : "zs-zone"} data-tip="放大">
          <ZoomIn size={13} strokeWidth={2.1} />
        </span>
      </div>
      <Glass className={lens.on ? "zs-lens on" : "zs-lens"} style={{ transform: `translateX(${lens.x}px)` }} aria-hidden />
    </div>
  );
}
