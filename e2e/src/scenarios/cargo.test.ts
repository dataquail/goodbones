import { afterAll, describe, expect, it } from "vitest";

import { CARRIES_RUST, check, cli, fingerprintsOf } from "../cli.js";
import { rust, typescript } from "../profile.js";
import { createRepo } from "../repo.js";

// The `cargo` family, what a `Cargo.toml` may say, which only the Rust engine
// carries: the one exception ADR 3 makes to a manifest both engines read. The
// second half pins the other side of it, that the TypeScript bin refuses the
// keys rather than ignoring them.

const crateOf = (name: string, ...dependencies: ReadonlyArray<string>): string =>
  [
    "[package]",
    `name = "${name}"`,
    'version = "0.0.0"',
    'edition = "2024"',
    "",
    "[lints]",
    "workspace = true",
    "",
    "[dependencies]",
    ...dependencies,
    "",
  ].join("\n");

const cargo = {
  checks: {
    declared: { message: "Give the crate a node." },
    members: { message: "Add it to the workspace.", within: ["crates/**"] },
    lints: { message: "Inherit the lints." },
  },
  slack: { message: "Nobody takes it. Delete the entry." },
};

const DOMAIN = "crates/todos/domain";
const APP = "crates/todos/app";
const ROOT_SOURCE = "#![forbid(unsafe_code)]\n";

describe.skipIf(!CARRIES_RUST)("the cargo family", () => {
  const repo = createRepo({
    files: {
      "Cargo.toml": '[workspace]\nmembers = ["crates/todos/*", "crates/kernel"]\n',
      "crates/kernel/Cargo.toml": `${crateOf("kernel")}\n[features]\napplication = []\n`,
      "crates/kernel/src/lib.rs": ROOT_SOURCE,
      [`${DOMAIN}/Cargo.toml`]: crateOf("todos-domain", 'kernel = { path = "../../kernel" }'),
      [`${DOMAIN}/src/lib.rs`]: ROOT_SOURCE,
      [`${APP}/Cargo.toml`]: crateOf(
        "todos-app",
        'kernel = { path = "../../kernel", features = ["application"] }',
        'todos-domain = { path = "../domain" }',
      ),
      [`${APP}/src/lib.rs`]: ROOT_SOURCE,
    },
    manifest: {
      resolve: { scopes: [rust.scope] },
      baseline: ".architecture-baseline.json",
      cargo,
      tree: {
        "crates/kernel/": { layout: "open", cargo: { message: "The kernel takes nothing." } },
        "crates/{module}/": {
          layout: "open",
          cargo: { message: "A module takes the kernel.", workspace: ["kernel"] },
          children: {
            "domain/": {
              layout: "open",
              cargo: {
                package: "{module}-domain",
                features: [{ dependency: "kernel", forbid: ["application"] }],
              },
            },
            "app/": { layout: "open", cargo: { workspace: ["{module}-domain"] } },
          },
        },
      },
    },
  });

  afterAll(repo.dispose);

  const findings = (): ReadonlyArray<string> => fingerprintsOf(check(repo, ["crates"]).json);

  it("passes a workspace that takes what its nodes grant", () => {
    const { code, json, stderr } = check(repo, ["crates"]);

    expect(json.violations, stderr).toEqual([]);
    expect(code).toBe(0);
  });

  it("reports each rule on the Cargo.toml that breaks it, and baselines what it reports", () => {
    repo.write(
      `${DOMAIN}/Cargo.toml`,
      crateOf(
        "todos-domain",
        'kernel = { path = "../../kernel", features = ["application"] }',
        'serde = "1"',
      ).replace("[lints]\nworkspace = true\n", ""),
    );
    repo.write("crates/stray/Cargo.toml", crateOf("stray"));

    const expected = [
      `cargo|cargo/lints|${DOMAIN}/Cargo.toml|`,
      "cargo|cargo/members|crates/stray/Cargo.toml|",
      `cargo|crates-module/domain/cargo-features-0|${DOMAIN}/Cargo.toml|kernel/application`,
      `cargo|crates-module/domain/cargo|${DOMAIN}/Cargo.toml|serde`,
    ];

    expect([...findings()].sort()).toEqual([...expected].sort());

    expect(cli(repo, ["baseline", "crates"]).code).toBe(0);
    expect(check(repo, ["crates"]).code).toBe(0);
  });

  it("refuses a grant no crate uses, where it was written", () => {
    repo.write(`${DOMAIN}/Cargo.toml`, crateOf("todos-domain"));
    repo.write(`${APP}/Cargo.toml`, crateOf("todos-app", 'todos-domain = { path = "../domain" }'));

    expect(findings()).toContain(
      `cargo|cargo/slack|architecture.yaml|crates-module: workspace "kernel"`,
    );
  });
});

describe.skipIf(CARRIES_RUST)("the cargo family's keys, to the TypeScript engine", () => {
  const refusal = (manifest: Readonly<Record<string, unknown>>): string => {
    const repo = createRepo({
      files: { "tsconfig.json": "{}", "src/a.ts": "export const a = 1;\n" },
      manifest: { resolve: { scopes: [typescript.scope] }, ...manifest },
    });

    const { code, stderr } = cli(repo, ["check", "src"]);

    repo.dispose();

    expect(code).toBe(1);

    return stderr;
  };

  it("are refused at the top of the manifest and on a node", () => {
    expect(refusal({ cargo, tree: {} })).toContain("cargo: Unexpected key");
    expect(refusal({ tree: { "src/": { layout: "open", cargo: {} } } })).toContain(
      'tree["src/"].cargo: Unexpected key',
    );
  });
});
