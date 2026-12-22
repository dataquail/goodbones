import { execFileSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  readlinkSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import * as path from "node:path";

import { describe, expect, it, onTestFinished, vi } from "vitest";

import { WHOLE } from "../../domain/git/diff.value-object.js";
import { gitEnv, makeGitClientLive } from "./git.client-live.js";

// A repository of one commit: `a.txt` and a ledger under a folder. Built
// with git's ambient variables stripped, as the client runs it: under a
// pre-commit hook GIT_DIR and GIT_INDEX_FILE point at the repository being
// committed, and would win over `cwd`.
const folder = (prefix: string): string => {
  const at = realpathSync(mkdtempSync(path.join(tmpdir(), prefix)));
  onTestFinished(() => {
    rmSync(at, { recursive: true, force: true });
  });

  return at;
};

const gitIn =
  (root: string) =>
  (...args: ReadonlyArray<string>): string =>
    execFileSync("git", args, {
      cwd: root,
      encoding: "utf8",
      env: gitEnv(),
      stdio: ["ignore", "pipe", "ignore"],
    }).trim();

const repository = (): string => {
  const root = folder("goodbones-git-");
  const git = gitIn(root);

  git("init", "-q");
  git("config", "user.email", "a@example.com");
  git("config", "user.name", "A");
  git("config", "commit.gpgsign", "false");
  writeFileSync(path.join(root, "a.txt"), "one\ntwo\n");
  mkdirSync(path.join(root, "ledgers"));
  writeFileSync(path.join(root, "ledgers/x.json"), "{}\n");
  git("add", ".");
  git("commit", "-q", "-m", "first");

  return root;
};

// A commit and a blob whose shas start with the same four digits, 8982.
const SHORT = {
  commit: [
    "tree 4b825dc642cb6eb9a060e54bf8d69288fbee4904",
    "author A <a@example.com> 1 +0000",
    "committer A <a@example.com> 1 +0000",
    "",
    "short",
    "",
  ].join("\n"),
  blob: "5035\n",
};

// One at a time: a variable one test sets is the whole process's.
describe("makeGitClientLive", { concurrent: false }, () => {
  it("reads the working tree's diff against HEAD, untracked files added whole", () => {
    const root = repository();
    writeFileSync(path.join(root, "a.txt"), "one\nTWO\n");
    writeFileSync(path.join(root, "b.txt"), "new\n");
    const diff = makeGitClientLive(root).diff(null);

    expect(diff.base).toBeNull();
    expect(diff.touched.get("a.txt")).toEqual([{ start: 2, end: 2 }]);
    expect(diff.added).toEqual(["b.txt"]);
  });

  it("reads a file, a commit and the log as they were", () => {
    const root = repository();
    const git = makeGitClientLive(root);

    expect(git.textAt("HEAD", "a.txt")).toBe("one\ntwo\n");
    expect(git.textAt("HEAD", "absent.txt")).toBeNull();
    expect(git.commitOf("HEAD")).toMatch(/^[0-9a-f]{40}$/);
    expect(git.commitsTouching(["ledgers"], null).map((one) => [one.subject, one.files])).toEqual([
      ["first", ["ledgers/x.json"]],
    ]);
    expect(() => git.commitOf("no-such-ref")).toThrow();
    // Where the fake must answer alike: an unknown ref reads no file, and a
    // log since one is refused.
    expect(git.textAt("no-such-ref", "a.txt")).toBeNull();
    expect(() => git.commitsTouching(["ledgers"], "no-such-ref")).toThrow();
  });

  it("reads one log, whatever the person running it has set git to", () => {
    const root = repository();
    const git = gitIn(root);
    writeFileSync(path.join(root, "ledgers/a.json"), '{"a":"moved whole"}\n');
    writeFileSync(path.join(root, "ledgers/b.json"), "{}\n");
    git("add", ".");
    git("commit", "-q", "-m", "café");
    git("mv", "ledgers/a.json", "ledgers/c.json");
    writeFileSync(path.join(root, "ledgers/x.json"), '{"x":2}\n');
    git("add", ".");
    writeFileSync(path.join(root, "order"), "ledgers/x.json\n");

    // The last commit is signed with a key made for the test, so that
    // `log.showSignature` has a signature to show. Where that cannot be done
    // (no ssh-keygen, or a git older than 2.34, which signs with no ssh key)
    // the commit is left unsigned and that setting is read over a log with no
    // signature in it.
    const key = path.join(folder("goodbones-key-"), "key");
    let signed = false;

    try {
      execFileSync("ssh-keygen", ["-q", "-t", "ed25519", "-N", "", "-C", "", "-f", key], {
        stdio: "ignore",
      });
      const signers = path.join(path.dirname(key), "allowed");
      const publicKey = readFileSync(`${key}.pub`, "utf8").trim();
      writeFileSync(signers, `a@example.com ${publicKey}\n`);
      git("config", "gpg.format", "ssh");
      git("config", "user.signingkey", key);
      git("config", "gpg.ssh.allowedSignersFile", signers);
      git("commit", "-q", "-S", "-m", "signed");
      signed = true;
    } catch {
      git("commit", "-q", "-m", "signed");
    }

    if (signed) expect(git("log", "-1", "--format=%G?")).toBe("G");

    const client = makeGitClientLive(root);
    const plain = client.commitsTouching(["ledgers"], null);
    expect(plain.map((one) => [one.subject, one.files])).toEqual([
      ["first", ["ledgers/x.json"]],
      ["café", ["ledgers/a.json", "ledgers/b.json"]],
      ["signed", ["ledgers/c.json", "ledgers/x.json"]],
    ]);

    for (const [key, value] of [
      ["log.showRoot", "false"],
      ["log.showSignature", "true"],
      ["i18n.logOutputEncoding", "ISO-8859-1"],
      ["diff.renames", "false"],
      ["diff.orderFile", path.join(root, "order")],
    ] as const) {
      git("config", key, value);
      expect(client.commitsTouching(["ledgers"], null), `${key}=${value}`).toEqual(plain);
      git("config", "--unset", key);
    }
  });

  it("reads the tree at a ref as a file system", () => {
    const root = repository();
    const tree = makeGitClientLive(root).fileSystemAt("HEAD");

    expect(tree.list("ledgers")).toEqual(["x.json"]);
    expect(tree.list("absent")).toEqual([]);
    expect(tree.exists("ledgers/x.json")).toBe(true);
    expect(tree.exists("ledgers/y.json")).toBe(false);
    expect(tree.readText("ledgers/x.json")).toBe("{}\n");
  });

  it("materializes the tree at a ref, and disposes of it", () => {
    const root = repository();
    const tree = makeGitClientLive(root).materializeTree("HEAD");

    expect(execFileSync("cat", [path.join(tree.root, "a.txt")], { encoding: "utf8" })).toBe(
      "one\ntwo\n",
    );
    tree.dispose();
    expect(() => execFileSync("ls", [tree.root], { stdio: "ignore" })).toThrow();
  });

  it("runs nothing a branch's name holds", () => {
    const root = repository();

    for (const branch of ["x$(touch${IFS}PROBE)", "y`touch${IFS}PROBE`", "z;touch${IFS}PROBE"]) {
      gitIn(root)("branch", branch);
      const git = makeGitClientLive(root);
      const tree = git.materializeTree(branch);

      expect(readFileSync(path.join(tree.root, "a.txt"), "utf8")).toBe("one\ntwo\n");
      tree.dispose();
      expect(git.diff(branch)).toMatchObject({ base: branch, added: [], deleted: [] });
      expect(git.commitsTouching(["ledgers"], branch)).toEqual([]);
      expect(existsSync(path.join(root, "PROBE")), branch).toBe(false);
    }
  });

  it("refuses what names no commit, an option included, wherever it takes a ref", () => {
    const root = repository();
    const git = makeGitClientLive(root);

    for (const ref of [
      "",
      "-R",
      "--output=PROBE",
      "no-such-ref",
      "a.txt",
      "HEAD:a.txt",
      "HEAD^{tree}",
      "HEAD...HEAD",
      "^HEAD",
      "HEAD@{2",
      "HEAD@{0",
      "HEAD@{yesterday",
    ]) {
      const refused = `"${ref}" names no commit here`;

      expect(() => git.commitOf(ref)).toThrow(refused);
      expect(() => git.diff(ref)).toThrow(refused);
      expect(() => git.materializeTree(ref)).toThrow(refused);
      expect(() => git.commitsTouching(["ledgers"], ref)).toThrow(refused);
    }

    expect(readdirSync(root).sort()).toEqual([".git", "a.txt", "ledgers"]);
  });

  it("answers for the commit of a tag, and of a branch named as a file is", () => {
    const root = repository();
    const git = makeGitClientLive(root);
    const head = git.commitOf("HEAD");
    gitIn(root)("tag", "-a", "v1", "-m", "v1");
    gitIn(root)("branch", "a.txt");

    expect(git.commitOf("v1")).toBe(head);
    expect(git.commitOf("a.txt")).toBe(head);
    expect(git.diff("a.txt").touched.size).toBe(0);
  });

  it("reads nothing at a ref that names no commit, and writes nothing for one", () => {
    const root = repository();
    const git = makeGitClientLive(root);

    for (const ref of ["--output=PROBE", "no-such-ref"]) {
      expect(git.textAt(ref, "a.txt")).toBeNull();
      expect(git.fileSystemAt(ref).readText("a.txt")).toBeNull();
      expect(git.fileSystemAt(ref).exists("a.txt")).toBe(false);
      expect(git.fileSystemAt(ref).list("ledgers")).toEqual([]);
    }

    expect(readdirSync(root).sort()).toEqual([".git", "a.txt", "ledgers"]);
    // The commit is found first: `:/first:a.txt` is a search for that text.
    expect(git.textAt(":/first", "a.txt")).toBe("one\ntwo\n");
  });

  it("takes a short sha for the commit, where a blob starts with it too", () => {
    const root = repository();
    const git = gitIn(root);
    const made = path.join(folder("goodbones-object-"), "object");

    const object = (type: string, text: string): string => {
      writeFileSync(made, text);

      return git("hash-object", "-t", type, "-w", made);
    };

    object("tree", "");
    const commit = object("commit", SHORT.commit);
    const blob = object("blob", SHORT.blob);
    const short = commit.slice(0, 4);

    expect(blob.slice(0, 4)).toBe(short);
    expect(makeGitClientLive(root).commitOf(short)).toBe(commit);
    expect(() => makeGitClientLive(root).commitOf(blob.slice(0, 6))).toThrow("names no commit");
  });

  it("gives tar none of the options its environment holds", () => {
    const root = repository();
    const bin = folder("goodbones-bin-");
    onTestFinished(() => {
      vi.unstubAllEnvs();
    });

    writeFileSync(
      path.join(bin, "tar"),
      '#!/bin/sh\n[ -z "${TAR_OPTIONS+set}" ] || exit 2\nPATH=${PATH#*:} exec tar "$@"\n',
      { mode: 0o755 },
    );

    vi.stubEnv("PATH", `${bin}${path.delimiter}${process.env.PATH ?? ""}`);
    vi.stubEnv("TAR_OPTIONS", "--strip-components=1");
    const tree = makeGitClientLive(root).materializeTree("HEAD");

    expect(readdirSync(tree.root).sort()).toEqual(["a.txt", "ledgers"]);
    tree.dispose();
  });

  it("says which program failed to materialize a tree, and leaves nothing behind", () => {
    const root = repository();
    const temporary = folder("goodbones-tmp-");
    const bin = folder("goodbones-bin-");
    onTestFinished(() => {
      vi.unstubAllEnvs();
    });
    vi.stubEnv("TMPDIR", temporary);
    const git = makeGitClientLive(root);

    // tar fails once git has written its archive.
    writeFileSync(path.join(bin, "tar"), "#!/bin/sh\necho planted >&2\nexit 2\n", { mode: 0o755 });
    vi.stubEnv("PATH", `${bin}${path.delimiter}${process.env.PATH ?? ""}`);
    expect(() => git.materializeTree("HEAD")).toThrow(/^Command failed: tar [^]*planted/);
    expect(readdirSync(temporary)).toEqual([]);

    // git fails partway: the commit stands, and a file of its tree is gone.
    const blob = gitIn(root)("rev-parse", "HEAD:ledgers/x.json");
    rmSync(path.join(root, ".git/objects", blob.slice(0, 2), blob.slice(2)), { force: true });
    expect(() => git.materializeTree("HEAD")).toThrow(/^Command failed: git archive /);
    expect(readdirSync(temporary)).toEqual([]);

    // Nowhere to write: the folder itself cannot be made.
    vi.stubEnv("TMPDIR", path.join(temporary, "absent"));
    expect(() => git.materializeTree("HEAD")).toThrow(/ENOENT/);
    expect(readdirSync(temporary)).toEqual([]);
  });

  // Every way a path may be printed, changed every way a diff may say it.
  const NAMES = [
    "plain.ts",
    "é.ts",
    'q"q.ts',
    "back\\slash.ts",
    "tab\tnl\n.ts",
    " edges ",
    "\u2028.ts",
  ];

  const write = (root: string, files: Readonly<Record<string, string | Buffer>>): void => {
    for (const [file, text] of Object.entries(files)) {
      mkdirSync(path.dirname(path.join(root, file)), { recursive: true });
      writeFileSync(path.join(root, file), text);
    }
  };

  const named = (dir: string, text: string): Readonly<Record<string, string>> =>
    Object.fromEntries(NAMES.map((name) => [`${dir}/${name}`, text]));

  const LONG = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";

  const KEPT = "a\nb\nc\nd\ne\nf\ng\nh\n";

  // Its own text in each, so that git pairs each with itself when it moves.
  const moving = (text: string, at: number): string => text.replaceAll("\n", `-${at}\n`);

  // Where each algorithm puts the hunks differently, and where a hunk may slide.
  const ALGORITHM = [
    "const d = 4;\nconst d = 4;\n\nconst a = 1;\nthrow 1;\n\n",
    "throw 1;\nconst d = 4;\nconst a = 1;\nconst a = 1;\nconst d = 4;\nconst b = 2;\n",
  ] as const;

  const SLIDING = [
    "start();\n\n/**\n * a\n */\na();\n",
    "start();\n\n/**\n * b\n */\nb();\n\n/**\n * a\n */\na();\n",
  ] as const;

  const changed = (): string => {
    const root = repository();
    const git = gitIn(root);
    write(root, {
      ...named("edited", LONG),
      ...named("gone", "x\n"),
      ...Object.fromEntries(NAMES.map((name, at) => [`from/${name}`, moving(LONG, at)])),
      "d b/a.ts": LONG,
      "kept.ts": KEPT,
      "logo.png": Buffer.from([0, 1, 2]),
      "mode.ts": "x\n",
      "algorithm.ts": ALGORITHM[0],
      "sliding.ts": SLIDING[0],
      "was-file.ts": "x\n",
    });
    symlinkSync("kept.ts", path.join(root, "was-link.ts"));
    git("add", "-A");
    git("commit", "-q", "-m", "second");

    for (const name of NAMES) git("mv", `from/${name}`, `to ${name}`);
    write(root, {
      ...named("edited", LONG.replace("2", "two").replace("8", "eight")),
      ...Object.fromEntries(
        NAMES.map((name, at) => [`to ${name}`, moving(LONG.replace("5", "five"), at)]),
      ),
      "d b/a.ts": LONG.replace("3", "three"),
      "kept.ts": KEPT.replace("a", "A"),
      "copy.ts": KEPT,
      "logo.png": Buffer.from([0, 1, 3]),
      "algorithm.ts": ALGORITHM[1],
      "sliding.ts": SLIDING[1],
    });
    rmSync(path.join(root, "was-link.ts"));
    rmSync(path.join(root, "was-file.ts"));
    writeFileSync(path.join(root, "was-link.ts"), "1\n2\n");
    symlinkSync("kept.ts", path.join(root, "was-file.ts"));

    for (const name of NAMES) rmSync(path.join(root, "gone", name));
    chmodSync(path.join(root, "mode.ts"), 0o755);
    git("add", "-A");
    write(root, named("untracked", "x\n"));

    return root;
  };

  it("reads every path as it is named, however git quotes it", () => {
    const diff = makeGitClientLive(changed()).diff(null);

    for (const name of NAMES) {
      expect(diff.touched.get(`edited/${name}`), name).toEqual([
        { start: 2, end: 2 },
        { start: 8, end: 8 },
      ]);
      expect(diff.touched.get(`to ${name}`), name).toEqual([{ start: 5, end: 5 }]);
      expect(diff.touched.get(`untracked/${name}`), name).toEqual([WHOLE]);
    }

    expect(diff.touched.get("d b/a.ts")).toEqual([{ start: 3, end: 3 }]);
    expect(diff.touched.get("logo.png")).toEqual([WHOLE]);
    expect(diff.touched.get("copy.ts")).toEqual([{ start: 1, end: 8 }]);
    expect(diff.touched.get("sliding.ts")).toEqual([{ start: 3, end: 7 }]);
    // Each changed type: there before and after, so neither deleted nor added.
    expect(diff.touched.get("was-link.ts")).toEqual([{ start: 1, end: 2 }]);
    expect(diff.touched.get("was-file.ts")).toEqual([{ start: 1, end: 1 }]);
    expect(diff.touched.size).toBe(3 * NAMES.length + 8);
    expect(diff.deleted).toEqual(NAMES.map((name) => `gone/${name}`).sort());
    expect(diff.added).toEqual(["copy.ts", ...NAMES.map((name) => `untracked/${name}`)].sort());
  });

  it("reads one diff, whatever the person running it has set git to", () => {
    const root = changed();
    const git = makeGitClientLive(root);
    const plain = git.diff(null);
    onTestFinished(() => {
      vi.unstubAllEnvs();
    });

    for (const [key, value] of [
      ["diff.noprefix", "true"],
      ["diff.mnemonicPrefix", "true"],
      ["diff.srcPrefix", "x/"],
      ["diff.dstPrefix", "y/"],
      ["diff.renames", "false"],
      ["diff.renames", "copies"],
      ["diff.relative", "true"],
      ["diff.interHunkContext", "50"],
      ["diff.context", "5"],
      ["diff.submodule", "log"],
      ["diff.external", "true"],
      ["diff.algorithm", "histogram"],
      ["diff.renameLimit", "1"],
      ["diff.indentHeuristic", "false"],
      ["core.quotePath", "false"],
      ["color.ui", "always"],
    ] as const) {
      gitIn(root)("config", key, value);
      expect(git.diff(null), `${key}=${value}`).toEqual(plain);
      gitIn(root)("config", "--unset", key);
    }

    for (const [name, value] of [
      ["GIT_DIFF_OPTS", "-u9"],
      ["GIT_EXTERNAL_DIFF", "true"],
    ] as const) {
      vi.stubEnv(name, value);
      expect(git.diff(null), name).toEqual(plain);
      vi.unstubAllEnvs();
    }

    // An attribute's algorithm, which wins over a configured one.
    gitIn(root)("config", "diff.other.algorithm", "histogram");
    writeFileSync(path.join(root, ".git/info/attributes"), "*.ts diff=other\n");
    expect(git.diff(null)).toEqual(plain);

    // A conversion that hides the change is not asked.
    gitIn(root)("config", "diff.hides.textconv", "true");
    writeFileSync(path.join(root, ".git/info/attributes"), "*.ts diff=hides\n");
    expect(git.diff(null)).toEqual(plain);

    // Marked `-diff`, a file is said to change and not where.
    writeFileSync(path.join(root, ".git/info/attributes"), "*.ts -diff\n");
    expect([...git.diff(null).touched.keys()].sort()).toEqual([...plain.touched.keys()].sort());
    expect(git.diff(null).touched.get("kept.ts")).toEqual([WHOLE]);
  });

  it("sees a submodule a file replaced, whatever submodules git is told to ignore", () => {
    const root = repository();
    const git = gitIn(root);

    for (const name of ["gone.ts", "left"]) {
      const module = ["-C", name, "-c", "user.name=A", "-c", "user.email=a@example.com"];
      git("init", "-q", name);
      git(...module, "commit", "-q", "--allow-empty", "-m", "module");
    }

    const modules = (ignore: string): string =>
      ["gone.ts", "left"]
        .map((name) => `[submodule "${name}"]\n\tpath = ${name}\n\turl = ./${name}\n${ignore}`)
        .join("");

    write(root, { ".gitmodules": modules("") });
    git("add", "-A");
    git("commit", "-q", "-m", "modules");
    rmSync(path.join(root, "gone.ts"), { recursive: true });
    // Untracked files alone are no change to the submodule that holds them.
    write(root, { "gone.ts": "throw 1;\n", "left/new.ts": "x\n" });

    const touched = (): ReadonlyArray<unknown> => {
      const diff = makeGitClientLive(root).diff(null);

      return [[...diff.touched.entries()], diff.deleted, diff.added];
    };

    const whole = ["gone.ts", [{ start: 1, end: 1 }]];
    expect(touched()).toEqual([[whole], [], []]);

    for (const [key, value] of [
      ["diff.ignoreSubmodules", "all"],
      ["diff.ignoreSubmodules", "none"],
      ["submodule.gone.ts.ignore", "all"],
    ] as const) {
      git("config", key, value);
      expect(touched(), `${key}=${value}`).toEqual([[whole], [], []]);
      git("config", "--unset", key);
    }

    write(root, { ".gitmodules": modules("\tignore = all\n") });
    git("commit", "-q", "-m", "ignored", ".gitmodules");
    expect(touched(), ".gitmodules").toEqual([[whole], [], []]);
  });

  it("names a path as it is in the log and in a tree", () => {
    const root = repository();
    write(root, named("ledgers/odd", "x\n"));
    gitIn(root)("add", "-A");
    gitIn(root)("commit", "-q", "-m", "odd");
    const git = makeGitClientLive(root);

    expect([...(git.commitsTouching(["ledgers/odd"], null)[0]?.files ?? [])].sort()).toEqual(
      NAMES.map((name) => `ledgers/odd/${name}`).sort(),
    );
    expect(git.fileSystemAt("HEAD").list("ledgers/odd")).toEqual([...NAMES].sort());
  });

  it("knows a path that is not UTF-8 by the name a walk gives it", () => {
    const root = repository();
    const blob = gitIn(root)("rev-parse", "HEAD:a.txt");
    // Put in the index, since not every file system can hold it.
    execFileSync("git", ["update-index", "--index-info"], {
      cwd: root,
      env: gitEnv(),
      input: Buffer.concat([Buffer.from(`100644 ${blob}\t`), Buffer.from([0xe9, 0x0a])]),
    });
    gitIn(root)("commit", "-q", "-m", "latin-1");

    expect(makeGitClientLive(root).diff(null).deleted).toEqual(["\ufffd"]);

    try {
      writeFileSync(Buffer.concat([Buffer.from(`${root}/new-`), Buffer.from([0xe9])]), "x\n");
    } catch {
      // This file system takes no such name.
      return;
    }

    const [walked] = readdirSync(root).filter((name) => name.startsWith("new-"));

    expect(walked).toBe("new-\ufffd");
    expect(makeGitClientLive(root).diff(null).added).toEqual([walked]);
  });
});

// A repository whose manifest's folder is `FOLDER`, beside one its name
// matches as a glob.
const FOLDER = "a b/[x]*é";
const BESIDE = "a b/xyé";

const put = (root: string, file: string, text: string): void => {
  mkdirSync(path.dirname(path.join(root, file)), { recursive: true });
  writeFileSync(path.join(root, file), text);
};

const below = (): { readonly top: string; readonly root: string } => {
  const top = repository();
  put(top, ".gitignore", "node_modules\n");
  put(top, "tsconfig.base.json", "{}");
  put(top, "lib/in.ts", "in\n");

  for (const at of [FOLDER, BESIDE]) {
    put(top, `${at}/src/a.ts`, "1\n2\n");
    put(top, `${at}/src/out.ts`, "out\n");
  }

  gitIn(top)("add", "-A");
  gitIn(top)("commit", "-q", "-m", "one");

  return { top, root: path.join(top, FOLDER) };
};

// The manifest's folder is not always the top of the git repository (#213).
// One at a time: every git run here blocks, so tests started together would
// each be timed for all of them.
describe("makeGitClientLive, below the top of the repository", { concurrent: false }, () => {
  it("reads the diff of its folder alone", () => {
    const { root, top } = below();

    for (const at of [FOLDER, BESIDE, "."]) {
      put(top, `${at}/src/a.ts`, "1\n3\n");
      put(top, `${at}/src/new.ts`, "");
    }

    gitIn(top)("add", "src");
    gitIn(top)("mv", "lib/in.ts", `${FOLDER}/src/in.ts`);
    gitIn(top)("mv", `${FOLDER}/src/out.ts`, "lib/out.ts");
    const git = makeGitClientLive(root);
    const plain = git.diff(null);

    expect([...plain.touched.keys()].sort()).toEqual(["src/a.ts", "src/in.ts", "src/new.ts"]);
    expect(plain.touched.get("src/a.ts")).toEqual([{ start: 2, end: 2 }]);
    expect(plain.added).toEqual(["src/in.ts", "src/new.ts"]);
    expect(plain.deleted).toEqual(["src/out.ts"]);
    expect(git.diff("HEAD").touched).toEqual(plain.touched);

    // Through a link, and with git set to a form of its own.
    gitIn(top)("config", "diff.relative", "true");
    const link = path.join(folder("goodbones-link-"), "link");
    symlinkSync(root, link);
    expect(makeGitClientLive(link).diff(null)).toEqual(plain);
  });

  it("reads a file, a folder and the log as its folder has them", () => {
    const { root, top } = below();
    put(top, `${BESIDE}/src/a.ts`, "beside\n");
    gitIn(top)("commit", "-q", "-a", "-m", "beside");
    put(top, `${FOLDER}/src/a.ts`, "3\n");
    gitIn(top)("commit", "-q", "-a", "-m", "two");
    const git = makeGitClientLive(root);
    const tree = git.fileSystemAt("HEAD~1");

    expect(git.textAt("HEAD~1", "src/a.ts")).toBe("1\n2\n");
    expect(tree.exists("src")).toBe(true);
    expect(tree.exists("lib/in.ts")).toBe(false);
    expect(tree.list("src")).toEqual(["a.ts", "out.ts"]);
    expect(tree.list("")).toEqual(["src"]);
    expect(git.commitsTouching(["src/a.ts"], null).map((one) => [one.subject, one.files])).toEqual([
      ["one", ["src/a.ts"]],
      ["two", ["src/a.ts"]],
    ]);
  });

  it("materializes what is above its folder too", () => {
    const { root, top } = below();
    put(top, "node_modules/hoisted/index.js", "top");
    put(top, "a b/node_modules/between/index.js", "between");
    put(top, `${FOLDER}/node_modules/own/index.js`, "own");
    const git = makeGitClientLive(root);
    const tree = git.materializeTree("HEAD");

    expect(tree.root.endsWith(`/${FOLDER}`)).toBe(true);

    for (const at of [
      "src/a.ts",
      "node_modules/own/index.js",
      "../node_modules/between/index.js",
      "../../node_modules/hoisted/index.js",
      "../../tsconfig.base.json",
    ]) {
      expect(existsSync(path.join(tree.root, at)), at).toBe(true);
    }

    tree.dispose();
    expect(existsSync(path.join(tree.root, "../.."))).toBe(false);
    expect(existsSync(path.join(top, "node_modules/hoisted/index.js"))).toBe(true);

    // One that is committed is the commit's.
    put(top, "a b/node_modules/between/index.js", "committed");
    gitIn(top)("add", "-f", "a b/node_modules");
    gitIn(top)("commit", "-q", "-m", "installed");
    put(top, "a b/node_modules/between/index.js", "since");
    const installed = git.materializeTree("HEAD");
    const between = path.join(installed.root, "../node_modules/between/index.js");
    expect(readFileSync(between, "utf8")).toBe("committed");
    installed.dispose();
  });

  it("makes its folder where the commit has none, and refuses one that was a link", () => {
    const top = repository();
    const outside = folder("goodbones-outside-");
    symlinkSync(outside, path.join(top, "app"));
    gitIn(top)("add", "-A");
    gitIn(top)("commit", "-q", "-m", "link");
    rmSync(path.join(top, "app"));
    put(top, "app/web/a.ts", "1\n");
    put(top, "app/node_modules/dep/index.js", "");
    const git = makeGitClientLive(path.join(top, "app/web"));
    const tree = git.materializeTree("HEAD~1");

    expect(readdirSync(tree.root)).toEqual([]);
    tree.dispose();
    expect(() => git.materializeTree("HEAD")).toThrow(/^app is a symbolic link at /);
    expect(readdirSync(outside)).toEqual([]);
  });

  it("runs the filters of its folder's files, and of no others", () => {
    const { root, top } = below();
    put(top, ".gitattributes", "*.bin filter=my.big\n*.dat filter=stream\n");
    put(top, "media/a.bin", "pointer\n");
    put(top, "media/a.dat", "pointer\n");
    put(top, `${FOLDER}/in.bin`, "pointer\n");
    gitIn(top)("add", "-A");
    gitIn(top)("commit", "-q", "-m", "filtered");
    const git = makeGitClientLive(root);

    // Each fails on a file outside, and the first answers for one inside.
    gitIn(top)(
      "config",
      "filter.my.big.smudge",
      'case %f in media/*) exit 1;; esac; sed "s/^/real /"',
    );
    gitIn(top)("config", "filter.my.big.required", "true");
    gitIn(top)("config", "filter.stream.process", "false");
    gitIn(top)("config", "filter.stream.required", "true");
    const tree = git.materializeTree("HEAD");
    expect(readFileSync(path.join(tree.root, "in.bin"), "utf8")).toBe("real pointer\n");
    expect(readFileSync(path.join(tree.root, "../../media/a.bin"), "utf8")).toBe("pointer\n");
    tree.dispose();

    gitIn(top)("config", "filter.my.big.smudge", "false");
    expect(() => git.materializeTree("HEAD")).toThrow(/in\.bin: smudge filter my\.big failed/);
  });

  it("runs the filters of its folder, wherever they are named", () => {
    const { root, top } = below();
    const here = gitIn(top);

    const layers = {
      "own.txt": [`${FOLDER}/.gitattributes`, "own.txt filter=up\n"],
      "top.txt": [".gitattributes", "a?b/*/top.txt filter=up\n"],
      "info.txt": [".git/info/attributes", "a?b/*/info.txt filter=up\n"],
    } as const;

    for (const [file, [attributes, line]] of Object.entries(layers)) {
      put(top, attributes, line);
      put(top, `${FOLDER}/${file}`, "pointer\n");
    }

    here("add", "-A");
    here("commit", "-q", "-m", "filtered");
    here("config", "filter.up.smudge", "sed s/pointer/real/");
    const git = makeGitClientLive(root);
    const tree = git.materializeTree("HEAD");

    for (const file of Object.keys(layers)) {
      expect(readFileSync(path.join(tree.root, file), "utf8"), file).toBe("real\n");
    }

    tree.dispose();

    // A folder newer than the commit has no files for a filter to run on.
    put(top, "newer/app/a.ts", "");
    const newer = makeGitClientLive(path.join(top, "newer/app")).materializeTree("HEAD");
    expect(readdirSync(newer.root)).toEqual([]);
    newer.dispose();
  });

  // #244: a workspace package is a link back into the repository, and the base
  // tree's copy of it is what an import of it resolved to there.
  it("leads a workspace package's link into the tree, in every node_modules", () => {
    const { root, top } = below();
    put(top, "lib/index.ts", "base\n");
    put(
      top,
      "lib/package.json",
      JSON.stringify({
        name: "@x/lib",
        main: "./src/index.js",
        types: "./dist/index.d.ts",
        exports: { ".": "./out.js", "./*": "./dist/*.js", "./up": "../escape.js" },
      }),
    );
    put(top, "lib/src/index.ts", "source\n");
    put(top, "lib/.gitignore", "dist\nout.js\nout.d.ts\nsrc/*.js\n");
    put(top, ".gitignore", "node_modules\ntypes\n");
    put(top, "package.json", JSON.stringify({ name: "root", types: "./types/root.d.ts" }));
    gitIn(top)("add", "-A");
    gitIn(top)("commit", "-q", "-m", "lib");
    put(top, "lib/index.ts", "head\n");
    // Built, so ignored: the commit has none of it.
    put(top, "lib/dist/index.d.ts", "built\n");
    put(top, "lib/dist/other.js", "not named\n");
    put(top, "lib/out.js", "out\n");
    put(top, "lib/out.d.ts", "out types\n");
    put(top, "lib/src/index.js", "emitted\n");
    put(top, "escape.js", "outside the package\n");
    put(top, "types/root.d.ts", "root types\n");
    put(top, "new/package.json", JSON.stringify({ name: "@x/new" }));
    put(top, "node_modules/dep/index.js", "dep");
    put(top, "node_modules/.pnpm/foo@1/node_modules/foo/index.js", "foo");
    symlinkSync(".pnpm/foo@1/node_modules/foo", path.join(top, "node_modules/foo"));
    mkdirSync(path.join(top, "node_modules/@x"));
    symlinkSync("../../lib", path.join(top, "node_modules/@x/lib"));
    symlinkSync("../../new", path.join(top, "node_modules/@x/new"));
    // The workspace's own root package.
    symlinkSync("..", path.join(top, "node_modules/root"));

    // pnpm links a package's own dependencies in its own node_modules.
    for (const at of [FOLDER, BESIDE]) {
      mkdirSync(path.join(top, at, "node_modules/@x"), { recursive: true });
      symlinkSync("../../../../lib", path.join(top, at, "node_modules/@x/lib"));
    }

    for (const at of [root, top]) {
      const tree = makeGitClientLive(at).materializeTree("HEAD");
      const inTree = realpathSync(path.join(tree.root, path.relative(at, top)));
      const read = (file: string): string => readFileSync(path.join(inTree, file), "utf8");
      const real = (file: string): string => realpathSync(path.join(inTree, file));

      for (const modules of ["", `${FOLDER}/`, `${BESIDE}/`]) {
        expect(real(`${modules}node_modules/@x/lib/index.ts`), modules).toBe(
          path.join(inTree, "lib/index.ts"),
        );
        expect(read(`${modules}node_modules/@x/lib/index.ts`)).toBe("base\n");
      }

      // Each file its entry fields name that git does not track is put in, in
      // the tree, under a folder git tracks too; the root's as well.
      expect(real("node_modules/@x/lib/dist/index.d.ts")).toBe(
        path.join(inTree, "lib/dist/index.d.ts"),
      );

      for (const [file, text] of [
        ["lib/dist/index.d.ts", "built\n"],
        ["lib/out.js", "out\n"],
        ["lib/out.d.ts", "out types\n"],
        ["lib/src/index.js", "emitted\n"],
        ["types/root.d.ts", "root types\n"],
      ] as const) {
        expect(read(file), file).toBe(text);
      }

      // A wildcard names nothing that can be listed, and nothing leaves the package.
      expect(existsSync(path.join(inTree, "lib/dist/other.js"))).toBe(false);
      expect(existsSync(path.join(inTree, "escape.js"))).toBe(false);
      expect(real("node_modules/root/package.json")).toBe(path.join(inTree, "package.json"));
      // New since the commit: it leads where it does from the checkout.
      expect(real("node_modules/@x/new/package.json")).toBe(path.join(top, "new/package.json"));
      expect(read("node_modules/dep/index.js")).toBe("dep");
      expect(real("node_modules/foo/index.js")).toBe(
        path.join(top, "node_modules/.pnpm/foo@1/node_modules/foo/index.js"),
      );

      // Copied, not linked: what is written in the tree is not the checkout's.
      writeFileSync(path.join(inTree, "lib/dist/index.d.ts"), "rewritten in the tree\n");
      tree.dispose();
      expect(readFileSync(path.join(top, "lib/dist/index.d.ts"), "utf8")).toBe("built\n");
    }

    expect(readFileSync(path.join(top, "node_modules/@x/lib/index.ts"), "utf8")).toBe("head\n");
  });

  it("puts in what a resolver tries for an entry point with no extension, or a folder", () => {
    const { top } = below();
    put(top, "lib/package.json", JSON.stringify({ name: "@x/lib", main: "./dist/index" }));
    put(top, "lib/.gitignore", "dist\n");
    put(top, "folder/package.json", JSON.stringify({ name: "@x/folder", main: "./build" }));
    put(top, "folder/.gitignore", "build\n");
    put(top, "bare/package.json", JSON.stringify({ name: "@x/bare" }));
    put(top, "bare/.gitignore", "index.js\n");
    put(top, "src/package.json", JSON.stringify({ name: "@x/src", main: "./index.ts" }));
    put(top, "src/index.ts", "tracked\n");
    gitIn(top)("add", "-A");
    gitIn(top)("commit", "-q", "-m", "packages");
    put(top, "lib/dist/index.js", "built\n");
    put(top, "lib/dist/index.d.ts", "built types\n");
    put(top, "folder/build/index.js", "folder\n");
    put(top, "bare/index.js", "bare\n");
    mkdirSync(path.join(top, "node_modules/@x"), { recursive: true });
    const git = makeGitClientLive(top);

    // Each tracked whole: what it resolves to is the commit's.
    symlinkSync("../../src", path.join(top, "node_modules/@x/src"));
    const tracked = git.materializeTree("HEAD");
    expect(tracked.fromCommit).toBe(true);
    tracked.dispose();

    for (const name of ["lib", "folder", "bare"]) {
      symlinkSync(`../../${name}`, path.join(top, "node_modules/@x", name));
    }

    const tree = git.materializeTree("HEAD");
    const read = (file: string): string => readFileSync(path.join(tree.root, file), "utf8");

    for (const [file, text] of [
      ["lib/dist/index.js", "built\n"],
      ["lib/dist/index.d.ts", "built types\n"],
      ["folder/build/index.js", "folder\n"],
      ["bare/index.js", "bare\n"],
    ] as const) {
      expect(read(file), file).toBe(text);
    }

    // What it resolves to is the checkout's build: no commit names it.
    expect(tree.fromCommit).toBe(false);
    tree.dispose();
  });

  it("leads a package the commit does not hold as the same package to the checkout", () => {
    const { top } = below();
    // Another package where this one is now, and one whose manifest git does not track.
    put(top, "packages/a/package.json", JSON.stringify({ name: "@x/a" }));
    put(top, "gen/index.ts", "tracked\n");
    put(top, "gen/.gitignore", "package.json\n");
    put(top, "lib/index.ts", "base\n");
    gitIn(top)("add", "-A");
    gitIn(top)("commit", "-q", "-m", "packages");
    put(top, "packages/a/package.json", JSON.stringify({ name: "@x/b" }));
    put(top, "gen/package.json", JSON.stringify({ name: "@x/gen" }));
    gitIn(top)("mv", "lib", "libs");
    mkdirSync(path.join(top, "node_modules/@x"), { recursive: true });
    symlinkSync("../../packages/a", path.join(top, "node_modules/@x/b"));
    symlinkSync("../../gen", path.join(top, "node_modules/@x/gen"));
    symlinkSync("../../libs", path.join(top, "node_modules/@x/lib"));
    const tree = makeGitClientLive(top).materializeTree("HEAD");
    const real = (file: string): string => realpathSync(path.join(tree.root, file));

    expect(real("node_modules/@x/b/package.json")).toBe(path.join(top, "packages/a/package.json"));
    expect(real("node_modules/@x/gen/index.ts")).toBe(path.join(top, "gen/index.ts"));
    expect(real("node_modules/@x/lib/index.ts")).toBe(path.join(top, "libs/index.ts"));
    tree.dispose();
  });

  it("links whole what it cannot read entry by entry", () => {
    const { top } = below();
    put(top, "node_modules/@y/z/index.js", "z");
    put(top, "node_modules/dep/index.js", "dep");
    const scope = path.join(top, "node_modules/@y");
    chmodSync(scope, 0o000);
    onTestFinished(() => {
      chmodSync(scope, 0o755);
    });
    const tree = makeGitClientLive(top).materializeTree("HEAD");

    expect(readlinkSync(path.join(tree.root, "node_modules/@y"))).toBe(scope);
    expect(readFileSync(path.join(tree.root, "node_modules/dep/index.js"), "utf8")).toBe("dep");
    tree.dispose();
  });

  it("follows a committed node_modules link that leads out of the tree from the checkout", () => {
    const { root, top } = below();
    const shared = folder("goodbones-shared-");
    put(shared, "dep/index.js", "shared");
    symlinkSync(path.join("..", path.basename(shared)), path.join(top, "node_modules"));
    // Nothing is behind this one, there or here.
    symlinkSync("../nowhere", path.join(top, "a b/node_modules"));
    symlinkSync(path.join("../../..", path.basename(shared)), path.join(root, "node_modules"));
    gitIn(top)("add", "-f", "node_modules", "a b/node_modules", `:(literal)${FOLDER}/node_modules`);
    gitIn(top)("commit", "-q", "-m", "linked");
    // With one set up, the folder's files are laid out twice.
    gitIn(top)("config", "filter.any.smudge", "cat");

    for (const at of [root, top]) {
      const tree = makeGitClientLive(at).materializeTree("HEAD");
      const inTree = path.join(tree.root, path.relative(at, top));
      expect(readFileSync(path.join(inTree, "node_modules/dep/index.js"), "utf8")).toBe("shared");
      expect(existsSync(path.join(tree.root, "node_modules/dep/index.js"))).toBe(true);
      expect(readlinkSync(path.join(inTree, "a b/node_modules"))).toBe("../nowhere");
      tree.dispose();
    }
  });
});
