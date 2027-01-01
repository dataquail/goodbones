//! The cargo family in this host: the workspace's manifests as the Rust pack's index reads them,
//! open documents included, and where in a `Cargo.toml` a finding is shown.

use goodbones_cargo::{
    CargoCrate, CargoDependency, CargoDependencyKind, CargoWorkspace, CargoWorkspaceClient,
    CrateRoot, WorkspaceUnreadable,
};
use goodbones_rust::WorkspaceIndex;
use goodbones_rust::modules::workspace::domain::cargo_manifest::DependencyKind;
use goodbones_rust::modules::workspace::domain::platform::{Platform, platform_of};
use goodbones_rust::modules::workspace::domain::workspace_index::{
    Crate, Dependency, DependencyTarget,
};

use crate::rust_pack::RustPack;
use crate::sites::Span;

fn dependency_of(index: &WorkspaceIndex, one: &Dependency) -> CargoDependency {
    let (package, workspace) = match &one.target {
        DependencyTarget::InRepository(id) => {
            index.krate(*id).map_or((one.key.clone(), false), |krate| {
                (krate.package.clone(), krate.workspace_member)
            })
        }
        DependencyTarget::Foreign(package) => (package.clone(), false),
    };
    CargoDependency {
        key: one.key.clone(),
        package,
        kind: match one.kind {
            DependencyKind::Normal => CargoDependencyKind::Normal,
            DependencyKind::Dev => CargoDependencyKind::Dev,
            DependencyKind::Build => CargoDependencyKind::Build,
        },
        workspace,
        features: one.features.clone(),
        default_features: one.default_features,
        optional: one.optional,
    }
}

fn crate_of(index: &WorkspaceIndex, one: &Crate) -> CargoCrate {
    let targets = one.targets.iter().map(|target| CrateRoot {
        file: target.root.clone(),
        forbids_unsafe: target.forbids_unsafe,
    });
    let outside = one.outside_roots.iter().map(|root| CrateRoot {
        file: root.clone(),
        forbids_unsafe: None,
    });
    CargoCrate {
        dir: one.dir.clone(),
        package: one.package.clone(),
        member: one.workspace_member,
        lints_workspace: one.lints_workspace,
        target_predicates: one.target_predicates.clone(),
        target_triples: one.target_triples.clone(),
        features: one.features.clone(),
        roots: targets.chain(outside).collect(),
        dependencies: one
            .dependencies
            .iter()
            .map(|dependency| dependency_of(index, dependency))
            .collect(),
    }
}

impl CargoWorkspaceClient for RustPack<'_> {
    fn workspace(&self, manifest: &str) -> Result<CargoWorkspace, WorkspaceUnreadable> {
        let index = self
            .index(manifest)
            .map_err(|error| WorkspaceUnreadable(error.to_string()))?;
        Ok(CargoWorkspace {
            crates: index
                .crates
                .iter()
                .map(|one| crate_of(&index, one))
                .collect(),
            unsafe_code: index.unsafe_code.clone(),
            unread: index.unread.clone(),
        })
    }
}

fn unquoted(text: &str) -> &str {
    text.trim().trim_matches(['"', '\''])
}

/// Whether a dependency's inline table renames `package` (`x = { package = "name" }`).
fn renames(line: &str, name: &str) -> bool {
    let packed: String = line.chars().filter(|one| !one.is_whitespace()).collect();
    [format!("package=\"{name}\""), format!("package='{name}'")]
        .iter()
        .any(|one| packed.contains(one.as_str()))
}

/// The parts of the dotted key that a text begins with, without their quotes: up to a `]`, a `=` or the end.
fn dotted_key(text: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut quote = None;
    let mut chars = text.chars();
    while let Some(one) = chars.next() {
        let of_part = match (quote, one) {
            (Some('"'), '\\') => chars.next(),
            (Some(open), _) if open == one => {
                quote = None;
                None
            }
            (Some(_), _) => Some(one),
            (None, '"' | '\'') => {
                quote = Some(one);
                None
            }
            (None, '.') => {
                parts.push(String::new());
                None
            }
            (None, ']' | '=') => break,
            (None, _) => (!one.is_whitespace()).then_some(one),
        };
        if let Some(last) = parts.last_mut() {
            last.extend(of_part);
        }
    }
    parts
}

/// The keys of the `target` tables for a platform that is asked about, each on a line of its own.
fn target_spots(text: &str, is_asked: &dyn Fn(&Platform) -> bool) -> Vec<Span> {
    let mut out = Vec::new();
    let mut table: Vec<String> = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let start = at + line.len() - line.trim_start().len();
        at += line.len();
        let line = line.trim();
        let key = if let Some(header) = line.strip_prefix('[') {
            table = dotted_key(header);
            table.clone()
        } else {
            table.iter().cloned().chain(dotted_key(line)).collect()
        };
        // Beneath the header that has the key, a line says nothing of its own.
        let is_stated_here = line.starts_with('[') || table.len() < 2;
        let asks = match key.as_slice() {
            [target, platform, ..] if target == "target" && is_stated_here => {
                platform_of(platform).is_ok_and(|one| is_asked(&one))
            }
            _ => false,
        };
        if asks {
            out.push(Span {
                start,
                end: start + line.len(),
            });
        }
    }
    out
}

