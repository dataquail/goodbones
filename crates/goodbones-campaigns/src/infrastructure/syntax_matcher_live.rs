//! The core's `SyntaxMatcher` port over ast-grep (`packages/ast-grep/src/matcher.ts`), built from
//! the crates the oracle's `@ast-grep/napi` 0.45.3 is built from. A campaign's `syntax` term is
//! an ast-grep rule object, passed through as a rule core's `rule`; each node it matches becomes
//! a `SyntaxMatch` with its text, what every metavariable captured, its range, and the nearest
//! enclosing named declaration as its anchor.
//!
//! Which grammar parses a file is a table from extension to language: the TypeScript pack's is
//! [`typescript_languages`], and a matcher for another pack is built with its own table.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use ast_grep_config::{DeserializeEnv, SerializableRuleCore};
use ast_grep_core::matcher::MatcherExt as _;
use ast_grep_core::tree_sitter::{LanguageExt, StrDoc};
use ast_grep_core::{AstGrep, Matcher as _, Node, NodeMatch};
use ast_grep_language::SupportLang;
use goodbones_core::ports::syntax_matcher::{
    Position, QueryFailed, QueryLimits, Range, SyntaxMatch, SyntaxMatcher, SyntaxRuleInvalid,
    SyntaxTree,
};
use indexmap::IndexMap;

type Doc = StrDoc<SupportLang>;

/// The extensions the TypeScript pack walks, to the grammar each is parsed with.
pub fn typescript_languages() -> Vec<(String, SupportLang)> {
    [
        (".ts", SupportLang::TypeScript),
        (".mts", SupportLang::TypeScript),
        (".cts", SupportLang::TypeScript),
        (".tsx", SupportLang::Tsx),
        (".js", SupportLang::JavaScript),
        (".mjs", SupportLang::JavaScript),
        (".cjs", SupportLang::JavaScript),
        (".jsx", SupportLang::JavaScript),
    ]
    .into_iter()
    .map(|(extension, language)| (extension.to_owned(), language))
    .collect()
}

/// The tree-sitter kinds that declare a name in their `name` field.
const DECLARATION_KINDS: [&str; 12] = [
    "class_declaration",
    "abstract_class_declaration",
    "function_declaration",
    "generator_function_declaration",
    "method_definition",
    "method_signature",
    "variable_declarator",
    "type_alias_declaration",
    "interface_declaration",
    "enum_declaration",
    "internal_module",
    "module",
];

fn is_declaration(node: &Node<'_, Doc>) -> bool {
    DECLARATION_KINDS.contains(&node.kind().as_ref())
}

fn name_of(node: &Node<'_, Doc>) -> Option<String> {
    node.field("name").map(|name| name.text().into_owned())
}

/// The match itself when it is a named declaration, else the nearest ancestor that is one.
fn anchor_of(node: &Node<'_, Doc>) -> Option<String> {
    if is_declaration(node)
        && let Some(own) = name_of(node)
    {
        return Some(own);
    }
    node.ancestors()
        .filter(is_declaration)
        .find_map(|ancestor| name_of(&ancestor))
}

/// A position as the napi binding reports it: the column in UTF-16 code units.
fn position_at(source: &str, line: usize, byte_column: usize, byte_offset: usize) -> Position {
    let column = source
        .get(byte_offset.saturating_sub(byte_column)..byte_offset)
        .map_or(byte_column, |prefix| prefix.encode_utf16().count());
    Position {
        line: i64::try_from(line).unwrap_or(i64::MAX),
        column: i64::try_from(column).unwrap_or(i64::MAX),
    }
}

fn range_of(node: &Node<'_, Doc>, source: &str) -> Range {
    let at = |position: ast_grep_core::Position, offset: usize| {
        let (line, column) = position.byte_point();
        position_at(source, line, column, offset)
    };
    let bytes = node.range();
    Range {
        start: at(node.start_pos(), bytes.start),
        end: at(node.end_pos(), bytes.end),
    }
}

