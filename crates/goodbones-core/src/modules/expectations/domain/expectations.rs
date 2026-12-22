//! A file of expectations: its codec, and the JSON Schema an editor checks one with.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::kernel::errors::ConfigInvalid;
use crate::kernel::facts::BindingKind;
use crate::kernel::manifest_path::{ManifestLocator, ManifestPath, Segment};
use crate::kernel::paths;
use crate::kernel::value::{Value, json_quote};
use crate::modules::manifest::domain::json_schema::plain_json_schema;
use crate::modules::manifest::domain::manifest::{BINDING_KINDS, describe_issue};
use crate::modules::manifest::domain::schema::{
    Field, Refinement, Schema, check, described, optional, required,
};
use crate::ports::StatedTarget;

/// The file `test` reads when it is named none, beside the manifest.
pub const EXPECTATIONS_FILENAME: &str = "architecture.test.yaml";

pub const EXPECTATIONS_SCHEMA_ID: &str =
    "https://dataquail.github.io/goodbones/schema/architecture-test.schema.json";

/// What a policy says of an import or a shape: whether any rule refuses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Allowed,
    Refused,
}

impl Verdict {
    /// The word the file and the report write.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::Refused => "refused",
        }
    }
}

/// What an import lands on: a file, a package or a builtin.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Target {
    File(String),
    External {
        external: String,
        path: Option<String>,
    },
    Builtin {
        builtin: String,
    },
}

impl Target {
    /// The target as a language pack is asked for it.
    pub fn stated(&self) -> StatedTarget<'_> {
        match self {
            Self::File(path) => StatedTarget::File(path),
            Self::External { external, path } => StatedTarget::External {
                package: external,
                path: path.as_deref(),
            },
            Self::Builtin { builtin } => StatedTarget::Builtin(builtin),
        }
    }
}

/// One import, and what the policy should say of it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ImportExpectation {
    pub name: String,
    pub from: String,
    pub to: Target,
    /// The name taken across the edge, which the `exports` rules judge.
    pub symbol: Option<String>,
    pub kind: Option<BindingKind>,
    pub expect: Verdict,
    /// The rule that has to be among those refusing it.
    pub by: Option<String>,
}

/// A small import graph, and what the graph rules should say of it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct GraphExpectation {
    pub name: String,
    #[serde(default)]
    pub edges: IndexMap<String, Vec<String>>,
    /// Files with no edge of their own, and the only ones an `orphans` rule is asked about.
    #[serde(default)]
    pub files: Vec<String>,
    pub expect: Verdict,
    pub by: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct Document {
    #[serde(default)]
    imports: Vec<ImportExpectation>,
    #[serde(default)]
    graph: Vec<GraphExpectation>,
}

/// A decoded file, which can say where in it each expectation was written.
pub struct Expectations {
    /// The file's path, as it was read.
    pub path: String,
    pub imports: Vec<ImportExpectation>,
    pub graph: Vec<GraphExpectation>,
    locate: Option<ManifestLocator>,
}

impl Expectations {
    /// The line an expectation starts on: `family` is `imports` or `graph`.
    pub fn line_of(&self, family: &str, index: usize) -> Option<usize> {
        let at = [Segment::from(family), Segment::from(index)];
        self.locate.as_ref()?(&at).map(|found| found.line)
    }

    /// One refusal at a path into the file, with its line.
    pub fn describe(&self, at: &[Segment], detail: &str) -> String {
        describe_issue(&self.path, self.locate.as_ref(), &[], at, detail)
    }
}

/// Why a path would match no rule as it is written, whatever it names.
fn stray(path: &str) -> Option<String> {
    let detail = if path.is_empty() {
        "a path is not empty".to_owned()
    } else if path.contains('\\') {
        format!("{} has a backslash", json_quote(path))
    } else if path == ".." || path.starts_with("../") {
        format!(
            "{} leaves the repository: paths are from the repository root, not from `from`",
            json_quote(path)
        )
    } else if path.starts_with('/') {
        format!("{} is outside the repository", json_quote(path))
    } else if paths::normalize(path) != path {
        format!(
            "{} is not normalized ({})",
            json_quote(path),
            json_quote(&paths::normalize(path))
        )
    } else {
        return None;
    };
    Some(format!(
        "{detail}. Rules match repo-relative paths, with forward slashes."
    ))
}

