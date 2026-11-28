import type { GlassEngine } from "../engine/engine";
import { clamp, Spring } from "../engine/spring";
import type { Lens } from "../engine/types";
import { LensOverlay } from "./lensOverlay";
import { listen } from "./listen";

/** Horizontal slider (0…1) whose knob becomes a stretched liquid lens while dragged. */
export class Slider {
  private track: HTMLDivElement;
  private fill: HTMLDivElement;
  private cloneFill: HTMLElement;
  private knob: HTMLDivElement;
  private k: Spring;
  private a = new Spring(0, 0.25, 0.85);
  private lens: LensOverlay;
  private drag = false;
  private lastKey = "";
  private off: (() => void)[] = [];
  private v: number;

  constructor(engine: GlassEngine, private el: HTMLElement, value: number, private onInput: (v: number) => void) {
    this.v = value;
    this.k = new Spring(value, 0.12, 0.9);
    el.classList.add("sl");
    el.tabIndex = 0;
    el.setAttribute("role", "slider");
    el.setAttribute("aria-valuemin", "0");
    el.setAttribute("aria-valuemax", "100");
    el.innerHTML = '<div class="sl-track"><div class="sl-fill"></div></div><div class="sl-knob"></div>';
    this.track = el.firstElementChild as HTMLDivElement;
    this.fill = this.track.firstElementChild as HTMLDivElement;
    this.knob = el.lastElementChild as HTMLDivElement;
    this.lens = new LensOverlay(this.track, engine.overlay);
    this.cloneFill = this.lens.clone.firstElementChild as HTMLElement;

    const on = <K extends keyof HTMLElementEventMap>(t: K, f: (e: HTMLElementEventMap[K]) => void) => this.off.push(listen(el, t, f));
    on("pointerdown", (e) => {
      if (e.button > 0) return;
      e.preventDefault();
      el.setPointerCapture(e.pointerId);
      el.focus({ preventScroll: true });
      this.drag = true;
      this.a.to(1, 0.2, 0.7);
      this.fromEvent(e);
    });
    on("pointermove", (e) => {
      if (this.drag) this.fromEvent(e);
    });
    const end = () => {
      if (!this.drag) return;
      this.drag = false;
      this.a.to(0, 0.38, 0.9);
    };
    on("pointerup", end);
    on("pointercancel", end);
    on("keydown", (e) => {
      const d = e.key === "ArrowRight" || e.key === "ArrowUp" ? 0.05 : e.key === "ArrowLeft" || e.key === "ArrowDown" ? -0.05 : 0;
      if (!d) return;
      e.preventDefault();
      this.set(this.v + d, true);
    });
    this.off.push(engine.addLens(this));
  }

  get dragging() {
    return this.drag;
  }

  set(v: number, fromUser = false) {
    this.v = clamp(v, 0, 1);
    this.k.to(this.v);
    this.el.setAttribute("aria-valuenow", String(Math.round(this.v * 100)));
    if (fromUser) this.onInput(this.v);
  }

  destroy() {
    this.off.forEach((f) => f());
    this.lens.destroy();
    this.k.dispose();
    this.a.dispose();
  }

  private fromEvent(e: PointerEvent) {
    const r = this.el.getBoundingClientRect();
    this.set((e.clientX - r.left) / r.width, true);
  }

  update(): Lens | null {
    const w = this.el.clientWidth;
    const kv = this.k.v;
    const a = this.a.v;
    const key = `${w}|${kv}|${a}`;
    if (key === this.lastKey && a < 0.005) return null; // at rest
    this.lastKey = key;
    this.knob.style.transform = `translateX(${kv * w}px)`;
    this.knob.style.opacity = (1 - a).toFixed(3);
    this.fill.style.width = this.cloneFill.style.width = `${kv * 100}%`;
    if (a < 0.005 || !this.el.isConnected || !this.el.offsetParent) {
      this.lens.update(null);
      return null;
    }
    const r = this.el.getBoundingClientRect();
    const L: Lens = {
      cx: r.left + kv * w,
      cy: r.top + r.height / 2,
      hw: 11 * (1 + 0.9 * a),
      hh: 11 * (1 + 0.32 * a),
      amt: a,
      zoom: 1 + 0.45 * a,
    };
    this.lens.update(L);
    return L;
  }
}
