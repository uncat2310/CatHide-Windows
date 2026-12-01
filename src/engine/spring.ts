/**
 * Critically/under-damped spring using SwiftUI's parameterisation:
 * `response` is the period in seconds, `damping` is the damping fraction (1 = no overshoot).
 * Values in the Mac app (e.g. `.spring(response: 0.28, dampingFraction: 0.78)`) carry over 1:1.
 */
const reduceMotion = typeof matchMedia !== "undefined" && matchMedia("(prefers-reduced-motion: reduce)").matches;

export const springs = new Set<Spring>();

export class Spring {
  v: number;
  t: number;
  vel = 0;

  constructor(v: number, public response = 0.3, public damping = 0.8) {
    this.v = v;
    this.t = v;
    springs.add(this);
  }

  to(target: number, response?: number, damping?: number) {
    this.t = target;
    if (response) this.response = response;
    if (damping != null) this.damping = damping;
  }

  snap(v: number) {
    this.v = this.t = v;
    this.vel = 0;
  }

  get settled() {
    return this.v === this.t && this.vel === 0;
  }

  step(dt: number) {
    if (this.settled) return;
    if (reduceMotion) {
      this.snap(this.t);
      return;
    }
    const w = (2 * Math.PI) / this.response;
    const k = w * w;
    const c = 2 * this.damping * w;
    const n = Math.ceil(dt / 0.004);
    const h = dt / n;
    for (let i = 0; i < n; i++) {
      const a = -k * (this.v - this.t) - c * this.vel;
      this.vel += a * h;
      this.v += this.vel * h;
    }
    if (Math.abs(this.v - this.t) < 1e-3 && Math.abs(this.vel) < 1e-2) {
      this.v = this.t;
      this.vel = 0;
    }
  }

  dispose() {
    springs.delete(this);
  }
}

/** Steps every spring; true while any of them is still moving. */
export function stepSprings(dt: number) {
  let moving = false;
  for (const s of springs) {
    s.step(dt);
    if (!s.settled) moving = true;
  }
  return moving;
}

export const clamp = (v: number, a: number, b: number) => Math.min(b, Math.max(a, v));