type Issues = Vec<(ManifestPath, String)>;

fn stray_at(at: ManifestPath, path: &str, issues: &mut Issues) {
    if let Some(detail) = stray(path) {
        issues.push((at, detail));
    }
}

fn text<'v>(value: &'v Value, key: &str) -> Option<&'v str> {
    value.as_object()?.get(key)?.as_str()
}

fn has(value: &Value, key: &str) -> bool {
    value.as_object().is_some_and(|one| one.contains_key(key))
}

fn by_beside_allowed(value: &Value, issues: &mut Issues) {
    if has(value, "by") && text(value, "expect") == Some(Verdict::Allowed.as_str()) {
        issues.push((
            vec![Segment::from("by")],
            "`by` names the rule that refuses, and `allowed` says that none does. Drop one."
                .to_owned(),
        ));
    }
}

/// Why no import takes `symbol` as `kind`.
fn kind_issue(symbol: Option<&str>, kind: Option<&str>) -> Option<String> {
    let kind = kind?;
    let Some(symbol) = symbol else {
        return Some("`kind` is how `symbol` is taken. State the `symbol` too.".to_owned());
    };
    // `import { default as x }` takes the name `default` as any other.
    let needs = match kind {
        "namespace" => (symbol != "*").then_some("*")?,
        "default" => (symbol != "default").then_some("default")?,
        _ if symbol == "*" => {
            return Some("`*` is the whole module, which is a `namespace` import.".to_owned());
        }
        _ => return None,
    };
    Some(format!(
        "a `{kind}` import takes the symbol {}, not {}.",
        json_quote(needs),
        json_quote(symbol)
    ))
}

fn import_issues(value: &Value) -> Issues {
    let mut issues = Vec::new();
    if let Some(from) = text(value, "from") {
        stray_at(vec![Segment::from("from")], from, &mut issues);
    }
    if let Some(to) = text(value, "to") {
        stray_at(vec![Segment::from("to")], to, &mut issues);
    }
    if let Some(path) = value
        .as_object()
        .and_then(|one| one.get("to"))
        .and_then(|to| text(to, "path"))
    {
        let at = vec![Segment::from("to"), Segment::from("path")];
        stray_at(at, path, &mut issues);
    }
    if let Some(detail) = kind_issue(text(value, "symbol"), text(value, "kind")) {
        issues.push((vec![Segment::from("kind")], detail));
    }
    by_beside_allowed(value, &mut issues);
    issues
}

fn graph_issues(value: &Value) -> Issues {
    let mut issues = Vec::new();
    let edges = value.as_object().and_then(|one| one.get("edges"));
    let files = value.as_object().and_then(|one| one.get("files"));
    let mut stated = 0;
    for (from, targets) in edges
        .and_then(Value::as_object)
        .iter()
        .flat_map(|one| one.iter())
    {
        let at = vec![Segment::from("edges"), Segment::from(from.as_str())];
        stray_at(at.clone(), from, &mut issues);
        for (index, to) in targets.as_array().into_iter().flatten().enumerate() {
            stated += 1;
            let mut at = at.clone();
            at.push(Segment::from(index));
            stray_at(at, to.as_str().unwrap_or_default(), &mut issues);
        }
    }
    for (index, file) in files
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        stated += 1;
        let at = vec![Segment::from("files"), Segment::from(index)];
        stray_at(at, file.as_str().unwrap_or_default(), &mut issues);
    }
    if stated == 0 {
        issues.push((
            Vec::new(),
            "a shape has at least one edge or one of `files`".to_owned(),
        ));
    }
    by_beside_allowed(value, &mut issues);
    issues
}

