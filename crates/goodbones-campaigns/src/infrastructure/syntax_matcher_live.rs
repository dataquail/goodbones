//! The core's `SyntaxMatcher` port over ast-grep (`packages/ast-grep/src/matcher.ts`), built from
//! the crates the oracle's `@ast-grep/napi` 0.45.3 is built from. A campaign's `syntax` term is
//! an ast-grep rule object, passed through as a rule core's `rule`; each node it matches becomes
//! a `SyntaxMatch` with its text, what every metavariable captured, its range, and the nearest
//! enclosing named declaration as its anchor.
//!
//! Which grammar parses a file is a table from extension to language: the TypeScript pack's is
//! [`typescript_languages`], and a matcher for another pack is built with its own table.

use std::sync::{Arc, OnceLock};

use ast_grep_config::{DeserializeEnv, SerializableRuleCore};
use ast_grep_core::tree_sitter::{LanguageExt, StrDoc};
use ast_grep_core::{AstGrep, Node};
use ast_grep_language::SupportLang;
use goodbones_core::ports::syntax_matcher::{
    Position, Range, SyntaxMatch, SyntaxMatcher, SyntaxRuleInvalid, SyntaxTree,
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

/// `$NAME` in the rule's text: the metavariables asked for by name.
fn metavariables_of(rule: &serde_json::Value) -> Vec<String> {
    let text = rule.to_string();
    let mut found: Vec<String> = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((_, one)) = chars.next() {
        if one != '$' {
            continue;
        }
        let mut name = String::new();
        while let Some((_, next)) = chars.peek() {
            let fits = if name.is_empty() {
                next.is_ascii_uppercase() || *next == '_'
            } else {
                next.is_ascii_uppercase() || next.is_ascii_digit() || *next == '_'
            };
            if !fits {
                break;
            }
            name.push(*next);
            chars.next();
        }
        if !name.is_empty() && !found.contains(&name) {
            found.push(name);
        }
    }
    found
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
}

/// Cheap to clone: every clone is the one parse.
#[derive(Clone)]
struct LiveTree(Arc<Parsed>);

impl Parsed {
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
        if !rule.is_object() {
            let named = match rule {
                serde_json::Value::Null => "object",
                serde_json::Value::Bool(_) => "boolean",
                serde_json::Value::Number(_) => "number",
                serde_json::Value::String(_) => "string",
                _ => "object",
            };
            return Err(SyntaxRuleInvalid {
                detail: format!("a syntax rule is an object of ast-grep rule keys, not {named}"),
            });
        }
        let refused = |detail: String| SyntaxRuleInvalid { detail };
        let core: SerializableRuleCore =
            serde_json::from_value(serde_json::json!({ "rule": rule }))
                .map_err(|error| refused(with_causes(&error)))?;
        let matcher = core
            .get_matcher(DeserializeEnv::new(self.0.language))
            .map_err(|error| refused(with_causes(&error)))?;
        let names = metavariables_of(rule);
        Ok(self
            .0
            .root
            .root()
            .find_all(&matcher)
            .map(|found| {
                let env = found.get_env();
                let mut captures = IndexMap::new();
                for name in &names {
                    if let Some(single) = env.get_match(name) {
                        captures.insert(name.clone(), single.text().into_owned());
                        continue;
                    }
                    let several = env.get_multiple_matches(name);
                    if !several.is_empty() {
                        captures.insert(
                            name.clone(),
                            several.iter().map(|one| one.text().into_owned()).collect(),
                        );
                    }
                }
                let node: &Node<'_, Doc> = &found;
                SyntaxMatch {
                    text: node.text().into_owned(),
                    captures,
                    range: range_of(node, &self.0.source),
                    anchor: anchor_of(node),
                }
            })
            .collect())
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
        }))))
    }
}

#[cfg(test)]
mod tests {
    use super::AstGrepMatcher;
    use goodbones_core::ports::syntax_matcher::{Position, SyntaxMatcher};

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
            .find_all(&serde_json::json!({ "pattern": "fetch($A)" }))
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
                serde_json::json!({ "all": [{ "kind": "nope" }] }),
                "`rule` is not configured correctly.\n |->Rule contains invalid kind matcher.\n |->Invalid Kind\n |->Kind `nope` is invalid.",
            ),
            (
                serde_json::json!({ "pattern": "" }),
                "`rule` is not configured correctly.\n |->Rule contains invalid pattern matcher.\n |->No AST root is detected. Please check the pattern source ``.",
            ),
            (
                serde_json::json!({ "regex": "(" }),
                "`rule` is not configured correctly.\n |->Rule contains invalid regex matcher.\n |->Parsing text matcher fails.\n |->regex parse error:\n    (\n    ^\nerror: unclosed group",
            ),
            (
                serde_json::json!({ "matches": "u" }),
                "`rule` is not configured correctly.\n |->Rule contains invalid matches reference.\n |->Rule `u` is not defined.",
            ),
            (
                serde_json::json!({}),
                "`rule` is not configured correctly.\n |->Rule must have one positive matcher.",
            ),
            (
                serde_json::json!({ "kind": 5 }),
                "invalid type: integer `5`, expected a string",
            ),
        ] {
            assert_eq!(detail_of(rule), detail);
        }
    }
}
