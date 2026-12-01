import { stepSprings } from "../engine/spring";
import type { LensProvider } from "../engine/engine";
import type { Lens } from "../engine/types";

/**
 * The liquid-glass lens for windows without the WebGL engine (the 划词 popup): the segmented
 * control's thumb still turns into a lens while pressed or dragged. Its magnified, refracted
 * labels come from LensOverlay, as in the main window; the glass body itself — a slightly
 * brightened, more saturated see-through capsule with a light rim and a soft shadow — is drawn
 * here with CSS. Frames run only while something moves.
 */
export class LiquidHost {
  readonly overlay: HTMLDivElement;
  private lenses = new Map<LensProvider, HTMLDivElement>();
  private raf = 0;
  private last = 0;
  private still = 0;

  constructor() {
    this.overlay = document.createElement("div");
    this.overlay.className = "liquid-host";
    this.overlay.setAttribute("aria-hidden", "true");
    document.body.appendChild(this.overlay);
    for (const t of ["pointerdown", "pointermove", "pointerup", "keydown"] as const) window.addEventListener(t, this.wake, { capture: true, passive: true });
    window.addEventListener("resize", this.wake);
  }

  addLens(p: LensProvider) {
    const body = document.createElement("div");
    body.className = "liquid-lens";
    this.overlay.appendChild(body);
    this.lenses.set(p, body);
    this.wake();
    return () => {
      body.remove();
      this.lenses.delete(p);
    };
  }

  /** Draw again from the next frame (something changed). */
  wake = () => {
    this.still = 0;
    if (this.raf) return;
    this.last = performance.now();
    this.raf = requestAnimationFrame(this.frame);
  };

  private frame = (now: number) => {
    const dt = Math.min(0.05, (now - this.last) / 1000);
    this.last = now;
    let busy = stepSprings(dt);
    for (const [p, body] of this.lenses) {
      const L = p.update();
      draw(body, L);
      if (L) busy = true;
    }
    this.still = busy ? 0 : this.still + 1;
    // A few quiet frames after the last movement, then no more frames until something happens.
    this.raf = this.still > 20 ? 0 : requestAnimationFrame(this.frame);
  };
}

function draw(body: HTMLDivElement, L: Lens | null) {
  const s = body.style;
  if (!L) {
    if (s.opacity !== "0") s.opacity = "0";
    return;
  }
  s.opacity = L.amt.toFixed(3);
  s.left = `${L.cx - L.hw}px`;
  s.top = `${L.cy - L.hh}px`;
  s.width = `${2 * L.hw}px`;
  s.height = `${2 * L.hh}px`;
  s.borderRadius = `${Math.min(L.hw, L.hh)}px`;
}

let shared: LiquidHost | null = null;
/** The page's one host (made on first use). */
export const liquidHost = () => (shared ??= new LiquidHost());