fn document_issues(value: &Value) -> Issues {
    let stated = ["imports", "graph"]
        .iter()
        .filter_map(|key| value.as_object()?.get(key)?.as_array())
        .any(|one| !one.is_empty());
    if stated {
        Vec::new()
    } else {
        vec![(
            Vec::new(),
            "the file states no expectation, so it tests nothing".to_owned(),
        )]
    }
}

fn filtered(schema: Schema, filter: fn(&Value) -> Issues) -> Schema {
    Schema::Refine(Box::new(schema), Refinement::Filter(filter))
}

fn some_text() -> Schema {
    Schema::Refine(Box::new(Schema::String), Refinement::MinLength(1))
}

fn array(item: Schema) -> Schema {
    Schema::Array(Box::new(item))
}

fn name() -> Field {
    required(
        "name",
        described(
            "What is expected, in words. A failure prints it.",
            some_text(),
        ),
    )
}

fn expect() -> Field {
    required(
        "expect",
        described(
            "`refused`: at least one rule refuses it. `allowed`: no rule does, and the policy speaks of the importing file: a rule or an `unrestricted` node names it, or a rule makes an exception of it for this target. Where no rule but those over every file has a say, `allowed` fails: a misspelled path would pass so. One that is misspelled below a folder a rule covers does pass.",
            Schema::Literals(&["allowed", "refused"]),
        ),
    )
}

fn by() -> Field {
    optional(
        "by",
        described(
            "The rule that has to be among those refusing, by the `ruleName` that `check --json` prints, so that a refusal for another reason fails. Only beside `expect: refused`: `allowed` already says that no rule refuses.",
            some_text(),
        ),
    )
}

fn target() -> Schema {
    Schema::Union(vec![
        described(
            "A file, repo-relative, written out: an alias of the manifest does not apply, and a path that starts with one is refused, even where a folder has that name. One whose import resolves to another file is refused where that file exists: write `x.ts`, not the `x.js` an import of it names. A package or a builtin is not written so, but as `{ external }` or `{ builtin }`. For TypeScript, a path under `node_modules/` stands for the package it is in: write one in full, as the resolver finds it, where the installer does not lay packages out as pnpm does (`node_modules/effect/dist/Effect.js` in a hoisted install).",
            Schema::String,
        ),
        Schema::Struct(vec![
            required(
                "external",
                described(
                    "A package, by the name an `external` allowance has: npm's for TypeScript, the one in its `Cargo.toml` for Rust. One that is in this repository is refused, since an import of it resolves to a file: write that file as a plain `to`.",
                    some_text(),
                ),
            ),
            optional(
                "path",
                described(
                    "The file in the package, from its root, for a rule that tells one from another. TypeScript only, and `index.js` when absent. The package is taken to be in pnpm's store: `node_modules/.pnpm/<package>@<version>/node_modules/<package>/<path>`. In a hoisted install, write the whole path as a plain `to` instead.",
                    Schema::String,
                ),
            ),
        ]),
        Schema::Struct(vec![required(
            "builtin",
            described(
                "A module the runtime ships: `node:crypto` for TypeScript, `std` for Rust. One it does not have is refused.",
                some_text(),
            ),
        )]),
    ])
}

fn import_schema() -> Schema {
    filtered(
        Schema::Struct(vec![
            name(),
            required(
                "from",
                described(
                    "The importing file, repo-relative, written out: an alias of the manifest does not apply. It need not exist. One that `check` would never read is refused: in no resolve scope, not a source file of the scope's language, or in a folder the walk does not enter, such as `dist`, which `check` judges only when the root it is given is that folder or one inside it.",
                    Schema::String,
                ),
            ),
            required(
                "to",
                described(
                    "What the import resolves to. It need not exist, so a misspelled one is not noticed.",
                    target(),
                ),
            ),
            optional(
                "symbol",
                described(
                    "A name taken across the import, for the `exports` rules, which are asked nothing without one. `default` for a default import, `*` for a namespace. One that no rule lists is allowed, a misspelled one too.",
                    some_text(),
                ),
            ),
            optional(
                "kind",
                described(
                    "How `symbol` is taken. When absent, `namespace` for `*`, `default` for `default` where the language has default imports, and `named` for any other. State `named` beside `default` for `import { default as x }`.",
                    Schema::Literals(BINDING_KINDS),
                ),
            ),
            expect(),
            by(),
        ]),
        import_issues,
    )
}

