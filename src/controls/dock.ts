import type { GlassEngine } from "../engine/engine";
import { Spring } from "../engine/spring";
import { listen } from "./listen";

// The Mac app's glass Dock (CanvasNavigationMath.dockLayout), radius scaled to the 54 pt tile.
const MAX_SCALE = 1.26; // tile right under the pointer
const RANGE = 126 / 54; // reach of the arch on each side, in tile widths
const LIFT = 5; // extra lift at full scale, on top of growing upward from the bottom edge
const SELECTED = 1.05; // the current tile stays a little larger
const RESPONSE = 0.2;
const DAMPING = 0.8;

interface Tile {
  el: HTMLElement;
  left: number;
  width: number;
  index: number;
  scale: Spring;
  shift: Spring;
  /** Last values written, so unchanged tiles cost no style work. */
  css: string;
  z: number;
  wave: boolean;
}

/**
 * macOS-Dock behaviour for the thumbnail strip, as in the Mac app:
 *  - hover: tiles near the pointer grow and lift on a cosine falloff, neighbours move aside by
 *    exactly the extra width, and the point under the pointer stays where it is;
 *  - press and drag sideways: switches to whichever image is under the pointer.
 * Tile geometry is read once per layout change, never per frame; the glass behind keeps its
 * size, so hovering redraws no WebGL.
 */
export class DockController {
  /** Pointer position in the strip's content coordinates. */
  private x: number | null = null;
  /** Settled tiles need no layout work until a pointer or layout change. */
  private idle = false;
  /** While a context menu is open the arch stays at rest. */
  private frozen = false;
  private scrubbing = false;
  private tiles: Tile[] = [];
  private stale = true;
  private off: (() => void)[] = [];

  constructor(
    private engine: GlassEngine,
    hoverArea: HTMLElement,
    private strip: HTMLElement,
    private onScrub: (index: number) => void,
  ) {
    const on = <K extends keyof HTMLElementEventMap>(el: HTMLElement, t: K, f: (e: HTMLElementEventMap[K]) => void) => this.off.push(listen(el, t, f));
    const toContent = (clientX: number) => clientX - strip.getBoundingClientRect().left + strip.scrollLeft;
    on(hoverArea, "pointermove", (e) => {
      if (this.frozen) return;
      if (e.pointerType !== "touch" || this.scrubbing) {
        this.x = toContent(e.clientX);
        this.invalidate();
      }
      if (this.scrubbing) this.scrubTo(this.x!);
    });
    on(hoverArea, "pointerleave", () => {
      if (!this.scrubbing) {
        this.x = null;
        this.invalidate();
      }
    });
    on(strip, "pointerdown", (e) => {
      if (e.button > 0) return;
      e.preventDefault();
      strip.setPointerCapture(e.pointerId);
      this.scrubbing = true;
      this.invalidate();
      this.x = toContent(e.clientX);
      this.scrubTo(this.x);
    });
    const end = (e: PointerEvent) => {
      if (!this.scrubbing) return;
      this.scrubbing = false;
      this.invalidate();
      const r = hoverArea.getBoundingClientRect();
      const outside = e.clientX < r.left || e.clientX > r.right || e.clientY < r.top - 40 || e.clientY > r.bottom;
      if (e.type === "pointercancel" || e.pointerType === "touch" || outside) this.x = null;
      strip.querySelector<HTMLElement>("[data-dock-item].on")?.scrollIntoView({ behavior: "smooth", block: "nearest", inline: "center" });
    };
    on(strip, "pointerup", end);
    on(strip, "pointercancel", end);

    // Tiles come and go (paging, removal) or change size (window width): re-measure lazily.
    // (A class change, e.g. a new current tile, only needs one more frame.)
    const mo = new MutationObserver((records) => {
      if (records.some((r) => r.type === "childList" || r.attributeName === "data-index")) this.stale = true;
      this.invalidate();
    });
    mo.observe(strip, { childList: true, subtree: true, attributes: true, attributeFilter: ["class", "data-index"] });
    const ro = new ResizeObserver(() => {
      this.stale = true;
      this.invalidate();
    });
    ro.observe(strip);
    this.off.push(() => mo.disconnect(), () => ro.disconnect());
    this.off.push(engine.addTicker(() => this.tick()));
  }

