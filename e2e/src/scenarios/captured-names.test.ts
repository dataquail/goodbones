import { afterAll, describe, expect, it } from "vitest";
import { stringify as toYaml } from "yaml";

import { type CheckJson, cli } from "../cli.js";
import { type FileContent, type Profile, rust, source, typescript } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// What the captures of a path say inside a rule: a name built from one, in a
// case or through a table, and which files an `except` leaves out. `check` and
// `goodbones test` are asked the same and have to agree.

type Verdict = {
  readonly allowed?: ReadonlyArray<string>;
  readonly refused?: ReadonlyArray<string>;
};

const check = (repo: Repo, ...roots: ReadonlyArray<string>): CheckJson => {
  const { stderr, stdout } = cli(repo, ["check", ...roots, "--json"]);

  return JSON.parse(stdout === "" ? `{"refused":${JSON.stringify(stderr)}}` : stdout) as CheckJson;
};

const reported = (json: CheckJson): ReadonlyArray<string> =>
  json.violations.map((one) => `${one.ruleName} ${one.file} ${one.subject ?? ""}`.trim()).sort();

const holds = (repo: Repo, plants: ReadonlyArray<Record<string, unknown>>): void => {
  repo.write("architecture.test.yaml", toYaml({ plants }));
  const { code, stdout } = cli(repo, ["test", "--json"]);
  const read = JSON.parse(stdout) as { expectations: ReadonlyArray<{ holds: boolean }> };

  expect(read.expectations.filter((one) => !one.holds)).toEqual([]);
  expect(read.expectations.length).toBeGreaterThan(0);
  expect(code).toBe(0);
};

