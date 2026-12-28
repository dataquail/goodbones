import { afterAll, describe, expect, it } from "vitest";
import { stringify as toYaml } from "yaml";

import { cli } from "../cli.js";
import { declares, exports, imports, type Profile, rust, typescript } from "../profile.js";
import { createRepo } from "../repo.js";

// `goodbones test`: what a policy's author expects of it, judged by its own
// rules. No source file named here exists, so each fixture is a manifest and a
// file of expectations.

type TestJson = {
  readonly files: ReadonlyArray<string>;
  readonly total: number;
  readonly failed: number;
  readonly expectations: ReadonlyArray<{
    readonly file: string;
    readonly line: number;
    readonly family: "imports" | "graph" | "plants";
    readonly name: string;
    readonly expected: "allowed" | "refused";
    readonly by: string | null;
    readonly rule?: string;
    readonly actual: "allowed" | "refused";
    readonly holds: boolean;
    readonly refusedBy: ReadonlyArray<{ readonly ruleName: string }>;
    readonly selectedBy: ReadonlyArray<string>;
    readonly vacuous: boolean;
  }>;
};

const FILE = "architecture.test.yaml";

const manifestOf = (
  profile: Profile,
  // What the domain may import.
  allow: ReadonlyArray<string>,
): Readonly<Record<string, unknown>> => ({
  aliases: { "@": "src" },
  resolve: { scopes: [profile.scope] },
  exports: [
    {
      name: "make-is-the-roots",
      message: "Only the root builds one.",
      module: "src/infra/**",
      symbols: ["make"],
      except: ["src/root/**"],
    },
  ],
  graph: {
    cycles: [{ name: "no-cycles", message: "These import each other.", within: "src/**" }],
    reach: [
      {
        name: "domain-reaches-no-infra",
        message: "The domain reaches an adapter.",
        from: "src/domain/**",
        to: "src/infra/**",
      },
    ],
  },
  tree: {
    "src/domain/": {
      layout: "open",
      imports: { message: "The domain names itself.", allow, external: ["granted"] },
    },
  },
});

