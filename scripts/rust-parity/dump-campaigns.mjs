#!/usr/bin/env node
// Dev-only (epic #162, #172): what the TypeScript engine makes of a repository's campaigns, as
// JSON, for the Rust campaigns crate's differential tests. It imports the built packages and
// changes none of them.
//
//   pnpm run build:packages
//   node scripts/rust-parity/dump-campaigns.mjs <case-dir>             # print one case
//   node scripts/rust-parity/dump-campaigns.mjs --write <corpus-dir>   # rewrite every expected.json
//
// A case is a directory holding `repo/`, a repository with an `architecture.json` (or an
// `architecture.config.mjs`, for functions written inline), and optionally
// `locale`, the `LC_ALL` it is answered under (`en_US.UTF-8` without one): a process has one
// locale, so `--write` runs each case in a process of its own. The policy is
// loaded as the CLI loads it — the TypeScript pack with the ast-grep matcher, the campaigns
// extension with the live report source and the `fn` terms' modules — and `expected.json` is:
//
//   - `load`: `{ ok: true }`, or `{ error }` with the refusal's message (`{ thrown }` for what
//     the oracle throws rather than returns), the repository's path written `<root>`;
//   - `lowered`: the campaigns as `lowerCampaigns` writes them, when the load succeeded;
//   - `campaigns`: per campaign, the files it sees, each objective's hits, `explain` lines and
//     measured parts per file, and the sectors its perimeter births.

import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const at = (pkg, file) => path.join(root, "packages", pkg, "build/esm", file);

const core = await import(at("core", "index.js"));
const { typescriptLanguage } = await import(at("typescript", "index.js"));
const { astGrepMatcher } = await import(at("ast-grep", "index.js"));
const { campaignsExtension } = await import(at("campaigns", "load/extension.js"));
const { loadCampaignFunctions } = await import(
  at("campaigns", "infrastructure/campaign-functions.js")
);
const { campaignsOf } = await import(at("campaigns", "load/campaign-policy.js"));
const { decodeCampaigns } = await import(at("campaigns", "load/decode.js"));
const { lowerCampaigns } = await import(at("campaigns", "manifest/lower.js"));
const { makeReportSourceLive } = await import(
  at("campaigns", "infrastructure/report-source-live.js")
);
const campaigns = await import(at("campaigns", "core/campaigns.js"));
const { discoverSectors } = await import(at("campaigns", "core/sectors.js"));
const Result = await import(path.join(root, "packages/core/node_modules/effect/dist/Result.js"));

const SKIPPED = new Set(["node_modules", ".architecture-campaigns", ".git"]);

const walk = (dir, prefix = "") =>
  readdirSync(dir).flatMap((name) => {
    if (SKIPPED.has(name)) return [];
    const full = path.join(dir, name);
    const relative = prefix === "" ? name : `${prefix}/${name}`;

    return statSync(full).isDirectory() ? walk(full, relative) : [relative];
  });

const plain = (value) => JSON.parse(JSON.stringify(value));

const scrub = (text, repoRoot) => text.split(repoRoot).join("<root>");

const rangeOf = (range) =>
  range === undefined || range === null
    ? null
    : { start: { ...range.start }, end: { ...range.end } };

