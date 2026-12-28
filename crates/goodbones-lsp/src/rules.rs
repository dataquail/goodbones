//! Where in the manifest each rule is stated, by its name: the join between a diagnostic and the
//! node that says why, as the browser's atlas joins them (`packages/browser/src/model/atlas.ts`).
//!
//! A tree node's rules are named by its slug (`core/src/domain`), which lowering builds from the
//! keys down to it, and a suffix saying which of the node's fields the rule came from. A flat rule
//! (`exports`, `graph`) is named by the manifest. The index is built from the manifest's value
//! as read, so it answers for a manifest that does not load too: a probe refusal names its rules.

use std::collections::HashMap;

use goodbones_core::kernel::manifest_path::{ManifestLocator, ManifestPath, Segment};
use goodbones_core::kernel::paths;
use goodbones_core::kernel::value::Value;

/// A position in one of the manifest's files: the absolute path, and a 1-based line and column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ManifestSite {
    pub file: String,
    pub line: usize,
    pub column: usize,
}

/// Rule names to the manifest paths that state them.
#[derive(Default)]
pub(crate) struct RuleIndex {
    /// A tree node's slug, to its path.
    nodes: HashMap<String, ManifestPath>,
    /// A rule named outright (`exports`, `graph`, the repository's `deny`, a root's taxonomy), or by
    /// an entry's `id`: the first that has it.
    named: HashMap<String, ManifestPath>,
}

fn strip_slash(key: &str) -> &str {
    key.strip_suffix('/').unwrap_or(key)
}

fn is_js_space(one: char) -> bool {
    one.is_whitespace() || one == '\u{feff}'
}

/// The first of `key.split(/\s*\|\s*/)`, its trailing slash stripped, as lowering names a child.
fn first_alternative(key: &str) -> String {
    let parts: Vec<&str> = key.split('|').collect();
    let last = parts.len().saturating_sub(1);
    parts
        .iter()
        .enumerate()
        .map(|(index, one)| {
            let one = if index > 0 {
                one.trim_start_matches(is_js_space)
            } else {
                one
            };
            let one = if index < last {
                one.trim_end_matches(is_js_space)
            } else {
                one
            };
            strip_slash(one).to_owned()
        })
        .find(|one| !one.is_empty())
        .unwrap_or_default()
}

/// A root key's slug: every run of non-alphanumerics a dash, one leading and one trailing dash
/// dropped (`root_name_of` in lowering).
fn root_name_of(key: &str) -> String {
    let mut out = String::new();
    let mut in_run = false;
    for one in strip_slash(key).chars() {
        if one.is_ascii_alphanumeric() {
            out.push(one);
            in_run = false;
        } else if !in_run {
            out.push('-');
            in_run = true;
        }
    }
    let out = out.strip_prefix('-').unwrap_or(&out);
    out.strip_suffix('-').unwrap_or(out).to_owned()
}

fn field<'v>(value: &'v Value, name: &str) -> Option<&'v Value> {
    value.as_object()?.get(name)
}

fn key(segment: &str) -> Segment {
    Segment::from(segment)
}

/// The field of a node a rule's suffix names (`deny-2` is `imports.deny[2]`).
fn field_of(suffix: &str) -> Option<ManifestPath> {
    let indexed = |prefix: &str| {
        suffix
            .strip_prefix(prefix)
            .and_then(|index| index.parse::<usize>().ok())
    };
    if let Some(index) = indexed("deny-") {
        return Some(vec![key("imports"), key("deny"), Segment::from(index)]);
    }
    if let Some(index) = indexed("members-") {
        return Some(vec![key("members"), Segment::from(index)]);
    }
    if let Some(index) = indexed("surface-") {
        return Some(vec![key("surface"), Segment::from(index)]);
    }
    if let Some(index) = indexed("lines-") {
        return Some(vec![key("lines"), Segment::from(index)]);
    }
    if let Some(index) = indexed("requires-") {
        return Some(vec![key("requires"), Segment::from(index)]);
    }
    if let Some(index) = indexed("cargo-features-") {
        return Some(vec![key("cargo"), key("features"), Segment::from(index)]);
    }
    if let Some(index) = indexed("cargo-cfg-") {
        return Some(vec![key("cargo"), key("cfg"), Segment::from(index)]);
    }
    let field = match suffix {
        "cargo" => "cargo",
        "imports" => "imports",
        "imported-by" => "importedBy",
        "requires" => "requires",
        "naming" | "naming-folder" => "name",
        "layout" => "layout",
        _ => return None,
    };
    Some(vec![key(field)])
}

