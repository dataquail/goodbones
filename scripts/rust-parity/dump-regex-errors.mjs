// Prints V8's message for each invalid regular expression in the table, so the Rust engine's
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
];
const out = [];
for (const pattern of PATTERNS) {
  for (const flags of ["", "d"]) {
    try {
      new RegExp(pattern, flags);
    } catch (error) {
      out.push({ pattern, flags, message: error.message });
    }
  }
}
process.stdout.write(`${JSON.stringify(out, null, 2)}\n`);
