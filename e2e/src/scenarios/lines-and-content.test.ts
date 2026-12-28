import { afterAll, describe, expect, it } from "vitest";

import { type CheckJson, cli } from "../cli.js";
import { typescript } from "../profile.js";
import { createRepo } from "../repo.js";

// A ceiling on the lines of a file, and the text a required file has to hold.
// The required one is Markdown, which no pack walks: only the rule reads it.

const HANDLER = "src/todo/handler.ts";
const INDEX = "src/todo/index.ts";
const WHY = "src/todo/WHY.md";

describe("lines and content", () => {
  const repo = createRepo({
    files: { [HANDLER]: "", [INDEX]: "", [WHY]: "" },
    manifest: {
      resolve: { scopes: [typescript.scope] },
      baseline: "baseline.json",
      tree: {
        "src/": {
          layout: "open",
          lines: [{ id: "short", message: "Split it.", files: "**/handler.ts", max: 3 }],
          requires: [
            {
              id: "says-why",
              message: "Say why.",
              files: "**/index.ts",
              paths: ["{dir}/WHY.md"],
              content: { regex: "^\\s*because", flags: "i" },
            },
          ],
        },
      },
    },
  });

  afterAll(repo.dispose);

  const found = (): ReadonlyArray<string> => {
    const json = JSON.parse(cli(repo, ["check", "src", "--json"]).stdout) as CheckJson;

    return json.violations
      .filter((one) => !one.baselined)
      .map((one) => `${one.ruleName} ${one.file}`)
      .sort();
  };

  const lengths: ReadonlyArray<readonly [string, string, boolean]> = [
    ["an empty file", "", true],
    ["the ceiling", "//\n//\n//\n", true],
    ["the ceiling, with no end on the last line", "//\n//\n//", true],
    ["one more", "//\n//\n//\n//", false],
    ["one more, all blank", "\n\n\n\n", false],
    ["one more, ended as on Windows", "//\r\n//\r\n//\r\n//\r\n", false],
  ];

  it.each(lengths)("judges the length of %s", (_, source, passes) => {
    repo.write(WHY, "Because.\n");
    repo.write(HANDLER, source);
    expect(found()).toEqual(passes ? [] : [`short ${HANDLER}`]);
  });

  const texts: ReadonlyArray<readonly [string, string, boolean]> = [
    ["the text", "because\n", true],
    ["the text after blank lines", "\n \r\n\t\nBECAUSE", true],
    ["the text on a later line", "Well,\nbecause\n", false],
    ["nothing", "", false],
  ];

  it.each(texts)("judges a required file with %s", (_, text, passes) => {
    repo.write(HANDLER, "");
    repo.write(WHY, text);
    expect(found()).toEqual(passes ? [] : [`says-why ${WHY}`]);
  });

  it("reports a file that is missing at the one that asks for it", () => {
    repo.write(HANDLER, "");
    repo.remove(WHY);
    expect(found()).toEqual([`says-why ${INDEX}`]);
  });

  it("holds what is in the baseline", () => {
    repo.write(HANDLER, "//\n".repeat(4));
    repo.write(WHY, "no\n");
    expect(cli(repo, ["baseline", "src"]).code).toBe(0);
    expect(found()).toEqual([]);
    repo.write(HANDLER, "//\n".repeat(5));
    expect(found()).toEqual([]);
    expect(cli(repo, ["check", "src"]).code).toBe(0);
  });
});
