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
//   test that did not run, or names a test whose predecessors were skipped.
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

// Tests that assert on prose as well as on `--json`, exit codes and files.
// Prose is not part of the parity contract (ADR 3) but should read the same,
// so a sub-issue listing one of these either makes the Rust bin print the
// same words or rewrites the assertion to `--json`, an exit code or a written
// file that keeps its intent — and removes it from here. Lines as of #164.
export const PROSE: Readonly<Record<string, ReadonlyArray<string>>> = {
  "scenarios/adoption.test.ts": [
    "adoption > init writes a starter manifest and says what to run next",
    "adoption > fails once the violation is fixed and its entry is stale, until the baseline is rewritten",
  ],
  "scenarios/campaigns.test.ts": [
    "an objective's ledger > check fails on a campaign with hits and no ledger, naming the command to run",
    "an objective's ledger > clear writes each ledger from what fires today, and check is then ok",
    "an objective's ledger > fails on a fixed holdout until it is cleared, and clear stamps lastCleared",
    "an objective's ledger > treats an edit inside the anchored declaration as the same match entry",
    "an objective's ledger > fails on unrecorded growth, and concede records it with a reason and an author",
    "an objective's ledger > fails when the ledger does not add up",
    "an objective's ledger > conformance reports progress, and a stall once staleAfter has passed",
    "an objective's ledger > fails a complete campaign declared onComplete: remove, and keeps one declared keep",
    "a campaign with sectors and phases > nudges a diff: the phase, what would move it on, and a verdict a hook reads",
  ],
  "scenarios/conformance.test.ts": [
    "conformance > holds a measure to the ceiling `limits.conformance` states, in check and not in conformance",
    "conformance > attributes an entry shared through `use` to the fragment, once, and tells slack from concentration",
    "conformance > measures against a target manifest with --against, and names it",
  ],
  "scenarios/discovery-and-options.test.ts": [
    "discovery and options > points at init when there is no manifest",
    "discovery and options > explain names the rule check reported for the file",
    "discovery and options > coverage prints the numbers check --json carries",
  ],
  "scenarios/formats.test.ts": [
    "manifest formats > refuses a repository holding two manifests, naming both",
    "manifest formats > migrates the module form to yaml that reports identically",
  ],
  "scenarios/inference.test.ts": [
    "inference > asks nothing off a terminal, and says so",
    "inference > generalizes with --yes into a manifest ARCHITECTURE_CONFIG can name, which checks clean",
    "inference > writes the exhaustive manifest, which checks clean with zero violations",
    "inference > refuses to overwrite the manifest it wrote",
  ],
  "scenarios/report-term.test.ts": ["a report term > fails to load when the command cannot run"],
  "properties/ledger-round-trip.test.ts": [
    "ledger round trip > clear then check is ok with every hit ledgered, and clear reproduces the entries",
  ],
};
