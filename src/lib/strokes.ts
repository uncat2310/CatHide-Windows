import type { Effect, Granularity, InkColor, Tool } from "./model";

// Mirrors MosaicStroke / MosaicEffectSpec in MosaicCore. Coordinates are original image pixels.

export interface Stroke {
  tool: Tool;
  /** Brush diameter in original pixels (0 for rectangles). */
  diameter: number;
  points: [number, number][];
  rect?: { x: number; y: number; w: number; h: number };
  /** Each stroke keeps the effect and strength it was drawn with. */
  effect: Effect;
  granularity: Granularity;
  /** Strokes added together (自动识别) share a group and are undone / redone as one step. */
  group?: number;
  /** Pen and arrow only: ink colour (`diameter` is then the line width). */
  color?: InkColor;
}

/** Pen and arrow strokes: ink drawn above all masking. */
export const isInk = (s: Stroke) => s.tool === "pen" || s.tool === "arrow";

export type StrokeLayers = { masks: Stroke[][]; ink: Stroke[][] };

/** Group before clipping. Removing an off-screen run must not merge two
 * overlapping antialiased runs on either side of it. */
export function strokeLayers(strokes: Stroke[]): StrokeLayers {
  const masks: Stroke[][] = [], ink: Stroke[][] = [];
  function add(runs: Stroke[][], s: Stroke) {
    const last = runs.at(-1);
    if (last && sourceKey(last[0]) === sourceKey(s)) last.push(s);
    else if (last || s.tool !== "eraser") runs.push([s]);
  }
  for (const s of strokes) {
    if (!isInk(s)) add(masks, s);
    if (isInk(s) || s.tool === "eraser") add(ink, s);
  }
  return { masks, ink };
}

/** Index only an immutable snapshot. A live gesture may still append points.
 * Quadratic curves stay inside their control hull. The arrow's wings can
 * project another 2.5 line widths. Include the shader's antialias margin. */
export function stripPlan(strokes: Stroke[], height: number) {
  const layers = strokeLayers(strokes);
  const index = (runs: Stroke[][]) => runs.map(run => run.map(s => {
    let low = Infinity, high = -Infinity;
    if (s.rect) {
      const { y, h } = s.rect;
      low = Math.min(y, y + h); high = Math.max(y, y + h);
    } else {
      for (const point of s.points) {
        low = Math.min(low, point[1]); high = Math.max(high, point[1]);
      }
    }
    const pad = 2 + (s.rect ? 0 : Math.max(0.5, s.diameter * (s.tool === "arrow" ? 2.5 : 0.5)));
    return { s, first: low - pad, last: high + pad };
  }));
  let masks: ReturnType<typeof index>, ink: ReturnType<typeof index>;
  return (top: number, rows: number): StrokeLayers => {
    if (top === 0 && rows >= height) return layers;
    masks ??= index(layers.masks);
    ink ??= index(layers.ink);
    function select(runs: typeof masks) {
      const result: Stroke[][] = [];
      for (const run of runs) {
        if (!result.length && run[0].s.tool === "eraser") continue;
        const local: Stroke[] = [];
        for (const { s, first, last } of run) {
          if (first <= top + rows && last >= top) local.push(s);
        }
        if (local.length) result.push(local);
      }
      return result;
    }
    return { masks: select(masks), ink: select(ink) };
  };
}

type Point = [number, number];

/** Match the native overlay. Distance weighting keeps the bend independent of
 * event frequency. Save a single control point rather than the whole gesture. */
export function arrowGesture(start: Point, curved: boolean, bounds: { x: number; y: number; right: number; bottom: number }) {
  let last = start, distance = 0;
  let [cx, cy] = start;
  return (point: Point): Point[] => {
    const limit = (x: number, y: number): Point => [
      Math.max(bounds.x, Math.min(x, bounds.right)), Math.max(bounds.y, Math.min(y, bounds.bottom)),
    ];
    const tip = limit(...point);
    const dx = tip[0] - start[0], dy = tip[1] - start[1];
    const length = Math.hypot(dx, dy);
    if (!curved || !length) return [start, tip];
    const step = Math.hypot(tip[0] - last[0], tip[1] - last[1]);
    if (step) {
      distance += step;
      cx += ((last[0] + tip[0]) * 0.5 - cx) * step / distance;
      cy += ((last[1] + tip[1]) * 0.5 - cy) * step / distance;
      last = tip;
    }
    const nx = dy / length, ny = -dx / length;
    const offset = (x: number, y: number) => (x - start[0]) * nx + (y - start[1]) * ny;
    const deviation = offset(cx, cy);
    const t = Math.min(1, Math.max(0, (Math.abs(deviation) / length - 0.015) / 0.055));
    const automatic = 0.26 * length;
    const manual = Math.min(0.75 * length, Math.max(-0.75 * length, 3 * deviation));
    const bend = automatic + (manual - automatic) * t * t * (3 - 2 * t);
    const control = (d: number) => limit(start[0] + 0.35 * dx + nx * d, start[1] + 0.35 * dy + ny * d);
    const c = control(bend);
    return [start, Math.abs(offset(...c)) < Math.abs(bend) * 0.25 ? control(-bend) : c, tip];
  };
}

export function arrowSteps(pts: Point[]) {
  if (pts.length !== 3) return 1;
  const length = Math.hypot(pts[2][0] - pts[0][0], pts[2][1] - pts[0][1]);
  return Math.min(96, Math.max(8, Math.ceil(Math.sqrt(length) * 1.5)));
}

