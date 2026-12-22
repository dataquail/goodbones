import * as path from "node:path";
import { fileURLToPath } from "node:url";

import { astGrepMatcher } from "@goodbones/ast-grep";
import {
  type CampaignPolicy,
  type CampaignRule,
  CAMPAIGNS_EXTENSION_ID,
  clearedMeasure,
  clearedSector,
  compileCampaignRules,
  EMPTY_LEDGER,
  EMPTY_MEASURE_LEDGER,
  EMPTY_SECTOR_RECORD,
  type Ledger,
  ledgerKeyOf,
  matchKeyOf,
  type MeasureLedger,
  NO_REPORTS,
  reachedRecord,
  type SectorRecord,
} from "@goodbones/campaigns";
import {
  makeBaseSidesClientFake,
  makeGitClientFake,
  makeMeasureCommandsClientFake,
  makeObjectiveLedgersRepositoryFake,
  makePlansRepositoryFake,
  makeSectorRecordsRepositoryFake,
  makeWorkspaceClientFake,
} from "@goodbones/campaigns/testing";
import {
  EMPTY_BASELINE,
  EMPTY_GRAPH_RULES,
  EMPTY_STRUCTURE,
  type LoadedPolicy,
  makeBaselineFilter,
} from "@goodbones/core";
import {
  makeFactExtractorFake,
  makeFileSystemFake,
  makeModuleResolverFake,
} from "@goodbones/core/testing";
import * as Result from "effect/Result";
import { RuleTester } from "oxlint/plugins-dev";
import { describe, it } from "vitest";

import { makeCampaignsRule } from "./campaigns/rule.js";

RuleTester.describe = describe;

RuleTester.it = it;

// The plugin sees one file, so a sector's phase comes from the ledgers: an
// objective named by a later phase is not reported while the sector's
// current phase still has residue, a holdout the ledger carries relative
// to the sector's root is silent, and a window the record says the sector
// has passed stays shut.

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");

const rules: ReadonlyArray<CampaignRule> = [
  {
    name: "campaign/ladder",
    id: "ladder",
    scope: "^phased/",
    extensions: [],
    perimeter: { kind: "glob", glob: "^phased/[^/]+/" },
    phases: [
      { id: "a", objectives: ["no-io"], attested: false, concessions: [], hash: "a" },
      { id: "b", objectives: ["no-knex"], attested: false, concessions: [], hash: "b" },
      { id: "c", objectives: ["no-flag"], attested: false, concessions: [], hash: "c" },
    ],
    objectives: [
      {
        name: "campaign/ladder/no-io",
        id: "no-io",
        campaign: "ladder",
        message: "No I/O.",
        holdout: "match",
        match: { syntax: { rule: { pattern: "readFileSync($$$)" } } },
        probes: { fires: [], ignores: [] },
      },
      {
        name: "campaign/ladder/no-knex",
        id: "no-knex",
        campaign: "ladder",
        message: "Behind the port.",
        holdout: "match",
        match: { syntax: { rule: { pattern: "knex($$$)" } } },
        probes: { fires: [], ignores: [] },
      },
      {
        name: "campaign/ladder/no-flag",
        id: "no-flag",
        campaign: "ladder",
        message: "Drop the flag.",
        holdout: "file",
        match: { content: { regex: "dualWrite" } },
        until: "c",
        probes: { fires: [], ignores: [] },
      },
    ],
    onComplete: "keep",
  },
  // A scalar holds the first phase until its number reaches the target.
  {
    name: "campaign/shrink",
    id: "shrink",
    scope: "^scalar/",
    extensions: [],
    perimeter: { kind: "glob", glob: "^scalar/[^/]+/" },
    phases: [
      { id: "small", objectives: ["lines"], attested: false, concessions: [], hash: "s" },
      { id: "ported", objectives: ["no-knex"], attested: false, concessions: [], hash: "p" },
    ],
    objectives: [
      {
        name: "campaign/shrink/lines",
        id: "lines",
        campaign: "shrink",
        message: "Shrink it.",
        measure: { lines: true },
        direction: "down",
        tolerance: 0,
        target: 1,
        probes: { fires: [], ignores: [] },
      },
      {
        name: "campaign/shrink/no-knex",
        id: "no-knex",
        campaign: "shrink",
        message: "Behind the port.",
        holdout: "match",
        match: { syntax: { rule: { pattern: "knex($$$)" } } },
        probes: { fires: [], ignores: [] },
      },
    ],
    onComplete: "keep",
  },
  // A prerequisite: read over the shared files, and named by the first phase,
  // where it holds every sector until the shared files meet it.
  {
    name: "campaign/shared",
    id: "shared",
    scope: "^shared/",
    extensions: [],
    shared: "^shared/platform/",
    perimeter: { kind: "glob", glob: "^shared/[^/]+/" },
    phases: [
      { id: "ready", objectives: ["no-stub"], attested: false, concessions: [], hash: "r" },
      { id: "ported", objectives: ["no-knex"], attested: false, concessions: [], hash: "p" },
    ],
    objectives: [
      {
        name: "campaign/shared/no-stub",
        id: "no-stub",
        campaign: "shared",
        message: "Build the guard.",
        holdout: "match",
        match: { syntax: { rule: { pattern: "stub($$$)" } } },
        over: "shared",
        probes: { fires: [], ignores: [] },
      },
      {
        name: "campaign/shared/no-knex",
        id: "no-knex",
        campaign: "shared",
        message: "Behind the port.",
        holdout: "match",
        match: { syntax: { rule: { pattern: "knex($$$)" } } },
        probes: { fires: [], ignores: [] },
      },
    ],
    onComplete: "keep",
  },
];

