import {
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import * as path from "node:path";

import { stringify as toYaml } from "yaml";

import { type FileContent, type Profile, typescript } from "./profile.js";

// A generated repository: the profile's support files, the stub packages, the
// source, and the manifest, under a temp directory outside this checkout.
//
// The directory is realpath'd because macOS's `/var` is a symlink to
// `/private/var`, and a resolver that realpaths its answers would otherwise
// hand back `../../..` paths for every edge.

export type ManifestFormat = "yaml" | "yml" | "json" | "mjs";

export const MANIFEST_FILENAMES: Readonly<Record<ManifestFormat, string>> = {
  yaml: "architecture.yaml",
  yml: "architecture.yml",
  json: "architecture.json",
  mjs: "architecture.config.mjs",
};

// A string is written verbatim; an object is serialized in the format.
export type ManifestContent = string | Readonly<Record<string, unknown>>;

export type RepoOptions = {
  readonly profile?: Profile;
  readonly files?: Readonly<Record<string, FileContent>>;
  // The externals the source uses, each with the subpaths it exposes.
  readonly packages?: Readonly<Record<string, ReadonlyArray<string>>>;
  readonly manifest?: ManifestContent;
  readonly manifestFormat?: ManifestFormat;
};

export type Repo = {
  readonly root: string;
  readonly profile: Profile;
  readonly path: (file: string) => string;
  readonly write: (file: string, content: FileContent) => void;
  readonly writeManifest: (content: ManifestContent, format?: ManifestFormat) => string;
  readonly read: (file: string) => string;
  // Every file under a folder, repo-relative.
  readonly list: (folder: string) => ReadonlyArray<string>;
  readonly exists: (file: string) => boolean;
  readonly remove: (file: string) => void;
  readonly dispose: () => void;
};

export const renderManifest = (content: ManifestContent, format: ManifestFormat): string => {
  if (typeof content === "string") return content;

  switch (format) {
    case "yaml":
    case "yml":
      return toYaml(content);
    case "json":
      return `${JSON.stringify(content, null, 2)}\n`;
    case "mjs":
      return `export default ${JSON.stringify(content, null, 2)};\n`;
  }
};

export const createRepo = (options: RepoOptions = {}): Repo => {
  const profile = options.profile ?? typescript;
  const root = realpathSync(mkdtempSync(path.join(tmpdir(), "goodbones-e2e-")));

  const at = (file: string): string => path.join(root, file);

  const writeText = (file: string, text: string): void => {
    mkdirSync(path.dirname(at(file)), { recursive: true });
    writeFileSync(at(file), text);
  };

  // The source files written so far, which the profile's derived files follow.
  const sources = new Set<string>();

  const derive = (): void => {
    for (const [file, text] of Object.entries(profile.derived([...sources].sort()))) {
      writeText(file, text);
    }
  };

  const write = (file: string, content: FileContent): void => {
    writeText(file, typeof content === "string" ? content : profile.render(content));

    if (!file.endsWith(profile.extension) || sources.has(file)) return;
    sources.add(file);
    derive();
  };

  const writeManifest = (content: ManifestContent, format: ManifestFormat = "yaml"): string => {
    const file = MANIFEST_FILENAMES[format];
    writeText(file, renderManifest(content, format));

    return file;
  };

  for (const [file, text] of Object.entries(profile.support(options.packages ?? {}))) {
    writeText(file, text);
  }

  for (const [file, content] of Object.entries(options.files ?? {})) write(file, content);

  if (options.manifest !== undefined) writeManifest(options.manifest, options.manifestFormat);

  return {
    root,
    profile,
    path: at,
    write,
    writeManifest,
    read: (file) => readFileSync(at(file), "utf8"),
    list: (folder) =>
      readdirSync(at(folder), { recursive: true, withFileTypes: true })
        .filter((one) => one.isFile())
        .map((one) => path.relative(root, path.join(one.parentPath, one.name)))
        .sort(),
    exists: (file) => existsSync(at(file)),
    remove: (file) => {
      rmSync(at(file), { force: true, recursive: true });

      for (const one of sources) {
        if (one === file || one.startsWith(`${file}/`)) sources.delete(one);
      }

      derive();
    },
    dispose: () => {
      // Dev-only: `E2E_KEEP_FIXTURES=<dir>` copies each fixture there, as it stands when its
      // scenario ends, to look at. Unset, nothing changes.
      const keep = process.env.E2E_KEEP_FIXTURES;

      if (keep !== undefined && keep !== "") {
        cpSync(root, path.join(keep, path.basename(root)), {
          recursive: true,
          verbatimSymlinks: true,
        });
      }

      rmSync(root, { force: true, recursive: true });
    },
  };
};
