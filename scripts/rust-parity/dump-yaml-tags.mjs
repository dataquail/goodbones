// Reads each text in the table as `readManifestFile` does (yaml's `parseDocument` with the core
// schema, merge keys on, no custom tags) and prints its problems, or the value the manifest
// decoder is handed, so the Rust engine's YAML reader can be held to them
// (crates/goodbones-core/tests/fixtures/yaml/tags.json). A Buffer, Date, Set or Map is printed as
// the decoder prints it: a Buffer by index, the rest as `{}`.
// Usage: node scripts/rust-parity/dump-yaml-tags.mjs > crates/goodbones-core/tests/fixtures/yaml/tags.json
import { createRequire } from "node:module";

const require = createRequire(new URL("../../packages/core/package.json", import.meta.url));
const { parseDocument } = require("yaml");

const TEXTS = [
  "a: !<tag:yaml.org,2002:str> x", "a: !<tag:yaml.org,2002:int> 7", "a: !<tag:yaml.org,2002:float> 1.5",
  "a: !<tag:yaml.org,2002:bool> true", "a: !<tag:yaml.org,2002:null> ''", "a: !<tag:yaml.org,2002:map> {b: 1}",
  "a: !<tag:yaml.org,2002:seq> [1]", "a: !<tag:yaml.org,2002:binary> aGk=", "!<tag:yaml.org,2002:merge> x: {b: 1}\nc: 2", "!!merge x: {b: 1}",
  "a: !!str 1", "a: !!int 7", "a: !!int x", "a: !!float 1", "a: !!float 1.5", "a: !!bool yes", "a: !!bool true",
  "a: !!null ~", "a: !!null x", "a: !!int 0x1F", "a: !!int 0o17", "a: !!float 1e3", "a: !!str", "a: !!null", "a: !!int",
  "a: !!binary aGVsbG8=", "a: !!binary '!!'", "a: !!binary", "a: !!binary aG=k", "a: !!binary -_8=",
  "a: !!timestamp 2001-12-14", "a: !!timestamp 2001-12-14t21:59:43.10-05:00", "a: !!timestamp nope", "a: !!timestamp",
  "a: !!set {x: null}", "a: !!set {x: 1}", "a: !!set {x: , y: ~}", "a: !!set {x: !!null ~}", "a: !!set", "a: !!set [1]",
  "a: !!omap [{x: 1}]", "a: !!omap [1]", "a: !!omap [{x: 1}, {x: 2}]", "a: !!omap [{x: 1, y: 2}]", "a: !!omap [{}]",
  "a: !!omap {b: 1}", "a: !!omap [{1: a}, {1.0: b}]",
  "a: !!pairs [{x: 1}]", "a: !!pairs [{x: 1}, {x: 2}]", "a: !!pairs [1, {}]", "a: !!pairs {b: 1}",
  "a: !!timestamp [1]", "a: !!binary [1]", "a: !!value x", "a: !!yaml x", "a: !custom x", "a: !<tag:example.com,2000:x> y",
  "a: !!map {b: 1}", "a: !!seq [1]", "a: !!map [1]", "a: !!seq {b: 1}", "a: !!str [1]", "a: !!str {b: 1}",
  "a: ! x", "a: ! 1", "a: !<!> x", "a: !<!> 1", "a: !<!!> x", "a: !<!x> y",
  "%TAG !e! tag:example.com,2000:\n---\na: !e!x y", "%TAG !e! tag:yaml.org,2002:\n---\na: !e!str 1",
  "<<: !!map {b: 1}", "<<: !<tag:yaml.org,2002:map> {b: 1}", "!!merge <<: {b: 1}\nc: 2",
  "a: &s !!set {x: ~}\nb: [*s, *s]", "a: &t !!timestamp 2001-01-01\nb: *t",
];

const shown = (value) => {
  if (value instanceof Uint8Array) return Object.fromEntries([...value].map((one, index) => [index, one]));
  if (value instanceof Date || value instanceof Map || value instanceof Set) return {};
  if (Array.isArray(value)) return value.map(shown);
  if (value !== null && typeof value === "object")
    return Object.fromEntries(Object.entries(value).map(([key, one]) => [key, shown(one)]));
  return value;
};

const out = [];
for (const text of TEXTS) {
  const document = parseDocument(text, { merge: true, uniqueKeys: true, customTags: [], schema: "core" });
  const problems = [...document.errors, ...document.warnings].map((problem) => {
    const [position] = problem.linePos ?? [];
    return `${String(position?.line)}:${String(position?.col)} ${problem.code}: ${problem.message.split("\n")[0]}`;
  });
  if (problems.length > 0) {
    out.push({ text, problems });
    continue;
  }
  try {
    out.push({ text, value: shown(document.toJS({ mapAsMap: false })) });
  } catch (error) {
    out.push({ text, thrown: error.message });
  }
}
process.stdout.write(`${JSON.stringify(out, null, 2)}\n`);
