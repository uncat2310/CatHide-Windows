import assert from "node:assert/strict";
import test from "node:test";
import { acquireBitmap } from "../src/lib/bitmap.ts";

function trackDecodes(t) {
  const original = globalThis.createImageBitmap;
  const images = [];
  globalThis.createImageBitmap = async (source, options) => {
    assert.equal(options.imageOrientation, "from-image");
    const bitmap = { source, closed: 0, close() { this.closed++; } };
    images.push(bitmap);
    return bitmap;
  };
  t.after(() => {
    if (original) globalThis.createImageBitmap = original;
    else delete globalThis.createImageBitmap;
    assert.ok(images.every(image => image.closed === 1), "every decode must be closed exactly once");
  });
  return images;
}

test("thumbnail, overview, live strip and export share one decode", async t => {
  const images = trackDecodes(t);
  const file = new Blob(["long"]);
  const thumbnail = await acquireBitmap(file);
  thumbnail.release(true);
  const overview = await acquireBitmap(file);
  overview.release(true);
  const [preview, output] = await Promise.all([acquireBitmap(file), acquireBitmap(file)]);
  assert.equal(images.length, 1);
  preview.release();
  preview.release();
  assert.equal(output.bitmap.closed, 0, "closing the editor must not interrupt export");
  output.release();
  assert.equal(images[0].closed, 1);
});

test("switching pages retires a pending handoff, an abandoned handoff expires", async t => {
  trackDecodes(t);
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const first = await acquireBitmap(new Blob(["page"]));
  first.release(true);
  const second = await acquireBitmap(new Blob(["page"]));
  assert.equal(first.bitmap.closed, 1);
  second.release(true);
  t.mock.timers.tick(1000);
  assert.equal(second.bitmap.closed, 1);
});

test("a decode shared by two consumers is retriable after failure", async t => {
  const images = trackDecodes(t);
  const decode = globalThis.createImageBitmap;
  let failed = 0;
  globalThis.createImageBitmap = async () => { failed++; throw Error("decode failed"); };
  const source = new Blob(["retry"]);
  const result = await Promise.allSettled([acquireBitmap(source), acquireBitmap(source)]);
  assert.deepEqual(result.map(r => r.status), ["rejected", "rejected"]);
  assert.equal(failed, 1);
  globalThis.createImageBitmap = decode;
  const retry = await acquireBitmap(source);
  retry.release();
  assert.equal(images.length, 1);
});
