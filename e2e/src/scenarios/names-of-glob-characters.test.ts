import { afterAll, describe, expect, it } from "vitest";
import { parse, stringify as toYaml } from "yaml";

import { type CheckJson, cli } from "../cli.js";
import { exports, imports, source, typescript } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// A folder may have any character in its name, and a brace, a bracket or a star
// is one that a glob reads. What a refusal says to write instead has to load in
// every key that takes a path, and to report. So has what `infer` writes.

type Outcome = { readonly refusal: string; readonly found: ReadonlyArray<string> };

const judge = (repo: Repo, manifest: Readonly<Record<string, unknown>>): Outcome => {
  repo.write("architecture.yaml", toYaml({ resolve: { scopes: [typescript.scope] }, ...manifest }));
  const { stderr, stdout } = cli(repo, ["check", "src", "--json"]);

  if (stdout === "") return { refusal: stderr, found: [] };
  const json = JSON.parse(stdout) as CheckJson;

  return { refusal: "", found: json.violations.map((one) => `${one.ruleName} ${one.file}`).sort() };
};

// The pattern a refusal says to write.
const advised = (refusal: string): string => /write "([^"]+)"/.exec(refusal)?.[1] ?? "none";

// Each folder is written as its own name, and as the class that a refusal gives.
const ESCAPED: Readonly<Record<string, string>> = {
  "src/{-$locale}": "src/[{]-$locale[}]",
  "src/{{slug.name}}": "src/[{][{]slug.name[}][}]",
  "src/[slug]": "src/[[]slug]",
};

type Case = {
  readonly key: string;
  // The manifest with the folder's glob in the key.
  readonly of: (folder: string) => Readonly<Record<string, unknown>>;
  // The files that it reports, with `@` for the folder.
  readonly reports: ReadonlyArray<string>;
};

const open = { layout: "open" };

const node = (folder: string, body: Readonly<Record<string, unknown>>) => ({
  tree: { "src/": open, [`${folder}/`]: { ...open, ...body } },
});

const probe = (content: Parameters<typeof source>[0]) => ({
  source: typescript.render(source(content)),
});

const surface = { id: "rule", message: "m", match: "Bad*", forbid: true };
const members = { id: "rule", message: "m", subject: "calls", match: "bad*" };
const outside = { id: "rule", message: "m" };

const CASES: ReadonlyArray<Case> = [
  { key: "surface", of: (at) => node(at, { surface: [surface] }), reports: ["@/a.ts"] },
  {
    key: "surface with a probe",
    of: (at) => node(at, { surface: [{ ...surface, probe: probe({ exports: ["BadProbe"] }) }] }),
    reports: ["@/a.ts"],
  },
  { key: "members", of: (at) => node(at, { members: [members] }), reports: ["@/a.ts"] },
  {
    key: "members with a probe",
    of: (at) =>
      node(at, {
        members: [
          {
            ...members,
            probe: { ...probe({ declares: [{ calls: "badProbe" }] }), name: "badProbe" },
          },
        ],
      }),
    reports: ["@/a.ts"],
  },
  {
    key: "imports.allow, beneath the key",
    of: (at) => node(at, { imports: { message: "m", allow: [`${at}/**`] } }),
    reports: ["@/a.ts"],
  },
  {
    key: "imports.deny, beneath the key",
    of: (at) =>
      node(at, {
        imports: { unrestricted: true, deny: [{ message: "m", match: "src/other/**" }] },
      }),
    reports: ["@/a.ts"],
  },
  {
    key: "imports.deny, as the target",
    of: (at) =>
      node("src/other", {
        imports: { unrestricted: true, deny: [{ message: "m", match: `${at}/**` }] },
      }),
    reports: ["src/other/b.ts"],
  },
  {
    key: "importedBy",
    of: (at) => node(at, { importedBy: { message: "m", allow: [`${at}/**`] } }),
    reports: ["src/other/b.ts"],
  },
  {
    key: "deny",
    of: (at) => ({ deny: [{ message: "m", match: `${at}/**` }], tree: { "src/": open } }),
    reports: ["src/other/b.ts"],
  },
  {
    key: "exports.module",
    of: (at) => ({
      exports: [{ name: "rule", message: "m", module: `${at}/**`, symbols: ["BadX"] }],
      tree: { "src/": open },
    }),
    reports: ["src/other/b.ts"],
  },
  {
    key: "exports.module with a probe",
    of: (at) => ({
      exports: [
        {
          name: "rule",
          message: "m",
          module: `${at}/**`,
          symbols: ["BadX"],
          probe: {
            symbol: "BadX",
            from: "src/zzprobe.ts",
            source: 'import { BadX } from "./x.js";',
          },
        },
      ],
      tree: { "src/": open },
    }),
    reports: ["src/other/b.ts"],
  },
  {
    key: "graph.reach.to",
    of: (at) => ({
      graph: { reach: [{ name: "rule", message: "m", from: "src/other/**", to: `${at}/**` }] },
      tree: { "src/": open },
    }),
    reports: ["src/other/b.ts"],
  },
  {
    key: "graph.reach.from",
    of: (at) => ({
      graph: { reach: [{ name: "rule", message: "m", from: `${at}/**`, to: "src/other/**" }] },
      tree: { "src/": open },
    }),
    reports: ["@/a.ts"],
  },
  {
    key: "requires",
    of: (at) => node(at, { requires: [{ ...outside, files: "a.ts", paths: ["a.md"] }] }),
    reports: ["@/a.ts"],
  },
];

