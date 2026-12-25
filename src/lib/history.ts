import type { CropRect, Rotation } from "./crop";
import type { Stroke } from "./strokes";

// Geometry is interleaved with the strokes it was applied to. A checkpoint
// never owns pixels, textures, or a copy of the accumulated pen paths.
type Geometry = { crop: CropRect; rotation: Rotation };
type Checkpoint = Geometry & { count: number };

type Marks = {
  strokes: Stroke[];
  redo: Stroke[];
  crops?: Checkpoint[];
  redoCrops?: Checkpoint[];
};
export type Edits = Geometry & Marks & { cleared?: Marks; exported: boolean };

export function hasStep(p: Edits, forward: boolean) {
  return forward ? !!(p.redo.length || p.redoCrops?.length) : !!(p.strokes.length || p.crops?.length || p.cleared);
}

export const commitMarks = (strokes: Stroke[]) =>
  ({ strokes, redo: [], redoCrops: undefined, cleared: undefined, exported: false });

export function clearMarks({ strokes, redo, crops, redoCrops }: Edits) {
  return { ...commitMarks([]), crops: undefined, cleared: { strokes, redo, crops, redoCrops } };
}

const checkpoint = (p: Edits): Checkpoint => ({ crop: p.crop, rotation: p.rotation, count: p.strokes.length });

export function commitCrop(p: Edits, crop: CropRect, rotation: Rotation) {
  return { crop, rotation, crops: [...(p.crops ?? []), checkpoint(p)], redoCrops: undefined, cleared: undefined, exported: false };
}

export function step(p: Edits, forward: boolean): Partial<Edits> | null {
  if (!forward && p.cleared) return { ...p.cleared, cleared: undefined, exported: false };
  const { strokes, redo, crops = [], redoCrops = [] } = p;
  const next = (forward ? redoCrops : crops).at(-1);
  if (next?.count === strokes.length) {
    const move = forward
      ? { crops: [...crops, checkpoint(p)], redoCrops: redoCrops.slice(0, -1) }
      : { crops: crops.slice(0, -1), redoCrops: [...redoCrops, checkpoint(p)] };
    return { ...move, crop: next.crop, rotation: next.rotation, exported: false };
  }
  const source = forward ? redo : strokes;
  if (!source.length) return null;
  // An automatic redaction batch is one action, but never cross a crop.
  const group = source[source.length - 1].group;
  const limit = next ? Math.abs(next.count - strokes.length) : source.length;
  let n = 1;
  while (group != null && n < limit && n < source.length && source[source.length - 1 - n].group === group) n++;
  const moved = source.slice(-n).reverse();
  return forward
    ? { strokes: [...strokes, ...moved], redo: redo.slice(0, -n), exported: false }
    : { strokes: strokes.slice(0, -n), redo: [...redo, ...moved], exported: false };
}