fn graph_schema() -> Schema {
    filtered(
        Schema::Struct(vec![
            name(),
            optional(
                "edges",
                described(
                    "Each importing file, with the files it imports. Repo-relative, as `from` is, and none need exist.",
                    Schema::Record(Box::new(array(Schema::String))),
                ),
            ),
            optional(
                "files",
                described(
                    "Files that are in the graph whether or not an edge names them. An `orphans` rule is asked about these alone, so list here the file it should allow: whatever starts a route in a small graph is imported by nothing.",
                    array(Schema::String),
                ),
            ),
            expect(),
            by(),
        ]),
        graph_issues,
    )
}

/// The file's shape.
pub fn expectations_schema() -> Schema {
    filtered(
        Schema::Struct(vec![
            optional(
                "$schema",
                described("For editors. Ignored by the loader.", Schema::String),
            ),
            optional(
                "imports",
                described(
                    "Single imports, judged by the import rules, and by the `exports` rules where a `symbol` is stated.",
                    array(import_schema()),
                ),
            ),
            optional(
                "graph",
                described(
                    "Small import graphs, judged by the graph rules. Their edges are not judged as imports.",
                    array(graph_schema()),
                ),
            ),
        ]),
        document_issues,
    )
}

/// The document at [`EXPECTATIONS_SCHEMA_ID`].
pub fn expectations_json_schema() -> serde_json::Value {
    plain_json_schema(
        EXPECTATIONS_SCHEMA_ID,
        "Architecture expectations",
        "What a repository expects its architecture manifest to allow and to refuse, as the `test` command reads it from `architecture.test.yaml`.",
        &expectations_schema(),
    )
}

