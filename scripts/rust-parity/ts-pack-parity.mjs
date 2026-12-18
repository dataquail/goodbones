#!/usr/bin/env node
// Dev-only (epic #162): the TypeScript pack's differential test over any repository. Dumps what
// the TypeScript pack reads and resolves (`ts-pack-dump.mjs`, whose arguments this takes), then
// answers the same files through the Rust pack (`cargo run --example ts_pack_parity`), which
// prints every difference and exits non-zero on any.
//
//   pnpm run parity:ts-pack -- <root> [--within <dir>]… [--widen <.ext>]… [--scopes <json>]
//
// Rust is keg-only on the maintainer's machine: put `/opt/homebrew/opt/rustup/bin` on PATH first.

import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const directory = mkdtempSync(path.join(tmpdir(), "goodbones-ts-pack-parity-"));
const dump = path.join(directory, "dump.jsonl");

const run = (command, args) => {
  const outcome = spawnSync(command, args, { stdio: "inherit" });

  return outcome.status ?? 1;
};

const args = process.argv.slice(2).filter((arg) => arg !== "--");
let status = run(process.execPath, [path.join(here, "ts-pack-dump.mjs"), ...args, "--out", dump]);

if (status === 0) {
  status = run("cargo", [
    "run",
    "--quiet",
    "--locked",
    "--package",
    "goodbones-typescript",
    "--example",
    "ts_pack_parity",
    "--",
    dump,
  ]);
}

rmSync(directory, { force: true, recursive: true });
process.exit(status);
