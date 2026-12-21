import { pathOf, quotedPathAt, unreadable } from "./quoted-path.value-object.js";

// What the nudge is scoped to: the files a diff touches, and where in each.
// Read from git — the working tree against `HEAD` on a developer's machine,
// or against `--base <ref>` in CI — with `-U0`, so a hunk is exactly the
// lines that changed and "nearest your change" means something.

export type Hunk = {
  // One-based, inclusive, in the new file; a pure deletion is a zero-length
  // hunk at the line after it.
  readonly start: number;
  readonly end: number;
};

export type Diff = {
  // The ref the diff was taken against; `null` for the working tree
  // against HEAD.
  readonly base: string | null;
  // Repo-relative paths, forward slashes, with the hunks in each. A file
  // added whole has one hunk covering it; a deleted file is not here.
  readonly touched: ReadonlyMap<string, ReadonlyArray<Hunk>>;
  readonly deleted: ReadonlyArray<string>;
  readonly added: ReadonlyArray<string>;
};

const HUNK = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/;

const HEADER = "diff --git ";

// A file taken whole.
export const WHOLE: Hunk = { start: 1, end: Number.MAX_SAFE_INTEGER };

// The path in `a/<old> b/<new>`, either of them quoted. Two bare paths have
// nothing between them but ` b/`, which a path may hold too, so they are read
// only where they are the same; a rename or a copy names its own below.
const headerPathOf = (sides: string): string | null => {
  const inNew = (side: string): string | null => {
    const path = pathOf(side);

    return path !== null && path.startsWith("b/") && path.length > 2 ? path.slice(2) : null;
  };

  if (sides.startsWith('"')) {
    const old = quotedPathAt(sides);

    return old !== null && old.path.startsWith("a/") && old.rest.startsWith(" ")
      ? inNew(old.rest.slice(1))
      : null;
  }

  // A bare path holds no quote, so the first one opens the new path.
  const quote = sides.indexOf(' "');

  if (quote !== -1) return sides.startsWith("a/") ? inNew(sides.slice(quote + 1)) : null;
  const middle = (sides.length - 1) / 2;
  const path = sides.slice(2, middle);

  return path !== "" && sides === `a/${path} b/${path}` ? path : null;
};

// What git may say of a file between its header and the name it now has.
const BEFORE_NAME = /^(?:old mode|new mode|similarity index|rename from|copy from) /;

const NAMED = /^(?:rename|copy) to /;

// Parses `git diff -U0`: one entry per file header, one hunk per `@@`. An
// empty file added or deleted has a header and a mode line and nothing
// else, so the mode lines are read too. Every line of a file's content starts
// with `+`, `-` or a backslash, so one that starts otherwise is git's own: a
// header it cannot read throws, rather than passing for no change. A file that
// changes type, as a link replaced by a file does, has two entries: deleted as
// the one and added as the other. It is there before and after, so it is
// touched, and neither of those.
export const parseDiff = (
  text: string,
): { touched: Map<string, Array<Hunk>>; deleted: Array<string>; added: Array<string> } => {
  const touched = new Map<string, Array<Hunk>>();
  const deleted = new Set<string>();
  const added = new Set<string>();
  let header: string | null = null;
  let current: string | null = null;
  let inHunks = false;
  let deleting = false;

  // Only on `\n`: a line of content may hold any other line break.
  for (const line of text.split("\n")) {
    if (line.startsWith(HEADER)) {
      if (header !== null && current === null) throw unreadable(header);
      header = line;
      current = headerPathOf(line.slice(HEADER.length));
      inHunks = false;
      deleting = false;
      continue;
    }

    if (header === null) {
      if (line === "" || line.startsWith("* Unmerged path ")) continue;
      throw unreadable(line);
    }

    const named = NAMED.exec(line);

    if (named !== null) {
      current = pathOf(line.slice(named[0].length));

      if (current === null) throw unreadable(line);
      continue;
    }

    if (current === null) {
      if (BEFORE_NAME.test(line)) continue;
      throw unreadable(header);
    }

    const hunk = HUNK.exec(line);

    if (hunk !== null) {
      inHunks = true;

      if (deleting) continue;
      const start = Number(hunk[3]);
      const count = hunk[4] === undefined ? 1 : Number(hunk[4]);
      const hunks = touched.get(current) ?? [];
      hunks.push({ start, end: count === 0 ? start : start + count - 1 });
      touched.set(current, hunks);
      continue;
    }

    // An added line may be `++ /dev/null`.
    if (inHunks) continue;

    if (line.startsWith("deleted file mode") || line === "+++ /dev/null") {
      deleted.add(current);
      deleting = true;
    } else if (deleting) {
      continue;
    } else if (line.startsWith("new file mode")) {
      added.add(current);

      if (!touched.has(current)) touched.set(current, []);
    } else if (line.startsWith("Binary files ")) {
      // Binary, or marked `-diff`: git says that it changed, and not where.
      touched.set(current, [WHOLE]);
    } else if (line.startsWith("+++ ") && !touched.has(current)) {
      touched.set(current, []);
    }
  }

  if (header !== null && current === null) throw unreadable(header);

  // A file added whole with no hunk of its own (empty) covers itself.
  for (const file of added) {
    if ((touched.get(file) ?? []).length === 0) touched.set(file, [{ start: 1, end: 1 }]);

    if (deleted.delete(file)) added.delete(file);
  }

  return { touched, deleted: [...deleted].sort(), added: [...added].sort() };
};

// The distance, in lines, from a range to the nearest hunk of a file: zero
// when they overlap. `Infinity` for a file with no hunk.
export const distanceToHunks = (hunks: ReadonlyArray<Hunk>, start: number, end: number): number => {
  let nearest = Number.POSITIVE_INFINITY;

  for (const hunk of hunks) {
    const distance = hunk.end < start ? start - hunk.end : end < hunk.start ? hunk.start - end : 0;

    if (distance < nearest) nearest = distance;
  }

  return nearest;
};
