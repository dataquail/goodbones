import { readFileSync } from "node:fs";

import { afterAll, describe, expect, it } from "vitest";
import { parse as fromYaml } from "yaml";

import { type CheckJson, cli } from "../cli.js";
import { rust, typescript } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// A rule over what the strings of a file name. The two entries are those that members.mdx shows.

const PAGE = new URL(
  "../../../website/src/content/docs/architecture-rules/manifest/members.mdx",
  import.meta.url,
);

const section = readFileSync(PAGE, "utf8").split("\n## Strings\n")[1]?.split("\n## ")[0] ?? "";

const shown = [...section.matchAll(/```yaml\n([\s\S]*?)```/g)].map(
  (one) => fromYaml(one[1] ?? "") as Readonly<Record<string, Readonly<Record<string, unknown>>>>,
);

const ORDERS = "src/modules/orders/lib.rs";

const repoOver = (
  modules: Readonly<Record<string, Readonly<Record<string, unknown>>>> | undefined,
  scope: unknown = rust.scope,
): Repo =>
  createRepo({
    profile: rust,
    files: {
      "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\nedition = "2024"\n',
      "src/lib.rs": "",
      [ORDERS]: "",
    },
    manifest: {
      resolve: { scopes: [scope], unresolved: "off" },
      tree: Object.fromEntries(
        Object.entries(modules ?? {}).map(([key, node]) => [key, { layout: "open", ...node }]),
      ),
    },
  });

const subjects = (repo: Repo): ReadonlyArray<string | null> => {
  const json = JSON.parse(cli(repo, ["check", "src", "--json"]).stdout) as CheckJson;

  return json.violations.map((one) => one.subject).sort();
};

describe("the example of the docs about topics", () => {
  const repo = repoOver(shown[0]);

  afterAll(repo.dispose);

  // The table under the example.
  const rows = [...section.matchAll(/^\| `(".*")` +\| (.*?) *\|$/gm)].map(
    (one) => [one[1] ?? "", /^`([^`]*)`/.exec(one[2] ?? "")?.[1]] as const,
  );

  it("has its table", () => {
    expect(rows).toHaveLength(6);
    expect(rows.filter(([, name]) => name !== undefined)).toHaveLength(2);
  });

  it.each(rows)("answers %s as the table does", (text, name) => {
    repo.write(ORDERS, `const A: &str = ${text};\n`);
    expect(subjects(repo)).toEqual(name === undefined ? [] : [name]);
  });

  it("reports a name once a file, and no string of another kind", () => {
    const topic = '"topic:users/made"';
    repo.write(ORDERS, `const A: &str = ${topic};\nfn f() { g!(${topic}) }\n`);
    expect(subjects(repo)).toEqual(["users/made"]);
    repo.write(
      ORDERS,
      `/// ${topic}\n#[a(${topic})]\nstruct S;\n#[cfg(test)]\nfn f() { ${topic}; }\n`,
    );
    expect(subjects(repo)).toEqual([]);
  });
});

describe("the example of the docs about SQL", () => {
  const repo = repoOver(shown[1]);

  afterAll(repo.dispose);

  it.each([
    ["select * from Users.t", ["users.t"]],
    ["SELECT * FROM orders.t JOIN generate(1) ON true", []],
    ["INSERT INTO t(id) VALUES (1)", [".t"]],
    ["WITH a AS (SELECT 1), b AS (SELECT 2) SELECT * FROM a JOIN b ON true", []],
    ["SELECT 1 /* FROM users.t */ FROM orders.t -- FROM users.t", []],
    ["failed to read from cache", []],
  ])("judges %s", (text, expected) => {
    repo.write(ORDERS, `const A: &str = "${text}";\n`);
    expect(subjects(repo)).toEqual(expected);
  });
});

describe("an entry over strings that could never report", () => {
  const LOWER = { find: { regex: "@(?<who>[a-z]+)", as: "@{who|lower}" } };

  const entry = {
    message: "m",
    subject: "literals",
    extract: { find: { regex: "@(?<who>[a-z]+)", as: "@{who}" } },
    probe: { source: 'const A: &str = "@zz";', name: "@zz" },
  };

  const refusal = (patch: Readonly<Record<string, unknown>>, scope?: unknown): string => {
    const repo = repoOver({ "src/": { members: [{ ...entry, ...patch }] } }, scope);
    const { code, stderr } = cli(repo, ["check", "src"]);
    repo.dispose();
    expect(code).not.toBe(0);

    return stderr;
  };

  it.each([
    [{ extract: undefined }, "states no `extract`"],
    [{ probe: undefined }, "no `probe`"],
    [{ subject: "calls" }, "has names already"],
    [{ declares: ["type"] }, "states `declares`"],
    [{ allow: ["zz"] }, "gives no such name"],
    [{ match: ["@zz", "@Zz*"], extract: LOWER }, "gives no such name"],
    [{ in: ["er", "#[error]"] }, "Write `error`"],
    [{ listedIn: { file: "src/a.rs", subject: "literals", in: "a(b)" } }, "in its `listedIn`"],
    [{ allow: ["@zz"] }, "do not report their own probe"],
    [{ kinds: ["doc"] }, "do not report their own probe"],
    [{ kinds: ["predicate"] }, "`literals` has the kinds code, doc, nameValue, list"],
  ])("is refused: %j", (patch, why) => {
    expect(refusal(patch)).toContain(why);
  });

  it("is refused of a language without the subject", () => {
    expect(refusal({}, typescript.scope)).toContain("literals");
  });
});
