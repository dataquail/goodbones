import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { check, cli } from "../cli.js";
import { exports, source } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// A campaign that asks functions the repository writes: a predicate that
// answers subjects and a measure, in a module with a sibling of its own, named
// from a data manifest and written inline in a module one. Nothing here
// clears, so each campaign is read before it has a ledger: `check` fails
// naming what it counted, and `explain` says what each function answered.

const probes = {
  fires: [{ path: "src/probe.ts", source: "legacy();" }],
  ignores: [{ path: "src/probe.ts", source: "modern();" }],
};

const manifest = (repo: Repo, predicate: string): Readonly<Record<string, unknown>> => ({
  resolve: { scopes: [repo.profile.scope], unresolved: "off" },
  campaigns: {
    modernise: {
      why: "legacy() is on its way out.",
      how: "Call modern() instead.",
      scope: ["src/**"],
      objectives: {
        "no-legacy": { holdout: "match", match: { fn: predicate }, probes },
        "legacy-lines": {
          measure: { fn: "./campaigns/legacy.mjs#legacyLines" },
          direction: "down",
          probes,
        },
      },
    },
  },
  tree: { "src/": { layout: "open", children: {} } },
});

const MODULE = `
import { linesOf } from "./lib/lines.mjs";

const isLegacy = (line) => line.includes("legacy()");

export const legacyCalls = ({ text, facts, syntax }) => {
  if (syntax === null || !(facts.bindings instanceof Map)) throw new Error("no tree or facts");
  return linesOf(text).flatMap((line, at) =>
    isLegacy(line)
      ? [{ subject: \`legacy@\${at}\`, range: { start: { line: at, column: 0 }, end: { line: at, column: line.length } } }]
      : [],
  );
};

export const legacyLines = ({ text }) => linesOf(text).filter(isLegacy).length;
export const throws = () => {
  throw new TypeError("boom");
};
export const version = 3;
`;

const REFERENCE = "./campaigns/legacy.mjs#legacyCalls";

// What `check --json` says of the campaign, whichever way its functions are named.
const COUNTED = [
  {
    id: "modernise",
    count: 2,
    new: [
      { objective: "no-legacy", sector: "scope", entry: "src/a.ts#legacy@0" },
      { objective: "no-legacy", sector: "scope", entry: "src/a.ts#legacy@1" },
    ],
    objectives: [{ id: "no-legacy" }, { id: "legacy-lines", measure: { value: 2 } }],
  },
];

let repo: Repo;

beforeAll(() => {
  repo = createRepo({
    files: {
      "src/a.ts": source({ declares: [{ calls: "legacy" }, { calls: "legacy" }] }),
      "src/b.ts": exports("b"),
      "campaigns/legacy.mjs": MODULE,
      "campaigns/lib/lines.mjs": 'export const linesOf = (text) => text.split("\\n");\n',
    },
  });
  repo.writeManifest(manifest(repo, REFERENCE));
});

afterAll(() => {
  repo.dispose();
});

const refusal = (reference: string): string => {
  repo.writeManifest(manifest(repo, reference));
  const refused = cli(repo, ["check", "--json", "src"]);
  expect(refused.code).toBe(1);
  expect(refused.stdout).toBe("");

  return refused.stderr;
};

describe("fn terms", { concurrent: false }, () => {
  it("counts what a module's functions answer", () => {
    const result = check(repo, ["src"]);
    expect(result.code).toBe(1);
    expect(result.json.ok).toBe(false);
    expect(result.json).toMatchObject({ campaigns: COUNTED });

    const explained = cli(repo, ["explain", "src/a.ts", "src"]);
    expect(explained.code, explained.stderr).toBe(0);
    expect(explained.stdout).toContain(REFERENCE);
  });

  it("refuses a reference that names no function", () => {
    expect(refusal("./campaigns/legacy.mjs")).toContain("is not `module#export`");
    expect(refusal("./campaigns/legacy.mjs#gone")).toContain("not a function (absent)");
    expect(refusal("./campaigns/legacy.mjs#version")).toContain("not a function (number)");
    expect(refusal("./campaigns/gone.mjs#f")).toContain("names a module that does not load");
    expect(refusal("left-pad#pad")).toContain("names a module that does not load");
  });

  it("fails on a function that throws", () => {
    expect(refusal("./campaigns/legacy.mjs#throws")).toContain("boom");
  });

  it("asks a function a module manifest writes inline", () => {
    repo.remove("architecture.yaml");
    repo.write(
      "architecture.config.mjs",
      `import { legacyCalls } from "./campaigns/legacy.mjs";
const manifest = ${JSON.stringify(manifest(repo, REFERENCE))};
manifest.campaigns.modernise.objectives["no-legacy"].match = { fn: (input) => legacyCalls(input) };
export default manifest;
`,
    );
    const explained = cli(repo, ["explain", "src/a.ts", "src"]);
    expect(explained.code, explained.stderr).toBe(0);
    expect(explained.stdout).toContain("<manifest>#fn1");
    expect(check(repo, ["src"]).json).toMatchObject({ campaigns: COUNTED });

    const refused = cli(repo, ["migrate"]);
    expect(refused.code).toBe(1);
    expect(repo.exists("architecture.yaml")).toBe(false);
  });
});