describe.each([typescript, rust])("expectations under a $language scope", (profile) => {
  const at = (file: string): string => `${file}${profile.extension}`;
  const model = at("src/domain/model");
  const port = at("src/domain/port");
  const store = at("src/infra/store");

  const expectations = {
    imports: [
      {
        name: "a domain naming an adapter",
        from: model,
        to: store,
        expect: "refused",
        by: "src-domain/imports",
      },
      { name: "a domain naming its port", from: model, to: port, expect: "allowed" },
      {
        name: "a domain naming a granted package",
        from: model,
        to: { external: "granted" },
        expect: "allowed",
      },
      {
        name: "a domain naming another package",
        from: model,
        to: { external: "other" },
        expect: "refused",
        by: "src-domain/imports",
      },
      {
        name: "an app building an adapter",
        from: at("src/app/run"),
        to: store,
        symbol: "make",
        expect: "refused",
        by: "make-is-the-roots",
      },
      {
        name: "the root building an adapter",
        from: at("src/root/main"),
        to: store,
        symbol: "make",
        expect: "allowed",
      },
    ],
    graph: [
      {
        name: "a domain reaching an adapter through its port",
        edges: { [model]: [port], [port]: [store] },
        expect: "refused",
        by: "domain-reaches-no-infra",
      },
      { name: "an adapter naming a port", edges: { [store]: [port] }, expect: "allowed" },
    ],
  };

  const repo = createRepo({ profile, manifest: manifestOf(profile, ["src/domain/**"]) });
  afterAll(repo.dispose);

  const run = (): { readonly code: number; readonly json: TestJson } => {
    const { code, stdout } = cli(repo, ["test", "--json"]);

    return { code, json: JSON.parse(stdout) as TestJson };
  };

  it("fails where there is no file, and where the file states nothing", () => {
    const missing = cli(repo, ["test"]);

    expect(missing.code).toBe(1);
    expect(missing.stderr).toContain(FILE);

    repo.write(FILE, "imports: []\n");
    const empty = cli(repo, ["test"]);

    expect(empty.code).toBe(1);
    expect(empty.stdout).toBe("");
  });

  it("passes a policy that says what is expected", () => {
    repo.write(FILE, toYaml(expectations));
    const { code, json } = run();

    expect(json.expectations.filter((one) => !one.holds)).toEqual([]);
    expect(json).toMatchObject({ files: [FILE], total: 8, failed: 0 });
    expect(code).toBe(0);
    expect(cli(repo, ["test", FILE]).code).toBe(0);
  });

  it("fails a loosened rule, and names the expectation where it is written", () => {
    repo.writeManifest(manifestOf(profile, ["src/domain/**", "src/infra/**"]));
    const { code, json } = run();
    const failed = json.expectations.filter((one) => !one.holds);

    expect(code).toBe(1);
    expect(json.failed).toBe(1);
    expect(failed).toMatchObject([
      {
        file: FILE,
        line: 2,
        name: "a domain naming an adapter",
        expected: "refused",
        actual: "allowed",
        refusedBy: [],
        selectedBy: ["src-domain/imports"],
      },
    ]);
    expect(cli(repo, ["test"]).stdout).toContain("a domain naming an adapter");
  });

  it("fails a refusal that another rule made", () => {
    const [first] = expectations.imports;
    repo.writeManifest(manifestOf(profile, ["src/domain/**"]));
    repo.write(FILE, toYaml({ imports: [{ ...first, by: "make-is-the-roots" }] }));
    const { code, json } = run();

    expect(code).toBe(1);
    expect(json.expectations[0]).toMatchObject({ actual: "refused", holds: false });
    expect(json.expectations[0]?.refusedBy.map((one) => one.ruleName)).toEqual([
      "src-domain/imports",
    ]);
  });

  it("fails an allowed that no rule had a say in, as a misspelled path has", () => {
    const misspelled = at("src/domian/model");

    repo.write(
      FILE,
      toYaml({
        imports: [{ name: "an import", from: misspelled, to: store, expect: "allowed" }],
        // The cycles rule names every file of `src/`, so the folder is misspelled at the top.
        graph: [
          { name: "a shape", edges: { [at("scr/domain/model")]: [store] }, expect: "allowed" },
          {
            name: "no cycle",
            edges: { [model]: [port, at("src/domain/other")] },
            expect: "allowed",
          },
        ],
      }),
    );
    const { code, json } = run();

    expect(code).toBe(1);
    expect(json.expectations).toMatchObject([
      { name: "an import", actual: "allowed", vacuous: true, holds: false },
      { name: "a shape", actual: "allowed", vacuous: true, holds: false },
      { name: "no cycle", actual: "allowed", vacuous: false, holds: true },
    ]);
  });

  it.each([
    ["a bare package", { from: model, to: "granted" }, '{ external: "granted" }'],
    ["an alias", { from: model, to: at("@/infra/store") }, store],
    ["a folder never walked", { from: at("src/domain/build/model"), to: store }, "never enters"],
    ["an unknown builtin", { from: model, to: { builtin: "node:cyrpto" } }, "node:cyrpto"],
  ])("refuses %s, and says what to write", (_, edge, said) => {
    repo.write(FILE, toYaml({ imports: [{ name: "n", ...edge, expect: "refused" }] }));
    const refused = cli(repo, ["test"]);

    expect(refused.code).toBe(1);
    expect(refused.stdout).toBe("");
    expect(refused.stderr).toContain(`${FILE}:`);
    expect(refused.stderr).toContain(said);
  });

  it("names the line of a key it does not know", () => {
    repo.write(FILE, `imports:\n  - name: n\n    form: ${model}\n`);
    const refused = cli(repo, ["test"]);

    expect(refused.code).toBe(1);
    expect(refused.stderr).toContain(`${FILE}:3:5`);
  });
});

// What a file owes, named by a part of its own name: `check`, `explain` and
// `test` say the same of it.
describe.each([typescript, rust])("captures in a file name under a $language scope", (profile) => {
  const at = (file: string): string => `${file}${profile.extension}`;
  const port = at("src/ports/todo_repository");
  const live = at("src/adapters/todo/live");
  const unit = at("src/ports/todo_repository_test");
  const integration = at("src/ports/todo_repository_integration_test");
  const text = exports("todo");

  const repo = createRepo({
    profile,
    files: { [port]: text, [unit]: text, [integration]: text },
    manifest: {
      resolve: { scopes: [profile.scope], unresolved: "off" },
      tree: {
        "src/": {
          layout: "open",
          requires: [
            {
              id: "port-adapters",
              message: "A port owes its adapter.",
              files: at("ports/{port}_repository"),
              paths: [at("src/adapters/{port}/live")],
            },
            {
              id: "test-has-subject",
              message: "A test sits beside its subject.",
              files: at("**/{subject}_test"),
              except: at("**/*_integration_test"),
              paths: [at("{dir}/{subject}")],
            },
            {
              id: "integration-test-has-subject",
              message: "An integration test sits beside its subject.",
              files: at("**/{subject}_integration_test"),
              paths: [at("{dir}/{subject}")],
            },
          ],
        },
      },
    },
  });

  afterAll(repo.dispose);

  const check = (): { readonly code: number; readonly found: ReadonlyArray<string> } => {
    const { code, stdout } = cli(repo, ["check", "src", "--json"]);

    const { violations } = JSON.parse(stdout) as {
      readonly violations: ReadonlyArray<{
        readonly ruleName: string;
        readonly file: string;
        readonly subject: string;
      }>;
    };

    return { code, found: violations.map((one) => `${one.ruleName} ${one.file} ${one.subject}`) };
  };

  it("reports the adapter a port lacks, and passes once it is there", () => {
    expect(check()).toEqual({ code: 1, found: [`port-adapters ${port} ${live}`] });
    expect(cli(repo, ["explain", port, "src"]).stdout).toContain(`${live}  [port-adapters]`);

    repo.write(
      FILE,
      toYaml({
        roots: ["src"],
        plants: [
          {
            name: "the adapter",
            plant: [
              { write: live, text: "" },
              { write: port, text: "" },
            ],
            allowed: ["port-adapters"],
          },
          {
            name: "a test of nothing",
            plant: [{ write: at("src/ports/gone_integration_test"), text: "" }],
            refused: ["integration-test-has-subject"],
            allowed: ["test-has-subject"],
          },
        ],
      }),
    );
    const judged = cli(repo, ["test", "--json"]);

    expect(judged.stdout).toContain('"failed": 0');
    expect(judged.code).toBe(0);

    // Neither a folder nor a name in other capitals is the file, whatever the disk takes for one.
    repo.write(`${live}/in.txt`, "");
    expect(check().found).toEqual([`port-adapters ${port} ${live}`]);
    repo.remove(live);
    repo.write(at("src/adapters/todo/Live"), text);
    expect(check().found).toEqual([`port-adapters ${port} ${live}`]);
    repo.remove(at("src/adapters/todo/Live"));

    repo.write(live, text);
    expect(check()).toEqual({ code: 0, found: [] });
  });
});

