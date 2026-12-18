import { subjects } from "./lib/subjects.mjs";

const probe = (file) => file === "src/probe.ts";
let calls = 0;

// Everything the engine hands a function, as text.
export const everything = ({ file, text, facts, syntax }) => subjects([
  file,
  text.length,
  JSON.stringify(Object.keys(facts)),
  JSON.stringify(facts.specifiers),
  facts.bindings instanceof Map,
  JSON.stringify([...facts.bindings]),
  JSON.stringify(facts.memberSites),
  JSON.stringify(facts.exportSites),
  syntax === null,
]);

export const tree = ({ file, syntax }) => {
  if (probe(file)) return subjects(["probe"]);
  const found = syntax.findAll({ pattern: "$F($$$ARGS)" });
  let thrown = "nothing";
  try { syntax.findAll("x"); } catch (error) { thrown = error.message; }
  return [
    ...found.map((one) => ({ subject: JSON.stringify([one.text, [...one.captures], one.range, one.anchor, one.text.length]), range: one.range })),
    ...[[0, 0], [2, 4], [4, 12], [99, 0], [-1, 0]].map(([line, column]) => ({ subject: `at ${line}:${column} ${syntax.anchorAt({ line, column })}` })),
    { subject: thrown },
  ];
};

// Verdicts, and answers whose order and repetition the engine keeps.
export const verdict = ({ file }) => file !== "src/b.ts";
export const repeated = () => [{ subject: "z" }, { subject: "a" }, { subject: "z", range: { start: { line: 3, column: 1 }, end: { line: 3, column: 2 } } }, { subject: "é" }, { subject: "" }];
export const sorted = () => subjects([["b", "a", "Z", "é", "z", "aa", "_", "1"].sort((x, y) => x.localeCompare(y)).join(" ")]);
export const declared = ({ facts }) => facts.exportSites.map((one) => ({ subject: one.name })).concat({ subject: "probe" });
export const stateful = () => subjects([`called ${(calls += 1) > 0}`]);

// Measures: what is not a finite number of zero or more did not measure.
const by = (other) => ({ file }) => (probe(file) ? 1 : other);
export const half = by(0.5);
export const tiny = by(1e-7);
export const negative = by(-1);
export const boolean = by(true);
export const list = by([]);
export const text = by("7");
export const infinite = by(Infinity);
export const missing = by(undefined);
export const negativeZero = by(-0);
