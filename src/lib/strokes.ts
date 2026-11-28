import type { Effect, Granularity, Tool } from "./model";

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
}

export interface EffectSpec {
  effect: Effect;
  granularity: Granularity;
}

export const specKey = (s: EffectSpec) => `${s.effect}:${s.granularity}`;

/** Eraser strokes paint the untouched original back; everything else paints its effect. */
export function sourceKey(s: Stroke) {
  return s.tool === "eraser" ? "original" : specKey(s);
}

/** MosaicGranularity.blockSize(forPixelDimensions:) */
export function blockSize(g: Granularity, w: number, h: number) {
  const m = Math.max(w, h);
  if (g === "fine") return Math.max(6, Math.round(m / 110));
  if (g === "medium") return Math.max(10, Math.round(m / 65));
  return Math.max(16, Math.round(m / 38));
}

/** MosaicGranularity.blurRadius(forPixelDimensions:) */
export function blurRadius(g: Granularity, w: number, h: number) {
  const m = Math.max(w, h);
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
  return Math.max(4, brushSize * (Math.max(w, h) / 1000));
}
