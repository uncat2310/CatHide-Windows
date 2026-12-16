import test from "node:test";
import assert from "node:assert/strict";
import { SNIP_KEY_DEFAULTS as defaults, SNIP_KEY_TITLES, assignSnipKey, editorShortcuts, matches, migrateMaskKey } from "../src/lib/shortcuts.ts";

const mask = SNIP_KEY_TITLES.indexOf("自动打码");
const code = (key) => key.charCodeAt(0);
const changed = (keys, index, key) => assignSnipKey(keys, index, code(key)).keys;

test("one automatic mask key drives both the editor shortcut and the screenshot toolbar", () => {
  assert.equal(SNIP_KEY_TITLES.filter(s => s.includes("打码")).length, 1);
  assert.equal(mask, 6);
  assert.equal(editorShortcuts(defaults).label("autoDetect"), "A");
  for (const key of ["M", "7"]) {
    const keys = changed(defaults, mask, key);
    assert.equal(keys[mask], code(key));
    const editor = editorShortcuts(keys);
    assert.equal(editor.label("autoDetect"), key);
    const event = new KeyboardEventStub(key);
    assert.equal(matches(event, editor.combo("autoDetect")), true);
    assert.equal(matches({ ...event, key: "Process", isComposing: true }, editor.combo("autoDetect")), true);
    assert.equal(matches({ ...event, ctrlKey: true }, editor.combo("autoDetect")), false);
    assert.equal(matches(new KeyboardEventStub("A"), editor.combo("autoDetect")), false);
    assert.deepEqual(changed(keys, mask, "A"), defaults);
  }
});

function KeyboardEventStub(key) {
  Object.assign(this, { key: key.toLowerCase(), code: (/\d/.test(key) ? "Digit" : "Key") + key, shiftKey: false, ctrlKey: false, altKey: false, metaKey: false });
}

test("swapping with OCR or translation updates both bindings and individual reset restores them", () => {
  for (const [action, letter] of [["ocrText", "O"], ["translate", "T"]]) {
    const keys = changed(defaults, mask, letter);
    const editor = editorShortcuts(keys);
    assert.equal(editor.label("autoDetect"), letter);
    assert.equal(editor.label(action), "A");
    assert.deepEqual(changed(keys, mask, "A"), defaults);
  }
});

test("direct and indirect assignments cannot steal a fixed editor key", () => {
  for (const key of ["B", "R", "E"]) assert.equal(changed(defaults, mask, key), null);
  assert.equal(changed(defaults, 4, "A"), null);
  assert.equal(changed(defaults, 5, "A"), null);
  assert.equal(String.fromCharCode(...defaults), "OTPLREAC");
});

test("upgrade prefers the overlay key and only imports a compatible unused editor override", () => {
  const custom = changed(defaults, mask, "M");
  assert.deepEqual(migrateMaskKey(defaults, { key: "m" }), custom);
  assert.deepEqual(migrateMaskKey(defaults, { key: "7" }), changed(defaults, mask, "7"));
  assert.equal(migrateMaskKey(custom, { key: "n" }), custom);
  for (const old of [undefined, {}, { key: "o" }, { key: "b" }, { key: "m", ctrl: true }, { key: "f2" }]) {
    assert.equal(migrateMaskKey(defaults, old), defaults);
  }
});

test("palette shares C, supports remapping and keeps Ctrl+C separate", () => {
  const sc = editorShortcuts(defaults);
  const copy = { ...new KeyboardEventStub("C"), ctrlKey: true };
  assert.equal(matches(copy, sc.combo("palette")), false);
  assert.equal(matches(copy, sc.combo("copyResult")), true);
  assert.equal(matches(new KeyboardEventStub("C"), sc.combo("palette")), true);
  assert.equal(editorShortcuts(changed(defaults, 7, "K")).label("palette"), "K");
  assert.equal(changed(defaults, 7, "R"), null);
});
