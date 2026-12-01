import type { LensProvider } from "../engine/engine";
import { clamp, Spring } from "../engine/spring";
import type { Lens } from "../engine/types";
import { LensOverlay } from "./lensOverlay";
import { listen } from "./listen";

const PAD = 2;

/** Where a control's lens is drawn: the main window's WebGL engine, or a LiquidHost. */
export interface LensHost {
  readonly overlay: HTMLElement;
  addLens(p: LensProvider): () => void;
  /** Draw again soon (the selection was changed from outside). */
  wake(): void;
}

/**
 * Segmented control whose white thumb turns into a clear magnifying lens while pressed or
 * dragged, then springs to the nearest segment. Mirrors LiquidGlassSegmentedControl.swift.
 */
export class Segmented {
  private thumb: HTMLDivElement;
  private items: HTMLDivElement;
  private x = new Spring(0, 0.28, 0.78);
  private a = new Spring(0, 0.3, 0.9);
  private lens: LensOverlay;
  private shown = -1;
  private drag = false;
  private moved = false;
  private sx = 0;
  private grab = 0;
  private first = true;
  private lastKey = "";
  private tm = 0;
  private off: (() => void)[] = [];
  private n: number;

  /** `live`: the selection follows the lens while dragging (else it changes on release, for
   * choices that start work, such as the language to translate into). */
  constructor(
    private host: LensHost,
    private el: HTMLElement,
    labels: string[],
    private index: number,
    private onChange: (i: number) => void,
    private live = true,
  ) {
    this.n = labels.length;
    el.classList.add("seg");
    el.tabIndex = 0;
    el.setAttribute("role", "radiogroup");
    el.innerHTML =
      '<div class="seg-thumb"></div><div class="seg-items">' +
      labels.map((l, i) => `<span class="seg-item" role="radio" aria-checked="false" data-i="${i}">${l}</span>`).join("") +
      "</div>";
    this.thumb = el.firstElementChild as HTMLDivElement;
    this.items = el.lastElementChild as HTMLDivElement;
    this.lens = new LensOverlay(this.items, host.overlay);

    const on = <K extends keyof HTMLElementEventMap>(t: K, f: (e: HTMLElementEventMap[K]) => void) => this.off.push(listen(el, t, f));
    on("pointerdown", (e) => this.down(e));
    on("pointermove", (e) => this.move(e));
    on("pointerup", (e) => this.up(e));
    on("pointercancel", (e) => this.up(e));
    on("keydown", (e) => {
      this.el.classList.remove("by-pointer");
      if (e.key === "ArrowRight" || e.key === "ArrowDown") this.select(this.index + 1, true);
      else if (e.key === "ArrowLeft" || e.key === "ArrowUp") this.select(this.index - 1, true);
      else return;
      e.preventDefault();
    });
    this.off.push(host.addLens(this));
  }

  /** Set selection from outside (e.g. keyboard shortcut) without firing onChange. */
  setIndex(i: number) {
    i = clamp(i, 0, this.n - 1);
    if (i === this.index) return;
    this.index = i;
    this.host.wake();
  }

  destroy() {
    this.off.forEach((f) => f());
    this.lens.destroy();
    this.x.dispose();
    this.a.dispose();
    clearTimeout(this.tm);
  }

  private sw() {
    return Math.max(1, (this.el.clientWidth - 2 * PAD) / this.n);
  }
  private local(e: PointerEvent) {
    return e.clientX - this.el.getBoundingClientRect().left - PAD;
  }
  private fadeLens(ms: number) {
    clearTimeout(this.tm);
    this.tm = window.setTimeout(() => this.a.to(0, 0.42, 0.92), ms);
  }

  private down(e: PointerEvent) {
    if (e.button > 0) return;
    e.preventDefault();
    // Focus for the arrow keys, without the keyboard focus ring for a press.
    this.el.classList.add("by-pointer");
    this.el.setPointerCapture(e.pointerId);
    this.el.focus({ preventScroll: true });
    const sw = this.sw();
    const lx = this.local(e);
    const c = this.x.v + sw / 2;
    this.drag = true;
    this.moved = false;
    this.sx = e.clientX;
    this.grab = Math.abs(lx - c) < sw / 2 ? lx - c : 0;
    if (this.grab === 0) this.x.to(clamp(lx - sw / 2, 0, sw * (this.n - 1)), 0.24, 0.8);
    clearTimeout(this.tm);
    this.a.to(1, 0.22, 0.72);
  }

  private move(e: PointerEvent) {
    if (!this.drag) return;
    if (Math.abs(e.clientX - this.sx) > 3) this.moved = true;
    const sw = this.sw();
    const x = clamp(this.local(e) - this.grab - sw / 2, 0, sw * (this.n - 1));
    this.x.to(x, 0.1, 0.9);
    // Like the Mac control, the selection follows the lens while dragging.
    const i = clamp(Math.floor((x + sw / 2) / sw), 0, this.n - 1);
    if (this.live && this.moved && i !== this.index) {
      this.index = i;
      this.onChange(i);
    }
  }

  private up(e: PointerEvent) {
    if (!this.drag) return;
    this.drag = false;
    const sw = this.sw();
    const i = this.moved ? Math.round(this.x.t / sw) : clamp(Math.floor(this.local(e) / sw), 0, this.n - 1);
    this.select(i, false);
    this.fadeLens(this.moved ? 40 : 160);
  }

  private select(i: number, pop: boolean) {
    i = clamp(i, 0, this.n - 1);
    this.x.to(i * this.sw(), 0.28, 0.78);
    if (pop) {
      this.a.to(1, 0.2, 0.75);
      this.fadeLens(190);
    }
    if (i !== this.index) {
      this.index = i;
      this.onChange(i);
    }
  }

  /** Per-frame: position the thumb, refresh labels, and report the lens (if visible). */
  update(): Lens | null {
    const sw = this.sw();
    const a = this.a.v;
    if (!this.drag) this.x.t = this.index * sw;
    if (this.first && this.el.clientWidth > 0) {
      this.x.snap(this.index * sw);
      this.first = false;
    }
    const key = `${sw}|${this.x.v}|${a}`;
    if (key === this.lastKey && a < 0.005) return null; // at rest: nothing changed since last frame
    this.lastKey = key;
    this.thumb.style.width = `${sw}px`;
    this.thumb.style.transform = `translateX(${this.x.v}px)`;
    this.thumb.style.opacity = (1 - a).toFixed(3);
    const cur = clamp(Math.round(this.x.v / sw), 0, this.n - 1);
    if (cur !== this.shown) {
      this.shown = cur;
      Array.from(this.items.children).forEach((c, j) => {
        c.classList.toggle("on", j === cur);
        c.setAttribute("aria-checked", String(j === cur));
      });
      this.lens.sync();
    }
    if (a < 0.005 || !this.el.isConnected || !this.el.offsetParent) {
      this.lens.update(null);
      return null;
    }
    const r = this.el.getBoundingClientRect();
    const L: Lens = {
      cx: r.left + PAD + this.x.v + sw / 2,
      cy: r.top + r.height / 2,
      // The prototype's "pop-out" lens: taller than the track, slightly wider than a segment.
      hw: (sw / 2) * (1 + 0.1 * a) + 2 * a,
      hh: (r.height / 2 - PAD) * (1 + 0.62 * a),
      amt: a,
      zoom: 1 + 0.18 * a,
    };
    this.lens.update(L);
    return L;
  }
}