/// Decodes a file's value, or says what is wrong with it, a line for each fault.
pub fn decode_expectations(
    path: &str,
    value: &Value,
    locate: Option<ManifestLocator>,
) -> Result<Expectations, ConfigInvalid> {
    let refused = |detail: String| ConfigInvalid {
        config_path: path.to_owned(),
        detail,
    };
    // A file of comments alone reads as null.
    let empty = Value::Object(crate::kernel::value::Object::new());
    let value = if matches!(value, Value::Null) {
        &empty
    } else {
        value
    };
    let mut issues = Vec::new();
    check(&expectations_schema(), value, &[], &mut issues);
    if !issues.is_empty() {
        let lines: Vec<String> = issues
            .iter()
            .map(|one| describe_issue(path, locate.as_ref(), &[], &one.path, &one.message))
            .collect();
        return Err(refused(format!(
            "the expectations do not decode:\n{}",
            lines.join("\n")
        )));
    }
    let document: Document = serde_json::from_value(value.to_serde())
        .map_err(|error| refused(format!("the expectations do not decode: {error}")))?;
    Ok(Expectations {
        path: path.to_owned(),
        imports: document.imports,
        graph: document.graph,
        locate,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn decode(value: &serde_json::Value) -> Result<Expectations, String> {
        decode_expectations("t.yaml", &Value::from_serde(value), None).map_err(|one| one.detail)
    }

    fn refusal(value: &serde_json::Value) -> String {
        decode(value).err().unwrap_or_else(|| "decodes".to_owned())
    }

    fn import(patch: &serde_json::Value) -> serde_json::Value {
        let mut one = json!({ "name": "n", "from": "a.ts", "to": "b.ts", "expect": "refused" });
        for (key, value) in patch.as_object().unwrap() {
            one[key] = value.clone();
        }
        json!({ "imports": [one] })
    }

    #[test]
    fn reads_each_kind_of_target() {
        for (written, target) in [
            (json!("b.ts"), Target::File("b.ts".to_owned())),
            (
                json!({ "external": "effect", "path": "dist/index.js" }),
                Target::External {
                    external: "effect".to_owned(),
                    path: Some("dist/index.js".to_owned()),
                },
            ),
            (
                json!({ "builtin": "std" }),
                Target::Builtin {
                    builtin: "std".to_owned(),
                },
            ),
        ] {
            let read = decode(&import(&json!({ "to": written }))).unwrap();
            assert_eq!(read.imports[0].to, target);
        }
    }

    #[test]
    fn a_file_that_states_nothing_is_refused() {
        for empty in [
            json!(null),
            json!({}),
            json!({ "imports": [], "graph": [] }),
        ] {
            assert!(refusal(&empty).contains("tests nothing"), "{empty}");
        }
    }

    #[test]
    fn a_path_no_rule_would_match_is_refused() {
        for path in ["", "/a.ts", "./a.ts", "../a.ts", "a//b.ts", "a/", "a\\b.ts"] {
            for key in ["from", "to"] {
                let said = refusal(&import(&json!({ key: path })));
                assert!(said.contains("Rules match repo-relative paths"), "{said}");
            }
            let into = json!({ "to": { "external": "x", "path": path } });
            assert!(refusal(&import(&into)).contains("imports[0].to.path"));
            for shape in [
                json!({ "edges": { path: ["a.ts"] } }),
                json!({ "files": [path] }),
            ] {
                let mut one = json!({ "name": "n", "expect": "refused" });
                one.as_object_mut()
                    .unwrap()
                    .extend(shape.as_object().unwrap().clone());
                let said = refusal(&json!({ "graph": [one] }));
                assert!(said.contains("Rules match repo-relative paths"), "{said}");
            }
        }
        // A route's folder is spelled with parentheses and pluses.
        assert!(
            decode(&import(
                &json!({ "to": "src/routes/(authed)/+page.svelte" })
            ))
            .is_ok()
        );
    }

    #[test]
    fn a_rule_is_named_only_where_one_refuses() {
        assert!(decode(&import(&json!({ "by": "r" }))).is_ok());
        let said = refusal(&import(&json!({ "by": "r", "expect": "allowed" })));
        assert!(said.contains("imports[0].by"), "{said}");
        let shape = json!({ "name": "n", "files": ["a.ts"], "expect": "allowed", "by": "r" });
        assert!(refusal(&json!({ "graph": [shape] })).contains("graph[0].by"));
    }

    #[test]
    fn a_kind_needs_a_symbol_and_a_shape_needs_a_file() {
        assert!(refusal(&import(&json!({ "kind": "default" }))).contains("State the `symbol`"));
        for (symbol, kind) in [
            ("*", "named"),
            ("*", "default"),
            ("make", "namespace"),
            ("make", "default"),
        ] {
            let said = refusal(&import(&json!({ "symbol": symbol, "kind": kind })));
            assert!(said.contains("imports[0].kind"), "{symbol} {kind}: {said}");
        }
        for (symbol, kind) in [
            ("*", "namespace"),
            ("default", "default"),
            ("default", "named"),
            ("make", "named"),
        ] {
            assert!(decode(&import(&json!({ "symbol": symbol, "kind": kind }))).is_ok());
        }
        for shape in [
            json!({}),
            json!({ "edges": {} }),
            json!({ "edges": { "a.ts": [] } }),
        ] {
            let mut one = json!({ "name": "n", "expect": "refused" });
            one.as_object_mut()
                .unwrap()
                .extend(shape.as_object().unwrap().clone());
            assert!(refusal(&json!({ "graph": [one] })).contains("at least one edge"));
        }
    }

    #[test]
    fn an_unknown_key_and_a_misspelled_verdict_are_refused() {
        assert!(refusal(&import(&json!({ "form": "a" }))).contains("Unexpected key"));
        let said = refusal(&import(&json!({ "expect": "refuse" })));
        assert!(said.contains(r#"Expected "allowed" | "refused""#), "{said}");
    }
}