const compiled = compileCampaignRules(rules);

if (Result.isFailure(compiled)) throw compiled.failure;

const policyWith = (
  ledgers: ReadonlyMap<string, Ledger>,
  records: ReadonlyMap<string, SectorRecord> = new Map(),
  measureLedgers: ReadonlyMap<string, MeasureLedger> = new Map(),
): LoadedPolicy => ({
  repoRoot,
  config: { resolve: { scopes: [{ files: "", language: "typescript" }] }, tree: {} },
  importRules: [],
  exportRules: [],
  memberRules: [],
  surfaceRules: [],
  graph: EMPTY_GRAPH_RULES,
  adoption: { unrestricted: [], partial: [] },
  structure: EMPTY_STRUCTURE,
  extensions: new Map<string, unknown>([
    [
      CAMPAIGNS_EXTENSION_ID,
      {
        campaignRules: compiled.success,
        ledgers,
        measureLedgers,
        legacyLedgers: new Map(),
        sectorRecords: records,
        plans: new Map(),
        ledgerDir: ".architecture-campaigns",
        repositories: {
          ledgers: makeObjectiveLedgersRepositoryFake(),
          sectorRecords: makeSectorRecordsRepositoryFake(),
          plans: makePlansRepositoryFake(),
        },
        readersAt: () => ({
          ledgers: makeObjectiveLedgersRepositoryFake(),
          sectorRecords: makeSectorRecordsRepositoryFake(),
        }),
        clients: {
          git: makeGitClientFake(),
          baseSides: makeBaseSidesClientFake(),
          commands: makeMeasureCommandsClientFake(),
          workspace: makeWorkspaceClientFake(),
        },
        functions: new Map(),
        reports: NO_REPORTS,
      } satisfies CampaignPolicy,
    ],
  ]),
  routeFor: () => undefined,
  now: 0,
  syntax: astGrepMatcher(),
  fileSystem: makeFileSystemFake([]),
  languages: [],
  extractor: makeFactExtractorFake({}),
  resolver: makeModuleResolverFake({}),
  ignoreUnresolved: [],
  notices: [],
  warnings: [],
  baseline: makeBaselineFilter(EMPTY_BASELINE),
});

const filename = path.join(repoRoot, "phased/billing/service.ts");
const CODE = "export function f() { readFileSync('x'); return knex('y'); }\n";

const ledger = (
  objective: string,
  sector: string,
  holdouts: ReadonlyArray<string>,
): [string, Ledger] => [
  ledgerKeyOf("ladder", objective),
  clearedSector(EMPTY_LEDGER("ladder", objective, 0), sector, holdouts, "match", 0, "inside"),
];