  private invalidate() {
    this.idle = false;
    this.engine.wake();
  }

  setFrozen(frozen: boolean) {
    this.frozen = frozen;
    if (frozen) this.x = null;
    this.invalidate();
  }

  destroy() {
    this.off.forEach((f) => f());
    for (const t of this.tiles) {
      t.scale.dispose();
      t.shift.dispose();
    }
  }

  private measure() {
    this.stale = false;
    const old = new Map(this.tiles.map((t) => [t.el, t]));
    this.tiles = Array.from(this.strip.querySelectorAll<HTMLElement>("[data-dock-item]")).map((el) => {
      const prev = old.get(el);
      old.delete(el);
      const t: Tile = prev ?? {
        el,
        left: 0,
        width: 0,
        index: 0,
        scale: new Spring(1, RESPONSE, DAMPING),
        shift: new Spring(0, RESPONSE, DAMPING),
        css: "",
        z: 0,
        wave: false,
      };
      // Layout positions (offsetLeft ignores transforms); the strip is the offset parent.
      t.left = el.offsetLeft;
      t.width = el.offsetWidth;
      t.index = Number(el.dataset.index);
      return t;
    });
    for (const t of old.values()) {
      t.scale.dispose();
      t.shift.dispose();
    }
  }

  private scrubTo(x: number) {
    if (this.stale) this.measure();
    let best = -1;
    let bd = Infinity;
    for (const t of this.tiles) {
      const d = Math.abs(x - (t.left + t.width / 2));
      if (d < bd) {
        bd = d;
        best = t.index;
      }
    }
    if (best >= 0) this.onScrub(best);
  }

  private tick() {
    if (this.idle) return;
    if (this.stale) this.measure();
    const tiles = this.tiles;
    const x = this.x;

    // Targets: each tile's scale from its distance to the pointer; its extra width is spread over
    // its own span, mapping resting positions to magnified ones, anchored at the pointer.
    const base = tiles.map((t) => {
      if (x == null) return 1;
      const d = Math.abs(x - (t.left + t.width / 2)) / (RANGE * t.width);
      return d < 1 ? 1 + (MAX_SCALE - 1) * 0.5 * (1 + Math.cos(Math.PI * d)) : 1;
    });
    const extra = tiles.map((t, i) => t.width * (base[i] - 1));
    // The influence radius only covers a few neighbours, even with hundreds of pages.
    const active: number[] = [];
    extra.forEach((width, i) => { if (width > 0) active.push(i); });
    const magnified = (p: number) => {
      let r = p;
      for (const j of active) r += extra[j] * Math.min(1, Math.max(0, (p - tiles[j].left) / tiles[j].width));
      return r;
    };
    const anchor = x == null ? 0 : magnified(x) - x;

    let settled = true;
    tiles.forEach((t, i) => {
      const c = t.left + t.width / 2;
      const shift = x == null ? 0 : magnified(c) - c - anchor;
      if (this.scrubbing) {
        // Dragging follows the finger directly, as on the Mac.
        t.scale.snap(base[i]);
        t.shift.snap(shift);
      } else {
        t.scale.to(base[i]);
        t.shift.to(shift);
      }
      if (!t.scale.settled || !t.shift.settled) settled = false;
      const s = t.scale.v;
      const on = t.el.classList.contains("on");
      const shown = Math.max(s, on ? SELECTED : 1);
      const lift = -LIFT * (s - 1) / (MAX_SCALE - 1);
      const css =
        Math.abs(shown - 1) < 1e-4 && Math.abs(t.shift.v) < 0.01
          ? ""
          : `translate3d(${t.shift.v.toFixed(2)}px, ${lift.toFixed(2)}px, 0) scale(${shown.toFixed(4)})`;
      if (css !== t.css) {
        t.css = css;
        t.el.style.transform = css;
      }
      const z = Math.round(s * 10) * 2 + (on ? 1 : 0);
      if (z !== t.z) {
        t.z = z;
        t.el.style.zIndex = z ? String(z) : "";
      }
      const wave = s > 1.01;
      if (wave !== t.wave) {
        t.wave = wave;
        t.el.classList.toggle("wave", wave);
      }
    });
    if (settled) this.idle = true;
    else this.engine.wake();
  }
}
