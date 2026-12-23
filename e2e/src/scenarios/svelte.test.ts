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
  repo.write(
    "ui/table.svelte",
    [
      '<!-- <script>import { secret } from "../server/commented";</script> -->',
      "<svelte:head>",
      '  <script type="application/ld+json">{"@type": "Table"}</script>',
      "</svelte:head>",
      "<p>{(total as Money<USD>) / 2} {total as Money<USD> / 100}</p>",
      '<script lang="ts" generics="Row extends Record<string, unknown>">',
      '  import { secret } from "../server/secret";',
      "  let { row }: { row: Row } = $props();",
      "</script><p>{total / 2}</p>",
      "",
      "<p>{row} {secret}</p>",
      "",
    ].join("\n"),
  );
  // Svelte 5 lets either block export what the other declares. The tag in the
  // comment is one more place where a script could start.
  repo.write(
    "ui/store.svelte",
    [
      "<script module>class Store {}</script>",
      "<script>",
      "  let open = 1; // usage: <script>",
      "  export { Store };",
      "</script>",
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
          entry: ["ui/index.ts", "ui/table.svelte", "ui/store.svelte"],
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
            surface: [{ message: "A component exports no class.", declares: ["class"] }],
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
      json.violations
        .filter((one) => one.file === "ui/badge.svelte")
        .map((one) => `${one.kind} [${one.ruleName}]`)
        .sort(),
    ).toEqual(["import [ui/imports]", "structure [ui/*.svelte/requires]"]);
  });

  // The `>` in its `generics` once ended the tag, and nothing held the file.
  // Nor may the JSON or a division above the script cost it its facts. What is
  // commented out is not read: that module does not exist, and an unresolved
  // import is an error here.
  it("is held by the imports of its own script, whatever stands around it", () => {
    const { json } = check(repo, ["ui"]);

    expect(
      json.violations
        .filter((one) => one.file === "ui/table.svelte" && one.kind !== "structure")
        .map((one) => `${one.kind} [${one.ruleName}]`),
    ).toEqual(["import [ui/imports]"]);
  });

  it("is held by its surface rules for what the other script block declares", () => {
    const { json } = check(repo, ["ui"]);

    expect(
      json.violations
        .filter((one) => one.file === "ui/store.svelte" && one.kind !== "structure")
        .map((one) => one.kind),
    ).toEqual(["surface"]);
  });
});
