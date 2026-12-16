import test from "node:test";
import assert from "node:assert/strict";
import { colorValue, sampleGrid } from "../src/lib/palette.ts";
import { inkRgb } from "../src/lib/model.ts";
import { sampleBounds, FULL_CROP } from "../src/lib/crop.ts";

test("exact ink channels round-trip and copy formats", () => {
  for (const rgb of [[0,0,0], [255,255,255], [92,120,178], [1,127,254]]) {
    const hex = colorValue(rgb, "HEX");
    assert.deepEqual(inkRgb(hex).map(c => Math.round(c*255)), rgb);
  }
  assert.equal(colorValue([92,120,178], "HEX"), "#5C78B2");
  assert.equal(colorValue([92,120,178], "RGB"), "rgb(92, 120, 178)");
  assert.equal(colorValue([0,255,0], "HSL"), "hsl(120, 100.0%, 50.0%)");
  assert.equal(colorValue([255,255,255], "HSL"), "hsl(0, 0.0%, 100.0%)");
  assert.deepEqual(inkRgb("#bad"), inkRgb("red"));
});

test("rotated crops read the intended half and keep thin strips nonempty", () => {
  const left = {...FULL_CROP,w:0.5};
  assert.deepEqual(sampleBounds(200,100,0,left), {x:0,y:0,right:100,bottom:100});
  assert.deepEqual(sampleBounds(200,100,1,left), {x:0,y:50,right:200,bottom:100});
  assert.deepEqual(sampleBounds(200,100,2,left), {x:100,y:0,right:200,bottom:100});
  assert.deepEqual(sampleBounds(200,100,3,left), {x:0,y:0,right:200,bottom:50});
  assert.deepEqual(sampleBounds(1,15000,0,left), {x:0,y:0,right:1,bottom:15000});
});

test("sampling avoids locking onto a single stripe and stays bounded", () => {
  for (const size of [512, 768, 1024, 2048, 4096]) {
    for (const n of sampleGrid(size, size)) {
      for (const stripe of [1, 2, 4, 8]) {
        let hits = 0;
        for (let i=0; i<n; i++) hits += Math.floor((i+0.5)*size/n/stripe) % 2;
        assert.ok(Math.abs(hits/n - 0.5) < 0.01);
      }
    }
  }
  for (const [w,h] of [[1,1],[1,128000],[128000,1],[80,451],[3840,2160],[321,60000]]) {
    const [x,y] = sampleGrid(w,h);
    assert.ok(x>0 && y>0 && x<=w && y<=h && x*y<=65536);
    if (w*h <= 65536) assert.deepEqual([x,y],[w,h]);
  }
});
