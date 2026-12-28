import { afterAll, describe, expect, it } from "vitest";

import { type CheckJson, cli } from "../cli.js";
import { rust, typescript } from "../profile.js";
import { createRepo } from "../repo.js";

// A name that one file declares and another has to list. The Rust case has the
// two subjects that only its pack has; the other has a list that TypeScript can say.

const checked = (repo: ReturnType<typeof createRepo>, root = "src"): ReadonlyArray<string> => {
  const json = JSON.parse(cli(repo, ["check", root, "--json"]).stdout) as CheckJson;

  return json.violations.map((one) => `${one.file} ${one.subject ?? ""}: ${one.message}`);
};

describe("a message that its group has to list", () => {
  const MESSAGE = "src/commands/create.rs";
  const GROUP = "src/commands/mod.rs";

  const repo = createRepo({
    files: {
      "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\nedition = "2024"\n',
      "src/lib.rs": "",
      [MESSAGE]: "pub struct Create;\nimpl cqrs::Message for Create {}\n",
    },
    manifest: {
      resolve: { scopes: [rust.scope], unresolved: "off" },
      tree: {
        "src/": {
          layout: "open",
          members: [
            {
              id: "routed",
              message: "No bus routes `{name}`.",
              files: "{side}/**",
              subject: "implementations",
              in: "Message",
              listedIn: { file: "src/{side}/mod.rs", subject: "macroNames", in: "*_group" },
            },
          ],
        },
      },
    },
  });

  afterAll(repo.dispose);

  it.each([
    ["listed", "cqrs::command_group! { create: create::Create }\n", undefined],
    ["not listed", "cqrs::command_group! {}\n", `${GROUP} does not list it`],
    ["in a comment", "cqrs::command_group! { /* Create */ }\n", `${GROUP} does not list it`],
    ["in another macro", "cqrs::bus! { Create }\n", `${GROUP} does not list it`],
  ])("judges one that is %s", (_, group, why) => {
    repo.write(GROUP, group);
    const found = checked(repo);
    expect(found).toHaveLength(why === undefined ? 0 : 1);
    expect(found.join()).toContain(why ?? "");
    expect(checked(repo, "src/commands/create.rs")).toEqual(found);
  });
});

describe("a list in TypeScript", () => {
  it("is what another file declares", () => {
    const repo = createRepo({
      files: {
        "src/port.ts": "export type Port = { save(): void; drop(): void };\n",
        "src/fake.ts": "export type Fake = { save(): void };\n",
      },
      manifest: {
        resolve: { scopes: [typescript.scope] },
        tree: {
          "src/": {
            layout: "open",
            members: [
              {
                message: "The fake lacks `{name}`.",
                files: "port.ts",
                subject: "members",
                listedIn: { file: "src/fake.ts", subject: "members", in: "Fake" },
              },
            ],
          },
        },
      },
    });

    const found = checked(repo);
    repo.dispose();
    expect(found).toHaveLength(1);
    expect(found[0]).toBe(
      "src/port.ts drop: The fake lacks `{name}`. (src/fake.ts does not list it)",
    );
  });
});