/** Match the native shaft and head, with the head following the final tangent. */
export function arrowParts(points: Point[], width: number) {
  const a = points[0], b = points[points.length - 1], c = points.length === 3 ? points[1] : a;
  const dx = b[0] - c[0], dy = b[1] - c[1];
  const tangent = Math.max(0.0001, Math.hypot(dx, dy));
  const ux = dx / tangent, uy = dy / tangent;
  const head = Math.min(Math.hypot(b[0] - a[0], b[1] - a[1]) * 0.68, tangent, width * 5);
  const half = head * 0.5;
  const notch = 0.85;
  const base: Point = [b[0] - ux * head * notch, b[1] - uy * head * notch];
  const back: Point = [b[0] - ux * head, b[1] - uy * head];
  const left: Point = [back[0] - uy * half, back[1] + ux * half];
  const right: Point = [back[0] + uy * half, back[1] - ux * half];
  const steps = arrowSteps(points);
  const shaft: Point[] = [a];
  for (let i = 1; i < steps; i++) {
    const t = i / steps, u = 1 - t;
    shaft.push([u*u*a[0] + 2*u*t*c[0] + t*t*base[0], u*u*a[1] + 2*u*t*c[1] + t*t*base[1]]);
  }
  shaft.push(base);
  return { shaft, tip: b, left, right, notch, width: Math.min(width, head * 0.4) };
}

/** Convert to local pixels while filling the reused WebGL instance buffer.
 * Subtract the origin before rounding to Float32, even on a 100,000-row page. */
export class StrokeVertices {
  data = new Float32Array(256);

  pack(strokes: Stroke[], scale: number, scaleY: number, top: number) {
    const count = strokes.reduce((n, s) => n + (s.rect ? 1 : s.tool === "arrow" ? arrowSteps(s.points) + 1 : Math.max(1, s.points.length - 1)), 0) * 8;
    if (this.data.length < count) this.data = new Float32Array(Math.max(count, this.data.length * 2));
    const data = this.data;
    const row = (y: number) => (y - top) * scaleY;
    let used = 0;
    const vertex = (x: number, y: number, u: number, v: number, a: number, b: number, radius: number, kind: number) => {
      data[used++] = x; data[used++] = y; data[used++] = u; data[used++] = v;
      data[used++] = a; data[used++] = b; data[used++] = radius; data[used++] = kind;
    };
    const seg = (a: [number, number], b: [number, number], r: number) => vertex(a[0] * scale, row(a[1]), b[0] * scale, row(b[1]), 0, 0, r, 0);
    for (const s of strokes) {
      if (s.rect) {
        const { x, y, w, h } = s.rect;
        vertex(x * scale, row(y), (x + w) * scale, row(y + h), 0, 0, 0, 1);
        continue;
      }
      const r = Math.max(0.5, (s.diameter * scale) / 2);
      const pts = s.points;
      if (s.tool === "arrow") {
        const a = pts[0];
        const b = pts[pts.length - 1];
        if (pts.length < 2 || Math.hypot(b[0] - a[0], b[1] - a[1]) <= 0.5) continue;
        const { shaft, tip, left, right, notch, width } = arrowParts(pts, s.diameter);
        for (let i = 1; i < shaft.length; i++) seg(shaft[i - 1], shaft[i], width * scale / 2);
        vertex(tip[0] * scale, row(tip[1]), left[0] * scale, row(left[1]),
               right[0] * scale, row(right[1]), notch, 2);
        continue;
      }
      if (pts.length === 1) seg(pts[0], pts[0], r);
      for (let i = 1; i < pts.length; i++) seg(pts[i - 1], pts[i], r);
    }
    return used;
  }
}

export interface EffectSpec {
  effect: Effect;
  granularity: Granularity;
}

export const specKey = (s: EffectSpec) => `${s.effect}:${s.granularity}`;

/** Eraser strokes paint the untouched original back; everything else paints its effect. */
export function sourceKey(s: Stroke) {
  if (isInk(s)) return `ink:${s.color ?? "red"}`;
  return s.tool === "eraser" ? "original" : specKey(s);
}

/**
 * The side sizes are measured against: the long side, except for a long screenshot (a page tall),
 * where it is the width, so its brush, blur and lines match an ordinary screenshot's.
 */
export function referenceSide(w: number, h: number) {
  const long = Math.max(w, h), short = Math.min(w, h);
  return long > 2.5 * short ? short : long;
}

/** MosaicGranularity.blockSize(forPixelDimensions:) */
export function blockSize(g: Granularity, w: number, h: number) {
  const m = referenceSide(w, h);
  if (g === "fine") return Math.max(6, Math.round(m / 110));
  if (g === "medium") return Math.max(10, Math.round(m / 65));
  return Math.max(16, Math.round(m / 38));
}

/** MosaicGranularity.blurRadius(forPixelDimensions:) */
export function blurRadius(g: Granularity, w: number, h: number) {
  const m = referenceSide(w, h);
  if (g === "fine") return Math.max(4, Math.round(m / 150));
  if (g === "medium") return Math.max(8, Math.round(m / 80));
  return Math.max(14, Math.round(m / 44));
}

/** Solid cover: black / grey / white (MosaicRenderer.makeSolidImage). */
export function solidGray(g: Granularity) {
  return g === "fine" ? 0.08 : g === "medium" ? 0.52 : 0.94;
}