describe.each(Object.entries(ESCAPED))("the folder %s", (folder, escaped) => {
  const other = `../${folder.slice("src/".length)}`;

  const repo = createRepo({
    files: {
      [`${folder}/a.ts`]: source({
        imports: [{ from: "../other/c.ts", names: ["c"] }],
        exports: ["BadX"],
        declares: [{ calls: "badCall" }],
      }),
      "src/other/b.ts": source({ imports: [{ from: `${other}/a.ts`, names: ["BadX"] }] }),
      "src/other/c.ts": exports("c"),
    },
  });

  afterAll(repo.dispose);

  it.each(CASES)("is ruled in $key by its escape", ({ of, reports }) => {
    const { found, refusal } = judge(repo, of(escaped));
    const files = [...new Set(found.map((one) => one.slice(one.indexOf(" ") + 1)))];

    expect(refusal).toBe("");
    expect(files).toEqual(reports.map((one) => one.replace("@", folder)).sort());
  });
});

describe.each(Object.entries(ESCAPED).filter(([folder]) => folder.includes("{")))(
  "the folder %s, written as its name",
  (folder, escaped) => {
    const repo = createRepo({ files: { [`${folder}/a.ts`]: exports("BadX") } });

    afterAll(repo.dispose);

    it.each(CASES)("is refused in $key, with the escape to paste", ({ of }) => {
      expect(advised(judge(repo, of(folder)).refusal).replace(/\/(\*\*)?$/, "")).toBe(escaped);
    });
  },
);

describe("an alias with a brace in its name", () => {
  const repo = createRepo({ files: { "src/a/x.ts": exports("BadX") } });

  afterAll(repo.dispose);

  const under = (key: string): Outcome =>
    judge(repo, {
      aliases: { "{root_dir}": "src" },
      tree: { "{root_dir}/": open, [key]: { ...open, surface: [surface] } },
    });

  it("is no capture in a key", () => {
    const { found, refusal } = under("{root_dir}/{m}/");

    expect(refusal).toBe("");
    expect(found).toHaveLength(1);
  });

  it("does not hide a brace beside it", () => {
    expect(under("{root_dir}/{m_x}/").refusal).toContain('write "src/[{]m_x[}]"');
  });
});