const dumpCase = async (dir) => {
  const repoRoot = path.join(dir, "repo");
  const data = path.join(repoRoot, "architecture.json");
  const configPath = existsSync(data) ? data : path.join(repoRoot, "architecture.config.mjs");
  const read = await core.readManifestFile(configPath);
  const languages = [typescriptLanguage({ syntax: astGrepMatcher() })];
  let loaded;
  let imported;

  try {
    imported = await loadCampaignFunctions(configPath, read.manifest);
  } catch (cause) {
    return { load: { error: scrub(cause.message, repoRoot) } };
  }

  const { functions, manifest } = imported;

  try {
    loaded = core.loadPolicy({
      repoRoot,
      configPath,
      manifest,
      locate: read.locate,
      languages,
      fileSystem: core.makeFileSystemLive(repoRoot),
      extensions: [campaignsExtension({ functions, reports: makeReportSourceLive(repoRoot) })],
      now: 0,
    });
  } catch (cause) {
    return { load: { thrown: scrub(String(cause.message ?? cause), repoRoot) } };
  }

  if (Result.isFailure(loaded)) {
    return { load: { error: scrub(loaded.failure.message, repoRoot) } };
  }

  const policy = loaded.success;
  const family = campaignsOf(policy);
  const spec = decodeCampaigns(
    Object.fromEntries(
      ["campaigns", "ledger"].filter((key) => key in manifest).map((key) => [key, manifest[key]]),
    ),
    (_path, detail) => detail,
  );
  const lowered = lowerCampaigns(Result.getOrThrow(spec), policy.config, languages);

  const files = walk(repoRoot).sort();
  const known = new Set(languages.flatMap((one) => one.extensions));

  const inputOf = (file) => {
    const text = readFileSync(path.join(repoRoot, file), "utf8");

    return {
      file,
      text,
      facts: policy.extractor.factsOf(file, text),
      resolver: policy.resolver,
      fileSystem: policy.fileSystem,
      syntax: policy.syntax.parse(file, text),
      functions: family.functions,
      reports: family.reports,
    };
  };

  const dumpCampaign = (rule) => {
    const seen = files.filter(
      (file) =>
        rule.scope.some((pattern) => pattern.test(file)) &&
        (known.has(path.extname(file)) || rule.extensions.includes(path.extname(file))),
    );
    const objectives = {};

    for (const objective of rule.objectives) {
      const detect = campaigns.detectorOf(objective);
      const perFile = {};

      for (const file of seen) {
        const input = inputOf(file);
        const one = {};

        if (objective.detect !== null) {
          one.hits = campaigns.evaluateObjective(objective, input).map((hit) => ({
            subject: hit.violation.subject,
            range: rangeOf(hit.range),
          }));
        }

        if (detect !== null) one.explain = plain(campaigns.explainDetector(detect, input));

        if (objective.measure !== null && objective.measure.kind !== "command") {
          one.measured = plain(campaigns.measureFile(objective.measure, input));
        }

        perFile[file] = one;
      }

      objectives[objective.id] = perFile;
    }

    const perimeter = rule.perimeter;
    const index = discoverSectors(rule, {
      files: seen,
      readText: (file) => readFileSync(path.join(repoRoot, file), "utf8"),
      globToRegExp: core.globToRegExp,
      projects: perimeter?.kind === "nx" ? core.listWorkspaceProjects(repoRoot, ["."]) : [],
      perimeterMatches:
        perimeter?.kind === "match"
          ? (file) =>
              campaigns
                .candidatesOf(perimeter.detect, perimeter.unit, inputOf(file))
                .map((one) => one.key.split("#")[0] ?? one.key)
          : undefined,
    });

    return {
      id: rule.id,
      files: seen,
      objectives,
      sectors: [...index.sectors.values()].map((sector) => ({
        name: sector.name,
        roots: sector.roots,
        files: sector.files,
        marker: sector.marker,
        declaration: sector.declaration,
        unmatchedOwns: sector.unmatchedOwns ?? null,
      })),
      legacy: index.legacy,
      shared: index.shared,
      drift: index.drift,
      sectorOf: Object.fromEntries(seen.map((file) => [file, index.sectorOf(file)])),
    };
  };

  let dumped;

  try {
    dumped = family.campaignRules.map(dumpCampaign);
  } catch (cause) {
    return {
      load: { ok: true },
      lowered: plain(lowered),
      evaluation: { thrown: scrub(String(cause.message ?? cause), repoRoot) },
    };
  }

  return { load: { ok: true }, lowered: plain(lowered), campaigns: dumped };
};

const [first, second] = process.argv.slice(2);

if (first === "--write") {
  const corpus = path.resolve(second);

  for (const name of readdirSync(corpus).sort()) {
    const dir = path.join(corpus, name);

    if (!statSync(dir).isDirectory()) continue;
    const localeFile = path.join(dir, "locale");
    const locale = existsSync(localeFile) ? readFileSync(localeFile, "utf8").trim() : "en_US.UTF-8";

    writeFileSync(
      path.join(dir, "expected.json"),
      execFileSync(process.execPath, [fileURLToPath(import.meta.url), dir], {
        encoding: "utf8",
        env: { ...process.env, LC_ALL: locale },
        maxBuffer: 64 * 1024 * 1024,
      }),
    );
    console.log(`wrote ${name}`);
  }
} else {
  console.log(JSON.stringify(await dumpCase(path.resolve(first)), null, 2));
}
