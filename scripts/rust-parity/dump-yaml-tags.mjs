// Reads each text in the table as `readManifestFile` does (yaml's `parseDocument` with the core
// schema, merge keys on, no custom tags) and prints its problems, or the value the manifest
// decoder is handed, so the Rust engine's YAML reader can be held to them
// (crates/goodbones-core/tests/fixtures/yaml/tags.json). A Buffer, Date, Set or Map is printed as
// the decoder prints it: a Buffer by index, the rest as `{}`.
// Usage: node scripts/rust-parity/dump-yaml-tags.mjs > crates/goodbones-core/tests/fixtures/yaml/tags.json
// A `!!timestamp` key is stringified by `Date.prototype.toString`, in the process's time zone;
// the Rust engine reads it as UTC, so the table is dumped in UTC.
process.env.TZ = "UTC";
// yaml warns once per object key it stringifies; the table records the key itself.
process.removeAllListeners("warning");

import { createRequire } from "node:module";

const require = createRequire(new URL("../../packages/core/package.json", import.meta.url));
const { parseDocument } = require("yaml");

const TEXTS = [
  "a: !<tag:yaml.org,2002:str> x",
  "a: !<tag:yaml.org,2002:int> 7",
  "a: !<tag:yaml.org,2002:float> 1.5",
  "a: !<tag:yaml.org,2002:bool> true",
  "a: !<tag:yaml.org,2002:null> ''",
  "a: !<tag:yaml.org,2002:map> {b: 1}",
  "a: !<tag:yaml.org,2002:seq> [1]",
  "a: !<tag:yaml.org,2002:binary> aGk=",
  "!<tag:yaml.org,2002:merge> x: {b: 1}\nc: 2",
  "!!merge x: {b: 1}",
  "a: !!str 1",
  "a: !!int 7",
  "a: !!int x",
  "a: !!float 1",
  "a: !!float 1.5",
  "a: !!bool yes",
  "a: !!bool true",
  "a: !!null ~",
  "a: !!null x",
  "a: !!int 0x1F",
  "a: !!int 0o17",
  "a: !!float 1e3",
  "a: !!str",
  "a: !!null",
  "a: !!int",
  "a: !!binary aGVsbG8=",
  "a: !!binary '!!'",
  "a: !!binary",
  "a: !!binary aG=k",
  "a: !!binary -_8=",
  "a: !!timestamp 2001-12-14",
  "a: !!timestamp 2001-12-14t21:59:43.10-05:00",
  "a: !!timestamp nope",
  "a: !!timestamp",
  "a: !!set {x: null}",
  "a: !!set {x: 1}",
  "a: !!set {x: , y: ~}",
  "a: !!set {x: !!null ~}",
  "a: !!set",
  "a: !!set [1]",
  "a: !!omap [{x: 1}]",
  "a: !!omap [1]",
  "a: !!omap [{x: 1}, {x: 2}]",
  "a: !!omap [{x: 1, y: 2}]",
  "a: !!omap [{}]",
  "a: !!omap {b: 1}",
  "a: !!omap [{1: a}, {1.0: b}]",
  "a: !!pairs [{x: 1}]",
  "a: !!pairs [{x: 1}, {x: 2}]",
  "a: !!pairs [1, {}]",
  "a: !!pairs {b: 1}",
  "a: !!timestamp [1]",
  "a: !!binary [1]",
  "a: !!value x",
  "a: !!yaml x",
  "a: !custom x",
  "a: !<tag:example.com,2000:x> y",
  "a: !!map {b: 1}",
  "a: !!seq [1]",
  "a: !!map [1]",
  "a: !!seq {b: 1}",
  "a: !!str [1]",
  "a: !!str {b: 1}",
  "a: ! x",
  "a: ! 1",
  "a: !<!> x",
  "a: !<!> 1",
  "a: !<!!> x",
  "a: !<!x> y",
  "%TAG !e! tag:example.com,2000:\n---\na: !e!x y",
  "%TAG !e! tag:yaml.org,2002:\n---\na: !e!str 1",
  "<<: !!map {b: 1}",
  "<<: !<tag:yaml.org,2002:map> {b: 1}",
  "!!merge <<: {b: 1}\nc: 2",
  "a: &s !!set {x: ~}\nb: [*s, *s]",
  "a: &t !!timestamp 2001-01-01\nb: *t",
  // Keys: an object key stringified as yaml does, an alias key counted, an anchored key registered.
  "? !!binary aGk=\n: 1",
  "? !!binary /w==\n: 1",
  "? !!binary 4pyT\n: 1",
  "x: &b !!binary aGk=\n*b : 1",
  "x: &d !!timestamp 2001-01-01\n*d : 1",
  "x: &k [1, 2]\n*k : 2",
  "x: &k {a: 1}\n*k : 2",
  "x: &k s\n*k : 2",
  "? !!timestamp 2001-12-14t21:59:43.10-05:00\n: 1",
  "? !!timestamp 0099-01-31\n: 1",
  "? !!timestamp 2001-13-45 25:61:61.5\n: 1",
  "? !!timestamp 2001-1-1 1:2:3 +5\n: 1",
  "? !!timestamp 2001-01-01 00:00:00 -03:30\n: 1",
  "? !!timestamp 0001-01-01\n: 1",
  "? !!timestamp 2001-01-01 00:00:00.123456\n: 1",
  "? !!timestamp 1969-12-31 23:59:59\n: 1",
  "? !!timestamp 2000-02-29\n: 1",
  "? !!timestamp 9999-99-99\n: 1",
  "k: &k z\n*k : 1\nz: 2",
  "&k a: 1\n*k : 2",
  "? .nan\n: 1\n? .nan\n: 2",
  "a: 1\n? *x\n: 2",
  "k: &k s\n" + Array.from({ length: 101 }, (_, index) => `m${index}: {*k : 1}`).join("\n"),
  "k: &k s\n" + Array.from({ length: 98 }, (_, index) => `m${index}: {*k : 1}`).join("\n"),
  "m: {&k s: 1}\n" + Array.from({ length: 100 }, (_, index) => `n${index}: *k`).join("\n"),
  // A merge tag on a collection, and `!<!>` only as a tag, never as text.
  "a: !!merge [1]",
  "a: !!merge {b: 1}",
  'a: ! "!<!>"',
  'a: &x ! "!<!>"',
  "a: &x !<!> y",
  "a: !<!> &x y",
  // An ordered map repeating a key through an alias.
  "k: &k z\na: !!omap [*k : 1, *k : 2]",
  "k: &k z\na: !!omap [z: 1, *k : 2]",
  "k: &k [1]\na: !!omap [*k : 1, *k : 2]",
  "k: &k [1]\na: !!omap [[1]: 1, *k : 2]",
  // A parse failure after a listed problem.
  "a: 1\na: 2\nb: *x",
  "a: !nope 1\nb: *x",
  "b: *x\na: 1\na: 2",
];

const shown = (value) => {
  if (value instanceof Uint8Array)
    return Object.fromEntries([...value].map((one, index) => [index, one]));
  if (value instanceof Date || value instanceof Map || value instanceof Set) return {};
  if (Array.isArray(value)) return value.map(shown);
  if (value !== null && typeof value === "object")
    return Object.fromEntries(Object.entries(value).map(([key, one]) => [key, shown(one)]));
  return value;
};

const out = [];
for (const text of TEXTS) {
  const document = parseDocument(text, {
    merge: true,
    uniqueKeys: true,
    customTags: [],
    schema: "core",
  });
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
