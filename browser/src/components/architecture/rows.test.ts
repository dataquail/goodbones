import { describe, expect, it } from "vitest";

import type { Atlas, AtlasViolation } from "../lib/model.js";
import { atlas, edge } from "./fixture.test-helper.js";
import {
  arcsOf,
  denialLabel,
  foldersRevealing,
  initiallyExpanded,
  relationsOf,
  rowIndexOf,
  rowsOf,
  straysOf,
} from "./rows.js";

// The tree's geometry: rows in the order a listing reads, arcs between the
// rows the edges land on, and a collapsed folder standing in for its files.

const everyFolder = (): ReadonlySet<string> =>
  new Set(atlas().folders.map((folder) => folder.path));

describe("initiallyExpanded", () => {
  it("opens the roots and leaves every folder under them collapsed", () => {
    expect([...initiallyExpanded(atlas())]).toEqual(["svc"]);
  });
});

describe("foldersRevealing", () => {
  it("opens every folder above a path, and the folder itself when asked", () => {
    expect(foldersRevealing(atlas(), "svc/domain/repo.go", false)).toEqual(["svc", "svc/domain"]);
    expect(foldersRevealing(atlas(), "svc/domain", false)).toEqual(["svc"]);
    expect(foldersRevealing(atlas(), "svc/domain", true)).toEqual(["svc", "svc/domain"]);
    expect(foldersRevealing(atlas(), "elsewhere/x.go", true)).toEqual([]);
  });
});

describe("rowsOf", () => {
  it("lists folders before files, each alphabetically, walking into the expanded", () => {
    const all = rowsOf(atlas(), everyFolder());
    expect(all.map((row) => `${row.kind}:${row.path}`)).toEqual([
      "folder:svc",
      "folder:svc/adapters",
      "file:svc/adapters/pg.go",
      "folder:svc/domain",
      "file:svc/domain/model.go",
      "file:svc/domain/repo.go",
      "file:svc/main.go",
    ]);
    expect(all[0]).toMatchObject({ kind: "folder", depth: 0, files: 4, violations: 1 });
    expect(all[2]).toMatchObject({ depth: 2 });
  });

  it("counts what is found in a file without a row at the folder it is in", () => {
    const stray: AtlasViolation = {
      fingerprint: "structure|svc/domain/layout|svc/domain/notes.md|notes.md",
      kind: "structure",
      rule: "svc/domain/layout",
      nodes: ["svc/domain"],
      file: "svc/domain/notes.md",
      subject: "notes.md",
      message: "Not here.",
      baselined: false,
    };

    const of = (violations: Atlas["violations"]): ReadonlyArray<number> =>
      rowsOf({ ...atlas(), violations }, everyFolder())
        .filter((row) => row.kind === "folder")
        .map((row) => row.violations);

    // `svc`, `svc/adapters` and `svc/domain`.
    expect(of(atlas().violations)).toEqual([1, 0, 0]);
    expect(of([...atlas().violations, stray])).toEqual([2, 0, 1]);
    expect(straysOf({ ...atlas(), violations: [stray] })).toEqual([stray]);
    // One of a file that has a row is counted there already.
    expect(straysOf({ ...atlas(), violations: [{ ...stray, file: "svc/main.go" }] })).toEqual([]);
  });

  it("hides what a collapsed folder holds, and counts it on the folder", () => {
    const rows = rowsOf(atlas(), new Set(["svc"]));
    expect(rows.map((row) => row.path)).toEqual([
      "svc",
      "svc/adapters",
      "svc/domain",
      "svc/main.go",
    ]);
    expect(rows[2]).toMatchObject({ kind: "folder", expanded: false, files: 2 });
  });
});

describe("arcsOf", () => {
  it("draws every edge between the rows it lands on, and folds hidden files onto their folder", () => {
    const expanded = everyFolder();
    const rows = rowsOf(atlas(), expanded);
    const at = rowIndexOf(rows, expanded);
    const arcs = arcsOf(atlas(), rows, expanded);
    expect(arcs).toHaveLength(3);
    expect(arcs.find((arc) => arc.refused)).toMatchObject({
      from: at("svc/adapters/pg.go"),
      to: at("svc/main.go"),
    });

    const collapsed = new Set(["svc"]);
    const fewer = rowsOf(atlas(), collapsed);
    const folded = arcsOf(atlas(), fewer, collapsed);
    // repo → model is inside the collapsed domain/ and is not drawn; the
    // other two land on the folder rows.
    expect(folded).toHaveLength(2);
    const index = rowIndexOf(fewer, collapsed);
    expect(index("svc/domain/repo.go")).toBe(index("svc/domain/model.go"));
    expect(folded.map((arc) => [arc.from, arc.to])).toEqual(
      expect.arrayContaining([
        [index("svc/main.go"), index("svc/domain")],
        [index("svc/adapters"), index("svc/main.go")],
      ]),
    );
  });
});

describe("relationsOf", () => {
  it("names a file reached both ways, whichever edge comes first", () => {
    const both = {
      ...atlas(),
      edges: [...atlas().edges, edge("svc/main.go", "svc/adapters/pg.go")],
    };

    expect(relationsOf(both, "svc/main.go", false).get("svc/adapters/pg.go")).toBe("both");
    const reversed = { ...both, edges: [...both.edges].reverse() };
    expect(relationsOf(reversed, "svc/main.go", false).get("svc/adapters/pg.go")).toBe("both");
    // A folder reached through one file each way is reached both ways too.
    expect(relationsOf(both, "svc/domain", true).get("svc/main.go")).toBe("importer");
  });

  it("names what a file reaches, what reaches it, and what it owes", () => {
    const withOwed = {
      ...atlas(),
      files: atlas().files.map((file) =>
        file.path === "svc/main.go"
          ? {
              ...file,
              requires: [{ sibling: "svc/main_test.go", present: false, rule: "svc/requires" }],
            }
          : file,
      ),
    };

    const relations = relationsOf(withOwed, "svc/main.go", false);
    expect([...relations.entries()]).toEqual([
      ["svc/main.go", "focus"],
      ["svc/domain/repo.go", "dep"],
      ["svc/adapters/pg.go", "importer"],
      ["svc/main_test.go", "sibling"],
    ]);
  });

  it("treats a folder as everything under it", () => {
    const relations = relationsOf(atlas(), "svc/domain", true);
    expect(relations.get("svc/domain/repo.go")).toBe("within");
    expect(relations.get("svc/domain/model.go")).toBe("within");
    expect(relations.get("svc/main.go")).toBe("importer");
    expect(relationsOf(atlas(), null, false).size).toBe(0);
  });
});

describe("denialLabel", () => {
  it("says the targets, the names it judges there, and the files it is about", () => {
    const message = "No.";
    expect(denialLabel({ match: ["src/a/**", "src/b/**"], message })).toBe(
      "deny src/a/** | src/b/**",
    );
    expect(denialLabel({ match: [], builtin: ["std"], symbols: ["fs::**"], message })).toBe(
      "deny std: fs::**",
    );
    expect(
      denialLabel({
        match: [],
        external: ["lodash"],
        symbolsNot: ["get"],
        files: ["ui/**"],
        message,
      }),
    ).toBe("deny lodash: all but get in ui/**");
  });
});