impl RuleIndex {
    /// The index of a manifest's value, as read (its `include`s expanded).
    pub(crate) fn of(manifest: &Value) -> Self {
        let mut index = Self::default();
        if let Some(tree) = field(manifest, "tree").and_then(Value::as_object) {
            for (root, node) in tree.iter() {
                let path = vec![key("tree"), key(root)];
                index
                    .named
                    .insert(format!("{}/taxonomy", strip_slash(root)), path.clone());
                index.walk(&root_name_of(root), node, path);
            }
        }
        index.denials("repo", field(manifest, "deny"), &[key("deny")]);
        index.flat(field(manifest, "exports"), &[key("exports")]);
        if let Some(graph) = field(manifest, "graph") {
            for kind in ["cycles", "orphans", "reach"] {
                index.flat(field(graph, kind), &[key("graph"), key(kind)]);
            }
        }
        if let Some(cargo) = field(manifest, "cargo") {
            let checks = field(cargo, "checks").and_then(Value::as_object);
            for check in checks
                .into_iter()
                .flat_map(goodbones_core::kernel::value::Object::keys)
            {
                let path = vec![key("cargo"), key("checks"), key(check)];
                index.named.insert(format!("cargo/{check}"), path);
            }
            let slack = vec![key("cargo"), key("slack")];
            index.named.insert("cargo/slack".to_owned(), slack);
        }
        for (id, campaign) in field(manifest, "campaigns")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(goodbones_core::kernel::value::Object::iter)
        {
            let at = vec![key("campaigns"), key(id)];
            let objectives = field(campaign, "objectives").and_then(Value::as_object);
            for objective in objectives
                .into_iter()
                .flat_map(goodbones_core::kernel::value::Object::keys)
            {
                let mut path = at.clone();
                path.extend([key("objectives"), key(objective)]);
                index
                    .named
                    .insert(format!("campaign/{id}/{objective}"), path);
            }
            index.named.insert(format!("campaign/{id}"), at);
        }
        index
    }

    fn walk(&mut self, slug: &str, node: &Value, path: ManifestPath) {
        if let Some(children) = field(node, "children").and_then(Value::as_object) {
            for (child, value) in children.iter() {
                let mut child_path = path.clone();
                child_path.push(key("children"));
                child_path.push(key(child));
                self.walk(
                    &format!("{slug}/{}", first_alternative(child)),
                    value,
                    child_path,
                );
            }
        }
        let at = |keys: &[&str]| -> ManifestPath {
            let mut path = path.clone();
            path.extend(keys.iter().map(|one| key(one)));
            path
        };
        if let Some(name) = field(node, "name") {
            self.identified(name, at(&["name"]));
        }
        let deny = field(node, "imports").and_then(|one| field(one, "deny"));
        self.denials(slug, deny, &at(&["imports", "deny"]));
        let of_cargo = |list: &str| field(node, "cargo").and_then(|one| field(one, list));
        for (list, keys) in [
            (field(node, "members"), &["members"][..]),
            (field(node, "surface"), &["surface"][..]),
            (field(node, "lines"), &["lines"][..]),
            (field(node, "requires"), &["requires"][..]),
            (of_cargo("features"), &["cargo", "features"][..]),
            (of_cargo("cfg"), &["cargo", "cfg"][..]),
        ] {
            let entries = list.and_then(Value::as_array).into_iter().flatten();
            for (index, entry) in entries.enumerate() {
                let mut path = at(keys);
                path.push(Segment::from(index));
                self.identified(entry, path);
            }
        }
        self.nodes.insert(slug.to_owned(), path);
    }

    /// An entry by its `id`, if it has one.
    fn identified(&mut self, entry: &Value, path: ManifestPath) {
        if let Some(id) = field(entry, "id").and_then(Value::as_str) {
            self.named.entry(id.to_owned()).or_insert(path);
        }
    }

    /// A list of denials. Lowering makes a rule of each `match` of one, and counts them through.
    fn denials(&mut self, slug: &str, list: Option<&Value>, at: &[Segment]) {
        let mut rule = 0;
        let entries = list.and_then(Value::as_array).into_iter().flatten();
        for (index, entry) in entries.enumerate() {
            let mut path = at.to_vec();
            path.push(Segment::from(index));
            self.identified(entry, path.clone());
            let globs = field(entry, "match").and_then(Value::as_array);
            for _ in 0..globs.map_or(1, Vec::len) {
                self.named
                    .insert(format!("{slug}/deny-{rule}"), path.clone());
                rule += 1;
            }
        }
    }

