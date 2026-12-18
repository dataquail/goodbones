import * as path from "node:path";

// The seam a second language fills. A scenario speaks in files, a manifest
// and CLI output; the profile is the one place that knows how a file which
// imports these and exports those is spelled, what a repository of the
// language needs beside its source, and how an external package is stubbed so
// resolution runs the way it does anywhere. Adding a language to this suite is
// adding a profile and a `resolve.scopes` entry; the scenarios do not change.

export type ImportSpec =
  // A side-effect import: an edge with no bindings.
  | string
  // Named bindings — the form the `exports` family judges.
  | { readonly from: string; readonly names: ReadonlyArray<string> }
  // The whole module under one name.
  | { readonly from: string; readonly namespace: string };

export type Declaration =
  // A declared shape with these members — what a `members` rule about
  // `subject: members` reads.
  | { readonly type: string; readonly members: ReadonlyArray<string> }
  // A bare call by this name — what `subject: calls` reads.
  | { readonly calls: string };

export type FileSpec = {
  readonly imports: ReadonlyArray<ImportSpec>;
  readonly exports: ReadonlyArray<string>;
  readonly declares: ReadonlyArray<Declaration>;
};

// A literal source, or a spec the profile renders.
export type FileContent = string | FileSpec;

export type Profile = {
  // The manifest's `language`.
  readonly language: string;
  readonly extension: string;
  readonly render: (spec: FileSpec) => string;
  // Files a repository of this language needs beside its source, given the
  // external packages it uses, each with the subpaths it exposes: a stub under
  // the repository's own `node_modules/`, a line in a manifest.
  readonly support: (
    packages: Readonly<Record<string, ReadonlyArray<string>>>,
  ) => Readonly<Record<string, string>>;
  // Files derived from which source files there are, rewritten as they come and
  // go: a module tree some file must declare. Empty for a language whose files
  // are modules by existing.
  readonly derived: (files: ReadonlyArray<string>) => Readonly<Record<string, string>>;
  // The `resolve.scopes` entry a manifest over such a repository names.
  readonly scope: Readonly<Record<string, unknown>>;
  // The manifest `infer` resolves through, for a language it cannot find the
  // resolver's options of by itself. `null` where it needs none: with no
  // manifest, `infer` looks for a tsconfig.
  readonly bootstrap: Readonly<Record<string, unknown>> | null;
  // How one repo-relative file names another.
  readonly specifier: (from: string, to: string) => string;
  // How a file names an external package (`zod`) or a subpath of one
  // (`effect/Schema`).
  readonly external: (named: string) => string;
};

export const source = (spec: Partial<FileSpec>): FileSpec => ({
  imports: [],
  exports: [],
  declares: [],
  ...spec,
});

export const imports = (...specs: ReadonlyArray<ImportSpec>): FileSpec =>
  source({ imports: specs });

export const exports = (...names: ReadonlyArray<string>): FileSpec => source({ exports: names });

export const declares = (...declarations: ReadonlyArray<Declaration>): FileSpec =>
  source({ declares: declarations });

const renderTypeScript = (spec: FileSpec): string => {
  const lines: Array<string> = [];

  for (const one of spec.imports) {
    if (typeof one === "string") lines.push(`import "${one}";`);
    else if ("names" in one) lines.push(`import { ${one.names.join(", ")} } from "${one.from}";`);
    else lines.push(`import * as ${one.namespace} from "${one.from}";`);
  }

  for (const name of spec.exports) lines.push(`export const ${name} = 1;`);

  for (const declaration of spec.declares) {
    if ("type" in declaration) {
      const members = declaration.members.map((member) => `${member}(): void`).join("; ");
      lines.push(`export type ${declaration.type} = { ${members} };`);
    } else {
      lines.push(`${declaration.calls}();`);
    }
  }

  if (lines.length === 0) lines.push("export {};");

  return `${lines.join("\n")}\n`;
};

const stubPackage = (
  name: string,
  subpaths: ReadonlyArray<string>,
): Readonly<Record<string, string>> => ({
  [`node_modules/${name}/package.json`]: `${JSON.stringify(
    {
      name,
      version: "1.0.0",
      type: "module",
      exports: {
        ".": "./index.js",
        ...Object.fromEntries(subpaths.map((subpath) => [`./${subpath}`, `./${subpath}.js`])),
      },
    },
    null,
    2,
  )}\n`,
  [`node_modules/${name}/index.js`]: "export const index = 1;\n",
  ...Object.fromEntries(
    subpaths.map((subpath) => [
      `node_modules/${name}/${subpath}.js`,
      `export const ${subpath.replaceAll(/\W/g, "_")} = 1;\n`,
    ]),
  ),
});

