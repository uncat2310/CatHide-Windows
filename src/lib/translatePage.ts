import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { GlassRenderer } from "../engine/renderer";
import type { MaskCompositor } from "../engine/mask";
import type { ImageItem } from "./images";
import { readSourceTiles } from "./export";
import { combineRows, joinTiles, overlayTiles, pageBatches, runBatches, type Group } from "./overlayTiles";
import type { Block } from "./inplace";
import type { TargetLang } from "./translate";

type Strip = { blocks: Block[]; revision: number; parallel: boolean; image: { image_url: { url: string } } | null };
type Plan = { groups: Group[]; todo: number[]; target: string };
type Reply = { translated: (string | null)[]; target: string; provider: string };

/** Only one padded tile of raw pixels at a time crosses IPC. The network
 * sees text only, unless the user explicitly allowed vision for that service. */
export async function translatePage(
  renderer: GlassRenderer, compositor: MaskCompositor, item: ImageItem, width: number, height: number,
  job: number, target: TargetLang | undefined, active: () => boolean,
  update: (blocks: Block[], lines: (string | null)[]) => void,
) {
  const tiles = overlayTiles(width, height);
  const strips = await readSourceTiles(renderer, compositor, item, tiles, active, (rgba, t) =>
    invoke<Strip>("read_overlay_strip", rgba, { headers: {
      "x-left": String(t.x), "x-top": String(t.y), "x-width": String(t.width), "x-height": String(t.height),
    } }));
  if (!active()) throw new Error("翻译已取消");
  const revision = strips[0].revision;
  if (strips.some(s => s.revision !== revision)) throw new Error("翻译设置已变化，请重试");
  const rows = joinTiles(tiles, strips.map(s => s.blocks));
  const { groups, todo, target: dest } = await invoke<Plan>("plan_overlay", {
    rows: rows.map(b => [[b.x, b.y, b.w, b.h], b.text, !b.lines?.length]), target,
  });
  const blocks = combineRows(rows, groups);
  const vision = strips.some(s => !!s.image);
  const parallel = !vision && strips.every(s => s.parallel);
  const batches = pageBatches(groups, rows, todo, vision);
  // Retain only image references still needed by pending vision requests.
  // A boundary paragraph may share a strip with a later batch.
  const imagesByBatch = batches.map(({ tiles }) =>
    [...tiles].sort((a, b) => a - b).map(i => strips[i].image?.image_url.url));
  strips.length = 0;
  const translated = new Array<string | null>(blocks.length).fill(null);
  const pending = new Set<number>();
  let language = "", provider = "";
  let last = 0;
  const apply = (batch: number, lines: Reply["translated"], final: boolean) => {
    if (!active() || !pending.has(batch)) return;
    for (const [i, ids] of batches[batch].ids.entries()) {
      for (const id of ids) translated[id] = lines[i] ?? null;
    }
    if (final || performance.now() - last >= 100) {
      last = performance.now();
      update(blocks, [...translated]);
    }
  };
  if (!active()) throw new Error("翻译已取消");
  update(blocks, [...translated]);
  const off = await listen<{ job: number; batch: number; translated: Reply["translated"] }>("translate-tile-partial", ({payload}) => {
    if (payload.job === job) apply(payload.batch, payload.translated, false);
  });
  try {
    await runBatches(batches.length, parallel, async (batch) => {
      if (!active()) throw new Error("翻译已取消");
      pending.add(batch);
      const { ids } = batches[batch];
      const texts = ids.map(([id]) => blocks[id].text);
      const r = await invoke<Reply>("translate_overlay_batch", { texts, images: imagesByBatch[batch], target: dest, job, batch, revision });
      imagesByBatch[batch] = [];
      if (r.translated.length !== ids.length) throw new Error("译文分段不完整");
      apply(batch, r.translated, true);
      pending.delete(batch);
      language = r.target;
      provider = r.provider;
    });
    return { blocks, translated, target: language, provider };
  } finally {
    pending.clear();
    off();
  }
}
