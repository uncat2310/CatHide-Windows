import type { GlassEngine } from "../engine/engine";
import { Spring } from "../engine/spring";
import { listen } from "./listen";

// The arch approved in the web prototype.
const MAX_SCALE = 1.6; // tile right under the pointer
const RANGE = 150; // px on each side that the arch reaches
const LIFT = 10; // extra lift at full scale, on top of growing upward from the bottom edge

/**
 * macOS-Dock behaviour for the thumbnail strip:
 *  - hover: tiles near the pointer grow and lift in a cosine arch and neighbours slide apart;
 *  - press and drag sideways: switches to whichever image is under the pointer.
 * Tiles are rendered by React (`[data-dock-item]` inside `strip`); this reads them every frame.
 */
export class DockController {
  /** Total extra width of the magnified tiles (for a glass surface that should widen). */
  extraWidth = 0;
  private x: number | null = null;
  /** Pointer away and every tile back at rest: nothing to do until the pointer returns. */
  private idle = true;
  /** While a context menu is open the arch stays at rest. */
  private frozen = false;
  private scrubbing = false;
  private scales = new WeakMap<Element, Spring>();
  private off: (() => void)[] = [];

  constructor(
    engine: GlassEngine,
    hoverArea: HTMLElement,
    private strip: HTMLElement,
    private tip: HTMLElement | null,
    private onScrub: (index: number) => void,
  ) {
    const on = <K extends keyof HTMLElementEventMap>(el: HTMLElement, t: K, f: (e: HTMLElementEventMap[K]) => void) => this.off.push(listen(el, t, f));
    on(hoverArea, "pointermove", (e) => {
      if (this.frozen) return;
      if (e.pointerType !== "touch" || this.scrubbing) {
        this.x = e.clientX;
        this.idle = false;
      }
      if (this.scrubbing) this.scrubTo(e.clientX);
    });
    on(hoverArea, "pointerleave", () => {
      if (!this.scrubbing) this.x = null;
    });
    on(strip, "pointerdown", (e) => {
      if (e.button > 0) return;
      e.preventDefault();
      strip.setPointerCapture(e.pointerId);
      this.scrubbing = true;
      this.x = e.clientX;
      this.scrubTo(e.clientX);
    });
    const end = (e: PointerEvent) => {
      if (!this.scrubbing) return;
      this.scrubbing = false;
      const r = hoverArea.getBoundingClientRect();
      const outside = e.clientX < r.left || e.clientX > r.right || e.clientY < r.top - 40 || e.clientY > r.bottom;
      if (e.type === "pointercancel" || e.pointerType === "touch" || outside) this.x = null;
      this.items()
        .find((el) => el.classList.contains("on"))
        ?.scrollIntoView({ behavior: "smooth", block: "nearest", inline: "center" });
    };
    on(strip, "pointerup", end);
    on(strip, "pointercancel", end);
    this.off.push(engine.addTicker(() => this.tick()));
  }

  setFrozen(frozen: boolean) {
    this.frozen = frozen;
    if (frozen) this.x = null;
  }

  destroy() {
    this.off.forEach((f) => f());
  }

  private items(): HTMLElement[] {
    return Array.from(this.strip.querySelectorAll<HTMLElement>("[data-dock-item]"));
  }

  private spring(el: Element) {
    let s = this.scales.get(el);
    if (!s) {
      s = new Spring(1, 0.2, 0.8);
      this.scales.set(el, s);
    }
    return s;
  }

  private scrubTo(x: number) {
    let best = -1;
    let bd = Infinity;
    for (const el of this.items()) {
      const r = el.getBoundingClientRect();
      const d = Math.abs(x - (r.left + r.width / 2));
      if (d < bd) {
        bd = d;
        best = Number(el.dataset.index);
      }
    }
    if (best >= 0) this.onScrub(best);
  }

  private tick() {
    if (this.idle) return;
    const items = this.items();
    const sr = this.strip.getBoundingClientRect();
        // Layout positions (offsetLeft ignores our transforms); the strip is the offset parent.
    const centers = items.map((el) => sr.left - this.strip.scrollLeft + el.offsetLeft + el.offsetWidth / 2);
    items.forEach((el, i) => {
      let t = 1;
      if (this.x != null) {
        const d = Math.abs(this.x - centers[i]);
        if (d < RANGE) t = 1 + (MAX_SCALE - 1) * (0.5 + 0.5 * Math.cos((Math.PI * d) / RANGE));
      }
      this.spring(el).to(t, this.scrubbing ? 0.14 : 0.2, 0.8);
    });
    const ex = items.map((el) => (this.spring(el).v - 1) * el.offsetWidth);
    const E = ex.reduce((a, b) => a + b, 0);
    let acc = 0;
    let near: HTMLElement | null = null;
    let nearD = Infinity;
    items.forEach((el, i) => {
      const s = this.spring(el).v;
      const shift = acc + ex[i] / 2 - E / 2;
      acc += ex[i];
      el.style.transform =
        Math.abs(s - 1) < 1e-4 && Math.abs(E) < 0.01
          ? ""
          : `translate(${shift.toFixed(2)}px, ${(-(s - 1) * LIFT).toFixed(2)}px) scale(${s.toFixed(4)})`;
      el.style.zIndex = String(Math.round(s * 100));
      el.classList.toggle("wave", s > 1.06);
      if (this.x != null) {
        const d = Math.abs(this.x - (centers[i] + shift));
        if (d < nearD) {
          nearD = d;
          near = el;
        }
      }
    });
    this.extraWidth = E;
    if (this.x == null && items.every((el) => this.spring(el).settled)) this.idle = true;
    if (!this.tip) return;
    const target = near as HTMLElement | null;
    if (target && nearD < 80) {
      const r = target.getBoundingClientRect();
      this.tip.textContent = target.dataset.label ?? "";
      this.tip.style.transform = `translate(${r.left + r.width / 2}px, ${r.top - 8}px) translate(-50%, -100%)`;
      this.tip.classList.add("show");
    } else {
      this.tip.classList.remove("show");
    }
  }
}
