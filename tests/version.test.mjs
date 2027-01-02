import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";

test("release manifests share one numeric revision and reset the following day", (t) => {
  const root = mkdtempSync(join(tmpdir(), "cathide-version-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  for (const file of ["scripts/version.mjs", "package.json", "package-lock.json", "src-tauri/Cargo.lock",
    "src-tauri/Cargo.toml", "src-tauri/tauri.conf.json"]) {
    const path = join(root, file);
    mkdirSync(dirname(path), { recursive: true });
    const source = readFileSync(new URL("../" + file, import.meta.url), "utf8");
    writeFileSync(path, source.replace(/\r?\n/g, "\r\n"));
  }
  const run = (...args) => spawnSync(process.execPath, ["scripts/version.mjs", ...args], { cwd: root, encoding: "utf8" });
  const read = (name) => readFileSync(join(root, name), "utf8");
  for (const [tag, internal] of [["v2027.1.3", "2027.1.3"], ["2027.1.3.1", "2027.1.3+1"],
    ["2027.1.3.10", "2027.1.3+10"],
    ["2027.1.4", "2027.1.4"], ["2028.2.29.65535", "2028.2.29+65535"]]) {
    assert.equal(run(tag).status, 0);
    assert.equal(run().status, 0);
    assert.equal(JSON.parse(read("src-tauri/tauri.conf.json")).version, internal);
    assert.equal(JSON.parse(read("package-lock.json")).packages[""].version, internal);
    assert.ok(read("src-tauri/Cargo.lock").includes('name = "cathide"\r\nversion = "' + internal + '"'));
  }
  for (const bad of ["2027.2.29", "2027.01.3", "2027.1.3.0", "2027.1.3.65536", "2027.1.3.2.2"]) {
    assert.notEqual(run(bad).status, 0);
  }
  assert.equal(run().status, 0);
  writeFileSync(join(root, "src-tauri/tauri.conf.json"), '{"version":"2027.1.3"}');
  assert.notEqual(run().status, 0);
});
