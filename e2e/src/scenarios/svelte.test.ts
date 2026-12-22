import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { check } from "../cli.js";
import { createRepo, type Repo } from "../repo.js";

// A Svelte component: its script blocks are read as a module's. It owes its
// story, the import that leaves its tier is refused, and the helper it imports
// is not dead.

let repo: Repo;

beforeAll(() => {
  repo = createRepo();
  repo.write("ui/index.ts", 'export { default as Badge } from "./badge.svelte";\n');
  repo.write("ui/tones.ts", 'export const TONE = { muted: "text-muted" } as const;\n');
  repo.write(
    "ui/badge.svelte",
    [
      '<script lang="ts">',
      '  import { TONE } from "./tones";',
      '  import { secret } from "../server/secret";',
      "</script>",
      "",
      "<span class={TONE.muted}>{secret}</span>",
      "",
    ].join("\n"),
  );
  repo.write("server/secret.ts", "export const secret = 1;\n");
  repo.writeManifest({
    resolve: { scopes: [repo.profile.scope], unresolved: "error" },
    graph: {
      orphans: [
        {
          name: "no-orphans",
          message: "Nothing imports this.",
          within: "ui/**",
          entry: ["ui/index.ts"],
        },
      ],
    },
    tree: {
      "ui/": {
        message: "ui/ admits components, their stories and their helpers.",
        imports: { message: "ui/ may reach only itself.", allow: ["ui/**"] },
        children: {
          "*.svelte": {
            message: "A component owes its story.",
            requires: ["{base}.stories.svelte"],
          },
          "*.stories.svelte": {},
          "*.ts": {},
        },
      },
    },
  });
});

afterAll(() => {
  repo.dispose();
});

describe("a Svelte component", () => {
  it("owes its story, stays in its tier, and keeps its helper alive", () => {
    const { json } = check(repo, ["ui"]);

    expect(
      json.violations.map((one) => `${one.kind} ${one.file} [${one.ruleName}]`).sort(),
    ).toEqual([
      "import ui/badge.svelte [ui/imports]",
      "structure ui/badge.svelte [ui/*.svelte/requires]",
    ]);
  });
});