// Each plant is judged twice: in memory by `test`, and by `check` once the same
// text is on the disk.
describe.each([typescript, rust])("planted source under a $language scope", (profile) => {
  const at = (file: string): string => `${file}${profile.extension}`;
  const model = at("src/domain/model");
  const store = at("src/infra/store");

  const repo = createRepo({
    profile,
    files: { [model]: exports("model"), [store]: exports("make") },
    manifest: {
      resolve: { scopes: [profile.scope] },
      tree: {
        "src/domain/": {
          layout: "open",
          imports: { message: "The domain names itself.", allow: ["src/domain/**"] },
          members: [
            {
              id: "no-shouting",
              message: "The domain is quiet.",
              subject: "calls",
              match: "shout",
              probe: { source: profile.render(declares({ calls: "shout" })), name: "shout" },
            },
          ],
        },
      },
    },
  });

  afterAll(repo.dispose);

  const run = (
    plants: ReadonlyArray<unknown>,
  ): { readonly code: number; readonly json: TestJson } => {
    repo.write(FILE, toYaml({ roots: ["src"], plants }));
    const { code, stdout } = cli(repo, ["test", "--json"]);

    return { code, json: JSON.parse(stdout) as TestJson };
  };

  it.each([
    [
      "src-domain/imports",
      profile.render(imports({ from: profile.specifier(model, store), names: ["make"] })),
    ],
    ["no-shouting", profile.render(declares({ calls: "shout" }))],
  ])("refuses by %s what check refuses on the disk", (rule, text) => {
    const before = repo.read(model);
    const { code, json } = run([{ name: "n", plant: [{ append: model, text }], refused: [rule] }]);

    expect(json.expectations).toMatchObject([
      { family: "plants", rule, actual: "refused", holds: true, refusedBy: [{ ruleName: rule }] },
    ]);
    expect(code).toBe(0);
    expect(repo.read(model)).toBe(before);
    expect(cli(repo, ["check", "src"]).code).toBe(0);

    repo.write(model, `${before}${text}`);
    const checked = cli(repo, ["check", "src", "--json"]);
    repo.write(model, before);

    const { violations } = JSON.parse(checked.stdout) as {
      violations: ReadonlyArray<{ ruleName: string }>;
    };

    expect(violations.map((one) => one.ruleName)).toEqual([rule]);
  });

  it("fails an allowed that proves nothing", () => {
    const quiet = profile.render(declares({ calls: "whisper" }));
    const lost = profile.render(imports({ from: profile.external("gone"), names: ["gone"] }));
    const allowed = ["no-shouting"];

    const { code, json } = run([
      { name: "selected", plant: [{ append: model, text: quiet }], allowed },
      { name: "elsewhere", plant: [{ append: store, text: quiet }], allowed },
      { name: "an import that is lost", plant: [{ append: model, text: lost }], allowed },
    ]);

    expect(code).toBe(1);
    expect(json.expectations).toMatchObject([
      { name: "selected", holds: true, vacuous: false },
      { name: "elsewhere", holds: false, vacuous: true },
      { name: "an import that is lost", actual: "allowed", holds: false, vacuous: false },
    ]);
  });
});
