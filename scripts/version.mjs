// The public version uses dots. Cargo and Tauri require a SemVer string and
// Tauri maps its numeric +build field to the native fourth Windows word.
import { readFileSync, writeFileSync } from "node:fs";

const root = new URL("../", import.meta.url);
const files = [
  ["package.json", /("version":\s*")([^"]+)"/],
  ["package-lock.json", /("version":\s*")([^"]+)"/],
  ["package-lock.json", /("":\s*\{\s*"name":\s*"cathide-windows",\s*"version":\s*")([^"]+)"/],
  ["src-tauri/tauri.conf.json", /("version":\s*")([^"]+)"/],
  ["src-tauri/Cargo.toml", /(\[package\]\s+name = "cathide"\s+version = ")([^"]+)"/],
  ["src-tauri/Cargo.lock", /(\[\[package\]\]\s+name = "cathide"\s+version = ")([^"]+)"/],
];
const requested = process.argv[2]?.replace(/^v/, "");
const current = JSON.parse(readFileSync(new URL("package.json", root), "utf8")).version;
const version = requested ?? current.replace("+", ".");
const [year, month, day, revision] = version.split(".").map(Number);
const date = new Date(Date.UTC(year, month - 1, day));
if (!/^[1-9]\d{3}\.[1-9]\d?\.[1-9]\d?(?:\.[1-9]\d{0,4})?$/.test(version)
    || date.getUTCFullYear() !== year || date.getUTCMonth() !== month - 1 || date.getUTCDate() !== day
    || revision > 65535) throw new Error("Expected YYYY.M.D or YYYY.M.D.REVISION (1–65535)");
const internal = revision ? `${year}.${month}.${day}+${revision}` : version;
const changes = new Map();
for (const [name, pattern] of files) {
  const source = changes.get(name) ?? readFileSync(new URL(name, root), "utf8");
  const field = source.match(pattern);
  if (!field || (!requested && field[2] !== internal)) throw new Error(`Check version in ${name}`);
  if (field[2] !== internal) changes.set(name, source.replace(pattern, (_, prefix) => prefix + internal + '"'));
}
for (const [name, contents] of changes) writeFileSync(new URL(name, root), contents);
console.log(`CatHide v${version}`);
