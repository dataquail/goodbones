import { afterEach, describe, expect, it } from "vitest";

import { check, cli, fingerprintsOf } from "../cli.js";
import { rust, typescript } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// What a policy says and no rule held: a key with a capture under a literal
// one (#197), a rule about one language proved by another's pack (#226), and a
// `name` on a file key (#304).

let repo: Repo | undefined;

afterEach(() => {
  repo?.dispose();
  repo = undefined;
});

const crate = (name: string): string =>
  `[package]\nname = "${name}"\nversion = "0.0.0"\nedition = "2024"\n`;

describe("a literal key beside one with a capture", () => {
  const files = {
    "Cargo.toml": '[workspace]\nmembers = ["crates/*", "crates/modules/*"]\nresolver = "3"\n',
    "crates/app/Cargo.toml": crate("app"),
    "crates/app/src/lib.rs": "pub fn app() {}\n",
    "crates/modules/todos/Cargo.toml": crate("todos"),
    "crates/modules/todos/src/lib.rs": "pub fn todos() {}\n",
  };

  const closed = {
    message: "Only lib.rs.",
    surface: [{ message: "Nothing public.", forbid: true }],
    children: { "lib.rs": {} },
  };

  const repoOf = (tree: Record<string, unknown>): Repo =>
    createRepo({
      profile: rust,
      files,
      manifest: { resolve: { scopes: [rust.scope] }, tree },
    });

  it("holds both, where the literal is where the other begins", () => {
    repo = repoOf({
      "crates/": { layout: "open" },
      "crates/modules/{module}/": { layout: "open", children: { "src/": closed } },
    });
    repo.write("crates/modules/todos/src/stray.rs", "");

    expect(fingerprintsOf(check(repo, ["crates"]).json)).toEqual([
      "structure|crates-modules-module/src/layout|crates/modules/todos/src/stray.rs|stray.rs",
      "surface|crates-modules-module/src/surface-0|crates/modules/todos/src/lib.rs|todos",
    ]);
  });

  it("admits a file that either layout does", () => {
    repo = repoOf({
      "crates/": {
        layout: "open",
        children: { "modules/": { layout: "open", children: { "todos/": { layout: "open" } } } },
      },
      "crates/modules/{module}/": { children: { "Cargo.toml": {}, "src/": { layout: "open" } } },
    });
    repo.write("crates/modules/todos/stray.rs", "");
    repo.write("crates/modules/user/stray.rs", "");

    expect(fingerprintsOf(check(repo, ["crates"]).json)).toEqual([
      "structure|crates-modules-module/layout|crates/modules/user/stray.rs|stray.rs",
    ]);
  });

  it("takes nothing from a closed folder for a key of wildcards alone", () => {
    repo = repoOf({
      "crates/": {
        layout: "open",
        children: {
          "app/": { name: "PascalCase", children: { "Cargo.toml": {} } },
          "app/**/": { layout: "open" },
        },
      },
    });
    repo.write("crates/app/Stray.rs", "");

    expect(fingerprintsOf(check(repo, ["crates"]).json)).toContain(
      "structure|crates/app/layout|crates/app/Stray.rs|Stray.rs",
    );
  });

  it("leaves the literal what the capture would take too", () => {
    repo = repoOf({
      "crates/app/": { layout: "open" },
      "crates/{name}/src/": { ...closed, layout: "open" },
    });
    repo.write("crates/lib/src/lib.rs", "pub fn lib() {}\n");

    expect(fingerprintsOf(check(repo, ["crates/app", "crates/lib"]).json)).toEqual([
      "surface|crates-name-src/surface-0|crates/lib/src/lib.rs|lib",
    ]);
  });
});