/// Calls `found` with the name of each metavariable a text writes, `$$$` or `$$` before it or not.
fn metavariables_in(text: &str, found: &mut impl FnMut(&str, bool)) {
    let mut dollars = 0;
    let mut rest = text;
    while let Some(one) = rest.chars().next() {
        let after = rest.strip_prefix(one).unwrap_or_default();
        if one == '$' {
            dollars += 1;
            let starts = after.starts_with(|next: char| next.is_ascii_uppercase() || next == '_');
            let end = after
                .find(|next: char| {
                    !(next.is_ascii_uppercase() || next.is_ascii_digit() || next == '_')
                })
                .unwrap_or(after.len());
            if let (true, Some((name, past))) = (starts, after.split_at_checked(end)) {
                found(name, dollars >= 3);
                dollars = 0;
                rest = past;
                continue;
            }
        } else {
            dollars = 0;
        }
        rest = after;
    }
}

/// What a rule makes ast-grep do to a file, as far as a limit asks. Read off the rule as it is
/// written, erring towards more.
#[derive(Default)]
struct Reach {
    /// The metavariables asked for by name, in the order written.
    names: Vec<String>,
    /// How many times the file's depth may be on the stack at once. Two things recurse over the
    /// file and not the rule: a name met again, whose two captures are compared, and a `has`
    /// whose `stopBy` is a rule. One such `has` inside another adds its own, since an `inside`
    /// between them climbs back up.
    descents: usize,
    /// How many `$$$NAME` the rule writes, each of which holds a list of nodes.
    lists: usize,
    /// How deep the rule nests: each level may hold its own copy of what is captured.
    levels: usize,
}

impl Reach {
    fn of(rule: &serde_json::Value) -> Self {
        let mut reach = Self::default();
        metavariables_in(&rule.to_string(), &mut |name, _| {
            if !reach.names.iter().any(|known| known == name) {
                reach.names.push(name.to_owned());
            }
        });
        let mut uses: HashMap<String, usize> = HashMap::new();
        reach.walk(rule, 0, 0, 1, &mut uses);
        // A name that starts with `_` captures nothing.
        if uses
            .iter()
            .any(|(name, uses)| *uses > 1 && !name.starts_with('_'))
        {
            reach.descents += 1;
        }
        reach
    }

    fn walk(
        &mut self,
        rule: &serde_json::Value,
        level: usize,
        descents: usize,
        weight: usize,
        uses: &mut HashMap<String, usize>,
    ) {
        self.levels = self.levels.max(level);
        self.descents = self.descents.max(descents);
        match rule {
            serde_json::Value::String(text) => metavariables_in(text, &mut |name, list| {
                *uses.entry(name.to_owned()).or_default() += weight;
                self.lists += usize::from(list);
            }),
            serde_json::Value::Array(items) => {
                for one in items {
                    self.walk(one, level + 1, descents, weight, uses);
                }
            }
            serde_json::Value::Object(object) => {
                for (key, one) in object {
                    let stops =
                        key == "has" && one.get("stopBy").is_some_and(serde_json::Value::is_object);
                    // What an `nthChild` captures stays captured when the position is then wrong,
                    // so a name written once there may be compared with itself.
                    let weight = if key == "nthChild" { 2 } else { weight };
                    self.walk(one, level + 1, descents + usize::from(stops), weight, uses);
                }
            }
            serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {
            }
        }
    }
}

/// How a file's tree is shaped.
#[derive(Clone, Copy)]
struct Shape {
    /// Levels from the root to the deepest node.
    depth: usize,
    /// The most children one node has.
    widest: usize,
}

/// What is left of the bytes a query's matches may hold.
struct Room {
    left: usize,
    limit: usize,
}

/// What one match costs besides its texts, in this process and as `QuickJS` is handed it.
const MATCH_BYTES: usize = 256;

impl Room {
    fn new(limit: usize) -> Self {
        Self { left: limit, limit }
    }

    fn take(&mut self, bytes: usize) -> Result<(), QueryFailed> {
        self.left = self
            .left
            .checked_sub(bytes)
            .ok_or(QueryFailed::TooLarge { limit: self.limit })?;
        Ok(())
    }
}

/// A named declaration, for anchoring a position.
struct Declared {
    name: String,
    start: Position,
    end: Position,
}

fn before(left: Position, right: Position) -> bool {
    left.line < right.line || (left.line == right.line && left.column <= right.column)
}