// The sector's record, as `clear` writes it, placed at a phase.
const [ladder] = compiled.success;

if (ladder === undefined) throw new Error("no campaign");

const placed = (phase: number): ReadonlyMap<string, SectorRecord> =>
  new Map([
    [
      ledgerKeyOf("ladder", "phased/billing"),
      reachedRecord(EMPTY_SECTOR_RECORD("ladder", "phased/billing", 0), ladder, phase, 0),
    ],
  ]);

// No `clear` has placed the sector: it stands at the first phase, and that
// phase's hit is unrecorded; the second phase's is not in window.
new RuleTester({ cwd: repoRoot }).run(
  "phases: a sector at its first phase reports that phase's objective only",
  makeCampaignsRule(policyWith(new Map())),
  {
    valid: [],
    invalid: [{ code: CODE, filename, errors: [{ message: "[campaign/ladder/no-io] No I/O." }] }],
  },
);

// With the I/O holdout ledgered under the sector's root-relative key, the
// sector still stands at `a` (a holdout remains), and is silent.
new RuleTester({ cwd: repoRoot }).run(
  "phases: a ledgered holdout is silent, and holds the sector at its phase",
  makeCampaignsRule(
    policyWith(new Map([ledger("no-io", "phased/billing", ["service.ts#f#00000000"])]), placed(0)),
  ),
  {
    valid: [{ code: CODE, filename }],
    invalid: [],
  },
);

// A rename of the declaration around a match moves its anchor and keeps its
// text: the plugin pairs it by file and hash, as `check` does, so a holdout
// the ledger carries under the old name is still silent. Other text under
// the new name is a new hit.
new RuleTester({ cwd: repoRoot }).run(
  "phases: a holdout whose declaration was renamed is still the ledger's",
  makeCampaignsRule(
    policyWith(
      new Map([
        ledger("no-io", "phased/billing", [`service.ts#${matchKeyOf("g", "readFileSync('x')")}`]),
      ]),
      placed(0),
    ),
  ),
  {
    valid: [{ code: CODE, filename }],
    invalid: [
      {
        code: "export function f() { readFileSync('z'); }\n",
        filename,
        errors: [{ message: "[campaign/ladder/no-io] No I/O." }],
      },
    ],
  },
);

// With `no-io` cleared for the sector, it stands at `b`: the knex call is
// the unrecorded hit now, and the flag objective — named by `c` — is not.
new RuleTester({ cwd: repoRoot }).run(
  "phases: a sector past its first phase is held to the next one",
  makeCampaignsRule(policyWith(new Map([ledger("no-io", "phased/billing", [])]), placed(1))),
  {
    valid: [],
    invalid: [
      {
        code: "export function f() { return knex('y'); }\nconst flag = dualWrite;\n",
        filename,
        errors: [{ message: "[campaign/ladder/no-knex] Behind the port." }],
      },
    ],
  },
);

// A file outside the perimeter's globs is legacy, held to the first phase.
new RuleTester({ cwd: repoRoot }).run(
  "phases: the legacy stands at the first phase",
  makeCampaignsRule(policyWith(new Map())),
  {
    valid: [
      { code: "export const x = knex('y');", filename: path.join(repoRoot, "phased/stray.ts") },
    ],
    invalid: [
      {
        code: "export const x = readFileSync('y');",
        filename: path.join(repoRoot, "phased/stray.ts"),
        errors: [{ message: "[campaign/ladder/no-io] No I/O." }],
      },
    ],
  },
);

// The record says the sector reached `c`: the flag's window is shut for it
// even though a plan edit sent it back to `a`.
new RuleTester({ cwd: repoRoot }).run(
  "phases: a passed window never reopens",
  makeCampaignsRule(
    policyWith(
      new Map([ledger("no-io", "phased/billing", []), ledger("no-knex", "phased/billing", [])]),
      placed(2),
    ),
  ),
  {
    valid: [{ code: "const flag = dualWrite;\n", filename }],
    invalid: [],
  },
);

// A scalar's record places the sector: the plugin cannot sum the sector's
// lines, so it reads the value `clear` recorded and its distance to target.
const shrink = compiled.success[1];

