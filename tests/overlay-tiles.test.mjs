import assert from "node:assert/strict";
import test from "node:test";
import { joinTiles, overlayTiles, pageBatches, runBatches, sourceRows, combineRows } from "../src/lib/overlayTiles.ts";
import { bakeInPlace, requireTranslation, setLive, paintInPlace } from "../src/lib/inplace.ts";
import { pixelCrop } from "../src/lib/crop.ts";

test("a wide heading fits in one original-resolution strip", () => {
  assert.equal(overlayTiles(2077, 468).length, 1);
  assert.equal(overlayTiles(468, 2077).length, 1);
});

test("a slow first batch cannot block the other lane or duplicate indices", async () => {
  let finish;
  const wait = new Promise(resolve => { finish = resolve; });
  const order = [];
  let busy = 0, peak = 0;
  await runBatches(4, true, async i => {
    peak = Math.max(peak, ++busy);
    if (i === 0) await wait;
    order.push(i);
    busy--;
    if (i === 3) finish();
  });
  assert.deepEqual(order, [1,2,3,0]);
  assert.equal(peak, 2);
});

test("paid batches are serial and a failure stops new requests", async () => {
  const calls = [];
  await assert.rejects(runBatches(6, false, async i => {
    calls.push(i);
    if (i === 1) throw Error("cancelled");
    await Promise.resolve();
  }), /cancelled/);
  assert.deepEqual(calls, [0,1]);
  const parallel = [];
  await assert.rejects(runBatches(6, true, async i => {
    parallel.push(i);
    if (i === 1) throw Error("cancelled");
    await new Promise(resolve => setImmediate(resolve));
  }), /cancelled/);
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(parallel, [0,1]);
});

test("overlapping reads partition tall and rotated pages at source scale", () => {
  for (const [w, h] of [[2310, 17994], [640, 100000], [3801, 27919]]) {
    for (const r of [0, 1, 2, 3]) {
      const crop = pixelCrop(w, h, r, { x: .043, y: .056, w: .84, h: .903 });
      const tiles = overlayTiles(crop.width, crop.height);
      assert(tiles.length > 1);
      let next = 0;
      const visited = new Uint8Array(h);
      for (const t of tiles) {
        assert.equal(t.start, next);
        assert.equal(t.horizontal, !!(r % 2));
        const x = crop.x + (t.horizontal ? t.start : t.x), y = crop.y + (!t.horizontal ? t.start : t.y);
        const core = t.end - t.start;
        const { first, end } = sourceRows(h, r, { x, y, width: t.horizontal ? core : t.width, height: t.horizontal ? t.height : core });
        for (let i = first; i < end; i++) visited[i]++;
        assert(t.width * t.height <= 4_000_000);
        next = t.end;
      }
      assert.equal(next, Math.max(crop.width, crop.height));
      assert(visited.every((count, i) => count === Number(i >= crop.first && i < crop.end)));
    }
  }
});

test("reconcile OCR jitter at a seam without swallowing a repeated label or a second column", () => {
  const a = { x: 56, y: 1999, w: 130, h: 30, text: "Open document" };
  const b = { ...a, y: 2048 };
  const c = { ...a, x: 257 };
  const tiles = overlayTiles(700, 4000);
  const rows = joinTiles(tiles, [[a, c, b], [{ ...a, y: 2000 }, { ...c, y: 1998 }, { ...b, y: 2047 }]]);
  assert.equal(rows.length, 3);
  const groups = rows.map((row, i) => ({ indices: [i], text: row.text }));
  assert.equal(pageBatches(groups, rows, [0, 1, 2], false)[0].ids[0].length, 3);
  assert.equal(pageBatches(groups, rows, [0, 1, 2], true)[0].ids.length, 3);
  const merged = combineRows(rows, [{ indices: [0, 2], x: 56, y: 1999, width: 130, height: 79, rowH: 30, text: "combined" }]);
  assert.equal(merged[0].backgrounds.length, 2);
  assert.equal(merged[0].lines.length, 2);
});

test("lone lines near either artificial edge survive in both orientations", () => {
  for (const horizontal of [false, true]) {
    const tiles = horizontal ? overlayTiles(4000, 700) : overlayTiles(700, 4000);
    const box = (at, column, text) => horizontal
      ? { x: at, y: column, w: 36, h: 22, text }
      : { x: column, y: at, w: 22, h: 36, text };
    const a = box(2075, 10, "North");
    const b = box(1890, 10, "South");
    const partial = box(2076, 84, "Stat");
    const full = box(2074, 84, "Station");
    assert.deepEqual(joinTiles(tiles, [[a, partial], [b, full]]),
      [{ ...a, tile: 0 }, { ...full, tile: 1 }, { ...b, tile: 1 }]);
  }
});

test("two labels in one tile survive even if the previous tile read them as a single fragment", () => {
  const tiles = overlayTiles(700, 4000);
  const fragment = { x: 10, y: 2068, w: 205, h: 32, text: "HomeNews" };
  const a = { ...fragment, w: 88, text: "Home" }, b = { ...fragment, x: 126, w: 89, text: "News" };
  assert.deepEqual(joinTiles(tiles, [[fragment], [a, b]]), [{ ...a, tile: 1 }, { ...b, tile: 1 }]);
});

test("batches preserve partial outputs, share no more than two tiles, and never truncate paragraphs", () => {
  const rows = Array.from({length: 220}, (_, tile) => ({ tile }));
  const groups = rows.map(({ tile }) => ({ text: "Item #" + tile, indices: [tile] }));
  const todo = rows.map(r => r.tile).filter(i => i % 4);
  for (const vision of [true, false]) {
    const batches = pageBatches(groups, rows, todo, vision);
    assert.deepEqual(batches.flatMap(b => b.ids.flat()), todo);
    assert(batches.every(b => b.ids.length <= 24 && b.tiles.size <= 2));
  }
});

test("translated source exports reject stale state and map all patches to the rotated output", () => {
  let transform;
  const painted = [];
  const g = { save(){}, restore(){}, setTransform(...v){transform=v}, drawImage(_, x, y){painted.push([x, y])}, fillText(s, x, y){painted.push([s, x, y])} };
  const out = { width: 18123, height: 630, getContext: () => g };
  const bg = { bitmap: {}, patch: { x: 18102, y: 83 } };
  const v = { status: "done", width: 18123, height: 630, blocks: [{ fg:[1,2,3], backgrounds:[bg] }], fits:[{ lines:["译文"], size:13, lineX:[18103], lineY:[92] }] };
  setLive({ page: v });
  requireTranslation("page", v);
  bakeInPlace(out, "page");
  assert.deepEqual(painted, [[18102, 83], ["译文", 18103, 92]]);
  assert.deepEqual(transform, [1,0,0,1,0,0]);
  paintInPlace({ ...out, width:9061, height:315 }, v);
  assert.deepEqual(transform, [9061/18123,0,0,.5,0,0]);
  assert.throws(() => requireTranslation("page", undefined), /变化/);
  let released = 0;
  bg.bitmap.close = () => released++;
  setLive({});
  assert.equal(released, 1);
  assert.throws(() => requireTranslation("page", v), /变化/);
});
