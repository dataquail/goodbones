//! A target an author states, spelled as the resolver spells the one it finds.

use goodbones_core::ports::{DependencyKind, ModuleResolver, ResolvedTarget, StatedTarget};
use nodejs_built_in_modules::is_nodejs_builtin_module;
use unrs_resolver::{FileSystem, FileSystemOs};

use super::npm_package::npm_package_of;
use super::paths;

/// A scope's resolver, and the root its answers are relative to.
pub(super) struct Installed<'r> {
    pub(super) resolver: &'r dyn ModuleResolver,
    pub(super) repo_root: &'r str,
}

/// The target an import of `stated` resolves to. A package is spelled at its place in pnpm's
/// store, which is where a linked one's path leads. A path under `node_modules/` stands for the
/// package it is in, so a repository whose installer lays packages out otherwise writes the path.
pub(super) fn stated_target(
    installed: &Installed<'_>,
    from_file: &str,
    stated: StatedTarget<'_>,
) -> Result<ResolvedTarget, String> {
    match stated {
        StatedTarget::File(path) => file(installed, from_file, path),
        StatedTarget::External { package, path } => {
            named_as_a_package(package)?;
            answered_as_a_package(installed, from_file, package)?;
            Ok(ResolvedTarget {
                path: format!(
                    "node_modules/.pnpm/{}@0.0.0/node_modules/{package}/{}",
                    package.replace('/', "+"),
                    path.unwrap_or("index.js")
                ),
                kind: DependencyKind::External,
                package: Some(package.to_owned()),
            })
        }
        StatedTarget::Builtin(name) => {
            named_as_a_builtin(name)?;
            Ok(ResolvedTarget {
                path: name.to_owned(),
                kind: DependencyKind::Builtin,
                package: None,
            })
        }
    }
}

/// Why the resolver answers no import with a target of this name, as far as the name alone says:
/// nothing that is installed has a part in it.
pub(super) fn misnamed(named: StatedTarget<'_>) -> Option<String> {
    match named {
        StatedTarget::File(_) => None,
        StatedTarget::External { package, .. } if package.contains(['*', '?', '{', '[', ' ']) => {
            Some(format!(
                "`{package}` is not a package's name, and a package is stated by its whole name. Write each."
            ))
        }
        StatedTarget::External { package, .. } => named_as_a_package(package).err(),
        StatedTarget::Builtin(name) => named_as_a_builtin(name).err(),
    }
}

fn named_as_a_builtin(name: &str) -> Result<(), String> {
    if !is_nodejs_builtin_module(name) {
        return Err(format!("Node has no builtin module `{name}`"));
    }
    if name.starts_with("node:") {
        return Ok(());
    }
    Err(format!(
        "a builtin resolves to its `node:` name. Write \"node:{name}\"."
    ))
}

/// A plain path is a file's. One that resolves to another file (`x.js`, where `x.ts` is), or only
/// as a specifier, was written as an import is, and no target is spelled so.
fn file(installed: &Installed<'_>, from_file: &str, path: &str) -> Result<ResolvedTarget, String> {
    if let Some(package) = npm_package_of(path) {
        if let Some(place) = place_in_the_repository(installed, from_file, &package) {
            return Err(is_here(&package, &place));
        }
        return Ok(ResolvedTarget {
            path: path.to_owned(),
            kind: DependencyKind::External,
            package: Some(package),
        });
    }
    let on_disk = paths::resolve(&[installed.repo_root, path]);
    let there = installed
        .resolver
        .resolve(from_file, &on_disk.to_string_lossy());
    if let Ok(found) = there.or_else(|_| installed.resolver.resolve(from_file, path))
        && found.path != path
    {
        let write = match (found.kind, found.package) {
            (DependencyKind::External, Some(package)) => format!("{{ external: \"{package}\" }}"),
            (DependencyKind::Builtin, _) => format!("{{ builtin: \"{}\" }}", found.path),
            (DependencyKind::Local | DependencyKind::External, _) => found.path,
        };
        return Err(format!(
            "an import of `{path}` resolves to another target, which is the one the rules are asked about. Write `to: {write}`."
        ));
    }
    Ok(ResolvedTarget {
        path: path.to_owned(),
        kind: DependencyKind::Local,
        package: None,
    })
}

