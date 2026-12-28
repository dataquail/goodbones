//! The workspace index against `cargo metadata --locked --offline`: the pack reads `Cargo.toml`
//! files itself and never runs cargo (ADR 3), so this is what holds the subset it reads to
//! cargo's own answer. Only tests run the subprocess.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use goodbones_core::infrastructure::FileSystemLive;
use goodbones_rust::modules::workspace::domain::cargo_manifest::DependencyKind;
use goodbones_rust::modules::workspace::domain::workspace_index::DependencyTarget;
use goodbones_rust::read_workspace_index_use_case;
use serde_json::Value;

fn run_cargo(root: &Path, arguments: &[&str]) -> Result<Vec<u8>, String> {
    let output = Command::new(env!("CARGO"))
        .args(arguments)
        .current_dir(root)
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).into_owned())
    }
}

fn text<'v>(value: &'v Value, key: &str) -> &'v str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn list<'v>(value: &'v Value, key: &str) -> &'v [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// What cargo is asked for. A dependency from a registry or from git has to be installed for it to
/// say more than what the members ask for.
#[derive(Clone, Copy)]
enum Reads {
    Members,
    EveryPackage,
}

/// Each package, target and dependency as one line, so a difference reads as a line.
fn from_cargo(root: &Path, reads: Reads) -> Result<BTreeSet<String>, String> {
    let mut arguments = vec!["metadata", "--locked", "--offline", "--format-version", "1"];
    match reads {
        Reads::Members => arguments.push("--no-deps"),
        Reads::EveryPackage => {}
    }
    let stdout = run_cargo(root, &arguments)?;
    let metadata: Value = serde_json::from_slice(&stdout).map_err(|error| error.to_string())?;
    let relative = |path: &str| -> String {
        Path::new(path)
            .strip_prefix(root)
            .map_or_else(|_| path.to_owned(), |inside| inside.display().to_string())
    };
    let members: BTreeSet<&str> = list(&metadata, "workspace_members")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mut lines = BTreeSet::new();
    for package in list(&metadata, "packages") {
        let name = text(package, "name");
        let manifest = relative(text(package, "manifest_path"));
        let dir = manifest
            .trim_end_matches("Cargo.toml")
            .trim_end_matches('/');
        let member = members.contains(text(package, "id"));
        lines.insert(format!("package {name} at `{dir}` member={member}"));
        for target in list(package, "targets") {
            // A library's kind is its crate types; the pack calls each of them a lib.
            let kind = match list(target, "kind").first().and_then(Value::as_str) {
                Some("proc-macro" | "rlib" | "dylib" | "cdylib" | "staticlib") => "lib",
                Some(kind) => kind,
                None => "",
            };
            lines.insert(format!(
                "target {name}: {kind} {} {}",
                text(target, "name"),
                relative(text(target, "src_path"))
            ));
        }
        // Cargo lists the feature an optional dependency implies; the manifest does not write it.
        for (feature, implied) in package
            .get("features")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            let implied: Vec<&str> = implied
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if implied != [format!("dep:{feature}")] {
                lines.insert(format!("feature {name}: {feature} {implied:?}"));
            }
        }
        for dependency in list(package, "dependencies") {
            let package_name = text(dependency, "name");
            let key = dependency
                .get("rename")
                .and_then(Value::as_str)
                .unwrap_or(package_name);
            let kind = dependency
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("normal");
            let mut features: Vec<&str> = list(dependency, "features")
                .iter()
                .filter_map(Value::as_str)
                .collect();
            features.sort_unstable();
            lines.insert(format!(
                "dependency {name}: {kind} {key} = {package_name} at {} optional={} default={} {features:?}",
                relative(text(dependency, "path")),
                flag(dependency, "optional"),
                flag(dependency, "uses_default_features"),
            ));
        }
    }
    Ok(lines)
}

fn from_index(root: &Path) -> Result<BTreeSet<String>, String> {
    let index = read_workspace_index_use_case(&FileSystemLive::new(root), "Cargo.toml")
        .map_err(|error| error.to_string())?;
    let mut lines = BTreeSet::new();
    for one in &index.crates {
        let name = &one.package;
        lines.insert(format!(
            "package {name} at `{}` member={}",
            one.dir, one.workspace_member
        ));
        for target in &one.targets {
            lines.insert(format!(
                "target {name}: {} {} {}",
                target.kind.as_str(),
                target.name,
                target.root
            ));
        }
        for dependency in &one.dependencies {
            let kind = match dependency.kind {
                DependencyKind::Normal => "normal",
                DependencyKind::Dev => "dev",
                DependencyKind::Build => "build",
            };
            let (package, dir) = match &dependency.target {
                DependencyTarget::Foreign(package) => (package.as_str(), ""),
                DependencyTarget::InRepository(id) => {
                    index.crates.get(*id).map_or(("", ""), |found| {
                        (found.package.as_str(), found.dir.as_str())
                    })
                }
            };
            let mut features: Vec<&str> = dependency.features.iter().map(String::as_str).collect();
            features.sort_unstable();
            lines.insert(format!(
                "dependency {name}: {kind} {} = {package} at {dir} optional={} default={} {features:?}",
                dependency.key, dependency.optional, dependency.default_features,
            ));
        }
        for (feature, implied) in &one.features {
            lines.insert(format!("feature {name}: {feature} {implied:?}"));
        }
    }
    Ok(lines)
}

/// The lines only one side has.
fn differences(root: &Path, reads: Reads) -> Result<Vec<String>, String> {
    let cargo = from_cargo(root, reads)?;
    let index = from_index(root)?;
    Ok(cargo
        .difference(&index)
        .map(|line| format!("only cargo: {line}"))
        .chain(
            index
                .difference(&cargo)
                .map(|line| format!("only the index: {line}")),
        )
        .collect())
}

#[test]
fn the_index_reads_the_omni_workspace_as_cargo_does() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/omni");
    let differences = differences(&root, Reads::Members).unwrap();
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

/// What the omni workspace does not have: a root package, every target kind, discovered and
/// declared, a proc-macro, renames, inherited, dev, build and target-specific dependencies, and
/// an excluded folder that is still a path dependency, target paths written with `.` and `..`,
/// a path dependency that inherits from a workspace of its own, a member listed under an
/// excluded folder, and members only because a member has a path dependency on them, through
/// another such one.
const EVERY_SHAPE: [(&str, &str); 40] = [
    (
        "Cargo.toml",
        r#"[package]
name = "root-app"
version = "0.0.0"
edition = "2024"

[workspace]
members = ["crates/*", "tools/gen", "vendor/kept"]
exclude = ["crates/left-out", "other", "vendor"]

[workspace.dependencies]
core-lib = { path = "crates/core-lib" }
shared = { package = "left-out", path = "crates/left-out" }
bare = { path = "crates/bare", default-features = false, features = ["one"] }

[features]
default = ["full"]
full = ["dep:extra", "core-lib/fast"]

[dependencies]
core-lib = { workspace = true, features = ["fast"] }
extra = { path = "crates/extra", optional = true, default-features = false }
bare = { workspace = true, default-features = true, features = ["two"] }
renamed = { package = "macros", path = "crates/macros" }
nest = { path = "other/nest" }

[dev-dependencies]
shared.workspace = true

[build-dependencies]
gen = { path = "tools/gen" }

[target.'cfg(unix)'.dependencies]
shared.workspace = true
"#,
    ),
    ("build.rs", "fn main() {}\n"),
    ("src/lib.rs", ""),
    ("src/main.rs", "fn main() {}\n"),
    ("src/bin/one.rs", "fn main() {}\n"),
    ("src/bin/two/main.rs", "fn main() {}\n"),
    ("src/bin/not-a-bin/other.rs", ""),
    ("tests/api.rs", ""),
    ("tests/suite/main.rs", ""),
    ("tests/common/mod.rs", ""),
    ("examples/show.rs", "fn main() {}\n"),
    ("benches/speed.rs", ""),
    (
        "crates/core-lib/Cargo.toml",
        "[package]\nname = \"core-lib\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[features]\nfast = []\n\n[lib]\nname = \"corelib\"\npath = \"lib/entry.rs\"\n\n[dependencies]\nbare.workspace = true\n\n",
    ),
    ("crates/core-lib/lib/entry.rs", ""),
    (
        "crates/macros/Cargo.toml",
        "[package]\nname = \"macros\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[lib]\nproc-macro = true\n",
    ),
    ("crates/macros/src/lib.rs", ""),
    (
        "crates/left-out/Cargo.toml",
        "[package]\nname = \"left-out\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    ),
    ("crates/left-out/src/lib.rs", ""),
    (
        "crates/bare/Cargo.toml",
        "[package]\nname = \"bare\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[features]\none = []\ntwo = [\"one\"]\n",
    ),
    ("crates/bare/src/lib.rs", ""),
    (
        "crates/extra/Cargo.toml",
        "[package]\nname = \"extra\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    ),
    ("crates/extra/src/lib.rs", ""),
    (
        "tools/gen/Cargo.toml",
        "[package]\nname = \"gen\"\nversion = \"0.0.0\"\nedition = \"2024\"\nautobins = false\nautotests = false\nbuild = false\n\n[[bin]]\nname = \"generate\"\npath = \"cmd/generate.rs\"\n\n[[test]]\nname = \"declared\"\n",
    ),
    ("tools/gen/build.rs", "fn main() {}\n"),
    ("tools/gen/cmd/generate.rs", "fn main() {}\n"),
    ("tools/gen/src/lib.rs", ""),
    ("tools/gen/src/bin/ignored.rs", "fn main() {}\n"),
    ("tools/gen/tests/declared.rs", ""),
    (
        "other/Cargo.toml",
        "[workspace]\nmembers = [\"nest\"]\nresolver = \"3\"\n\n[workspace.dependencies]\nnear = { path = \"near\" }\n",
    ),
    (
        "other/nest/Cargo.toml",
        "[package]\nname = \"nest\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[lib]\npath = \"./src/lib.rs\"\n\n[[bin]]\nname = \"tool\"\npath = \"./src/../src/bin/tool.rs\"\n\n[dependencies]\nnear.workspace = true\n",
    ),
    ("other/nest/src/lib.rs", ""),
    ("other/nest/src/bin/tool.rs", "fn main() {}\n"),
    (
        "other/near/Cargo.toml",
        "[package]\nname = \"near\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    ),
    ("other/near/src/lib.rs", ""),
    (
        "vendor/kept/Cargo.toml",
        "[package]\nname = \"kept\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dev-dependencies]\nkernel = { path = \"../../deep/kernel\" }\n",
    ),
    ("vendor/kept/src/lib.rs", ""),
    (
        "deep/kernel/Cargo.toml",
        "[package]\nname = \"kernel\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dependencies]\nsubstrate = { path = \"../substrate\" }\n",
    ),
    ("deep/kernel/src/lib.rs", ""),
    (
        "deep/substrate/Cargo.toml",
        "[package]\nname = \"substrate\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    ),
    ("deep/substrate/src/lib.rs", ""),
];

/// Writes a workspace to a folder of its own, locks it, and answers where the index and cargo
/// differ.
fn differences_in(files: &[(&str, &str)]) -> Result<Vec<String>, String> {
    let scratch = tempfile::tempdir().map_err(|error| error.to_string())?;
    // macOS's temporary folder is a symlink, and cargo answers with real paths.
    let root = scratch
        .path()
        .canonicalize()
        .map_err(|error| error.to_string())?;
    for (path, content) in files {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, content).map_err(|error| error.to_string())?;
    }
    run_cargo(&root, &["generate-lockfile", "--offline"])?;
    differences(&root, Reads::EveryPackage)
}

#[test]
fn the_index_reads_every_shape_as_cargo_does() {
    let differences = differences_in(&EVERY_SHAPE).unwrap();
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