/// An error and every cause under it, joined as the napi binding joins them: the top of the
/// chain says only that the rule is wrong, and the last cause says how.
fn with_causes(error: &dyn std::error::Error) -> String {
    let mut sentence = error.to_string();
    let mut cause = error.source();
    while let Some(one) = cause {
        sentence.push_str("\n |->");
        sentence.push_str(&one.to_string());
        cause = one.source();
    }
    sentence
}

struct Parsed {
    root: AstGrep<Doc>,
    source: String,
    language: SupportLang,
    declared: OnceLock<Vec<Declared>>,
    shape: OnceLock<Shape>,
}

/// Cheap to clone: every clone is the one parse.
#[derive(Clone)]
struct LiveTree(Arc<Parsed>);

impl Parsed {
    /// Measured with a loop: the tree is as deep as whoever wrote the file made it.
    fn shape(&self) -> Shape {
        *self.shape.get_or_init(|| {
            let root = self.root.root().get_inner_node();
            let mut cursor = root.walk();
            let mut shape = Shape {
                depth: 0,
                widest: 1,
            };
            // The siblings seen so far at each level above.
            let mut above = Vec::new();
            let mut siblings = 1;
            loop {
                if cursor.goto_first_child() {
                    above.push(siblings);
                    siblings = 1;
                    shape.depth = shape.depth.max(above.len());
                    continue;
                }
                while !cursor.goto_next_sibling() {
                    let Some(held) = above.pop().filter(|_| cursor.goto_parent()) else {
                        return shape;
                    };
                    siblings = held;
                }
                siblings += 1;
                shape.widest = shape.widest.max(siblings);
            }
        })
    }

    /// Refuses what cannot be stopped once it has begun.
    fn refuse(&self, reach: &Reach, limits: &QueryLimits<'_>) -> Result<(), QueryFailed> {
        if let Some(limit) = limits.depth.checked_div(reach.descents) {
            let depth = self.shape().depth;
            if depth > limit {
                return Err(QueryFailed::TooDeep { depth, limit });
            }
        }
        if reach.lists > 0 {
            let held = self
                .shape()
                .widest
                .saturating_mul(size_of::<Node<'_, Doc>>())
                .saturating_mul(reach.lists)
                .saturating_mul(reach.levels);
            if held > limits.bytes {
                return Err(QueryFailed::TooLarge {
                    limit: limits.bytes,
                });
            }
        }
        Ok(())
    }

    /// A match as the port gives it, each text counted before it is copied.
    fn read(
        &self,
        found: &NodeMatch<'_, Doc>,
        names: &[String],
        room: &mut Room,
    ) -> Result<SyntaxMatch, QueryFailed> {
        room.take(MATCH_BYTES + found.range().len())?;
        let env = found.get_env();
        let mut captures = IndexMap::new();
        for name in names {
            if let Some(single) = env.get_match(name) {
                room.take(name.len() + single.range().len())?;
                captures.insert(name.clone(), single.text().into_owned());
                continue;
            }
            let several = env.get_multiple_matches(name);
            if !several.is_empty() {
                let held: usize = several.iter().map(|one| one.range().len()).sum();
                room.take(name.len() + held)?;
                captures.insert(
                    name.clone(),
                    several.iter().map(|one| one.text().into_owned()).collect(),
                );
            }
        }
        let node: &Node<'_, Doc> = found;
        let anchor = anchor_of(node);
        room.take(anchor.as_ref().map_or(0, String::len))?;
        Ok(SyntaxMatch {
            text: node.text().into_owned(),
            captures,
            range: range_of(node, &self.source),
            anchor,
        })
    }

    /// Every named declaration, kind by kind in the order the oracle asks for them.
    fn declarations(&self) -> &[Declared] {
        self.declared.get_or_init(|| {
            let nodes: Vec<Node<'_, Doc>> = self.root.root().dfs().collect();
            let mut found = Vec::new();
            for kind in DECLARATION_KINDS {
                for node in nodes.iter().filter(|node| node.kind() == kind) {
                    let Some(name) = name_of(node) else {
                        continue;
                    };
                    let range = range_of(node, &self.source);
                    found.push(Declared {
                        name,
                        start: range.start,
                        end: range.end,
                    });
                }
            }
            found
        })
    }
}

impl SyntaxTree for LiveTree {
    fn find_all(&self, rule: &serde_json::Value) -> Result<Vec<SyntaxMatch>, SyntaxRuleInvalid> {
        let unlimited = QueryLimits {
            depth: usize::MAX,
            bytes: usize::MAX,
            late: &|| false,
        };
        self.find_within(rule, &unlimited)
            .map_err(|failed| match failed {
                QueryFailed::Invalid(invalid) => invalid,
                other @ (QueryFailed::TooDeep { .. }
                | QueryFailed::TooLarge { .. }
                | QueryFailed::Late) => SyntaxRuleInvalid {
                    detail: other.to_string(),
                },
            })
    }