    fn flat(&mut self, list: Option<&Value>, at: &[Segment]) {
        let Some(rules) = list.and_then(Value::as_array) else {
            return;
        };
        for (index, rule) in rules.iter().enumerate() {
            if let Some(name) = field(rule, "name").and_then(Value::as_str) {
                let mut path = at.to_vec();
                path.push(Segment::from(index));
                self.named.entry(name.to_owned()).or_insert(path);
            }
        }
    }

    /// The manifest path that states a rule, or `None` for a name the index does not know.
    pub(crate) fn path_of(&self, rule: &str) -> Option<ManifestPath> {
        if let Some(path) = self.named.get(rule) {
            return Some(path.clone());
        }
        let (slug, suffix) = rule.rsplit_once('/')?;
        // The cargo family names a node at the repository's root `.`.
        let slug = if slug == "." { "" } else { slug };
        let node = self.nodes.get(slug)?;
        let mut path = node.clone();
        path.extend(field_of(suffix).unwrap_or_default());
        Some(path)
    }

    /// Whether the index can place a rule: what a refusal's list of names is filtered by.
    pub(crate) fn knows(&self, rule: &str) -> bool {
        self.path_of(rule).is_some()
    }
}

/// Where a manifest path was written: in the root manifest, or in a file it included.
pub(crate) fn site_of(
    locate: Option<&ManifestLocator>,
    config_path: &str,
    path: &[Segment],
) -> Option<ManifestSite> {
    let found = locate?(path)?;
    let file = match found.file {
        None => config_path.to_owned(),
        Some(included) => paths::resolve(&paths::dirname(config_path), &included),
    };
    Some(ManifestSite {
        file,
        line: found.line,
        column: found.column,
    })
}

#[cfg(test)]
mod tests {
    use goodbones_core::kernel::manifest_path::Segment;
    use goodbones_core::kernel::value::Value;

    use super::{RuleIndex, first_alternative, root_name_of};

    fn manifest() -> Value {
        Value::from_serde(&serde_json::json!({
            "resolve": {},
            "deny": [{ "from": "a", "to": "b", "message": "m" }],
            "tree": {
                "packages/core/": {
                    "children": {
                        "src/domain/ | src/kernel/": {
                            "imports": { "allow": [] },
                            "cargo": { "cfg": [{}, { "id": "one-host" }] },
                        },
                    },
                },
            },
            "exports": [{ "name": "no-effect-deep", "from": "x", "to": "y", "message": "m" }],
            "graph": { "cycles": [{ "name": "no-cycles", "within": "x", "message": "m" }] },
        }))
    }

    fn keys(path: &[Segment]) -> Vec<String> {
        path.iter().map(Segment::as_key).collect()
    }

    #[test]
    fn names_a_node_as_lowering_does() {
        assert_eq!(root_name_of("packages/core/"), "packages-core");
        assert_eq!(root_name_of("~/@x/"), "x");
        assert_eq!(first_alternative("src/domain/ | src/kernel/"), "src/domain");
    }

    #[test]
    fn places_each_kind_of_rule() {
        let index = RuleIndex::of(&manifest());
        let node = [
            "tree",
            "packages/core/",
            "children",
            "src/domain/ | src/kernel/",
        ];
        let with = |more: &[&str]| -> Vec<String> {
            node.iter()
                .chain(more)
                .map(|one| (*one).to_owned())
                .collect()
        };
        assert_eq!(
            keys(&index.path_of("packages-core/src/domain/imports").unwrap()),
            with(&["imports"])
        );
        assert_eq!(
            keys(&index.path_of("packages-core/src/domain/deny-1").unwrap()),
            with(&["imports", "deny", "1"])
        );
        assert_eq!(
            keys(&index.path_of("packages-core/src/domain/surface-0").unwrap()),
            with(&["surface", "0"])
        );
        for (rule, index_of) in [
            ("packages-core/src/domain/cargo-cfg-0", "0"),
            ("one-host", "1"),
        ] {
            assert!(index.knows(rule));
            assert_eq!(
                keys(&index.path_of(rule).unwrap()),
                with(&["cargo", "cfg", index_of])
            );
        }
        assert_eq!(
            keys(&index.path_of("packages/core/taxonomy").unwrap()),
            ["tree", "packages/core/"]
        );
        assert_eq!(keys(&index.path_of("repo/deny-0").unwrap()), ["deny", "0"]);
        assert_eq!(
            keys(&index.path_of("no-effect-deep").unwrap()),
            ["exports", "0"]
        );
        assert_eq!(
            keys(&index.path_of("no-cycles").unwrap()),
            ["graph", "cycles", "0"]
        );
        assert!(index.path_of("elsewhere/imports").is_none());
    }
}
