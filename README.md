# goodbones

Architecture enforcement, and multi-step mechanical refactors, for many languages: TypeScript and
Rust today. You write how your repository is meant to be built in one manifest, `architecture.yaml`,
and one binary, `goodbones`, holds every change to it.

📖 **[Documentation](https://dataquail.github.io/goodbones)**

## Install

Commit a copy of the install script, and run it from `prepare`, or from whatever sets a checkout up. It
needs neither Node nor Rust, and a repeat uses no network:

```sh
mkdir -p scripts
curl -fsSL https://github.com/dataquail/goodbones/releases/download/v0.6.0/install.sh -o scripts/install-goodbones.sh
sh scripts/install-goodbones.sh --version 0.6.0 --to node_modules/.bin
```

[Installation](https://dataquail.github.io/goodbones/architecture-rules/getting-started/installation/)
has the other ways: a repository without Node, CI, and a single install on your machine. There are
binaries for macOS and Linux, and none for Windows outside WSL.

## Use

```yaml
# architecture.yaml
resolve:
  scopes:
    - { files: "", language: typescript, options: { tsconfig: tsconfig.json } }
tree:
  "src/domain/":
    imports:
      message: "domain/ may not reach the framework."
      allow: ["src/domain/**"]
    children:
      "*.ts": {}
```

```sh
goodbones check src     # fails on every import, export, name or file the manifest does not allow
goodbones campaigns src # where each refactor stands, and what is left of it
goodbones browse src    # both, drawn as a page that follows your edits
```

Installed as above, `goodbones` is on `PATH` in your `package.json` scripts; from a shell, run
`node_modules/.bin/goodbones`. [`goodbones test`](https://dataquail.github.io/goodbones/architecture-rules/enforcement/test/)
holds the manifest to what you write in `architecture.test.yaml`: the imports and the planted source it
should allow, and those it should refuse.

Name the folder your code is in: the default is `packages`
([#301](https://github.com/dataquail/goodbones/issues/301)). `goodbones --help` lists the other verbs.
`goodbones-lsp`, in the same archive, shows the findings in
[your editor](https://dataquail.github.io/goodbones/language-server/introduction/).

## Repository layout

```
crates/         the engine, the `goodbones` bin and the language server
browser/        the page `goodbones browse` serves, embedded in the bin
e2e/            the end-to-end suite, over the bin
schema/         the published JSON Schemas
website/        Astro + Starlight documentation site (GitHub Pages)
scripts/        the release's scripts, the local oxlint rules, and the docs site's checks
```

## Development

It needs the Rust toolchain `rust-toolchain.toml` pins, a C compiler, cargo-deny 0.22.2, Node and pnpm.

```sh
pnpm install

pnpm lint                 # oxlint over the page and the end-to-end suite, type-aware
pnpm run test             # the page's tests
pnpm run check            # typecheck, and build the page and the docs site
pnpm run check:rust       # fmt, clippy, tests, the repository's own policy, cargo-deny
pnpm run precommit        # all of the above

pnpm run e2e              # generated repositories through the release build
pnpm run browse           # the two browsers over this repository

pnpm run dev:website      # docs site at localhost:4321
pnpm run build:website
```

A plain `cargo build` needs no Node, and its `browse` has no page to serve. For one that does:
`pnpm run build:page`, then `cargo build -p goodbones-cli --features page`.

`architecture.yaml` is a real policy over `crates/` and `browser/`, Rust and TypeScript in one
manifest: `pnpm run lint:architecture`. [RELEASE.md](RELEASE.md) says how a version is released.

Commits follow the [conventional-commit](https://www.conventionalcommits.org) format; commitlint
enforces it on every commit and in CI.

## License

MIT
