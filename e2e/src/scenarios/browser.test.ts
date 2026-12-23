import { readFileSync } from "node:fs";
import * as path from "node:path";

import { afterAll, beforeAll, describe, expect, it, onTestFinished } from "vitest";

import { cli, ROOT, start } from "../cli.js";
import {
  EVERY_FAMILY_ROOTS,
  everyFamilyFiles,
  everyFamilyManifest,
} from "../fixtures/every-family.js";
import { exports } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// The browser, from the page the bin carries: `browse build` writes it with the
// three documents beside it, and `browse` serves the same and says when the
// repository changes.

type AtlasJson = {
  readonly version: number;
  readonly name: string;
  readonly files: ReadonlyArray<{ readonly path: string; readonly walked: boolean }>;
  readonly edges: ReadonlyArray<unknown>;
  readonly manifest: { readonly nodes: ReadonlyArray<unknown> };
};

type CampaignsJson = {
  readonly campaigns: ReadonlyArray<{
    readonly id: string;
    readonly sectors: ReadonlyArray<unknown>;
  }>;
  readonly nudge: unknown;
};

type StatusJson = { readonly live: boolean };

// What the feed says of a change.
type ChangeJson = { readonly files: ReadonlyArray<string>; readonly at: string };

const ENDING = ["SIGINT", "SIGTERM", "SIGHUP"] as const;

let repo: Repo;

beforeAll(() => {
  repo = createRepo({ files: everyFamilyFiles });
  repo.writeManifest(everyFamilyManifest(repo.profile));
});

afterAll(() => {
  repo.dispose();
});

type Documents = {
  readonly atlas: AtlasJson;
  readonly campaigns: CampaignsJson;
  readonly status: StatusJson;
};

const documentOf = <Name extends keyof Documents>(from: Repo, name: Name): Documents[Name] =>
  JSON.parse(from.read(`out/__goodbones/${name}.json`)) as Documents[Name];

// What a server says as it says it: resolves with all of it so far, once that
// is `enough`. The test's own timeout is what gives up.
const listenTo = (stream: AsyncIterable<Uint8Array | string>) => {
  const chunks = stream[Symbol.asyncIterator]();
  const decoder = new TextDecoder();
  let said = "";

  return async (enough: (said: string) => boolean): Promise<string> => {
    while (!enough(said)) {
      const next = await chunks.next();

      if (next.done === true) throw new Error(`it ended after:\n${said}`);
      said += typeof next.value === "string" ? next.value : decoder.decode(next.value);
    }

    return said;
  };
};

const holds =
  (wanted: string) =>
  (said: string): boolean =>
    said.includes(wanted);

// Whether a feed has told of `file` since `edited`, this many times. A change
// that names a folder stands for what is in it, `""` being the repository: macOS
// may say no more of a new file. One that names nothing stands for any: the
// system lost count. The page reads everything again at each.
const tellsOf =
  (file: string, edited: Date, times: number) =>
  (said: string): boolean =>
    said
      .split("\n\n")
      // The last is not whole yet, or is empty.
      .slice(0, -1)
      .flatMap((event) => /^event: changed\ndata: (.+)$/mu.exec(event)?.[1] ?? [])
      .map((data) => JSON.parse(data) as ChangeJson)
      .filter(
        ({ at, files }) =>
          new Date(at) >= edited &&
          (files.length === 0 ||
            files.some((one) => one === "" || one === file || file.startsWith(`${one}/`))),
      ).length >= times;

