#!/usr/bin/env node
// Dev-only (epic #162): turns the manifests capture-e2e.config.mjs recorded into corpus cases
// under crates/goodbones-core/tests/fixtures/manifests/e2e/, one per distinct manifest, written
// as YAML by the core's own formatter. Then rerun dump-manifest.mjs --write over the corpus.
//
//   node scripts/rust-parity/import-e2e-manifests.mjs [records.jsonl]
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const core = await import(path.join(root, "packages/core/build/esm/index.js"));
const records = process.argv[2] ?? path.join(tmpdir(), "e2e-manifests.jsonl");
const corpus = path.join(root, "crates/goodbones-core/tests/fixtures/manifests/e2e");

const cases = new Map();

for (const line of readFileSync(records, "utf8").split("\n")) {
  if (line.trim() === "") continue;
  const record = JSON.parse(line);
  const yaml = core.formatManifestYaml(record.content);
  const hash = createHash("sha256").update(yaml).digest("hex").slice(0, 8);
  const name = `${record.file.replace(/\.test\.ts$/, "")}-${hash}`;

  if (![...cases.values()].some((one) => one.hash === hash)) {
    cases.set(name, { hash, yaml, test: record.test });
  }
}

rmSync(corpus, { recursive: true, force: true });

for (const [name, { test, yaml }] of [...cases.entries()].sort()) {
  mkdirSync(path.join(corpus, name), { recursive: true });
  writeFileSync(path.join(corpus, name, "architecture.yaml"), `# e2e: ${test}\n${yaml}`);
}

process.stdout.write(`${String(cases.size)} cases written under ${path.relative(root, corpus)}\n`);
