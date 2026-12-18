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
//   manifest and says what to run next"]` one test. An entry that matches no
//   test that ran fails the run (`parity-reporter.ts`), so a renamed test
//   cannot drop out of the list unnoticed.
// - A test that also runs oxlint ("… in both hosts") is eligible: its oxlint
//   half runs this checkout's TypeScript plugin, so it holds the Rust bin to
//   what the plugin reports.
//
// `GOODBONES_PARITY=all` treats every test outside `EXCLUDED` as listed, which
// is how the harness itself is proven against the TypeScript bin:
//
//   GOODBONES_BIN=packages/cli/build/esm/main.js GOODBONES_PARITY=all pnpm run e2e:rust

export type ParityEntry = ReadonlyArray<string>;

export const PARITY: ReadonlyArray<ParityEntry> = [];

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