fn named_as_a_package(package: &str) -> Result<(), String> {
    if is_nodejs_builtin_module(package) {
        let name = package.strip_prefix("node:").unwrap_or(package);
        return Err(format!(
            "an import of `{package}` resolves to Node's own. Write `{{ builtin: \"node:{name}\" }}`."
        ));
    }
    if let Some((name, _)) = package
        .rsplit_once('@')
        .filter(|(name, _)| !name.is_empty())
    {
        return Err(format!(
            "`{package}` states a version, and an import names none. Write \"{name}\"."
        ));
    }
    if npm_package_of(&format!("node_modules/{package}")).as_deref() != Some(package)
        || (package.starts_with('@') && !package.contains('/'))
        || package.starts_with("node:")
    {
        return Err(format!(
            "`{package}` is not a package's name. Name the package, and the file in it as `path`."
        ));
    }
    Ok(())
}

/// Whether the resolver would answer an import of a package with that package, as far as what is
/// installed says. One that is not installed is taken at its word.
fn answered_as_a_package(
    installed: &Installed<'_>,
    from_file: &str,
    package: &str,
) -> Result<(), String> {
    if let Ok(found) = installed.resolver.resolve(from_file, package) {
        return match (found.kind, found.package) {
            (DependencyKind::External, Some(called)) if called != package => Err(format!(
                "`{package}` is installed as an alias of `{called}`, which is its name to the rules. Write `{{ external: \"{called}\" }}`."
            )),
            (DependencyKind::External, _) => Ok(()),
            (DependencyKind::Local | DependencyKind::Builtin, _) => {
                Err(is_here(package, &found.path))
            }
        };
    }
    // One whose entry is not built, or not exported, does not resolve, and is linked all the same.
    match place_in_the_repository(installed, from_file, package) {
        Some(place) => Err(is_here(package, &place)),
        None => Ok(()),
    }
}

fn is_here(package: &str, place: &str) -> String {
    format!(
        "`{package}` is in this repository, at {place}, so an import of it resolves to a file there. Write that file's path as `to`."
    )
}

