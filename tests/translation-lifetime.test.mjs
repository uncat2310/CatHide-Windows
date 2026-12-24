import assert from "node:assert/strict";
import test from "node:test";
import { TranslationJobs, bakeInPlace, setLive } from "../src/lib/inplace.ts";

const page = (id) => ({ id, strokes: [], crop: { x: 0, y: 0, w: 1, h: 1 }, rotation: 0 });

test("translation jobs are independent and late replies cannot replace a retry", () => {
  const jobs = new TranslationJobs(), a = page("a"), b = page("b");
  const first = jobs.start(a), other = jobs.start(b);
  assert(jobs.current("a", first));
  const retry = jobs.start(a);
  assert(!jobs.current("a", first));
  assert(jobs.current("b", other));
  jobs.close("b");
  assert(jobs.current("a", retry));
  assert(!jobs.current("b", other));
});

test("closing, cropping or masking a page removes only its stale translation", () => {
  const jobs = new TranslationJobs(), a = page("a"), b = page("b");
  jobs.start(a);
  const second = jobs.start(b);
  assert.deepEqual(jobs.prune([{ ...a, tex: null }, b]), []);
  for (const patch of [{ rotation: 1 }, { crop: { ...a.crop, w: 0.7 } }, { strokes: [{}] }]) {
    jobs.start(a);
    assert.deepEqual(jobs.prune([{ ...a, ...patch }, b]), ["a"]);
  }
  assert(jobs.current("b", second));
  assert.deepEqual(jobs.prune([]), ["b"]);
});

test("export waits for translations and closing a page releases its decoded patches", () => {
  let closed = 0;
  const blocks = [{ bitmap: { close: () => closed++ } }];
  for (const status of ["reading", "translating", "error"]) {
    setLive({ a: { blocks, status } });
    assert.throws(() => bakeInPlace(null, "a"), /翻译未完成/);
    assert.doesNotThrow(() => bakeInPlace(null, "b"));
  }
  assert.equal(closed, 0);
  setLive({});
  assert.equal(closed, 1);
  assert.doesNotThrow(() => bakeInPlace(null, "a"));
});
