// What the Rust engine's `architecture` bin must pass: the parity list of epic
// #162 (ADR 3, "The parity contract"). `pnpm run e2e:rust` builds
// `goodbones-cli` and runs this suite against it through `GOODBONES_BIN`,
// running only the tests named here; every other test is skipped, never
// marked expected-to-fail.
//
// The rules:
//
// - The list only grows. A test in it that fails is a failure, as in any run.
// - Each sub-issue that makes a test pass adds it here, in the same change.
// - An entry is a name path as vitest prints it: `["adoption"]` is the whole
//   scenario (its top-level `describe`), `["adoption", "init writes a starter
//   manifest and says what to run next"]` one test. A scenario's tests share
//   one fixture and run in order, a later test leaning on what an earlier one
//   wrote, so prefer whole scenarios: a test may be listed alone only with
//   every test declared before it in its scenario.
// - `parity-reporter.ts` fails the run on an entry that names no test (so a
//   renamed test cannot drop out unnoticed), names an excluded test, names a
//   test that did not run, or names a test whose predecessors were skipped. It
//   also fails on a test that is neither listed nor in an exclusion below, and
//   on an exclusion that names no test.
// - A test that also runs oxlint ("… in both hosts") is eligible: its oxlint
//   half runs this checkout's TypeScript plugin, so it holds the Rust bin to
//   what the plugin reports.
//
// `GOODBONES_PARITY=all` treats every test outside `EXCLUDED` as listed, which
// is how the harness itself is proven against the TypeScript bin:
//
//   GOODBONES_BIN=packages/cli/build/esm/main.js GOODBONES_PARITY=all pnpm run e2e:rust

export type ParityEntry = ReadonlyArray<string>;

export const PARITY: ReadonlyArray<ParityEntry> = [
  // #169: the bin, over fixtures with no campaigns, `fn` term or module manifest.
  ["adoption"],
  ["conformance"],
  ["discovery and options"],
  ["inference"],
  ["a Svelte component"],
  ["baseline round trip"],
  ["explain agrees with check"],
  ["inference is sound"],
  ["one edge, one finding"],
  // #172: campaigns, as `check`, `conformance` and `explain` read them.
  ["every family fires"],
  ["fingerprints are position-free"],
  // #173: JavaScript, as a manifest and as `fn` terms.
  ["manifest formats"],
  ["fn terms"],
  // #174: the verbs that write the ledgers, and the nudge.
  ["an objective's ledger"],
  ["a report term"],
  ["ledger round trip"],
  ["a campaign with sectors and phases"],
  ["a scalar objective"],
  // #228: what is kept and cannot be read, refused by both engines in the same words.
  ["a stored file that cannot be read"],
  // #233: a value flag with no value, refused by both engines in the same words.
  ["a value flag without its value"],
  // #236: a baseline that cannot be read, taken for empty by both engines and said in the same words.
  ["a baseline that cannot be read"],
  // #170: the Rust pack, which only this engine carries; the TypeScript bin skips these.
  ["a Cargo workspace"],
  ["baseline round trip (rust)"],
  ["explain agrees with check (rust)"],
  ["inference is sound (rust)"],
  ["one edge, one finding (rust)"],
  // #171: the cargo family, the one thing a manifest may say that only this engine reads.
  ["the cargo family"],
  // #213: the nudge and the history, from below the top of the git repository.
  ["a manifest in a subfolder"],
  // #244: a workspace package's link leads into the base tree, not the checkout.
  ["a workspace package linked in node_modules"],
  // #232: a base, or HEAD's tree, with no manifest has no campaigns.
  ["a base with no manifest, at the top"],
  ["a base with no manifest, in a subfolder"],
];

// The scenarios that are about a TypeScript host or the npm install rather
// than the engine, out of parity for good. Keyed by the file, relative to
// `e2e/src`, with the reason.
export const EXCLUDED: Readonly<Record<string, string>> = {
  "scenarios/plugin-parity.test.ts":
    "its subject is the oxlint plugin: loading it, refusing a probe, its per-file findings",
  "scenarios/browser.test.ts":
    "its subject is the browser host: its packed bin and the static export it writes",
  "scenarios/installed-shape.test.ts":
    "its subject is the npm install: the tarballs, the exports map, the .bin link's shebang",
  "scenarios/bare-install.test.ts":
    "its subject is the optional peers, which have no meaning where families are compiled in",
  "bench/scale.test.ts":
    "a timing table under BENCH=1, not an assertion; it names its own bin with BENCH_BIN",
};

// The scenarios in a file that does run which are not the Rust engine's to pass, by their name
// path, with the reason. A test that is neither listed nor excluded fails the run, so a new one
// is decided on when it is written.
export const EXCLUDED_TESTS: Readonly<Record<string, string>> = {
  "the cargo family's keys, to the TypeScript engine":
    "it pins that the TypeScript engine refuses the keys only the Rust engine reads (ADR 3)",
};

const escape = (text: string): string => text.replace(/[$()*+.?[\\\]^{|}]/gu, "\\$&");

// The `testNamePattern` the parity run filters by. vitest matches it against
// a test's full name, its suites' names and its own joined by " > ". `null`
// when every test outside `EXCLUDED` runs.
export const parityPattern = (entries: ReadonlyArray<ParityEntry>, all: boolean): RegExp | null => {
  if (all) return null;

  // An empty list matches nothing: every test is skipped.
  if (entries.length === 0) return /^(?!)/u;

  const alternatives = entries.map((entry) => entry.map(escape).join(" > "));

  return new RegExp(`^(?:${alternatives.join("|")})(?: > |$)`, "u");
};

// Whether a test with this full name is one an entry names.
export const entryMatches = (entry: ParityEntry, fullName: string): boolean => {
  const prefix = entry.join(" > ");

  return fullName === prefix || fullName.startsWith(`${prefix} > `);
};

// Tests that assert on prose as well as on `--json`, exit codes and files.
// Prose is not part of the parity contract (ADR 3) but should read the same,
// so a sub-issue listing one of these either makes the Rust bin print the
// same words or rewrites the assertion to `--json`, an exit code or a written
// file that keeps its intent — and removes it from here. Lines as of #164.
export const PROSE: Readonly<Record<string, ReadonlyArray<string>>> = {};
