// Prints V8's message for each regular expression in the table, so the Rust engine's
// `JsRegex` errors can be held to them (crates/goodbones-core/tests/fixtures/regex/errors.json).
// Usage: node scripts/rust-parity/dump-regex-errors.mjs > crates/goodbones-core/tests/fixtures/regex/errors.json
const PATTERNS = [
  "(", "((a)", "(?:a", "(?<n>a", "(?=a", "(?!a", "(?<=a", "(?<!a",
  "a)", "())", "a)b(",
  "[z-a]", "[b-a]x", "[a", "[^a", "[a-", "[\\", "x[",
  "*", "*x", "+a", "?a", "a**", "a++", "a??+", "a{1}{2}", "a{1}*", "^*", "$+", "|*", "(*)", "(?:*)", "a|*",
  "a{2,1}", "a{3,2}x", "a{9,0}",
  "\\", "a\\", "[a]\\",
  "(?x)", "(?", "(?P<n>a)", "(?<1a>x)", "(?<>x)", "(?<a-b>x)",
  "(?<a>x)(?<a>y)",
  "\\k<nope>(?<a>x)", "(?<a>x)\\k<b>",
  "(?<=a)+", "(?<!a)*", "(?=a){2}",
  "\\b+", "\\B*", "^+",
  "a{", "{1}", "x{1,}{2}",
  // Bounds past 2^31-1, which V8 clamps before comparing.
  "a{3000000000,2500000000}", "a{2147483648,2147483647}", "a{99999999999999999999}", "a{5,99999999999}",
  "a{2147483647,2147483646}",
  // Group names: ID_Start and ID_Continue, and escapes.
  "(?<\u00e9>a)", "(?<é>a)", "(?<\u0061>a)\\k<a>", "(?<\\u0061>a)\\k<a>", "(?<\\u{61}b>x)", "(?<a\u0301>x)",
  "(?<\\uD835\\uDC9C>x)", "(?<𝒜>x)", "(?<1>x)", "(?<\\u0031>x)", "(?<a\\x41>x)", "(?<a\\u>x)", "(?<ab\\u{110000}>x)",
  "(?<a\u200Cb>x)", "(?<\u200C>x)", "(?<π>x)\\k<π>", "(?<π>x)\\k<\\u03c0>", "(?<a>x)(?<\\u0061>y)",
  // Class ranges by UTF-16 code unit, and Annex B escapes in a class.
  "[😀-😁]", "[😁-😀]", "[a-😀]", "[😀-a]", "[\\2-\\1]", "[\\2]", "[\\377-\\1]", "[\\400-\\1]", "[\\8-\\1]",
  "[\\cA-\\c@]", "[\\c]", "[\\c1-\\cA]", "[\\c_-\\cA]", "[\\07-\\1]", "[\\18-\\2]", "[\\u{61}-a]",
  // Error order.
  "(?<a>x)(?<a>y", "(?<a>(?<a>", "(?<a>x)(?<a>y)(", "(?<a>x)(?<a>y))", "(?<a>x)(?<a>y)[", "(?<a>x)(?<a>y)\\k<b>", "(?<=a){2,1}", "(?<=a){2}", "{2,1}", "^{2,1}", "(?<!a){3,1}",
  // \k with named groups present, in and out of a class.
  "(?<a>x)\\k", "(?<a>x)\\ka", "(?<a>x)\\k<", "(?<a>x)\\k<1>", "(?<a>x)[\\k]", "\\k", "[\\k]", "\\k<a",
  "(?<a>x)\\k<a", "\\k(?<a>x)", "[(?<a>]\\k", "\\(?<a>x)\\k", "(?<a>x)\\k<b", "(?<=x)\\k(?<a>y)",
];
const out = [];
for (const pattern of PATTERNS) {
  for (const flags of ["", "d"]) {
    try {
      new RegExp(pattern, flags);
      out.push({ pattern, flags, message: "compiled" });
    } catch (error) {
      out.push({ pattern, flags, message: error.message });
    }
  }
}
process.stdout.write(`${JSON.stringify(out, null, 2)}\n`);
