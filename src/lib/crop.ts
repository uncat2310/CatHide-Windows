// Crop & rotate geometry, ported from CanvasNavigationMath.swift (with y pointing down).
// The crop rect is normalised (0…1) relative to the image *after* rotation; strokes stay in the
// unrotated original's pixels, so rotation and crop are applied only when showing / exporting.

export interface CropRect {
  x: number;
  y: number;
  w: number;
  h: number;
}
export type Rotation = 0 | 1 | 2 | 3; // clockwise quarter turns
export type AspectPreset = "free" | "original" | "square" | "4:3" | "16:9";

export const FULL_CROP: CropRect = { x: 0, y: 0, w: 1, h: 1 };
export const ASPECT_TITLE: Record<AspectPreset, string> = { free: "自由", original: "原比例", square: "1:1", "4:3": "4:3", "16:9": "16:9" };
const MIN_SIZE = 0.06;

export const isFullCrop = (c: CropRect) => Math.abs(c.x) < 1e-4 && Math.abs(c.y) < 1e-4 && Math.abs(c.w - 1) < 1e-4 && Math.abs(c.h - 1) < 1e-4;
export const sameCrop = (a: CropRect, b: CropRect) => Math.abs(a.x - b.x) < 1e-6 && Math.abs(a.y - b.y) < 1e-6 && Math.abs(a.w - b.w) < 1e-6 && Math.abs(a.h - b.h) < 1e-6;

/** Size of a w×h image after `rot` quarter turns. */
export function rotatedSize(w: number, h: number, rot: Rotation): [number, number] {
  return rot % 2 ? [h, w] : [w, h];
}

/** Point in the rotated image (pixels) → the same point in the unrotated image (w×h). */
export function rotatedToSource(x: number, y: number, rot: Rotation, w: number, h: number): [number, number] {
  if (rot === 1) return [y, h - x];
  if (rot === 2) return [w - x, h - y];
  if (rot === 3) return [w - y, x];
  return [x, y];
}

/** Point in the unrotated image (w×h) → the same point in the image after `rot` quarter turns. */
export function sourceToRotated(x: number, y: number, rot: Rotation, w: number, h: number): [number, number] {
  if (rot === 1) return [h - y, x];
  if (rot === 2) return [w - x, h - y];
  if (rot === 3) return [y, w - x];
  return [x, y];
}

/** CropAspectPreset.targetAspectRatio, for the (rotated) image size. */
export function aspectRatio(p: AspectPreset, w: number, h: number): number | null {
  if (p === "original") return w / Math.max(1, h);
  if (p === "square") return 1;
  if (p === "4:3") return 4 / 3;
  if (p === "16:9") return 16 / 9;
  return null;
}

/** rotateNormalizedCropClockwise */
export function rotateCropCW(c: CropRect): CropRect {
  return { x: clamp01(1 - c.y - c.h), y: clamp01(c.x), w: Math.max(0.01, Math.min(1, c.h)), h: Math.max(0.01, Math.min(1, c.w)) };
}

/** fittedCropRect: largest rect of `ratio` (pixels) centred inside `within`. */
export function fittedCrop(within: CropRect, ratio: number, w: number, h: number): CropRect {
  const bw = within.w * w;
  const bh = within.h * h;
  let tw: number;
  let th: number;
  if (bw / bh > ratio) {
    th = bh;
    tw = th * ratio;
  } else {
    tw = bw;
    th = tw / ratio;
  }
  const nw = Math.min(within.w, tw / w);
  const nh = Math.min(within.h, th / h);
  return { x: within.x + (within.w - nw) / 2, y: within.y + (within.h - nh) / 2, w: nw, h: nh };
}

export type Handle = "move" | "l" | "r" | "t" | "b" | "tl" | "tr" | "bl" | "br";

