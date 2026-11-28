import type { GlassEngine } from "../engine/engine";
import { clamp, Spring } from "../engine/spring";
import type { Lens } from "../engine/types";
import { LensOverlay } from "./lensOverlay";
import { listen } from "./listen";

// Geometry of LiquidGlassZoomControl.swift.
const PAD = 2;
const SIDE = 28;
const LENS_W = 34;
const DRAG_START = 4;
const SENSITIVITY = 0.014; // CanvasNavigationMath.zoomScaleForDrag

/**
 * "−  适应  +" capsule: click the ends to step zoom, the middle to fit; press and drag
 * sideways to scrub zoom continuously, during which a small glass lens follows the pointer.
 */
export class ZoomScrub {
  private zones: HTMLDivElement;
  private label: HTMLSpanElement;
  private a = new Spring(0, 0.22, 0.78);
  private lx = new Spring(0, 0.08, 0.9);
  private lens: LensOverlay;
  private off: (() => void)[] = [];
  private startX = 0;
  private baseZoom = 1;
  private pressed = false;
  private dragging = false;

  constructor(
    engine: GlassEngine,
    private el: HTMLElement,
    icons: { minus: string; plus: string },
    private onActive: (active: boolean) => void,
  ) {
    el.classList.add("zscrub");
    el.setAttribute("role", "group");
    el.innerHTML =
      `<div class="zs-zones"><span class="zs-zone" data-zone="minus" data-tip="缩小">${icons.minus}</span>` +
      `<span class="zs-zone zs-mid" data-zone="fit" data-tip="适应窗口"><span class="zs-label">适应</span></span>` +
      `<span class="zs-zone" data-zone="plus" data-tip="放大">${icons.plus}</span></div>`;
    this.zones = el.firstElementChild as HTMLDivElement;
    this.label = el.querySelector(".zs-label") as HTMLSpanElement;
    this.lens = new LensOverlay(this.zones, engine.overlay);
    el.dataset.tip = "点击 - / + 缩放，点击中间适应窗口，或按住左右拖动无极缩放";

    const on = <K extends keyof HTMLElementEventMap>(t: K, f: (e: HTMLElementEventMap[K]) => void) => this.off.push(listen(el, t, f));
    on("pointerdown", (e) => {
      if (e.button > 0 || !engine.image) return;
      e.preventDefault();
      el.setPointerCapture(e.pointerId);
      this.pressed = true;
      this.startX = e.clientX;
      this.press(this.zoneAt(e.clientX));
    });
    on("pointermove", (e) => {
      if (!this.pressed) return;
      const dx = e.clientX - this.startX;
      if (!this.dragging && Math.abs(dx) >= DRAG_START) {
        this.dragging = true;
        this.baseZoom = engine.view.zoom;
        this.press(null);
        this.lx.snap(this.lensX(e.clientX));
        this.a.to(1, 0.22, 0.78);
        this.onActive(true);
      }
      if (this.dragging) {
        this.lx.to(this.lensX(e.clientX));
        engine.zoomAt(this.baseZoom * Math.exp(dx * SENSITIVITY)); // zoomAt clamps to 10%–800%
      }
    });
    const end = (e: PointerEvent) => {
      if (!this.pressed) return;
      this.pressed = false;
      this.press(null);
      if (!this.dragging && e.type === "pointerup") {
        const z = this.zoneAt(e.clientX);
        if (z === "minus") engine.zoomOut();
        else if (z === "plus") engine.zoomIn();
        else engine.fit();
      }
      if (this.dragging) {
        this.dragging = false;
        this.a.to(0, 0.26, 0.8);
        this.onActive(false);
      }
    };
    on("pointerup", end);
    on("pointercancel", end);
    this.off.push(
      engine.onView((v) => {
        this.label.textContent = v.mode === "fit" ? "适应" : `${Math.round(v.zoom * 100)}%`;
        this.lens.sync();
      }),
      engine.addLens(this),
    );
  }

  destroy() {
    this.off.forEach((f) => f());
    this.lens.destroy();
    this.a.dispose();
    this.lx.dispose();
  }

  private zoneAt(clientX: number): "minus" | "fit" | "plus" {
    const r = this.el.getBoundingClientRect();
    const x = clientX - r.left;
    if (x < PAD + SIDE) return "minus";
    if (x > r.width - PAD - SIDE) return "plus";
    return "fit";
  }

  private press(zone: string | null) {
    this.zones.querySelectorAll<HTMLElement>(".zs-zone").forEach((z) => z.classList.toggle("pressed", z.dataset.zone === zone));
  }

  /** Left edge of the lens inside the track, clamped. */
  private lensX(clientX: number) {
    const r = this.el.getBoundingClientRect();
    return clamp(clientX - r.left - PAD - LENS_W / 2, 0, r.width - PAD * 2 - LENS_W);
  }

  update(): Lens | null {
    const a = this.a.v;
    if (a < 0.005 || !this.el.isConnected) {
      this.lens.update(null);
      return null;
    }
    const r = this.el.getBoundingClientRect();
    const h = r.height - PAD * 2 - 2;
    const L: Lens = {
      cx: r.left + PAD + this.lx.v + LENS_W / 2,
      cy: r.top + r.height / 2,
      hw: (LENS_W / 2) * (1 + 0.12 * a),
      hh: (h / 2) * (1 + 0.6 * a),
      amt: a,
      zoom: 1 + 0.18 * a,
    };
    this.lens.update(L);
    return L;
  }
}
