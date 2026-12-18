// Evaluated before any module: what the sandbox takes away, and the shapes a module is handed.
// It keeps its own references to the built-ins it uses, since a module may replace them.
(host) => {
  "use strict";
  const { parse, stringify } = JSON;
  const { getPrototypeOf, defineProperty } = Object;
  const { isArray } = Array;
  const objectPrototype = Object.prototype;

  // --- What would make an answer depend on when or where it was computed ---------------------

  const refuse = (what, why) => {
    throw new Error(`${what} is not available to a goodbones module: ${why}`);
  };
  const clock = "a module answers from what it is handed, never from the clock.";
  for (const name of ["Date", "performance"]) {
    defineProperty(globalThis, name, { configurable: true, get: () => refuse(`\`${name}\``, clock) });
  }
  Math.random = () => refuse("`Math.random`", "a module answers the same every time.");
  for (const name of ["SharedArrayBuffer", "Atomics", "WeakRef", "FinalizationRegistry"]) {
    delete globalThis[name];
  }

  const locale = "this engine carries no `Intl`, and would answer differently from Node.";
  String.prototype.localeCompare = function localeCompare(that, locales, options) {
    if (locales !== undefined || options !== undefined) {
      refuse("`localeCompare` with a locale or options", locale);
    }
    return host.localeCompare(String(this).toWellFormed(), String(that).toWellFormed());
  };
  for (const name of ["toLocaleUpperCase", "toLocaleLowerCase"]) {
    const plain = String.prototype[name === "toLocaleUpperCase" ? "toUpperCase" : "toLowerCase"];
    String.prototype[name] = function (locales) {
      if (locales !== undefined) refuse(`\`${name}\` with a locale`, locale);
      return plain.call(this);
    };
  }
  for (const kind of [Number, BigInt]) {
    kind.prototype.toLocaleString = () => refuse("`toLocaleString`", locale);
  }

  // --- console, on standard error -------------------------------------------------------------

  const plain = (key, value) => {
    if (value instanceof Map) return { Map: [...value] };
    if (value instanceof Set) return { Set: [...value] };
    if (typeof value === "bigint") return `${value}n`;
    if (typeof value === "function") return `[Function: ${value.name || "(anonymous)"}]`;
    return value;
  };
  const shown = (value) => {
    if (typeof value === "string") return value;
    if (value instanceof Error) return value.stack ? `${value}\n${value.stack}` : String(value);
    if (typeof value !== "object" || value === null) return String(value);
    try {
      return stringify(value, plain) ?? String(value);
    } catch {
      return objectPrototype.toString.call(value);
    }
  };
  const print = (...values) => host.print(values.map(shown).join(" ").toWellFormed());
  globalThis.console = { log: print, info: print, warn: print, error: print, debug: print };

  // --- What a function is handed --------------------------------------------------------------

  const factsOf = (text) => {
    const facts = parse(text);
    facts.bindings = new Map(facts.bindings);
    return facts;
  };
  const isRule = (rule) => typeof rule === "object" && rule !== null && !isArray(rule);
  const syntaxOf = (call) => ({
    findAll: (rule) => {
      if (!isRule(rule)) {
        throw new Error(`a syntax rule is an object of ast-grep rule keys, not ${typeof rule}`);
      }
      const found = parse(host.findAll(call, stringify(rule).toWellFormed()));
      for (const match of found) match.captures = new Map(match.captures);
      return found;
    },
    anchorAt: (position) => host.anchorAt(call, Number(position.line), Number(position.column)),
  });
  // `facts` is read when it is first asked for: most functions read the path and the text.
  const inputOf = (call, file, text, parsed) => {
    let facts;
    return {
      file,
      text,
      get facts() {
        facts ??= factsOf(host.facts(call));
        return facts;
      },
      syntax: parsed ? syntaxOf(call) : null,
    };
  };

  // --- What it hands back ---------------------------------------------------------------------

  const article = (word) => `${/^[aeiou]/i.test(word) ? "an" : "a"} ${word}`;
  // What a value is, as the conversion to plain data reads it.
  const kindOf = (value) => {
    if (value === null) return "null";
    if (typeof value !== "object") return typeof value;
    if (isArray(value)) return "array";
    const prototype = getPrototypeOf(value);
    if (prototype === null || prototype === objectPrototype) return "object";
    const name = prototype.constructor?.name;
    return typeof name === "string" && name !== "" ? name : "class instance";
  };
  const at = (position) => [position.line, position.column ?? 0];
  const isPlace = (position) => position.every((one) => typeof one === "number" && isFinite(one));
  // `[true]`, `[7]`, `[null, [[subject, range]]]`, or `["an answer of no such kind"]`.
  const settle = (answer) => {
    if (typeof answer === "boolean" || typeof answer === "number") return [answer];
    if (!isArray(answer)) {
      const kind = kindOf(answer);
      return [answer == null ? kind : article(kind)];
    }
    const subjects = [];
    for (const one of answer) {
      const subject = one?.subject;
      if (typeof subject !== "string") {
        const held = one == null ? String(one) : typeof one !== "object" ? article(typeof one) : null;
        return [
          held === null
            ? `a list whose entry ${subjects.length} has a \`subject\` that is ${subject == null ? String(subject) : article(kindOf(subject))}, not a string`
            : `a list whose entry ${subjects.length} is ${held}, not \`{ subject }\``,
        ];
      }
      let range = null;
      if (one.range != null) {
        range = one.range.start && one.range.end ? [...at(one.range.start), ...at(one.range.end)] : [NaN];
        if (!isPlace(range)) {
          return [`a list whose entry ${subjects.length} has a \`range\` without a line at both ends`];
        }
      }
      subjects.push([subject.toWellFormed(), range]);
    }
    return [null, subjects];
  };

  const wellFormed = (text) => text.toWellFormed();
  return { inputOf, settle, kindOf, wellFormed };
};