describe("the probe of an exports rule over two languages", () => {
  const repoOf = (probe: Record<string, unknown>): Repo =>
    createRepo({
      profile: typescript,
      files: {
        "Cargo.toml": '[workspace]\nmembers = ["crates/*"]\nresolver = "3"\n',
        "crates/a/Cargo.toml": crate("a"),
        "crates/a/src/lib.rs": "pub mod bus;\n",
        "crates/a/src/bus.rs": "pub fn make() {}\n",
        "crates/b/Cargo.toml": `${crate("b")}\n[dependencies]\na = { path = "../a" }\n`,
        "crates/b/src/lib.rs": "pub fn f() { a::bus::make(); }\n",
        "web/main.ts": "export const main = 1;\n",
      },
      manifest: {
        resolve: { scopes: [{ files: "^crates/", language: "rust" }, typescript.scope] },
        exports: [
          {
            name: "make",
            message: "Not here.",
            module: "crates/a/src/**",
            symbols: ["make"],
            except: "crates/a/**",
            probe,
          },
        ],
        tree: { "crates/": { layout: "open" }, "web/": { layout: "open" } },
      },
    });

  it("is read in the language of the module it guards", () => {
    // TypeScript's scope covers where a probe stood whatever the module: "crates/a/src/**", and reads no import here.
    repo = repoOf({ source: "use std::make;", symbol: "make" });

    expect(fingerprintsOf(check(repo, ["crates", "web"]).json)).toEqual([
      "export|make|crates/b/src/lib.rs|crates/a/src/bus.rs#make",
    ]);
  });

  it("is read as the file it names", () => {
    // Only a file of a crate that depends on `a` can name it.
    const probe = { source: "use a::bus::make;", symbol: "make" };
    repo = repoOf(probe);
    const { code, stderr } = cli(repo, ["check", "crates", "web"]);
    expect(code).not.toBe(0);
    expect(stderr).toContain("probe.from");
    repo.dispose();

    repo = repoOf({ ...probe, from: "crates/b/src/lib.rs" });
    expect(check(repo, ["crates", "web"]).json.violations).toHaveLength(1);
  });
});

describe("a name on a file key", () => {
  const files = {
    "src/a/Thing.view.ts": "export const a = 1;\n",
    "src/a/other-thing.view.ts": "export const b = 1;\n",
    "src/a/BadName.ts": "export const c = 1;\n",
    "src/a/README.ts": "export const d = 1;\n",
    "src/a/foo.Bar_test.ts": "export const e = 1;\n",
  };

  const named = (name: unknown, children: Record<string, unknown>): ReadonlyArray<string> => {
    repo = createRepo({
      files,
      manifest: {
        resolve: { scopes: [typescript.scope] },
        tree: { "src/a/": { name, layout: "open", children } },
      },
    });
    const { json, stderr } = check(repo, ["src"]);
    expect(json.unparsed, stderr).toEqual([]);

    return fingerprintsOf(json).map((one) => one.replace("structure|", ""));
  };

  it("is judged in place of the folder's, and `off` ends an inherited one", () => {
    expect(
      named("kebab-case", { "*.view.ts": { name: "PascalCase" }, "README.ts": { name: "off" } }),
    ).toEqual([
      "src-a/*.view.ts/naming|src/a/other-thing.view.ts|other-thing",
      "src-a/naming|src/a/BadName.ts|BadName",
    ]);
  });

  it("reaches the last dot with `whole`", () => {
    const regex = "^[a-zA-Z-]+$";

    expect(named({ regex }, {})).toEqual([]);
    expect(named({ regex, whole: true }, { "*.view.ts": { name: "off" } })).toEqual([
      "src-a/naming|src/a/foo.Bar_test.ts|foo.Bar_test",
    ]);
    const explained = cli(repo as Repo, ["explain", "src/a/foo.Bar_test.ts", "src"]);
    expect(explained.stdout).toContain("up to the last dot");
  });

  it("leaves the folder's rule to what the key does not select", () => {
    // The file key takes the name that the folder's rule is proved by first.
    expect(named("kebab-case", { "[a-z]*": { name: "snake_case" } })).toEqual([
      "src-a/[a-z]*/naming|src/a/other-thing.view.ts|other-thing",
      "src-a/naming|src/a/BadName.ts|BadName",
      "src-a/naming|src/a/README.ts|README",
      "src-a/naming|src/a/Thing.view.ts|Thing",
    ]);
  });

  it("ends the folder's rule and not another key's", () => {
    expect(
      named("PascalCase", { "*.ts": { name: "PascalCase" }, "*.view.ts": { name: "off" } }),
    ).toContain("src-a/*.ts/naming|src/a/other-thing.view.ts|other-thing");
  });

  it("is refused on a key that names one file", () => {
    repo = createRepo({
      files,
      manifest: {
        resolve: { scopes: [typescript.scope] },
        tree: { "src/a/": { layout: "open", children: { "README.ts": { name: "kebab-case" } } } },
      },
    });
    const { code, stderr } = cli(repo, ["check", "src"]);

    expect(code).not.toBe(0);
    expect(stderr).toContain("src-a/README.ts");
  });
});