/// Where a `Cargo.toml` says what a finding is about: each `target` table for a `cfg(…)` or a
/// `target.<triple>`, each entry
/// taking the dependency the subject names (`serde`, or `serde/derive` for a feature of it), else the
/// package's name when it is the subject. Nothing for a finding about the manifest as a whole.
pub(crate) fn spots(text: &str, subject: Option<&str>) -> Vec<Span> {
    let asked = subject.and_then(|one| one.strip_prefix("cfg(")?.strip_suffix(')'));
    if let Some(predicate) = asked {
        return target_spots(text, &|platform| match platform {
            Platform::Cfg(names) => names.iter().any(|one| one == predicate),
            Platform::Triple(_) => false,
        });
    }
    if let Some(triple) = subject.and_then(|one| one.strip_prefix("target.")) {
        return target_spots(text, &|platform| match platform {
            Platform::Triple(name) => name == triple,
            Platform::Cfg(_) => false,
        });
    }
    let Some(name) = subject
        .and_then(|one| one.split('/').next())
        .filter(|one| !one.is_empty())
    else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    let mut package = Vec::new();
    let mut table = "";
    // The header of a `[dependencies.x]`, under which `package = "…"` renames it.
    let mut own_table: Option<Span> = None;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let lead = line.len() - line.trim_start().len();
        let start = at + lead;
        at += line.len();
        let line = line.trim();
        if let Some(header) = line.strip_prefix('[') {
            table = header.split(']').next().unwrap_or("").trim();
            let whole = Span {
                start,
                end: start + line.len(),
            };
            own_table = None;
            if let Some((of, key)) = table.rsplit_once('.')
                && of.ends_with("dependencies")
            {
                own_table = Some(whole);
                if unquoted(key) == name {
                    entries.push(whole);
                }
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim_end();
        // `serde.workspace = true`
        let head = unquoted(key.split('.').next().unwrap_or(key));
        let span = Span {
            start,
            end: start + key.len(),
        };
        if table.ends_with("dependencies") && (head == name || renames(value, name)) {
            entries.push(span);
        } else if let Some(whole) = own_table {
            if head == "package" && renames(line, name) && !entries.contains(&whole) {
                entries.push(whole);
            }
        } else if table == "package"
            && head == "name"
            && unquoted(value.split('#').next().unwrap_or("")) == name
        {
            package.push(span);
        }
    }
    if entries.is_empty() { package } else { entries }
}

#[cfg(test)]
mod tests {
    use super::spots;

    const TEXT: &str = r#"[package]
name = "app"

[dependencies]
serde.workspace = true
alias = { package = "real", version = "1" }

[dev-dependencies]
serde = "1"

[target.'cfg(unix)'.dependencies.libc]
version = "1"

[dependencies.other]
package = "renamed"
"#;

    #[test]
    fn a_dependency_is_found_wherever_it_is_taken() {
        let said = |subject: Option<&str>| -> Vec<&str> {
            spots(TEXT, subject)
                .iter()
                .map(|span| TEXT.get(span.start..span.end).unwrap())
                .collect()
        };
        assert_eq!(said(Some("serde")), ["serde.workspace", "serde"]);
        assert_eq!(said(Some("serde/derive")), ["serde.workspace", "serde"]);
        assert_eq!(said(Some("real")), ["alias"]);
        assert_eq!(
            said(Some("libc")),
            ["[target.'cfg(unix)'.dependencies.libc]"]
        );
        assert_eq!(said(Some("renamed")), ["[dependencies.other]"]);
        assert_eq!(said(Some("app")), ["name"]);
        assert!(said(Some("../out/main.rs")).is_empty());
        assert!(said(None).is_empty());
        assert_eq!(
            said(Some("cfg(unix)")),
            ["[target.'cfg(unix)'.dependencies.libc]"]
        );
    }

    #[test]
    fn a_predicate_is_found_in_the_keys_of_target_tables() {
        let text = r#"[target.'cfg(all(unix, feature = "windows"))'.dependencies]
unix = "1"
[target."cfg(target_os = \"x\")"]
[target]
'cfg(not(unix))' = {}
[package.metadata]
a = 'cfg(unix)'
[target.'cfg(feature = "a")'.dependencies.unix]
["target".'cfg(unix)'.dependencies]
b = { cfg = 'cfg(unix)' }
"#;
        let lines = |subject: &str| -> Vec<usize> {
            let spans = spots(text, Some(subject));
            let line_of = |at: usize| text.get(..at).unwrap().matches('\n').count();
            spans.iter().map(|span| line_of(span.start)).collect()
        };
        assert_eq!(lines("cfg(unix)"), [0, 4, 8]);
        assert_eq!(lines("cfg(feature)"), [0, 7]);
        assert_eq!(lines("cfg(target_os)"), [2]);
        assert!(lines("cfg(windows)").is_empty());
        assert!(lines("cfg(x)").is_empty());
    }

    #[test]
    fn a_triple_is_found_in_the_keys_of_target_tables() {
        let text = r#"target.a-b-c.dependencies.x = "1"
[package]
name = "a-b-c"
[dependencies]
a-b-c = "1"
[target.a-b-c.dev-dependencies]
libc = "1"
[target."a-b-c".build-dependencies.cc]
[target]
a-b-c.dependencies = {}
[target.'mine.json'.dependencies]
[target.a-b-c-d.dependencies]
[target.'cfg(unix)'.dependencies.a-b-c]
"#;
        let lines = |subject: &str| -> Vec<usize> {
            let spans = spots(text, Some(subject));
            let line_of = |at: usize| text.get(..at).unwrap().matches('\n').count();
            spans.iter().map(|span| line_of(span.start)).collect()
        };
        assert_eq!(lines("target.a-b-c"), [0, 5, 7, 9]);
        assert_eq!(lines("target.mine.json"), [10]);
        assert_eq!(lines("cfg(unix)"), [12]);
        assert!(lines("target.x").is_empty());
    }
}