describe("browser", { concurrent: false }, () => {
  it("writes the page and its documents as a static export", () => {
    const run = cli(repo, ["browse", "build", "--out", "out", ...EVERY_FAMILY_ROOTS]);
    expect(run.code, run.stderr).toBe(0);
    expect(run.stdout).toContain("wrote out:");
    expect(repo.read("out/index.html")).toContain("/_astro/");

    const atlas = documentOf(repo, "atlas");
    expect(atlas.version).toBe(1);
    expect(atlas.name).toBe(path.basename(repo.root));
    expect(atlas.files.length).toBeGreaterThan(0);
    expect(atlas.files.every((file) => file.walked)).toBe(true);
    expect(atlas.edges.length).toBeGreaterThan(0);
    expect(atlas.manifest.nodes.length).toBeGreaterThan(0);

    const view = documentOf(repo, "campaigns");
    expect(view.campaigns.map((one) => one.id)).toEqual(["legacy-to-modern"]);
    expect(view.campaigns[0]?.sectors.length).toBeGreaterThan(0);
    // A static export runs no git: the nudge is the served page's alone.
    expect(view.nudge).toBeNull();

    expect(documentOf(repo, "status").live).toBe(false);
  });

  it("exports a repository that declares no campaign", () => {
    const { campaigns: _campaigns, ...rest } = everyFamilyManifest(repo.profile);
    const without = createRepo({ files: everyFamilyFiles, manifest: rest });

    try {
      const run = cli(without, ["browse", "build", "--out", "out", ...EVERY_FAMILY_ROOTS]);
      expect(run.code, run.stderr).toBe(0);
      expect(documentOf(without, "atlas").files.length).toBeGreaterThan(0);
      expect(documentOf(without, "campaigns").campaigns).toEqual([]);
    } finally {
      without.dispose();
    }
  });

  it("serves the page, and says when a file changes", async () => {
    const live = createRepo({ files: everyFamilyFiles });
    live.writeManifest(everyFamilyManifest(live.profile));
    const server = start(live, ["browse", "--port", "0", ...EVERY_FAMILY_ROOTS]);
    const feed = new AbortController();

    const stop = (): void => {
      server.kill("SIGKILL");
    };

    // A signal ends a process without its `exit` event, so each is heard, and
    // then sent again to end this one as it would have.
    const stopOn = (signal: NodeJS.Signals): void => {
      stop();
      process.kill(process.pid, signal);
    };

    // However the test ends, by its timeout too, and if this process exits or is
    // told to end first. Only a SIGKILL of this process leaves the server
    // running, since nothing here runs then.
    process.once("exit", stop);

    for (const signal of ENDING) process.once(signal, stopOn);
    onTestFinished(() => {
      feed.abort();
      stop();
      process.off("exit", stop);

      for (const signal of ENDING) process.off(signal, stopOn);

      live.dispose();
    });

    const served = await listenTo(server.stdout)(holds("watching for changes"));
    const url = /http:\/\/[^\s/]+/u.exec(served)?.[0];
    expect(url, served).toBeDefined();

    const get = async (at: string): Promise<Response> => {
      const answer = await fetch(`${url ?? ""}/${at}`);
      expect(answer.status, at).toBe(200);

      return answer;
    };

    expect(await (await get("")).text()).toContain("/_astro/");

    const filesOf = async (): Promise<ReadonlyArray<string>> =>
      ((await (await get("__goodbones/atlas.json")).json()) as AtlasJson).files.map(
        (file) => file.path,
      );

    expect(await filesOf()).not.toContain("src/pure/added.ts");
    const view = (await (await get("__goodbones/campaigns.json")).json()) as CampaignsJson;
    expect(view.campaigns.map((one) => one.id)).toEqual(["legacy-to-modern"]);
    const status = (await (await get("__goodbones/status.json")).json()) as StatusJson;
    expect(status.live).toBe(true);

    const events = await fetch(`${url ?? ""}/__goodbones/events`, { signal: feed.signal });

    if (events.body === null) throw new Error("the feed has no body");
    const hear = listenTo(events.body);
    await hear(holds("event: hello"));
    const edited = new Date();
    live.write("src/pure/added.ts", exports("added"));
    let found: ReadonlyArray<string> = [];

    // One told of a folder may be of what came before the file was there, and
    // then another is still to come. If none does, this waits until it times out.
    for (let times = 1; !found.includes("src/pure/added.ts"); times += 1) {
      await hear(tellsOf("src/pure/added.ts", edited, times));
      found = await filesOf();
    }

    expect(found).toContain("src/pure/added.ts");
  });

  // No job runs the root's `browse` script, so this serves what it says: its
  // variables and its arguments, over this repository.
  it("serves this repository as `pnpm run browse` asks", async () => {
    const { scripts } = JSON.parse(readFileSync(path.join(ROOT, "package.json"), "utf8")) as {
      readonly scripts: Readonly<Record<string, string>>;
    };

    const run = /&& (?<env>(?:\w+=\S+ )*)cargo run .* -- (?<argv>browse.*)$/u.exec(
      scripts.browse ?? "",
    )?.groups;

    const env = Object.fromEntries(
      (run?.env ?? "")
        .trim()
        .split(" ")
        .map((one) => one.split("=")),
    ) as Record<string, string>;

    const argv = (run?.argv ?? "").split(" ");
    expect(argv[0], scripts.browse).toBe("browse");
    const server = start({ root: ROOT }, [...argv, "--port", "0"], { env });

    const stop = (): void => {
      server.kill("SIGKILL");
    };

    process.once("exit", stop);
    onTestFinished(() => {
      stop();
      process.off("exit", stop);
    });

    const served = await listenTo(server.stdout)(holds("watching for changes"));
    const url = /http:\/\/[^\s/]+/u.exec(served)?.[0] ?? "";
    const atlas = await fetch(`${url}/__goodbones/atlas.json`);
    const said = await atlas.text();
    expect(atlas.status, said.slice(0, 300)).toBe(200);
    expect((JSON.parse(said) as AtlasJson).files.length).toBeGreaterThan(100);
  });
});