export const typescript: Profile = {
  language: "typescript",
  extension: ".ts",
  render: renderTypeScript,
  support: (packages) => ({
    "package.json": `${JSON.stringify({ name: "fixture", private: true, type: "module" }, null, 2)}\n`,
    "tsconfig.json": `${JSON.stringify({ compilerOptions: { baseUrl: "." } }, null, 2)}\n`,
    ...Object.fromEntries(
      Object.entries(packages).flatMap(([name, subpaths]) =>
        Object.entries(stubPackage(name, subpaths)),
      ),
    ),
  }),
  derived: () => ({}),
  scope: { files: "", language: "typescript", options: { tsconfig: "tsconfig.json" } },
  bootstrap: null,
  specifier: (from, to) => {
    const relative = path.posix.relative(path.posix.dirname(from), to);

    return relative.startsWith(".") ? relative : `./${relative}`;
  },
  external: (named) => named,
};

const renderRust = (spec: FileSpec): string => {
  const lines: Array<string> = [];

  for (const one of spec.imports) {
    if (typeof one === "string") lines.push(`use ${one} as _;`);
    else if ("names" in one) lines.push(`use ${one.from}::{${one.names.join(", ")}};`);
    else lines.push(`use ${one.from} as ${one.namespace};`);
  }

  for (const name of spec.exports) lines.push(`pub fn ${name}() {}`);

  const calls: Array<string> = [];

  for (const declaration of spec.declares) {
    if ("type" in declaration) {
      const members = declaration.members.map((member) => `fn ${member}(&self);`).join(" ");
      lines.push(`pub trait ${declaration.type} { ${members} }`);
    } else {
      calls.push(`${declaration.calls}();`);
    }
  }

  // Rust has no statement outside a body.
  if (calls.length > 0) lines.push(`fn calls() { ${calls.join(" ")} }`);

  return `${lines.join("\n")}\n`;
};

type Modules = Map<string, Modules | null>;

// `lib.rs` at the repository's root declares every other file through inline
// modules named for its folders, so a scenario's folders need no `mod.rs` and
// the folder it walks holds only the files it wrote: `src/auth/model.rs` is
// `crate::src::auth::model`, found where rustc looks for it.
const crateRoot = (files: ReadonlyArray<string>): string => {
  const root: Modules = new Map();

  for (const file of files) {
    const segments = file.replace(/\.rs$/u, "").split("/");
    const name = segments.pop() ?? "";
    let at = root;

    for (const segment of segments) {
      const inside = at.get(segment) ?? (new Map() as Modules);
      at.set(segment, inside);
      at = inside;
    }

    at.set(name, at.get(name) ?? null);
  }

  const render = (modules: Modules, indent: string): string =>
    [...modules]
      .map(([name, inside]) =>
        inside === null
          ? `${indent}pub mod ${name};\n`
          : `${indent}pub mod ${name} {\n${render(inside, `${indent}    `)}${indent}}\n`,
      )
      .join("");

  return render(root, "");
};

export const rust: Profile = {
  language: "rust",
  extension: ".rs",
  render: renderRust,
  // An external is a registry dependency: a path dependency inside the
  // repository is a local crate (ADR 3), and nothing here builds, so the
  // version is never fetched. The targets are off so that a file called
  // `src/main.rs` is a module like any other.
  support: (packages) => ({
    "Cargo.toml": [
      "[package]",
      'name = "fixture"',
      'version = "0.0.0"',
      'edition = "2024"',
      "autobins = false",
      "",
      "[lib]",
      'path = "lib.rs"',
      "",
      "[dependencies]",
      ...Object.keys(packages).map((name) => `${name} = "1"`),
      "",
    ].join("\n"),
  }),
  derived: (files) => ({ "lib.rs": crateRoot(files) }),
  scope: { files: "", language: "rust" },
  bootstrap: {
    resolve: { scopes: [{ files: "", language: "rust" }], unresolved: "error" },
    tree: {},
  },
  specifier: (_, to) => `crate::${to.replace(/\.rs$/u, "").replaceAll("/", "::")}`,
  external: (named) => named.replaceAll("/", "::"),
};
