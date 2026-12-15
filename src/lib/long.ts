export type Range = [number, number];
export interface Edit {
  top: number;
  bottom: number;
  cuts: Range[];
}

/** What is kept: [top, bottom] without the cuts, as whole-row ranges in order. */
export function kept({ top, bottom, cuts }: Edit): Range[] {
  const out: Range[] = [];
  let at = Math.round(top);
  const end = Math.round(bottom);
  for (const [ca, cb] of [...cuts].sort((x, y) => x[0] - y[0])) {
    const a = Math.min(end, Math.max(Math.round(ca), at)), b = Math.min(Math.round(cb), end);
    if (b <= at) continue;
    if (a > at) out.push([at, a]);
    at = Math.max(at, b);
  }
  if (end > at) out.push([at, end]);
  return out;
}

/** Visible, unrotated rows in the original screenshot. */
export function visibleRows(height: number, texHeight: number, cropY: number, panY: number, zoom: number, viewport: number) {
  const scale = height / (texHeight * zoom);
  return {
    first: Math.max(0, Math.floor(cropY * height - panY * scale)),
    last: Math.min(height, Math.ceil(cropY * height + (viewport - panY) * scale)),
  };
}

/** The width cap refers to original pixels even when the overview was downscaled. */
export function readingScale(viewport: number, visibleWidth: number, originalPerTexel: number) {
  const available = Math.max(80, viewport - 48);
  return Math.min(available / Math.max(1, visibleWidth), 2 * originalPerTexel);
}

/** A new stroke keeps the same screen footprint at any zoom. Existing marks stay attached. */
export function longBrush(diameter: number, cssPerOriginal: number) {
  return diameter / cssPerOriginal;
}
