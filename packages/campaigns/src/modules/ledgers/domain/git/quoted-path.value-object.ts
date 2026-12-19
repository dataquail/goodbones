// A path as git prints it. One with a quote, a backslash or a control
// character in it, and under `core.quotePath` one that is not ASCII, comes
// as a C string: `"src/\303\251.ts"`.

const ESCAPES: Readonly<Record<string, number>> = {
  a: 7,
  b: 8,
  t: 9,
  n: 10,
  v: 11,
  f: 12,
  r: 13,
  '"': 34,
  "\\": 92,
};

const QUOTED = /^"((?:[^"\\]|\\[abtnvfr"\\]|\\[0-3][0-7]{2})*)"/;

const ESCAPED = /\\([0-3][0-7]{2}|[abtnvfr"\\])/;

const unescape = (text: string): string | null => {
  // Split on a capture, the odd pieces are the escapes.
  const bytes = text
    .split(ESCAPED)
    .map((piece, at) =>
      at % 2 === 0
        ? Buffer.from(piece, "utf8")
        : Buffer.from([ESCAPES[piece] ?? Number.parseInt(piece, 8)]),
    );

  try {
    return new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(Buffer.concat(bytes));
  } catch {
    return null;
  }
};

// The quoted path the text starts with, and what follows it. `null` where it
// starts with none, or with one whose bytes are not UTF-8.
export const quotedPathAt = (
  text: string,
): { readonly path: string; readonly rest: string } | null => {
  const found = QUOTED.exec(text);
  const path = found === null ? null : unescape(found[1] ?? "");

  return found === null || path === null ? null : { path, rest: text.slice(found[0].length) };
};

// A path that is all of the text, quoted or not. `null` where it cannot be
// read: no policy can name a path that is not UTF-8.
export const pathOf = (text: string): string | null => {
  if (!text.startsWith('"')) return text === "" ? null : text;
  const quoted = quotedPathAt(text);

  return quoted?.rest === "" ? quoted.path : null;
};

// What git printed and this does not know how to read. Passed over, it would
// be a change nobody is told of.
export const unreadable = (line: string): Error =>
  new Error(`cannot read this line of what git printed: ${line}`);

// The paths git printed, one to a line.
export const pathsOf = (lines: ReadonlyArray<string>): ReadonlyArray<string> =>
  lines.flatMap((line) => {
    if (line === "") return [];
    const file = pathOf(line);

    if (file === null) throw unreadable(line);

    return [file];
  });
