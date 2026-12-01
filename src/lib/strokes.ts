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

/** Pen and arrow strokes: ink drawn above all masking, untouched by the eraser. */
export const isInk = (s: Stroke) => s.tool === "pen" || s.tool === "arrow";

/**
 * What is drawn above the masking: ink, plus the eraser strokes that follow it (they wipe ink
 * back to what is underneath, like a real eraser).
 */
export function inkLayer(strokes: Stroke[]) {
  const first = strokes.findIndex(isInk);
  return first < 0 ? [] : strokes.slice(first).filter((s) => isInk(s) || s.tool === "eraser");
}

/** Arrow geometry (MosaicRenderer.arrowPaths): shaft end and the head's two triangles. */
export function arrowParts(a: [number, number], b: [number, number], width: number) {
  const dx = b[0] - a[0];
  const dy = b[1] - a[1];
  const length = Math.max(0.001, Math.hypot(dx, dy));
  const ux = dx / length;
  const uy = dy / length;
  const head = Math.min(length, Math.max(width * 4.5, 10));
  const half = head * 0.5;
  const base: [number, number] = [b[0] - ux * head * 0.85, b[1] - uy * head * 0.85];
  const back: [number, number] = [b[0] - ux * head, b[1] - uy * head];
  const left: [number, number] = [back[0] - uy * half, back[1] + ux * half];
  const right: [number, number] = [back[0] + uy * half, back[1] - ux * half];
  return { base, heads: [[b, left, base], [b, base, right]] as [number, number][][] };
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

/** MosaicDocumentState.brushDiameterInOriginalPixels: the slider value is per 1000 px of the long side. */
export function brushDiameter(brushSize: number, w: number, h: number) {
  return Math.max(4, brushSize * (referenceSide(w, h) / 1000));
}
