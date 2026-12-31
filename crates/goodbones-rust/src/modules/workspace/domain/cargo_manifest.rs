//! The subset of Cargo's manifest format the pack reads (ADR 3, "The workspace index"): only
//! what decides a name a path is written by, which file is a target's root, and which crate a
//! dependency is; and what a policy over the manifests (`goodbones-cargo`) judges: features, which
//! dependencies are optional, and the lints. `[patch]` and `[replace]` can make a registry or git
//! dependency a crate of the repository, so they are read, and with them the sources and versions
//! that say which dependencies they apply to. `[profile]` and the rest are not read; nor is
//! Cargo's own configuration (`.cargo/config.toml`). A key in the subset the pack cannot interpret is a limit on the manifest,
//! never a guess.

use indexmap::IndexMap;
use toml::{Table, Value};

use crate::modules::workspace::domain::platform::{Platform, platform_of};

/// The tables a dependency is declared in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DependencyKind {
    Normal,
    Dev,
    Build,
}

impl DependencyKind {
    const TABLES: [(&'static str, DependencyKind); 5] = [
        ("dependencies", DependencyKind::Normal),
        ("dev-dependencies", DependencyKind::Dev),
        ("dev_dependencies", DependencyKind::Dev),
        ("build-dependencies", DependencyKind::Build),
        ("build_dependencies", DependencyKind::Build),
    ];
}

/// One dependency as a manifest writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencySpec {
    /// The key: the name the package writes the dependency by, before `-` becomes `_`.
    pub key: String,
    pub kind: DependencyKind,
    /// `package = "…"`: the package's real name, when the key renames it.
    pub package: Option<String>,
    /// `path = "…"`, relative to the manifest's folder.
    pub path: Option<String>,
    /// `workspace = true`: the rest comes from `[workspace.dependencies]`.
    pub workspace: bool,
    pub version: Option<String>,
    /// `git = "…"`.
    pub git: Option<String>,
    /// `registry = "…"`, when it is not crates.io.
    pub registry: Option<String>,
    /// The features this entry turns on.
    pub features: Vec<String>,
    /// `default-features`, when the entry says.
    pub default_features: Option<bool>,
    pub optional: bool,
}

/// One entry of `[patch]` or `[replace]`: what stands in for a crate of `source`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchSpec {
    /// The source patched, as the manifest writes it: `crates-io`, a registry's name or a URL.
    pub source: String,
    pub spec: DependencySpec,
}

/// The source `[patch.crates-io]` names.
pub const CRATES_IO: &str = "crates-io";

/// An explicit `[lib]`, `[[bin]]`, `[[test]]`, `[[example]]` or `[[bench]]` entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TargetSpec {
    pub name: Option<String>,
    pub path: Option<String>,
}

/// `package.build`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildScript {
    /// `build.rs`, when it exists.
    Auto,
    Off,
    Path(String),
}

/// Whether Cargo looks for the targets of a kind that the manifest does not write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Discovery {
    On,
    Off,
    /// The manifest writes a target of the kind, and no `auto…` key: edition 2015 then looks for none.
    ByEdition,
}

