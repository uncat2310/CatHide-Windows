// Prepare the offline Windows bundle at build time. Never package unverified local files.
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { deflateRawSync, inflateRawSync } from "node:zlib";

const assets = JSON.parse(readFileSync("ocr.json", "utf8"));
const cache = "ocr-assets";
mkdirSync(cache, { recursive: true });
const digest = (data) => createHash("sha256").update(data).digest("hex");
const base = "https://github.com/uncat2310/CatHide-Windows/releases/download/ocr-v1/";
for (const [name, asset, sha] of assets) {
  const packed = join(cache, name + ".deflate");
  if (existsSync(packed)) {
    try {
      if (digest(inflateRawSync(readFileSync(packed), { maxOutputLength: 32 << 20 })) === sha) continue;
    } catch { /* Rebuild an interrupted cache entry. */ }
  }
  const local = process.env.CATHIDE_OCR_DIR || join(process.env.LOCALAPPDATA || "", "com.local.cathide", "ocr");
  const file = join(local, name);
  let data = existsSync(file) ? readFileSync(file) : null;
  if (!data || digest(data) !== sha) {
    const response = await fetch(base + asset, { signal: AbortSignal.timeout(180000) });
    if (!response.ok) throw new Error(asset + " download failed, HTTP " + response.status);
    data = Buffer.from(await response.arrayBuffer());
  }
  if (digest(data) !== sha) throw new Error("Unexpected SHA-256 for " + asset);
  writeFileSync(packed, deflateRawSync(data, { level: 9 }));
}

// One rule set for WebView2 and the local screenshot worker. No runtime module loader.
if (process.env.OUT_DIR) {
  const ts = (await import("typescript")).default;
  const rules = ts.transpileModule(readFileSync("../src/lib/sensitive.ts", "utf8"), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  });
  const wrapper = "(function(exports){\n" + rules.outputText
    + "\nreturn input => JSON.stringify(exports.quickBoxes(JSON.parse(input)));\n})({})";
  writeFileSync(join(process.env.OUT_DIR, "rules.js"), wrapper);
}