    fn find_within(
        &self,
        rule: &serde_json::Value,
        limits: &QueryLimits<'_>,
    ) -> Result<Vec<SyntaxMatch>, QueryFailed> {
        if !rule.is_object() {
            let named = match rule {
                // JavaScript's `typeof`, for which `null` is an object.
                serde_json::Value::Null
                | serde_json::Value::Array(_)
                | serde_json::Value::Object(_) => "object",
                serde_json::Value::Bool(_) => "boolean",
                serde_json::Value::Number(_) => "number",
                serde_json::Value::String(_) => "string",
            };
            return Err(QueryFailed::Invalid(SyntaxRuleInvalid {
                detail: format!("a syntax rule is an object of ast-grep rule keys, not {named}"),
            }));
        }
        let refused = |detail: String| QueryFailed::Invalid(SyntaxRuleInvalid { detail });
        let core: SerializableRuleCore =
            serde_json::from_value(serde_json::json!({ "rule": rule }))
                .map_err(|error| refused(with_causes(&error)))?;
        let matcher = core
            .get_matcher(DeserializeEnv::new(self.0.language))
            .map_err(|error| refused(with_causes(&error)))?;
        let reach = Reach::of(rule);
        self.0.refuse(&reach, limits)?;
        let root = self.0.root.root();
        let kinds = matcher.potential_kinds();
        let mut room = Room::new(limits.bytes);
        let mut matches = Vec::new();
        // What ast-grep's own `find_all` does, stopping between one node and the next.
        for node in root.dfs() {
            if (limits.late)() {
                return Err(QueryFailed::Late);
            }
            if kinds
                .as_ref()
                .is_some_and(|kinds| !kinds.contains(node.kind_id().into()))
            {
                continue;
            }
            if let Some(found) = matcher.match_node(node) {
                matches.push(self.0.read(&found, &reach.names, &mut room)?);
            }
        }
        Ok(matches)
    }

    fn anchor_at(&self, position: Position) -> Option<String> {
        let mut innermost: Option<&Declared> = None;
        for one in self.0.declarations() {
            if !(before(one.start, position) && before(position, one.end)) {
                continue;
            }
            if innermost.is_none_or(|known| before(known.start, one.start)) {
                innermost = Some(one);
            }
        }
        innermost.map(|one| one.name.clone())
    }

    fn shared(&self) -> Arc<dyn SyntaxTree + Send + Sync> {
        Arc::new(self.clone())
    }
}

/// The matcher, over a table of extensions to grammars.
pub struct AstGrepMatcher {
    languages: Vec<(String, SupportLang)>,
}

impl AstGrepMatcher {
    pub fn new(languages: Vec<(String, SupportLang)>) -> Self {
        Self { languages }
    }

    /// The TypeScript pack's matcher.
    pub fn typescript() -> Self {
        Self::new(typescript_languages())
    }
}

fn extension_of(file: &str) -> &str {
    let base = file
        .rfind('/')
        .and_then(|at| file.get(at + 1..))
        .unwrap_or(file);
    base.rfind('.')
        .and_then(|dot| base.get(dot..))
        .unwrap_or("")
}

impl SyntaxMatcher for AstGrepMatcher {
    fn parse(&self, file: &str, text: &str) -> Option<Box<dyn SyntaxTree>> {
        let extension = extension_of(file);
        let (_, language) = self.languages.iter().find(|(one, _)| one == extension)?;
        Some(Box::new(LiveTree(Arc::new(Parsed {
            root: language.ast_grep(text),
            source: text.to_owned(),
            language: *language,
            declared: OnceLock::new(),
            shape: OnceLock::new(),
        }))))
    }
}

#[cfg(test)]
mod tests {
    use super::AstGrepMatcher;
    use goodbones_core::ports::syntax_matcher::{Position, SyntaxMatcher, SyntaxTree};
    use serde_json::json;