/// Where a package linked beside the importing file, or above it, leads, when that is no
/// package store.
fn place_in_the_repository(
    installed: &Installed<'_>,
    from_file: &str,
    package: &str,
) -> Option<String> {
    let disk = FileSystemOs::new();
    let mut folder = paths::dirname(from_file);
    loop {
        let linked = paths::resolve(&[installed.repo_root, folder, "node_modules", package]);
        // A link into a folder that is not built yet leads nowhere on the disk, and says where.
        let real = disk.canonicalize(&linked).ok().or_else(|| {
            let to = disk.read_link(&linked).ok()?;
            let beside = linked.parent()?.to_string_lossy().into_owned();
            Some(paths::resolve(&[&beside, &to.to_string_lossy()]))
        });
        if let Some(real) = real {
            let place = paths::relative(installed.repo_root, &real);
            return npm_package_of(&place).is_none().then_some(place);
        }
        if matches!(folder, "" | "." | "/") {
            return None;
        }
        folder = paths::dirname(folder);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use goodbones_core::kernel::js_regex::JsRegex;
    use goodbones_core::ports::{DependencyKind, ModuleResolver, ResolveScope, StatedTarget};
    use serde_json::json;

    use super::super::{TypescriptModuleResolver, make_module_resolver};

    fn resolver(root: &Path) -> TypescriptModuleResolver {
        fs::write(
            root.join("tsconfig.json"),
            r##"{ "compilerOptions": { "paths": { "#lib/*": ["./src/lib/*"] } } }"##,
        )
        .unwrap();
        let scope = ResolveScope {
            files: JsRegex::new("").unwrap(),
            language: "typescript".to_owned(),
            options: Some(json!({ "tsconfig": "tsconfig.json" })),
        };
        make_module_resolver(root.to_str().unwrap(), &[scope]).unwrap()
    }

    fn package(at: &Path, name: &str) {
        fs::create_dir_all(at).unwrap();
        let manifest = json!({ "name": name, "main": "index.js" }).to_string();
        fs::write(at.join("package.json"), manifest).unwrap();
        fs::write(at.join("index.js"), "module.exports = 1;\n").unwrap();
    }

    fn external(package: &str) -> StatedTarget<'_> {
        StatedTarget::External {
            package,
            path: None,
        }
    }

    #[test]
    fn a_package_is_at_its_place_in_the_store() {
        let repo = tempfile::tempdir().unwrap();
        let resolver = resolver(repo.path());
        let stated = |package, path| {
            let stated = StatedTarget::External { package, path };
            let target = resolver.stated_target("src/a.ts", stated).unwrap();
            assert_eq!(target.kind, DependencyKind::External);
            assert_eq!(target.package.as_deref(), Some(package));
            target.path
        };
        assert_eq!(
            stated("effect", Some("dist/Effect.js")),
            "node_modules/.pnpm/effect@0.0.0/node_modules/effect/dist/Effect.js"
        );
        assert_eq!(
            stated("@effect/sql-pg", None),
            "node_modules/.pnpm/@effect+sql-pg@0.0.0/node_modules/@effect/sql-pg/index.js"
        );
    }

    #[test]
    fn what_no_import_resolves_to_is_refused() {
        let repo = tempfile::tempdir().unwrap();
        let resolver = resolver(repo.path());
        let refusal = |stated| resolver.stated_target("src/a.ts", stated).unwrap_err();
        for package in ["effect/Effect", "@effect", "@effect/sql/x", "", "node:x"] {
            let said = refusal(external(package));
            assert!(said.contains("is not a package's name"), "{said}");
        }
        for package in ["crypto", "node:crypto"] {
            let said = refusal(external(package));
            assert!(said.contains(r#"`{ builtin: "node:crypto" }`"#), "{said}");
        }
        assert_eq!(
            refusal(StatedTarget::Builtin("crypto")),
            "a builtin resolves to its `node:` name. Write \"node:crypto\"."
        );
        for name in ["node:cyrpto", "node:", "cyrpto"] {
            let said = refusal(StatedTarget::Builtin(name));
            assert_eq!(said, format!("Node has no builtin module `{name}`"));
        }
        // One of those a `node:` has to stand before.
        for name in ["node:crypto", "node:fs/promises", "node:test"] {
            let stated = resolver.stated_target("src/a.ts", StatedTarget::Builtin(name));
            assert_eq!(stated.unwrap().kind, DependencyKind::Builtin);
        }
    }

    /// A path written out is the target the resolver finds there, whichever way the installer
    /// lays packages out: hoisted, or linked into bun's store.
    #[cfg(unix)]
    #[test]
    fn a_path_under_node_modules_is_what_the_resolver_answers() {
        let repo = tempfile::tempdir().unwrap();
        let root = repo.path().canonicalize().unwrap();
        package(&root.join("node_modules/hoisted"), "hoisted");
        let store = root.join("node_modules/.bun/stored@1.0.0/node_modules/stored");
        package(&store, "stored");
        std::os::unix::fs::symlink(&store, root.join("node_modules/stored")).unwrap();

        let resolver = resolver(&root);
        for (specifier, path) in [
            ("hoisted", "node_modules/hoisted/index.js"),
            (
                "stored",
                "node_modules/.bun/stored@1.0.0/node_modules/stored/index.js",
            ),
        ] {
            assert_eq!(
                resolver
                    .stated_target("src/a.ts", StatedTarget::File(path))
                    .unwrap(),
                resolver.resolve("src/a.ts", specifier).unwrap()
            );
            assert!(
                resolver
                    .stated_target("src/a.ts", external(specifier))
                    .is_ok()
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_package_of_the_repository_is_named_by_its_file() {
        let repo = tempfile::tempdir().unwrap();
        let root = repo.path().canonicalize().unwrap();
        package(&root.join("packages/lib"), "@org/lib");
        package(&root.join("packages/unbuilt"), "@org/unbuilt");
        fs::remove_file(root.join("packages/unbuilt/index.js")).unwrap();
        fs::create_dir_all(root.join("packages/dist-only")).unwrap();
        let store = root.join("node_modules/.pnpm/real@1.0.0/node_modules/real");
        package(&store, "real");
        let links = root.join("packages/app/node_modules");
        fs::create_dir_all(links.join("@org")).unwrap();
        for (to, at) in [
            (root.join("packages/lib"), "@org/lib"),
            (root.join("packages/unbuilt"), "@org/unbuilt"),
            // As a `publishConfig.directory` links one, relative, before it is built.
            ("../../../dist-only/dist".into(), "@org/dist-only"),
            (store, "alias"),
        ] {
            std::os::unix::fs::symlink(to, links.join(at)).unwrap();
        }
        let resolver = resolver(&root);
        // The importing file's folder does not exist, and the links are above it.
        let refusal = |stated| {
            resolver
                .stated_target("packages/app/src/gone/a.ts", stated)
                .unwrap_err()
        };
        for (stated, said) in [
            (external("@org/lib"), "at packages/lib/index.js"),
            (external("@org/unbuilt"), "at packages/unbuilt"),
            (external("@org/dist-only"), "at packages/dist-only/dist"),
            (
                StatedTarget::File("node_modules/@org/lib/index.js"),
                "at packages/lib",
            ),
            (external("alias"), r#"`{ external: "real" }`"#),
        ] {
            let refused = refusal(stated);
            assert!(refused.contains(said), "{refused}");
        }
    }

    #[test]
    fn a_specifier_is_no_path() {
        let repo = tempfile::tempdir().unwrap();
        let root = repo.path().canonicalize().unwrap();
        package(&root.join("node_modules/chart.js"), "chart.js");
        fs::create_dir_all(root.join("src/lib")).unwrap();
        fs::write(root.join("src/lib/deep.ts"), "").unwrap();
        fs::write(root.join("own.css"), "").unwrap();
        fs::write(root.join("src/both.js"), "").unwrap();
        fs::create_dir_all(root.join("src/folder.d")).unwrap();
        fs::write(root.join("src/folder.d/index.ts"), "").unwrap();
        let resolver = resolver(&root);
        let stated = |path| resolver.stated_target("src/a.ts", StatedTarget::File(path));
        for (path, write) in [
            ("chart.js", r#"`to: { external: "chart.js" }`"#),
            ("#lib/deep.ts", "`to: src/lib/deep.ts`"),
            // As a NodeNext import names the file.
            ("src/lib/deep.js", "`to: src/lib/deep.ts`"),
            ("src/folder.d", "`to: src/folder.d/index.ts`"),
        ] {
            let refused = stated(path).unwrap_err();
            assert!(refused.contains(write), "{refused}");
        }
        assert_eq!(
            resolver.resolve("src/a.ts", "./lib/deep.js").unwrap().path,
            "src/lib/deep.ts"
        );
        for path in [
            "src/lib/deep.ts",
            "src/both.js",
            "src/gone.js",
            "own.css",
            "gone.json",
            "src/gone.ts",
        ] {
            let target = stated(path).unwrap();
            assert_eq!(
                (target.path.as_str(), target.kind),
                (path, DependencyKind::Local)
            );
        }
    }
}
