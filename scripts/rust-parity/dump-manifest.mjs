#!/usr/bin/env node
// Dev-only (epic #162, Decision 1): what the TypeScript engine makes of a manifest, as JSON, for
// the Rust core's differential tests. It imports the built packages and changes none of them.
//
//   pnpm exec nx run-many -t build -p @goodbones/core @goodbones/typescript
//   node scripts/rust-parity/dump-manifest.mjs <dir> [manifest]      # print one case
//   node scripts/rust-parity/dump-manifest.mjs --write <corpus-dir>   # rewrite every expected.json
//
// A case is a directory holding a manifest (discovered as the CLI discovers one, or named in
// `case.json` as `{ "manifest": "<file>" }`) and whatever it includes. The manifest is read with
// the working directory at the case, so every path in a message is relative to it, as the Rust
// test reads it.
//
// The core is loaded with the TypeScript pack, whose resolver is replaced by one that answers
// nothing (building a resolver is the pack's business, #167), and with a stand-in for the
// campaigns family that claims `campaigns` and `ledger` and decodes them to themselves (the
// family is #172's). Every snippet an authored probe parses is recorded with what the pack read
// out of it, so the Rust test's fake extractor answers the same.

// A `!!timestamp` key is stringified in the process's time zone; the Rust engine reads it as UTC.
process.env.TZ = "UTC";
process.removeAllListeners("warning");

import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const core = await import(path.join(root, "packages/core/build/esm/index.js"));
const pack = await import(path.join(root, "packages/typescript/build/esm/index.js"));

const Result = await import(path.join(root, "packages/core/node_modules/effect/dist/Result.js"));

const plain = (value) => JSON.parse(JSON.stringify(value));

const factsJson = (facts) => ({
  specifiers: [...facts.specifiers],
  bindings: [...facts.bindings.entries()].map(([specifier, bindings]) => [specifier, bindings]),
  memberSites: facts.memberSites,
  exportSites: facts.exportSites,
});

const languageOf = (parsed) => {
  const real = pack.typescriptLanguage();

  return {
    ...real,
    extractor: {
      factsOf: (file, text) => {
        const facts = real.extractor.factsOf(file, text);
        parsed.push({ file, source: text, facts: factsJson(facts) });

        return facts;
      },
    },
    makeResolver: () => Result.succeed({ resolve: () => Result.fail(undefined) }),
  };
};

// The stand-in for @goodbones/campaigns: it claims the family's keys and loads nothing.
const campaignsStandIn = {
  id: "campaigns",
  manifestKeys: ["campaigns", "ledger"],
  decode: (slice) => Result.succeed(slice),
  load: () => Result.succeed({ value: null }),
};

const messageOf = (error) => (error instanceof Error ? error.message : String(error));

export const dumpCase = async (dir) => {
  const options = existsSync(path.join(dir, "case.json"))
    ? JSON.parse(readFileSync(path.join(dir, "case.json"), "utf8"))
    : {};

  const previous = process.cwd();
  const parsed = [];
  process.chdir(dir);

  try {
    const configPath = options.manifest ?? path.basename(core.findManifestFile("."));

    const read = await core.readManifestFile(configPath);
    const languages = [languageOf(parsed)];

    const input = {
      repoRoot: ".",
      configPath,
      manifest: read.manifest,
      locate: read.locate,
      languages,
      fileSystem: core.makeFileSystemLive("."),
      extensions: options.campaigns === false ? [] : [campaignsStandIn],
      uninstalled: options.uninstalled ?? [],
      now: 0,
    };

    const loaded = core.loadPolicy(input);

    if (loaded._tag === "Failure") {
      return {
        files: read.files.map((one) => path.relative(".", one)),
        error: loaded.failure.message,
        probeFacts: parsed,
      };
    }

    const policy = loaded.success;
    const decoded = core.decodeManifest(configPath, read.manifest, {
      locate: read.locate,
      extensions: input.extensions,
    });
    const lowered = core.lowerManifest(policy.config, languages, {
      substitutions: decoded.success.substitutions,
    });

    return {
      files: read.files.map((one) => path.relative(".", one)),
      config: plain(policy.config),
      notices: policy.notices,
      lowered: plain(lowered),
      probeFacts: parsed,
    };
  } catch (error) {
    // A thrown refusal: a file that does not read or include, or a sentence lowering throws.
    return { error: messageOf(error), thrown: error?._tag ?? "Error", probeFacts: parsed };
  } finally {
    process.chdir(previous);
  }
};

const isCase = (dir) =>
  existsSync(path.join(dir, "case.json")) ||
  readdirSync(dir).some((name) => /^architecture\.(ya?ml|json|config\.mjs)$/.test(name));

const casesUnder = (dir) =>
  readdirSync(dir)
    .map((name) => path.join(dir, name))
    .filter((one) => statSync(one).isDirectory())
    .flatMap((one) => (isCase(one) ? [one] : casesUnder(one)));

// The core is handed a relative manifest path here, and `path.resolve` makes an included file's
// absolute against the working directory, which is the case's folder. A host hands it an absolute
// path, so that prefix is where the case sits on this machine, not behaviour: it is taken out.
const portable = (dumped, dir) =>
  JSON.parse(JSON.stringify(dumped).split(`${dir}${path.sep}`).join(""));

const [first, second] = process.argv.slice(2);

if (first === "--write") {
  for (const dir of casesUnder(path.resolve(second))) {
    const dumped = portable(await dumpCase(dir), dir);
    writeFileSync(path.join(dir, "expected.json"), `${JSON.stringify(dumped, null, 2)}\n`);
    process.stdout.write(
      `${path.relative(root, dir)}: ${dumped.error === undefined ? "loads" : "refused"}\n`,
    );
  }
} else if (first !== undefined) {
  const dir = path.resolve(first);
  if (second !== undefined) {
    writeFileSync(path.join(dir, "case.json"), JSON.stringify({ manifest: second }));
  }
  process.stdout.write(`${JSON.stringify(portable(await dumpCase(dir), dir), null, 2)}\n`);
} else {
  process.stderr.write("usage: dump-manifest.mjs <case-dir> | --write <corpus-dir>\n");
  process.exitCode = 2;
}
