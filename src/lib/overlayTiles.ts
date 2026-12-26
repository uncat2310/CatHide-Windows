import type { Block } from "./inplace";
import type { Rotation } from "./crop";

export type Region = { x: number; y: number; width: number; height: number };
export type Tile = Region & { horizontal: boolean; start: number; end: number };
export type Row = Block & { tile: number };
export interface Group extends Region {
  indices: number[];
  rowH: number;
  text: string;
  vertical: boolean;
}

/** Tile the rotated, cropped output, never the desktop or pixels outside the crop. */
export function overlayTiles(width: number, height: number): Tile[] {
  const horizontal = width > height;
  const [span, cross] = horizontal ? [width, height] : [height, width];
  const margin = 112;
  const limit = Math.max(256, Math.min(2048, Math.floor(4_000_000 / cross) - margin * 2));
  // Equal-size cores avoid a tiny, unreadable last tile.
  const step = Math.ceil(span / Math.ceil(span / limit));
  const tiles: Tile[] = [];
  for (let start = 0; start < span; start += step) {
    const end = Math.min(span, start + step);
    const first = Math.max(0, start - margin);
    const length = Math.min(span, end + margin) - first;
    const rect = horizontal ? { x: first, y: 0, width: length, height } : { x: 0, y: first, width, height: length };
    tiles.push({ ...rect, start, end, horizontal });
  }
  return tiles;
}

export function sourceRows(h: number, rotation: Rotation, r: Region) {
  const first = [r.y, h - r.x - r.width, h - r.y - r.height, r.x][rotation];
  return { first, end: first + (rotation % 2 ? r.width : r.height) };
}

/** Two readings can differ by a pixel at the boundary. Prefer the full line
 * furthest from the artificial edge. Equal text at different positions survives. */
export function joinTiles(tiles: Tile[], readings: Block[][]): Row[] {
  const kept: Row[] = [];
  let boundary: number[] = [], previousEnd = 0;
  for (const [tile, blocks] of readings.entries()) {
    const { horizontal, x, y, width, height } = tiles[tile];
    const next = tiles[tile + 1];
    const nextStart = next ? (horizontal ? next.x : next.y) : Infinity;
    const score = (r: Block, t: number) => {
      const s = horizontal ? r.x : r.y, d = horizontal ? r.w : r.h;
      const a = horizontal ? tiles[t].x : tiles[t].y;
      return d + Math.min(100, t ? s - a : Infinity,
        tiles[t + 1] ? a + (horizontal ? tiles[t].width : tiles[t].height) - s - d : Infinity);
    };
    // A single reading at a cut is still useful. Only reconcile it when
    // another tile actually contains the same line.
    const prev = boundary.length;
    for (const b of blocks) {
      const start = horizontal ? b.x : b.y;
      const stop = start + (horizontal ? b.w : b.h);
      const row = { ...b, tile };
      let match = -1;
      for (let j = start < previousEnd ? prev - 1 : -1; j >= 0; j--) {
        const i = boundary[j], p = kept[i];
        if (p.tile === tile) continue;
        const ox = Math.min(b.x + b.w, p.x + p.w) - Math.max(b.x, p.x);
        const oy = Math.min(b.y + b.h, p.y + p.h) - Math.max(b.y, p.y);
        if (ox > 0.68 * Math.min(b.w, p.w) && oy > 0.68 * Math.min(b.h, p.h)) { match = i; break; }
      }
      if (match < 0) {
        if (stop > nextStart) boundary.push(kept.length);
        kept.push(row);
      } else if (score(row, tile) > score(kept[match], kept[match].tile)) kept[match] = row;
    }
    previousEnd = horizontal ? x + width : y + height;
    boundary = boundary.filter(i => (horizontal ? kept[i].x + kept[i].w : kept[i].y + kept[i].h) > nextStart);
  }
  return kept;
}

/** OCR and erasure run on each tile. Paragraph layout spans the entire page. */
export function combineRows(rows: Row[], groups: Group[]): Block[] {
  return groups.map(group => {
    const parts = group.indices.map(i => rows[i]);
    const first = parts[0];
    const longest = parts.reduce((best, row) => row.w > best.w ? row : best);
    return {
      ...longest, x: group.x, y: group.y, w: group.width, h: group.height, text: group.text,
      rows: group.vertical ? Math.max(2, parts.length) : parts.length, rowH: group.rowH,
      lines: group.vertical ? [] : parts.map(r => [r.x, r.y, r.w, r.h]),
      patch: parts.length === 1 ? first.patch : null,
      backgrounds: parts.length === 1 ? undefined : parts,
    };
  });
}

/** Each response is addressed to exact paragraph indices. Avoid paying to
 * translate repeated captions twice when no image context is attached. */
export function pageBatches(groups: Group[], rows: Row[], todo: number[], vision: boolean) {
  const unique = new Map<string, number[]>();
  const batches: { ids: number[][]; tiles: Set<number> }[] = [];
  let count = 0;
  for (const id of todo) {
    const group = groups[id];
    const seen = !vision && unique.get(group.text);
    if (seen) { seen.push(id); continue; }
    const tiles = vision ? group.indices.map(i => rows[i].tile) : [];
    let batch = batches.at(-1);
    if (!batch || count + group.text.length > 1400 || batch.ids.length >= 24 ||
        (vision && new Set([...batch.tiles, ...tiles]).size > 2)) {
      batch = { ids: [], tiles: new Set() };
      batches.push(batch);
      count = 0;
    }
    const ids = [id];
    batch.ids.push(ids);
    for (const tile of tiles) batch.tiles.add(tile);
    count += group.text.length;
    if (!vision) unique.set(group.text, ids);
  }
  return batches;
}
