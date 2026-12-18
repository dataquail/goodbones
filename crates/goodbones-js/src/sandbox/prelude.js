// Evaluated before any module: what the sandbox takes away, and the shapes a module is handed.
//
// Every module of a load shares one realm, as in Node, so one that replaces `Array.prototype.map`
// replaces it for the others. It must not change what this file does, or one module could rewrite
// another's ledger keys: whatever is used below after a module has run is captured here, and
// nothing below iterates, spreads, destructures or calls a method of a prototype.
(host) => {
  "use strict";
  const { parse, stringify } = JSON;
  const { getPrototypeOf, defineProperty } = Object;
  const { isArray } = Array;
  const { isInteger } = Number;
  const [Text, Failure, Entries] = [String, Error, Map];
  const objectPrototype = Object.prototype;
  const bound = Function.prototype.call.bind.bind(Function.prototype.call);
  const wellFormed = bound(String.prototype.toWellFormed);
  const upper = bound(String.prototype.toUpperCase);
  const lower = bound(String.prototype.toLowerCase);
  const entry = bound(Map.prototype.set);
  const eachEntry = bound(Map.prototype.forEach);
  const eachMember = bound(Set.prototype.forEach);
  const tagOf = bound(Object.prototype.toString);

  const own = (target, key, value) =>
    defineProperty(target, key, {
      __proto__: null,
      value,
      writable: true,
      enumerable: true,
      configurable: true,
    });
  const append = (list, value) => own(list, list.length, value);
  const mapOf = (entries) => {
    const map = new Entries();
    for (let at = 0; at < entries.length; at += 1) entry(map, entries[at][0], entries[at][1]);
    return map;
  };

  // --- What would make an answer depend on when or where it was computed ---------------------

  const refuse = (what, why) => {
    throw new Failure(`${what} is not available to a goodbones module: ${why}`);
  };
  const clock = "a module answers from what it is handed, never from the clock.";
  for (const name of ["Date", "performance"]) {
    defineProperty(globalThis, name, {
      configurable: true,
      get: () => refuse(`\`${name}\``, clock),
    });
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
    return host.localeCompare(wellFormed(Text(this)), wellFormed(Text(that)));
  };
  for (const name of ["toLocaleUpperCase", "toLocaleLowerCase"]) {
    const plain = name === "toLocaleUpperCase" ? upper : lower;
    String.prototype[name] = function (locales) {
      if (locales !== undefined) refuse(`\`${name}\` with a locale`, locale);
      return plain(this);
    };
  }
  for (const kind of [Number, BigInt]) {
    kind.prototype.toLocaleString = () => refuse("`toLocaleString`", locale);
  }

  // --- console, on standard error -------------------------------------------------------------

  const plain = (key, value) => {
    const list = [];
    if (value instanceof Entries) {
      eachEntry(value, (held, name) => append(list, [name, held]));
      return { Map: list };
    }
    if (value instanceof Set) {
      eachMember(value, (held) => append(list, held));
      return { Set: list };
    }
    if (typeof value === "bigint") return `${value}n`;
    if (typeof value === "function") return `[Function: ${value.name || "(anonymous)"}]`;
    return value;
  };
  const shown = (value) => {
    if (typeof value === "string") return value;
    if (typeof value !== "object" || value === null) return Text(value);
    try {
      if (value instanceof Failure) return value.stack ? `${value}\n${value.stack}` : Text(value);
      return stringify(value, plain) ?? Text(value);
    } catch {
      return tagOf(value);
    }
  };
  let indent = "";
  const print = (...values) => {
    let line = indent;
    for (let at = 0; at < values.length; at += 1)
      line += `${at === 0 ? "" : " "}${shown(values[at])}`;
    host.print(wellFormed(line));
  };
  const group = (...values) => {
    if (values.length > 0) print(`${shown(values[0])}`);
    indent += "  ";
  };
  const counts = new Entries();
  const countOf = bound(Map.prototype.get);
  const nothing = () => {};
  globalThis.console = {
    log: print,
    info: print,
    warn: print,
    error: print,
    debug: print,
    dir: (value) => print(value),
    dirxml: print,
    table: (value) => print(value),
    trace: (message) => print(message === undefined ? "Trace" : `Trace: ${shown(message)}`),
    assert: (holds, message) => {
      if (holds) return;
      print(message === undefined ? "Assertion failed" : `Assertion failed: ${shown(message)}`);
    },
    group,
    groupCollapsed: group,
    groupEnd: () => {
      let shorter = "";
      for (let at = 2; at < indent.length; at += 1) shorter += " ";
      indent = shorter;
    },
    count: (label = "default") => {
      const name = Text(label);
      const seen = (countOf(counts, name) ?? 0) + 1;
      entry(counts, name, seen);
      print(`${name}: ${seen}`);
    },
    countReset: (label = "default") => {
      entry(counts, Text(label), 0);
    },
    // There is no clock to time with, no screen to clear and no profiler.
    time: nothing,
    timeLog: nothing,
    timeEnd: nothing,
    timeStamp: nothing,
    profile: nothing,
    profileEnd: nothing,
    clear: nothing,
  };

  // --- What a function is handed --------------------------------------------------------------

  const factsOf = (text) => {
    const facts = parse(text);
    facts.bindings = mapOf(facts.bindings);
    return facts;
  };
  const isRule = (rule) => typeof rule === "object" && rule !== null && !isArray(rule);
  const syntaxOf = (call) => ({
    findAll: (rule) => {
      if (!isRule(rule)) {
        throw new Failure(`a syntax rule is an object of ast-grep rule keys, not ${typeof rule}`);
      }
      const text = stringify(rule);
      // Measured before it is copied out of the memory a module is bounded to.
      if (text.length > host.ruleLength) throw new Failure(host.ruleTooLong);
      const found = parse(host.findAll(call, wellFormed(text)));
      for (let at = 0; at < found.length; at += 1) {
        found[at].captures = mapOf(found[at].captures);
      }
      return found;
    },
    anchorAt: (position) => host.anchorAt(call, +position.line, +position.column),
  });
  // `facts` is read when it is first asked for, since most functions read the path and the text,
  // and is otherwise the plain property it is in Node: kept past the call, and assigned.
  const inputOf = (call, file, text, read, parsed) => {
    let facts;
    return {
      file,
      text,
      get facts() {
        facts ??= factsOf(read());
        return facts;
      },
      set facts(value) {
        own(this, "facts", value);
      },
      syntax: parsed ? syntaxOf(call) : null,
    };
  };

  // --- What it hands back ---------------------------------------------------------------------

  const article = (word) => {
    const first = lower(word[0]);
    const vowel = first === "a" || first === "e" || first === "i" || first === "o" || first === "u";
    return `${vowel ? "an" : "a"} ${word}`;
  };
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
  // Where a subject sits, for the line a person is shown; it is no part of the ledger's key. One
  // without a whole line at both ends is no position, and the subject is taken without one.
  const placeOf = (range) => {
    const start = range?.start;
    const end = range?.end;
    const from = start?.line;
    const to = end?.line;
    if (!isInteger(from) || !isInteger(to)) return null;
    const left = start.column;
    const right = end.column;
    return [from, isInteger(left) ? left : 0, to, isInteger(right) ? right : 0];
  };
  // `[true]`, `[7]`, `[null, [[subject, range]]]`, or `["an answer of no such kind"]`.
  const settle = (answer) => {
    if (typeof answer === "boolean" || typeof answer === "number") return [answer];
    if (!isArray(answer)) {
      const kind = kindOf(answer);
      return [answer == null ? kind : article(kind)];
    }
    const subjects = [];
    const { length } = answer;
    for (let at = 0; at < length; at += 1) {
      const one = answer[at];
      const subject = one?.subject;
      if (typeof subject !== "string") {
        const held = one == null ? Text(one) : typeof one !== "object" ? article(typeof one) : null;
        return [
          held === null
            ? `a list whose entry ${subjects.length} has a \`subject\` that is ${subject == null ? Text(subject) : article(kindOf(subject))}, not a string`
            : `a list whose entry ${subjects.length} is ${held}, not \`{ subject }\``,
        ];
      }
      append(subjects, [wellFormed(subject), placeOf(one.range)]);
    }
    return [null, subjects];
  };

  return { inputOf, settle, kindOf, wellFormed };
};