if (shrink === undefined) throw new Error("no campaign");

const scalarFile = path.join(repoRoot, "scalar/billing/service.ts");

const recordedAt = (value: number): ReadonlyMap<string, MeasureLedger> =>
  new Map([
    [
      ledgerKeyOf("shrink", "lines"),
      clearedMeasure(
        EMPTY_MEASURE_LEDGER("shrink", "lines", "down", 0),
        "scalar/billing",
        value,
        0,
        0,
        "inside",
      ),
    ],
  ]);

const shrinkPlaced = (phase: number): ReadonlyMap<string, SectorRecord> =>
  new Map([
    [
      ledgerKeyOf("shrink", "scalar/billing"),
      reachedRecord(EMPTY_SECTOR_RECORD("shrink", "scalar/billing", 0), shrink, phase, 0),
    ],
  ]);

new RuleTester({ cwd: repoRoot }).run(
  "phases: a scalar short of its target holds the sector at its phase",
  makeCampaignsRule(policyWith(new Map(), shrinkPlaced(0), recordedAt(40))),
  {
    valid: [{ code: "export const x = knex('y');", filename: scalarFile }],
    invalid: [],
  },
);

new RuleTester({ cwd: repoRoot }).run(
  "phases: a scalar recorded at its target lets the sector on to the next phase",
  makeCampaignsRule(policyWith(new Map(), shrinkPlaced(0), recordedAt(1))),
  {
    valid: [],
    invalid: [
      {
        code: "export const x = knex('y');",
        filename: scalarFile,
        errors: [{ message: "[campaign/shrink/no-knex] Behind the port." }],
      },
    ],
  },
);

// A prerequisite is the shared files' to meet. The plugin places a sector by
// what the shared files' ledger carries for it, reports it on the shared files'
// own files, and never on a sector's.
const shared = compiled.success[2];

if (shared === undefined) throw new Error("no campaign");

const sharedFile = path.join(repoRoot, "shared/billing/service.ts");
const platformFile = path.join(repoRoot, "shared/platform/guard.ts");
const SHARED_CODE = "export function f() { stub('guard'); return knex('y'); }\n";

const stubLedger = (holdouts: ReadonlyArray<string>): ReadonlyMap<string, Ledger> =>
  new Map([
    [
      ledgerKeyOf("shared", "no-stub"),
      clearedSector(EMPTY_LEDGER("shared", "no-stub", 0), "shared", holdouts, "match", 0, "inside"),
    ],
  ]);

const sharedPlaced: ReadonlyMap<string, SectorRecord> = new Map([
  [
    ledgerKeyOf("shared", "shared/billing"),
    reachedRecord(EMPTY_SECTOR_RECORD("shared", "shared/billing", 0), shared, 0, 0),
  ],
]);

new RuleTester({ cwd: repoRoot }).run(
  "shared: an unmet prerequisite holds the sector, and is not reported on its files",
  makeCampaignsRule(policyWith(stubLedger(["shared/platform/guard.ts#f#00000000"]), sharedPlaced)),
  {
    // The stub call in a sector's file is not the shared files'; the knex call
    // belongs to the next phase, which the sector has not reached.
    valid: [{ code: SHARED_CODE, filename: sharedFile }],
    invalid: [],
  },
);

new RuleTester({ cwd: repoRoot }).run(
  "shared: a prerequisite the shared files have met lets every sector on",
  makeCampaignsRule(policyWith(stubLedger([]), sharedPlaced)),
  {
    valid: [],
    invalid: [
      {
        code: SHARED_CODE,
        filename: sharedFile,
        errors: [{ message: "[campaign/shared/no-knex] Behind the port." }],
      },
    ],
  },
);

new RuleTester({ cwd: repoRoot }).run(
  "shared: its own files answer to what is read over it, and to nothing else",
  makeCampaignsRule(policyWith(stubLedger([]))),
  {
    // No sector's objective counts on the shared files.
    valid: [{ code: "export const x = knex('y');", filename: platformFile }],
    invalid: [
      {
        code: SHARED_CODE,
        filename: platformFile,
        errors: [{ message: "[campaign/shared/no-stub] Build the guard." }],
      },
    ],
  },
);