describe("what infer writes", () => {
  const NAMES = ["{-$locale}", "{{slug.name}}", "[slug]", "[...rest]", "a*b", "a?b", "a|b", "$id"];

  const files = Object.fromEntries(
    NAMES.flatMap((name) => [
      [`src/${name}/a.ts`, imports("../plain/p.ts", "./deep/b.ts")],
      [`src/${name}/deep/b.ts`, exports("b")],
    ]),
  );

  const repo = createRepo({ files: { ...files, "src/plain/p.ts": exports("p") } });

  afterAll(repo.dispose);

  it.each([[[]], [["--yes"]], [["--collapse"]], [["--depth", "3"]]])(
    "loads, and finds nothing, with %j",
    (flags) => {
      const inferred = cli(repo, ["infer", "src", ...flags]);
      expect(inferred.code, inferred.stderr).toBe(0);
      repo.write("architecture.yaml", inferred.stdout);
      const { code, stderr, stdout } = cli(repo, ["check", "src"]);

      expect(code, stdout + stderr).toBe(0);
    },
  );

  it("selects each folder by a node of its own", () => {
    const inferred = cli(repo, ["infer", "src"]);

    const { tree } = parse(inferred.stdout) as {
      tree: { "src/": { children: Record<string, unknown> } };
    };

    expect(Object.keys(tree["src/"].children)).toHaveLength(NAMES.length + 1);

    repo.write("architecture.yaml", inferred.stdout);

    for (const name of NAMES) {
      // What a node allows is what its files import today, so one more is refused.
      repo.write(`src/${name}/a.ts`, typescript.render(imports("../extra/e.ts")));
    }

    repo.write("src/extra/e.ts", typescript.render(exports("e")));
    const json = JSON.parse(cli(repo, ["check", "src", "--json"]).stdout) as CheckJson;
    const refused = json.violations.filter((one) => one.subject === "src/extra/e.ts");

    // A `|` parts a key, so `a|b` is written `a?b`, which takes `a*b` too.
    expect([...new Set(refused.map((one) => one.file))].sort()).toEqual(
      NAMES.map((name) => `src/${name}/a.ts`).sort(),
    );
  });
});

describe("a folder that is named as infer would name a capture", () => {
  const repo = createRepo({
    files: Object.fromEntries(
      ["{module}", "auth", "billing"].flatMap((name) => [
        [`src/modules/${name}/index.ts`, imports("./domain/d.ts")],
        [`src/modules/${name}/domain/d.ts`, exports("d")],
        [`src/modules/${name}/commands/c.ts`, exports("c")],
      ]),
    ),
  });

  afterAll(repo.dispose);

  it("is one of the folders that --yes generalizes", () => {
    const inferred = cli(repo, ["infer", "src", "--yes"]);
    expect(inferred.code, inferred.stderr).toBe(0);
    expect(inferred.stdout).toContain('"{module2}/"');

    repo.write("architecture.yaml", inferred.stdout);
    const { code, stderr, stdout } = cli(repo, ["check", "src"]);

    expect(code, stdout + stderr).toBe(0);
  });
});

describe("a surface rule", () => {
  const repo = createRepo({ files: { "src/a.ts": "export const x = 1;\nexport default x;\n" } });

  afterAll(repo.dispose);

  const under = (rule: Readonly<Record<string, unknown>>): Outcome =>
    judge(repo, {
      tree: { "src/": { ...open, surface: [{ id: "rule", message: "m", ...rule }] } },
    });

  it.each([{}, { match: "default" }])(
    "is refused where it counts two defaults, with %j",
    (rule) => {
      const { refusal } = under({ kinds: ["default"], count: { max: 1 }, ...rule });

      expect(refusal).toContain("can never report");
    },
  );

  it("asks for one default export", () => {
    const { refusal } = under({ kinds: ["default"], count: { min: 1, max: 1 } });

    expect(refusal).toBe("");
  });

  it.each(["^x\\{m}$", "^ab}?$", "^a{-b}$", "^a{}$"])("takes the lone brace of %s", (regex) => {
    expect(under({ match: "*", convention: { regex } }).refusal).toBe("");
  });

  it.each(["^{m|snake_case}$", "^{module_name}$", "^{m$"])("refuses the capture of %s", (regex) => {
    expect(under({ match: "*", convention: { regex } }).refusal).toContain("has a brace");
  });
});