describe.each([typescript, rust])("captured names under a $language scope", (profile: Profile) => {
  const at = (file: string): string => `${file}${profile.extension}`;

  const text = (content: FileContent): string =>
    typeof content === "string" ? content : profile.render(content);

  describe("a name built from a capture", () => {
    const manifest = {
      resolve: { scopes: [profile.scope] },
      filters: { owner: { role: "platform" } },
      tree: {
        "src/{module}/": {
          layout: "open",
          surface: [
            {
              id: "root",
              message: "The module's root.",
              match: "*Root",
              allow: "{module|pascal}Root",
            },
            {
              id: "grant",
              message: "A grant is its module's.",
              match: "*_grant",
              convention: { regex: "^{module|owner}(_[a-z]+)?_grant$" },
              probe: { source: text(source({ exports: ["zz_grant"] })) },
            },
          ],
          members: [
            { id: "reset", message: "Not here.", subject: "calls", match: "{module|camel}Reset" },
            {
              id: "port",
              message: "A port finds its own.",
              subject: "members",
              in: "{module|pascal}Port",
              match: "find*",
              allow: "find_{module}",
            },
          ],
        },
      },
    };

    const good = source({
      exports: ["TodoItemRoot", "todo_item_grant", "todo_item_peer_grant"],
      declares: [
        { type: "TodoItemPort", members: ["find_todo_item"] },
        { type: "OtherPort", members: ["find_other"] },
        { calls: "roleReset" },
      ],
    });

    const bad = source({
      exports: ["RoleRoot", "todoItemRoot", "role_grant"],
      declares: [{ type: "TodoItemPort", members: ["find_other"] }, { calls: "todoItemReset" }],
    });

    const table = source({ exports: ["platform_grant", "RoleRoot"] });

    const repo = createRepo({
      profile,
      files: {
        [at("src/todo_item/good")]: good,
        [at("src/todo_item/bad")]: bad,
        [at("src/role/table")]: table,
      },
      manifest,
    });

    afterAll(repo.dispose);

    it("is judged by check", () => {
      const file = at("src/todo_item/bad");

      expect(reported(check(repo, "src"))).toEqual([
        `grant ${file} role_grant`,
        `port ${file} find_other`,
        `reset ${file} todoItemReset`,
        `root ${file} RoleRoot`,
        `root ${file} todoItemRoot`,
      ]);
    });

    it("is judged by test alike", () => {
      const plant = (name: string, file: string, content: FileContent, verdict: Verdict) => ({
        name,
        plant: [{ write: at(file), text: text(content) }],
        ...verdict,
      });

      holds(repo, [
        plant("its own names", "src/todo_item/new", good, { allowed: ["root", "grant", "port"] }),
        plant("a name of another", "src/todo_item/new", bad, {
          refused: ["root", "grant", "port", "reset"],
        }),
        plant("the same names in another module", "src/role/new", good, {
          refused: ["root", "grant", "reset"],
        }),
        plant("a name by the table", "src/role/new", table, { allowed: ["root", "grant"] }),
      ]);
    });

    it("names its rules in explain", () => {
      const { code, stdout } = cli(repo, ["explain", at("src/todo_item/good"), "src"]);

      expect(code).toBe(0);

      for (const id of ["root", "grant", "reset", "port"]) expect(stdout).toContain(id);
    });
  });

  // One meaning, whichever family states it and however the folder is written.
  describe.each(["src/gen", "src/gen/", "src/gen/**", "@/gen/**"])("except: %s", (except) => {
    const target = at("lib/target");

    const breaking = (file: string) =>
      source({
        imports: [{ from: profile.specifier(file, target), names: ["thing"] }],
        exports: ["bad"],
      });

    const files = [at("src/gen/a"), at("src/gen/deep/b"), at("src/generated")];
    const rules = ["everywhere", "here", "symbol", "names", "owes"];

    const repo = createRepo({
      profile,
      files: {
        [target]: source({ exports: ["thing"] }),
        ...Object.fromEntries(files.map((file) => [file, breaking(file)])),
      },
      manifest: {
        aliases: { "@": "src" },
        resolve: { scopes: [profile.scope] },
        deny: [{ id: "everywhere", message: "m", match: "lib/**", except }],
        exports: [{ name: "symbol", message: "m", module: "lib/**", symbols: ["thing"], except }],
        tree: {
          "src/": {
            layout: "open",
            imports: {
              message: "m",
              unrestricted: true,
              deny: [{ id: "here", message: "m", match: "lib/**", except }],
            },
            surface: [{ id: "names", message: "m", match: "bad", except }],
            requires: [{ id: "owes", message: "m", except, paths: ["{dir}/{base}.md"] }],
          },
        },
      },
    });

    afterAll(repo.dispose);

    it("leaves out the folder, and not a file whose name begins as it", () => {
      const json = check(repo, "src", "lib");
      const broken = json.violations.map((one) => `${one.ruleName} ${one.file}`).sort();

      expect(broken).toEqual(rules.map((rule) => `${rule} ${at("src/generated")}`).sort());
    });

    it("is judged by test alike", () => {
      const plant = (file: string) => [{ write: at(file), text: text(breaking(at(file))) }];

      holds(repo, [
        { name: "beneath", plant: plant("src/gen/new"), allowed: rules },
        { name: "beside", plant: plant("src/generation"), refused: rules },
      ]);
    });
  });
});

// With a `/` at its end, a glob is a folder: a file whose name it would match stays in.
describe.each([
  ["src/*/", ["src/a.ts", "src/generated.ts"]],
  ["src/**/", ["src/a.ts", "src/generated.ts"]],
  ["src/g*/", ["src/a.ts", "src/generated.ts", "src/lib/x.ts"]],
  ["src/[a-g]*/", ["src/a.ts", "src/generated.ts", "src/lib/x.ts"]],
])("except: %s", (except, left) => {
  const files = ["src/a.ts", "src/generated.ts", "src/gen/x.ts", "src/lib/x.ts"];

  const repo = createRepo({
    files: {
      "lib/target.ts": "export const thing = 1;\n",
      ...Object.fromEntries(
        files.map((file) => [
          file,
          `import { thing } from "${typescript.specifier(file, "lib/target.ts")}";\nexport const bad = thing;\n`,
        ]),
      ),
    },
    manifest: {
      resolve: { scopes: [typescript.scope] },
      deny: [{ id: "everywhere", message: "m", match: "lib/**", except }],
      exports: [{ name: "symbol", message: "m", module: "lib/**", symbols: ["thing"], except }],
      tree: {
        "src/": {
          layout: "open",
          surface: [{ id: "names", message: "m", match: "bad", except }],
          requires: [{ id: "owes", message: "m", except, paths: ["{dir}/{base}.md"] }],
        },
      },
    },
  });

  afterAll(repo.dispose);

  it("leaves out what is beneath a folder, and no file", () => {
    expect(
      check(repo, "src", "lib")
        .violations.map((one) => `${one.ruleName} ${one.file}`)
        .sort(),
    ).toEqual(
      ["everywhere", "names", "owes", "symbol"].flatMap((rule) =>
        left.map((file) => `${rule} ${file}`),
      ),
    );
  });
});