describe("the end state of a sector whose folder is written like a glob", () => {
  const repoOf = (endState: Record<string, unknown>, aliases: Record<string, string> = {}): Repo =>
    createRepo({
      files: {
        "src/[slug]/Bad.ts": "export const a = 1;\n",
        "src/s/good.ts": "export const b = 1;\n",
      },
      manifest: {
        aliases,
        resolve: { scopes: [typescript.scope] },
        campaigns: {
          names: {
            scope: "src/**",
            perimeter: { glob: "src/*/" },
            endState,
            objectives: {
              none: {
                holdout: "file",
                match: { content: { regex: "readFileSync" } },
                probes: { fires: [{ path: "src/a/x.ts", source: "readFileSync" }] },
              },
            },
          },
        },
        tree: { "src/": { layout: "open" } },
      },
    });

  it("holds that folder, by its brackets", () => {
    repo = repoOf({ "~/": { layout: "open", name: "kebab-case" } });
    const { code, stdout } = cli(repo, ["objectives", "clear", "names", "src"]);

    expect(code).toBe(0);
    expect(stdout).toMatch(/end-state-structure: 2 sectors entered .*; 1 holdout left/u);
    expect(check(repo, ["src"]).code).toBe(0);
  });

  it("finds the file that an entry of requires asks for in it", () => {
    repo = repoOf({
      "~/": {
        layout: "open",
        requires: [{ message: "A page.", files: "{x}.ts", paths: ["~/{x}.md"] }],
      },
    });
    repo.write("src/[slug]/Bad.md", "");
    const { code, stdout } = cli(repo, ["objectives", "clear", "names", "src"]);

    expect(code).toBe(0);
    // `src/s/good.ts` has no page.
    expect(stdout).toMatch(/end-state-structure: 2 sectors entered .*; 1 holdout left/u);
  });

  it("refuses a folder in braces, which an entry of requires would read as a capture", () => {
    repo = repoOf({
      "~/": {
        layout: "open",
        requires: [{ message: "A page.", files: "{x}.ts", paths: ["~/{x}.md"] }],
      },
    });
    // Another sector has the page that `src/{x}/x.ts` lacks.
    repo.write("src/{x}/x.ts", "export const c = 1;\n");
    repo.write("src/x/x.md", "");
    const { code, stderr } = cli(repo, ["check", "src"]);

    expect(code).not.toBe(0);
    expect(stderr).toContain('"src/{x}" has a brace');
  });

  it("names the campaign and the sector where it does not lower", () => {
    // The alias is read in a sector and not where the campaign is loaded.
    repo = repoOf(
      { "~/": { layout: "open", children: { "@/*.ts": { name: "kebab-case" } } } },
      { "@": "x[z-a]" },
    );
    const { code, stderr } = cli(repo, ["check", "src"]);

    expect(code).not.toBe(0);
    expect(stderr).toContain('campaign "names"');
    expect(stderr).toContain('sector "src/[slug]"');
  });
});