impl Discovery {
    pub fn is_on(self, edition: Edition) -> bool {
        match self {
            Self::On => true,
            Self::Off => false,
            Self::ByEdition => edition == Edition::Later,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Edition {
    /// What a package has that states none.
    #[default]
    Of2015,
    Later,
}

impl Edition {
    fn stated(value: Option<&Value>) -> Self {
        match value.and_then(Value::as_str) {
            None | Some("2015") => Self::Of2015,
            Some(_) => Self::Later,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageSection {
    pub name: String,
    /// `package.workspace`: the folder of the workspace root the package names.
    pub workspace: Option<String>,
    /// `package.version`, when it is written here rather than inherited.
    pub version: Option<String>,
    /// `package.edition`, or `None` where it is the workspace's.
    pub edition: Option<Edition>,
    pub build: BuildScript,
    pub autolib: bool,
    pub autobins: Discovery,
    pub autotests: Discovery,
    pub autoexamples: Discovery,
    pub autobenches: Discovery,
    pub lib: Option<TargetSpec>,
    pub proc_macro: bool,
    pub bins: Vec<TargetSpec>,
    pub tests: Vec<TargetSpec>,
    pub examples: Vec<TargetSpec>,
    pub benches: Vec<TargetSpec>,
    /// Every table's entries, `[target.'…'.*]` included, in the order written.
    pub dependencies: Vec<DependencySpec>,
    /// Each predicate that a `[target.'cfg(…)']` key names, once, an empty table's too.
    pub target_predicates: Vec<String>,
    /// Each `[target.….*]` key that is the name of a target and no `cfg(…)`, an empty table's too.
    pub target_triples: Vec<String>,
    /// `[features]`: each feature and what it turns on.
    pub features: IndexMap<String, Vec<String>>,
    /// `[lints] workspace = true`.
    pub lints_workspace: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceSection {
    pub members: Vec<String>,
    pub exclude: Vec<String>,
    /// `[workspace.package] version`.
    pub version: Option<String>,
    /// `[workspace.package] edition`.
    pub edition: Edition,
    /// `[workspace.dependencies]`, by key.
    pub dependencies: IndexMap<String, DependencySpec>,
    /// The level `[workspace.lints.rust]` sets `unsafe_code` to.
    pub unsafe_code: Option<String>,
}

/// What the pack read out of one `Cargo.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CargoManifest {
    pub workspace: Option<WorkspaceSection>,
    pub package: Option<PackageSection>,
    /// `[patch]` and `[replace]`, which Cargo reads from a workspace's root alone.
    pub patches: Vec<PatchSpec>,
    /// What the pack could not interpret, each a sentence naming the key.
    pub limits: Vec<String>,
}

fn string_of(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(ToOwned::to_owned)
}

fn flag(table: &Table, key: &str, default: bool) -> bool {
    table.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value.and_then(Value::as_array).map_or_default(|items| {
        items
            .iter()
            .filter_map(Value::as_str)
            .map(ToOwned::to_owned)
            .collect()
    })
}

fn target_of(value: &Value) -> TargetSpec {
    let table = value.as_table();
    TargetSpec {
        name: string_of(table.and_then(|one| one.get("name"))),
        path: string_of(table.and_then(|one| one.get("path"))),
    }
}

fn targets_of(table: &Table, key: &str) -> Vec<TargetSpec> {
    table
        .get(key)
        .and_then(Value::as_array)
        .map_or_default(|items| items.iter().map(target_of).collect())
}

/// One dependency entry, or why it cannot be read.
fn dependency_of(key: &str, kind: DependencyKind, value: &Value) -> Result<DependencySpec, String> {
    let mut spec = DependencySpec {
        key: key.to_owned(),
        kind,
        package: None,
        path: None,
        workspace: false,
        version: None,
        git: None,
        registry: None,
        features: Vec::new(),
        default_features: None,
        optional: false,
    };
    match value {
        // A version requirement: a registry crate under its own name.
        Value::String(version) => {
            spec.version = Some(version.clone());
            Ok(spec)
        }
        Value::Table(table) => {
            spec.package = string_of(table.get("package"));
            spec.path = string_of(table.get("path"));
            spec.workspace = flag(table, "workspace", false);
            spec.version = string_of(table.get("version"));
            spec.git = string_of(table.get("git"));
            spec.registry = string_of(table.get("registry"));
            spec.features = strings(table.get("features"));
            spec.default_features = table
                .get("default-features")
                .or_else(|| table.get("default_features"))
                .and_then(Value::as_bool);
            spec.optional = flag(table, "optional", false);
            if table.contains_key("package") && spec.package.is_none() {
                return Err(format!(
                    "the dependency `{key}` names its package with something other than a string"
                ));
            }
            Ok(spec)
        }
        Value::Integer(_)
        | Value::Float(_)
        | Value::Boolean(_)
        | Value::Datetime(_)
        | Value::Array(_) => Err(format!(
            "the dependency `{key}` is neither a version nor a table"
        )),
    }
}

fn dependency_tables(table: &Table, out: &mut Vec<DependencySpec>, limits: &mut Vec<String>) {
    for (name, kind) in DependencyKind::TABLES {
        let Some(entries) = table.get(name).and_then(Value::as_table) else {
            continue;
        };
        for (key, value) in entries {
            match dependency_of(key, kind, value) {
                Ok(spec) => out.push(spec),
                Err(reason) => limits.push(reason),
            }
        }
    }
}

fn discovery_of(root: &Table, package: &Table, key: &str, kind: &str) -> Discovery {
    match package.get(key).and_then(Value::as_bool) {
        Some(false) => Discovery::Off,
        None if root.contains_key(kind) => Discovery::ByEdition,
        Some(true) | None => Discovery::On,
    }
}

fn package_of(root: &Table, package: &Table, limits: &mut Vec<String>) -> Option<PackageSection> {
    let Some(name) = string_of(package.get("name")) else {
        limits.push("`package.name` is not a string".to_owned());
        return None;
    };
    let workspace = string_of(package.get("workspace"));
    if package.contains_key("workspace") && workspace.is_none() {
        limits.push("`package.workspace` is not a string".to_owned());
    }
    let build = match package.get("build") {
        None | Some(Value::Boolean(true)) => BuildScript::Auto,
        Some(Value::Boolean(false)) => BuildScript::Off,
        Some(Value::String(path)) => BuildScript::Path(path.clone()),
        Some(_) => {
            limits.push("`package.build` is neither a path nor a boolean".to_owned());
            BuildScript::Off
        }
    };
    let lib = root.get("lib").map(target_of);
    let proc_macro = root
        .get("lib")
        .and_then(Value::as_table)
        .is_some_and(|lib| flag(lib, "proc-macro", false) || flag(lib, "proc_macro", false));
    let mut dependencies = Vec::new();
    dependency_tables(root, &mut dependencies, limits);
    if let Some(targets) = root.get("target").and_then(Value::as_table) {
        for platform in targets.values().filter_map(Value::as_table) {
            dependency_tables(platform, &mut dependencies, limits);
        }
    }
    Some(PackageSection {
        name,
        workspace,
        version: string_of(package.get("version")),
        edition: match package.get("edition") {
            Some(Value::Table(_)) => None,
            stated => Some(Edition::stated(stated)),
        },
        build,
        autolib: flag(package, "autolib", true),
        autobins: discovery_of(root, package, "autobins", "bin"),
        autotests: discovery_of(root, package, "autotests", "test"),
        autoexamples: discovery_of(root, package, "autoexamples", "example"),
        autobenches: discovery_of(root, package, "autobenches", "bench"),
        lib,
        proc_macro,
        bins: targets_of(root, "bin"),
        tests: targets_of(root, "test"),
        examples: targets_of(root, "example"),
        benches: targets_of(root, "bench"),
        dependencies,
        target_predicates: Vec::new(),
        target_triples: Vec::new(),
        features: root
            .get("features")
            .and_then(Value::as_table)
            .map_or_default(|features| {
                features
                    .iter()
                    .map(|(name, implied)| (name.clone(), strings(Some(implied))))
                    .collect()
            }),
        lints_workspace: root
            .get("lints")
            .and_then(Value::as_table)
            .is_some_and(|lints| flag(lints, "workspace", false)),
    })
}

fn workspace_of(workspace: &Table, limits: &mut Vec<String>) -> WorkspaceSection {
    let mut dependencies = IndexMap::new();
    if let Some(entries) = workspace.get("dependencies").and_then(Value::as_table) {
        for (key, value) in entries {
            match dependency_of(key, DependencyKind::Normal, value) {
                Ok(spec) => {
                    dependencies.insert(key.clone(), spec);
                }
                Err(reason) => limits.push(format!("in `[workspace.dependencies]`, {reason}")),
            }
        }
    }
    // A lint is a level, or a table holding one.
    let unsafe_code = workspace
        .get("lints")
        .and_then(|lints| lints.get("rust"))
        .and_then(|rust| rust.get("unsafe_code"))
        .and_then(|lint| string_of(Some(lint)).or_else(|| string_of(lint.get("level"))));
    WorkspaceSection {
        members: strings(workspace.get("members")),
        exclude: strings(workspace.get("exclude")),
        version: string_of(
            workspace
                .get("package")
                .and_then(Value::as_table)
                .and_then(|package| package.get("version")),
        ),
        edition: Edition::stated(
            workspace
                .get("package")
                .and_then(|package| package.get("edition")),
        ),
        dependencies,
        unsafe_code,
    }
}

/// `[patch.<source>]`'s entries, and `[replace]`'s, whose keys are package ids: `name:version`,
/// `name@version`, or either after `<url>#`.
fn patches_of(root: &Table, limits: &mut Vec<String>) -> Vec<PatchSpec> {
    let mut patches = Vec::new();
    let sources = root.get("patch").and_then(Value::as_table);
    for (source, entries) in sources.into_iter().flatten() {
        for (key, value) in entries.as_table().into_iter().flatten() {
            match dependency_of(key, DependencyKind::Normal, value) {
                Ok(spec) => patches.push(PatchSpec {
                    source: source.clone(),
                    spec,
                }),
                Err(reason) => limits.push(format!("in `[patch]`, {reason}")),
            }
        }
    }
    let replaced = root.get("replace").and_then(Value::as_table);
    for (id, value) in replaced.into_iter().flatten() {
        let (source, package) = id.rsplit_once('#').unwrap_or((CRATES_IO, id));
        let Some((name, version)) = package.split_once(['@', ':']) else {
            limits.push(format!("`[replace]`'s `{id}` is not a name and a version"));
            continue;
        };
        match dependency_of(name, DependencyKind::Normal, value) {
            Ok(mut spec) => {
                // It stands in for that one version, which it must itself have.
                spec.version = Some(format!("={version}"));
                patches.push(PatchSpec {
                    source: source.to_owned(),
                    spec,
                });
            }
            Err(reason) => limits.push(format!("in `[replace]`, {reason}")),
        }
    }
    patches
}

/// The predicates that the `[target.….*]` keys name, and the keys that are triples.
fn target_keys_of(root: &Table) -> Result<(Vec<String>, Vec<String>), String> {
    let targets = root.get("target").and_then(Value::as_table);
    let mut predicates: Vec<String> = Vec::new();
    let mut triples = Vec::new();
    for key in targets.into_iter().flat_map(Table::keys) {
        match platform_of(key)? {
            Platform::Triple(name) => triples.push(name),
            Platform::Cfg(names) => {
                for name in names {
                    if !predicates.contains(&name) {
                        predicates.push(name);
                    }
                }
            }
        }
    }
    Ok((predicates, triples))
}

/// Reads one manifest's text, or says why it does not parse: as TOML, or by the key of a `target` table,
/// which Cargo refuses the whole manifest for.
pub fn read_cargo_manifest(text: &str) -> Result<CargoManifest, String> {
    let root: Table = toml::from_str(text).map_err(|error| error.message().to_owned())?;
    let (target_predicates, target_triples) = target_keys_of(&root)?;
    let mut limits = Vec::new();
    let workspace = root
        .get("workspace")
        .and_then(Value::as_table)
        .map(|workspace| workspace_of(workspace, &mut limits));
    let package = root
        .get("package")
        .or_else(|| root.get("project"))
        .and_then(Value::as_table)
        .and_then(|package| package_of(&root, package, &mut limits))
        .map(|package| PackageSection {
            target_predicates,
            target_triples,
            ..package
        });
    let patches = patches_of(&root, &mut limits);
    Ok(CargoManifest {
        workspace,
        package,
        patches,
        limits,
    })
}

#[cfg(test)]
mod tests {
    use super::{BuildScript, DependencyKind, Discovery, read_cargo_manifest};

    #[test]
    fn it_reads_the_names_targets_and_dependencies() {
        let manifest = read_cargo_manifest(
            r#"
[workspace]
members = ["crates/*"]
exclude = ["vendor"]

[workspace.dependencies]
gb = { package = "goodbones-core", path = "crates/core" }

[package]
name = "my-app"
build = false
autobins = false

[lib]
name = "app"
proc-macro = true

[[bin]]
name = "tool"
path = "src/tool.rs"

[dependencies]
serde = "1"
core-crate = { workspace = true }
renamed = { package = "real-name", version = "1" }

[target.'cfg(unix)'.dev-dependencies]
nix = "0.1"

[build-dependencies]
cc = "1"
"#,
        )
        .unwrap();
        let workspace = manifest.workspace.unwrap();
        assert_eq!(workspace.members, ["crates/*"]);
        assert_eq!(workspace.exclude, ["vendor"]);
        assert_eq!(
            workspace.dependencies["gb"].package.as_deref(),
            Some("goodbones-core")
        );
        let package = manifest.package.unwrap();
        assert_eq!(package.name, "my-app");
        assert_eq!(package.build, BuildScript::Off);
        assert_eq!(package.autobins, Discovery::Off);
        assert!(package.proc_macro);
        assert_eq!(package.lib.unwrap().name.as_deref(), Some("app"));
        assert_eq!(package.bins[0].path.as_deref(), Some("src/tool.rs"));
        let found: Vec<(&str, DependencyKind, Option<&str>, bool)> = package
            .dependencies
            .iter()
            .map(|one| {
                (
                    one.key.as_str(),
                    one.kind,
                    one.package.as_deref(),
                    one.workspace,
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                ("serde", DependencyKind::Normal, None, false),
                ("core-crate", DependencyKind::Normal, None, true),
                ("renamed", DependencyKind::Normal, Some("real-name"), false),
                ("cc", DependencyKind::Build, None, false),
                ("nix", DependencyKind::Dev, None, false),
            ]
        );
        assert!(manifest.limits.is_empty());
    }

    #[test]
    fn what_it_cannot_interpret_is_a_limit() {
        let manifest =
            read_cargo_manifest("[package]\nname = \"a\"\nworkspace = 1\n[dependencies]\nx = 1\n")
                .unwrap();
        assert_eq!(manifest.limits.len(), 2);
        assert!(read_cargo_manifest("[package").is_err());
    }

    #[test]
    fn it_names_the_predicates_of_every_target_table() {
        let named = |tables: &str| {
            let text = format!("[package]\nname = \"a\"\n{tables}\n");
            read_cargo_manifest(&text).map(|one| one.package.unwrap().target_predicates)
        };
        for (tables, names) in [
            ("[target.'cfg(unix)'.dependencies]", vec!["unix"]),
            (
                "[target.\"cfg(target_os = \\\"x\\\")\".dependencies]",
                vec!["target_os"],
            ),
            ("[target.'cfg(unix)']", vec!["unix"]),
            (
                "[target]\n'cfg(unix)' = { dependencies = {} }",
                vec!["unix"],
            ),
            (
                "[target.'cfg(unix)'.dependencies]\n[target.'cfg(not(unix))'.dev-dependencies]\n[target.'cfg(windows)'.build-dependencies]",
                vec!["unix", "windows"],
            ),
            ("[target.wasm32-unknown-unknown.dependencies]", vec![]),
            ("# [target.'cfg(unix)'.dependencies]", vec![]),
            ("[package.metadata.a]\ncheck-cfg = ['cfg(unix)']", vec![]),
        ] {
            assert_eq!(named(tables).unwrap(), names, "{tables}");
        }
        assert_eq!(
            named("[target.'cfg(unix windows)'.dependencies]").unwrap_err(),
            "`[target.'cfg(unix windows)']` is no `cfg` that Cargo reads"
        );
    }

    #[test]
    fn it_names_the_triple_of_every_target_table_once() {
        let named = |tables: &str| {
            // Before `[package]`, where a dotted key of the root can be written too.
            let text = format!("{tables}\n[package]\nname = \"a\"\n");
            read_cargo_manifest(&text).map(|one| one.package.unwrap().target_triples)
        };
        for (tables, triples) in [
            ("[target.a-b-c.dependencies]", vec!["a-b-c"]),
            ("[target.a-b-c.dev-dependencies]", vec!["a-b-c"]),
            ("[target.a-b-c.build-dependencies]", vec!["a-b-c"]),
            ("[target.a-b-c.dependencies.libc]", vec!["a-b-c"]),
            ("[target.a-b-c]", vec!["a-b-c"]),
            ("[target.\"a-b-c\".dependencies]", vec!["a-b-c"]),
            ("target.a-b-c.dependencies.x = \"1\"", vec!["a-b-c"]),
            ("[target]\na-b-c.dependencies = {}", vec!["a-b-c"]),
            ("target = { a-b-c = { dependencies = {} } }", vec!["a-b-c"]),
            ("[target.'mine.json'.dependencies]", vec!["mine.json"]),
            // As TOML has it, the target `mine` and an unknown key of its table.
            ("[target.mine.json.dependencies]", vec!["mine"]),
            (
                "[target.a-b-c.dependencies]\n[target.x.dependencies]\n[target.'a-b-c'.dev-dependencies]",
                vec!["a-b-c", "x"],
            ),
            ("[target.'cfg(unix)'.dependencies]", vec![]),
            ("[target.'cfg(all())'.dependencies]", vec![]),
            ("[target]", vec![]),
            ("# [target.a-b-c.dependencies]", vec![]),
        ] {
            assert_eq!(named(tables).unwrap(), triples, "{tables}");
        }
        assert!(named("[target.'targets/mine.json'.dependencies]").is_err());
    }
}