    #[test]
    fn matches_a_pattern_and_anchors_it_on_its_declaration() {
        let matcher = AstGrepMatcher::typescript();
        let tree = matcher
            .parse(
                "src/a.ts",
                "export function load() {\n  return fetch($url);\n}\nconst x = fetch(1);\n",
            )
            .expect("a .ts file parses");
        let found = tree
            .find_all(&json!({ "pattern": "fetch($A)" }))
            .expect("the rule reads");
        let summary: Vec<(String, Option<String>, Option<String>)> = found
            .iter()
            .map(|one| {
                (
                    one.text.clone(),
                    one.anchor.clone(),
                    one.captures.get("A").cloned(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                (
                    "fetch($url)".to_owned(),
                    Some("load".to_owned()),
                    Some("$url".to_owned())
                ),
                (
                    "fetch(1)".to_owned(),
                    Some("x".to_owned()),
                    Some("1".to_owned())
                ),
            ]
        );
        assert_eq!(
            tree.anchor_at(Position { line: 1, column: 4 }),
            Some("load".to_owned())
        );
        assert_eq!(tree.anchor_at(Position { line: 4, column: 0 }), None);
        assert!(matcher.parse("src/a.rs", "fn main() {}").is_none());
        // Line 0 in another tool's report is -1 here: before every declaration.
        let before_all = Position {
            line: -1,
            column: -1,
        };
        assert_eq!(tree.anchor_at(before_all), None);
    }

    #[test]
    fn an_invalid_rule_is_refused_with_every_cause() {
        let matcher = AstGrepMatcher::typescript();
        let tree = matcher
            .parse("src/a.ts", "const x = 1;")
            .expect("a .ts file parses");
        let detail_of = |rule: serde_json::Value| {
            tree.find_all(&rule)
                .expect_err("the rule is invalid")
                .detail
        };
        // Each as `@ast-grep/napi` 0.45.3 throws it.
        for (rule, detail) in [
            (
                json!({ "all": [{ "kind": "nope" }] }),
                "`rule` is not configured correctly.\n |->Rule contains invalid kind matcher.\n |->Invalid Kind\n |->Kind `nope` is invalid.",
            ),
            (
                json!({ "pattern": "" }),
                "`rule` is not configured correctly.\n |->Rule contains invalid pattern matcher.\n |->No AST root is detected. Please check the pattern source ``.",
            ),
            (
                json!({ "regex": "(" }),
                "`rule` is not configured correctly.\n |->Rule contains invalid regex matcher.\n |->Parsing text matcher fails.\n |->regex parse error:\n    (\n    ^\nerror: unclosed group",
            ),
            (
                json!({ "matches": "u" }),
                "`rule` is not configured correctly.\n |->Rule contains invalid matches reference.\n |->Rule `u` is not defined.",
            ),
            (
                json!({}),
                "`rule` is not configured correctly.\n |->Rule must have one positive matcher.",
            ),
            (
                json!({ "kind": 5 }),
                "invalid type: integer `5`, expected a string",
            ),
        ] {
            assert_eq!(detail_of(rule), detail);
        }
    }

    fn parsed(file: &str, text: &str) -> Box<dyn SyntaxTree> {
        AstGrepMatcher::typescript()
            .parse(file, text)
            .expect("the extension has a grammar")
    }

    /// One rule per form ast-grep has, so one renamed upstream fails here.
    #[test]
    fn every_rule_form_is_passed_through() {
        let tree = parsed(
            "src/a.tsx",
            "function a() { b(); }\nconst c = () => { useState(); };\nuseEffect();",
        );
        for (rule, texts) in [
            (
                json!({ "kind": "call_expression" }),
                &["b()", "useState()", "useEffect()"][..],
            ),
            (
                json!({ "kind": "call_expression", "regex": "^use" }),
                &["useState()", "useEffect()"],
            ),
            (
                json!({ "kind": "function_declaration", "has": { "pattern": "b()", "stopBy": "end" } }),
                &["function a() { b(); }"],
            ),
            (
                json!({ "pattern": "$F()", "inside": { "kind": "arrow_function", "stopBy": "end" } }),
                &["useState()"],
            ),
            (
                json!({ "all": [{ "kind": "call_expression" }, { "regex": "Effect" }] }),
                &["useEffect()"],
            ),
            (
                json!({ "any": [{ "pattern": "b()" }, { "pattern": "useEffect()" }] }),
                &["b()", "useEffect()"],
            ),
            (
                json!({ "kind": "call_expression", "not": { "regex": "^use" } }),
                &["b()"],
            ),
            (
                json!({ "kind": "call_expression", "nthChild": 1 }),
                &["b()", "useState()", "useEffect()"],
            ),
        ] {
            let found: Vec<String> = tree
                .find_all(&rule)
                .expect("the rule reads")
                .into_iter()
                .map(|one| one.text)
                .collect();
            assert_eq!(found, texts, "{rule}");
        }
    }

    #[test]
    fn a_match_is_anchored_on_the_nearest_named_declaration_of_every_kind() {
        let tree = parsed(
            "src/a.ts",
            "class C { m() { hit(1); } }\n\
             abstract class AC { p = hit(2); }\n\
             function f() { hit(3); }\n\
             function* g() { hit(4); }\n\
             const v = () => { hit(5); };\n\
             type T = ReturnType<typeof hit>;\n\
             interface I { p: typeof hit }\n\
             enum E { A = hit(8) }\n\
             namespace N { hit(9); }\n\
             hit(10);",
        );
        let anchors = |rule: serde_json::Value| -> Vec<(Option<String>, Option<String>)> {
            tree.find_all(&rule)
                .expect("the rule reads")
                .into_iter()
                .map(|one| (one.captures.get("N").cloned(), one.anchor))
                .collect()
        };
        let known = |number: &str, anchor: Option<&str>| {
            (Some(number.to_owned()), anchor.map(ToOwned::to_owned))
        };
        assert_eq!(
            anchors(json!({ "pattern": "hit($N)" })),
            [
                known("1", Some("m")),
                known("2", Some("AC")),
                known("3", Some("f")),
                known("4", Some("g")),
                known("5", Some("v")),
                known("8", Some("E")),
                known("9", Some("N")),
                known("10", None),
            ]
        );
        // A declaration that is the match is its own anchor.
        for (kind, name) in [
            ("type_alias_declaration", "T"),
            ("interface_declaration", "I"),
            ("function_declaration", "f"),
            ("variable_declarator", "v"),
        ] {
            assert_eq!(
                anchors(json!({ "kind": kind })),
                [(None, Some(name.to_owned()))]
            );
        }
    }

    #[test]
    fn a_position_is_anchored_on_the_innermost_declaration_that_holds_it() {
        let tree = parsed(
            "src/a.ts",
            "export function outer() {\n  const inner = () => {\n    return 1;\n  };\n  return inner;\n}\nconst top = 1;\n",
        );
        for (line, column, anchor) in [
            (2, 4, Some("inner")),
            (4, 2, Some("outer")),
            (6, 8, Some("top")),
            (7, 0, None),
        ] {
            let found = tree.anchor_at(Position { line, column });
            assert_eq!(found.as_deref(), anchor, "{line}:{column}");
        }
        // JavaScript's grammar has no type alias to look for.
        let script = parsed("src/a.js", "function f() { return 1; }");
        let within = Position {
            line: 0,
            column: 16,
        };
        assert_eq!(script.anchor_at(within).as_deref(), Some("f"));
    }

    #[test]
    fn a_rule_that_is_no_object_is_refused_by_what_it_is() {
        let tree = parsed("src/a.ts", "let x = 1;");
        for (rule, named) in [
            (json!("pattern"), "string"),
            (json!(null), "object"),
            (json!([]), "object"),
            (json!(1), "number"),
            (json!(true), "boolean"),
        ] {
            assert_eq!(
                tree.find_all(&rule)
                    .expect_err("the rule is invalid")
                    .detail,
                format!("a syntax rule is an object of ast-grep rule keys, not {named}")
            );
        }
    }

    #[test]
    fn a_file_that_does_not_parse_is_read_as_what_was_recovered() {
        let tree = parsed("src/a.tsx", "let x = ;\nuseState();");
        let found = tree.find_all(&json!({ "pattern": "useState()" }));
        assert_eq!(found.expect("the rule reads").len(), 1);
    }
}
