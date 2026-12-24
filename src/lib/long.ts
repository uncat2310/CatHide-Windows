export type Range = [number, number];
export interface Edit {
  left: number;
  right: number;
  top: number;
  bottom: number;
  cuts: Range[];
}

/** What is kept: [top, bottom] without the cuts, as whole-row ranges in order. */
export function kept({ top, bottom, cuts }: Pick<Edit, "top" | "bottom" | "cuts">): Range[] {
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

export type Edge = "left" | "right" | "top" | "bottom";

/** Half-open original pixels. Keep the opposite edge fixed and never cross a seam. */
export function trimEdge(start: Edit, edge: Edge, delta: number, w: number, h: number): Edit {
  const value = Math.round(start[edge] + delta);
  const min = 24;
  if (edge === "left") return { ...start, left: Math.max(0, Math.min(value, start.right - min)) };
  if (edge === "right") return { ...start, right: Math.min(w, Math.max(value, start.left + min)) };
  const rows = kept(start);
  if (edge === "top") {
    const max = Math.max(start.top, rows[0][1] - min);
    return { ...start, top: Math.max(0, Math.min(value, max)) };
  }
  const floor = Math.min(start.bottom, rows[rows.length - 1][0] + min);
  return { ...start, bottom: Math.min(h, Math.max(value, floor)) };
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

/** Translate a drag on stitched rows to the original image, skipping all hidden gaps. */
export function trimVisible(start: Edit, edge: Edge, delta: number, width: number, height: number): Edit {
  if (edge === "left" || edge === "right" || !start.cuts.length) return trimEdge(start, edge, delta, width, height);
  const rows = kept({ ...start, top: 0, bottom: height });
  const length = (end: number) => rows.reduce((n, [a, b]) => n + Math.max(0, Math.min(b, end) - a), 0);
  const source = (y: number) => {
    for (const [a, b] of rows) {
      if (y < b - a) return a + y;
      y -= b - a;
    }
    return height;
  };
  const total = length(height);
  const page = { ...start, top: length(start.top), bottom: length(start.bottom), cuts: [] };
  const next = trimEdge(page, edge, delta, width, total);
  if (next[edge] === page[edge]) return start;
  if (edge === "top") return { ...start, top: next.top === 0 ? 0 : source(next.top) };
  return { ...start, bottom: next.bottom === total ? height : source(next.bottom - 1) + 1 };
}