describe("a probe that is written, beside a capture", () => {
  const manifest = (name: string) => ({
    resolve: { scopes: [typescript.scope] },
    tree: {
      "src/{m}/": {
        layout: "open",
        children: {
          "{x}.ts": {
            surface: [
              {
                message: "m",
                match: "{x}_*",
                convention: "snake_case",
                probe: { source: `export const ${name} = 1;` },
              },
            ],
          },
        },
      },
    },
  });

  const repo = createRepo({ files: { "src/a/b.ts": "" }, manifest: manifest("create_todo_X") });

  afterAll(repo.dispose);

  it("is told the file it is read as, and what the captures hold there", () => {
    const { code, stderr } = cli(repo, ["check", "src"]);

    expect(code).not.toBe(0);
    expect(stderr).toContain("read as src/alpha/beta.ts, where {m} is `alpha` and {x} is `beta`");

    repo.writeManifest(manifest("beta_X"));

    expect(cli(repo, ["check", "src"]).code).toBe(0);
  });
});

describe("a table that an end state names", () => {
  const manifest = (allow: string, filters: Readonly<Record<string, unknown>>) => ({
    resolve: { scopes: [typescript.scope] },
    filters,
    tree: { "src/": { layout: "open" } },
    campaigns: {
      move: {
        title: "Move",
        objectives: {},
        scope: "src/**",
        perimeter: { glob: "src/*/" },
        phases: [
          {
            id: "end",
            intent: "Moved.",
            endState: {
              "~/{p}/": { layout: "open", surface: [{ message: "m", match: "*Root", allow }] },
            },
          },
        ],
      },
    },
  });

  const changed = (repo: Repo): ReadonlyArray<string> =>
    (
      JSON.parse(cli(repo, ["check", "src", "--json"]).stdout) as {
        campaigns: ReadonlyArray<{ plan: { changed: ReadonlyArray<string> } }>;
      }
    ).campaigns.flatMap((one) => one.plan.changed);

  const owner = { role: "platform" };

  it.each([
    ["{p|owner}Root", 1],
    ["{p|pascal}Root", 0],
  ])("is part of what the phase asks: %s", (allow, count) => {
    const repo = createRepo({
      files: { "src/a/role/x.ts": "export const x = 1;\n" },
      manifest: manifest(allow, { owner, other: { a: "b" } }),
    });

    try {
      expect(cli(repo, ["objectives", "clear", "src"])).toMatchObject({ code: 0 });
      expect(changed(repo)).toHaveLength(0);

      repo.writeManifest(manifest(allow, { owner, other: { a: "c" } }));
      expect(changed(repo)).toHaveLength(0);

      repo.writeManifest(manifest(allow, { owner: { role: "other" }, other: { a: "b" } }));
      expect(changed(repo)).toHaveLength(count);
    } finally {
      repo.dispose();
    }
  });
});

describe("an except that names a file", () => {
  const breaking = 'import { thing } from "../lib/target.js";\nexport const bad = thing;\n';
  const except = "src/one.ts";

  const repo = createRepo({
    files: {
      "lib/target.ts": "export const thing = 1;\n",
      "src/one.ts": breaking,
      "src/one.tsx": breaking,
    },
    manifest: {
      resolve: { scopes: [typescript.scope] },
      deny: [{ id: "everywhere", message: "m", match: "lib/**", except }],
      exports: [{ name: "symbol", message: "m", module: "lib/**", symbols: ["thing"], except }],
      tree: {
        "src/": {
          layout: "open",
          surface: [{ id: "names", message: "m", match: "bad", except }],
          requires: [{ id: "owes", message: "m", except, paths: ["{dir}/{base}.md"] }],
        },
      },
    },
  });

  afterAll(repo.dispose);

  it("leaves out that file, and not one whose ending begins as its", () => {
    expect(
      check(repo, "src", "lib")
        .violations.map((one) => `${one.ruleName} ${one.file}`)
        .sort(),
    ).toEqual(["everywhere", "names", "owes", "symbol"].map((rule) => `${rule} src/one.tsx`));
  });
});