/** adjustedCropRect: drag a handle by (dx, dy) normalised, optionally keeping a pixel aspect ratio. */
export function adjustCrop(s: CropRect, handle: Handle, dx: number, dy: number, ratio: number | null, w: number, h: number): CropRect {
  if (handle === "move") {
    return { ...s, x: Math.max(0, Math.min(1 - s.w, s.x + dx)), y: Math.max(0, Math.min(1 - s.h, s.y + dy)) };
  }
  let left = s.x;
  let right = s.x + s.w;
  let top = s.y;
  let bottom = s.y + s.h;
  const mL = handle.includes("l");
  const mR = handle.includes("r");
  const mT = handle.includes("t");
  const mB = handle.includes("b");
  if (mL) left = Math.max(0, Math.min(right - MIN_SIZE, s.x + dx));
  if (mR) right = Math.min(1, Math.max(left + MIN_SIZE, s.x + s.w + dx));
  if (mT) top = Math.max(0, Math.min(bottom - MIN_SIZE, s.y + dy));
  if (mB) bottom = Math.min(1, Math.max(top + MIN_SIZE, s.y + s.h + dy));

  if (ratio && ratio > 0) {
    const nr = ratio * (h / w); // ratio in normalised units
    let cw = right - left;
    let ch = bottom - top;
    if ((mL || mR) && !(mT || mB)) {
      ch = cw / nr;
      const mid = (top + bottom) / 2;
      top = Math.max(0, Math.min(1 - ch, mid - ch / 2));
      bottom = top + ch;
      if (bottom > 1) {
        bottom = 1;
        ch = bottom - top;
        cw = ch * nr;
        if (mL) left = right - cw;
        else right = left + cw;
      }
    } else if ((mT || mB) && !(mL || mR)) {
      cw = ch * nr;
      const mid = (left + right) / 2;
      left = Math.max(0, Math.min(1 - cw, mid - cw / 2));
      right = left + cw;
      if (right > 1) {
        right = 1;
        cw = right - left;
        ch = cw / nr;
        if (mT) top = bottom - ch;
        else bottom = top + ch;
      }
    } else {
      // corner: keep the opposite corner anchored
      const maxW = mL ? right : 1 - left;
      const maxH = mT ? bottom : 1 - top;
      if (cw / Math.max(1e-4, ch) > nr) ch = cw / nr;
      else cw = ch * nr;
      if (cw > maxW) [cw, ch] = [maxW, maxW / nr];
      if (ch > maxH) [ch, cw] = [maxH, maxH * nr];
      if (cw < MIN_SIZE) [cw, ch] = [MIN_SIZE, MIN_SIZE / nr];
      if (ch < MIN_SIZE) [ch, cw] = [MIN_SIZE, MIN_SIZE * nr];
      if (mL) left = right - cw;
      else right = left + cw;
      if (mT) top = bottom - ch;
      else bottom = top + ch;
    }
  }
  return {
    x: Math.max(0, left),
    y: Math.max(0, top),
    w: Math.max(MIN_SIZE, Math.min(1 - Math.max(0, left), right - left)),
    h: Math.max(MIN_SIZE, Math.min(1 - Math.max(0, top), bottom - top)),
  };
}

const clamp01 = (v: number) => Math.max(0, Math.min(1, v));

/** Rotated crop mapped back to the unrotated texture for pixel sampling. */
export function sampleBounds(w: number, h: number, rot: Rotation, crop: CropRect) {
  const [rw, rh] = rotatedSize(w, h, rot);
  const [ax, ay] = rotatedToSource(crop.x*rw, crop.y*rh, rot, w, h);
  const [bx, by] = rotatedToSource((crop.x+crop.w)*rw, (crop.y+crop.h)*rh, rot, w, h);
  const x = Math.max(0, Math.min(w-1, Math.round(Math.min(ax, bx))));
  const y = Math.max(0, Math.min(h-1, Math.round(Math.min(ay, by))));
  return { x, y, right: Math.min(w, Math.max(x+1, Math.round(Math.max(ax,bx)))), bottom: Math.min(h, Math.max(y+1, Math.round(Math.max(ay,by)))) };
}
