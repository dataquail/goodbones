#!/usr/bin/env node
// Dev-only (epic #162, Decision 1): what the TypeScript core's `formatManifestYaml` writes, for
// the Rust core's `format_manifest_yaml` differential test. It imports the built core and changes
// nothing in it.
//
//   pnpm exec nx build @goodbones/core
//   node scripts/rust-parity/dump-yaml.mjs     # rewrites crates/goodbones-core/tests/fixtures/yaml-format/cases.json
//
// The corpus is every manifest committed under the Rust core's fixtures, and a set of adversarial
// strings and numbers, each placed as a value at three depths, as a list item and as a key.

import { readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const core = await import(path.join(root, "packages/core/build/esm/index.js"));
const { parse } = await import(path.join(root, "packages/core/node_modules/yaml/dist/index.js"));

const long = (word, times) => Array.from({ length: times }, () => word).join(" ");

const STRINGS = [
  "",
  " ",
  "  leading",
  "trailing ",
  "plain",
  "src/**",
  "*.ts",
  "a: b",
  "a:b",
  "a:",
  ":a",
  "a :b",
  "http://example.com/x",
  "x #y",
  "x#y",
  "#x",
  "- x",
  "-",
  "-x",
  "?",
  "? x",
  "?x",
  "1",
  "-1",
  "+1",
  "1.5",
  ".5",
  "1.",
  "1e3",
  "1E-3",
  "0x1F",
  "0o17",
  "0b1",
  "007",
  "1_000",
  "true",
  "True",
  "TRUE",
  "false",
  "yes",
  "no",
  "on",
  "null",
  "Null",
  "NULL",
  "~",
  ".inf",
  "-.Inf",
  ".nan",
  "@scope/pkg",
  "`x`",
  "{a}",
  "[a]",
  "a,b",
  "&a",
  "*a",
  "!a",
  "|",
  ">",
  "%x",
  "'",
  '"',
  "it's",
  'say "hi"',
  `both ' and "`,
  "back\\slash",
  "tab\there",
  "\ttab",
  "é",
  "日本語",
  "\u{1F600} astral",
  "nbsp\u00a0here",
  "line\u2028sep",
  "next\u0085line",
  "bell\u0007",
  "esc\u001b",
  "del\u007f",
  "nul\u0000",
  "cr\r\nlf",
  "---",
  "...",
  "--- x",
  "a\n---\nb",
  "one\ntwo",
  "one\ntwo\n",
  "one\ntwo\n\n",
  "one\n\ntwo",
  "  indented\nnext",
  "\nleading newline",
  "\n\nleading newlines\nx",
  "trailing space \nnext",
  "next \n line",
  "x\n  ",
  "\n",
  "\n\n",
  " \n ",
  "export const a = 1;\nexport const b = 2;\n",
  "a".repeat(300),
  `${"a".repeat(120)} tail`,
  long("word", 40),
  long("colon: word", 20),
  long('quote "word"', 20),
  long("it's", 40),
  `${long("bell\u0007", 20)}`,
  `${long("x", 30)}\n${long("y", 30)}`,
  `${long("x", 30)} \n ${long("y", 30)}`,
  long("\u{1F600}", 60),
  long("日本語", 50),
  `${"b".repeat(60)}   ${"c".repeat(60)}`,
  `${"d".repeat(95)}\\n${"e".repeat(30)}`,
];

const NUMBERS = [0, -0, 1, -3, 1.5, 0.47, 0.1, 1e21, 1e-7, 123456789012, -0.5, 2 ** 53];

const cases = [];
// What JSON can carry: a -0 or an infinity does not survive the trip, and the Rust unit tests
// cover those.
const add = (name, value) => {
  const carried = JSON.parse(JSON.stringify(value));
  cases.push({ name, value: carried, yaml: core.formatManifestYaml(carried) });
};

STRINGS.forEach((text, index) => {
  add(`string ${index} at the root`, { key: text });
  add(`string ${index} deep`, { a: { b: { c: text } } });
  add(`string ${index} as an item`, { list: [text, { nested: [text] }] });
  add(`string ${index} as a key`, { [text]: "v", deep: { [text]: [1] } });
});
NUMBERS.forEach((number, index) => add(`number ${index}`, { n: number, list: [number] }));
add("a long key", { ["k".repeat(1100)]: "v" });
add("empties", { list: [], map: {}, nested: [[], {}], value: null, yes: true, no: false });
add("integer-like keys", { b: 1, 2: "two", a: 3, 1: "one" });

const walk = (dir) =>
  readdirSync(dir).flatMap((entry) => {
    const at = path.join(dir, entry);
    if (statSync(at).isDirectory()) return walk(at);
    return /\.(ya?ml|json)$/.test(entry) && !entry.startsWith("expected") ? [at] : [];
  });

const manifests = path.join(root, "crates/goodbones-core/tests/fixtures/manifests");
for (const file of walk(manifests).sort()) {
  let value;
  try {
    value = parse(readFileSync(file, "utf8"), { merge: true });
  } catch {
    continue;
  }
  if (value === null || typeof value !== "object") continue;
  add(`manifest ${path.relative(manifests, file)}`, value);
}

const out = path.join(root, "crates/goodbones-core/tests/fixtures/yaml-format/cases.json");
writeFileSync(out, `${JSON.stringify(cases, null, 2)}\n`);
console.log(`${cases.length} cases written to ${path.relative(root, out)}`);
