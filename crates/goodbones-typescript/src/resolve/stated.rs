//! A target an author states, spelled as the resolver spells the one it finds.

use goodbones_core::ports::{DependencyKind, ResolvedTarget, StatedTarget};

use super::npm_package::npm_package_of;

/// The target an import of `stated` resolves to. A package is spelled at its place in pnpm's
/// store, which is where a linked one's path leads. A path under `node_modules/` stands for the
/// package it is in, so a repository whose installer lays packages out otherwise writes the path.
pub fn stated_target(stated: StatedTarget<'_>) -> Result<ResolvedTarget, String> {
    match stated {
        StatedTarget::File(path) => {
            let package = npm_package_of(path);
            Ok(ResolvedTarget {
                path: path.to_owned(),
                kind: if package.is_some() {
                    DependencyKind::External
                } else {
                    DependencyKind::Local
                },
                package,
            })
        }
        StatedTarget::External { package, path } => {
            if npm_package_of(&format!("node_modules/{package}")).as_deref() != Some(package)
                || (package.starts_with('@') && !package.contains('/'))
            {
                return Err(format!(
                    "`{package}` is not a package's name. Name the package, and the file in it as `path`."
                ));
            }
            if package.starts_with("node:") {
                return Err(format!(
                    "`{package}` is Node's own. Write {{ builtin: \"{package}\" }}."
                ));
            }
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
        StatedTarget::Builtin(name)
            if name
                .strip_prefix("node:")
                .is_some_and(|one| !one.is_empty()) =>
        {
            Ok(ResolvedTarget {
                path: name.to_owned(),
                kind: DependencyKind::Builtin,
                package: None,
            })
        }
        StatedTarget::Builtin(name) => Err(format!(
            "a builtin resolves to its `node:` name. Write \"node:{name}\"."
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use goodbones_core::kernel::js_regex::JsRegex;
    use goodbones_core::ports::{DependencyKind, ModuleResolver, ResolveScope, StatedTarget};
    use serde_json::json;

    use super::super::make_module_resolver;
    use super::stated_target;

    #[test]
    fn a_package_is_at_its_place_in_the_store() {
        let stated = |package, path| {
            let target = stated_target(StatedTarget::External { package, path }).unwrap();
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
        for package in ["effect/Effect", "@effect", "@effect/sql/x", "", "node:fs"] {
            let stated = StatedTarget::External {
                package,
                path: None,
            };
            assert!(stated_target(stated).is_err(), "{package}");
        }
        assert_eq!(
            stated_target(StatedTarget::Builtin("crypto")).unwrap_err(),
            "a builtin resolves to its `node:` name. Write \"node:crypto\"."
        );
        assert!(stated_target(StatedTarget::Builtin("node:")).is_err());
        let builtin = stated_target(StatedTarget::Builtin("node:crypto")).unwrap();
        assert_eq!(builtin.kind, DependencyKind::Builtin);
    }

    /// A path written out is the target the resolver finds there, whichever way the installer
    /// lays packages out: hoisted, or linked into bun's store.
    #[cfg(unix)]
    #[test]
    fn a_path_under_node_modules_is_what_the_resolver_answers() {
        let repo = tempfile::tempdir().unwrap();
        let root = repo.path().canonicalize().unwrap();
        fs::write(root.join("tsconfig.json"), "{}").unwrap();
        let package = |at: &Path, name: &str| {
            fs::create_dir_all(at).unwrap();
            let manifest = json!({ "name": name, "main": "index.js" }).to_string();
            fs::write(at.join("package.json"), manifest).unwrap();
            fs::write(at.join("index.js"), "module.exports = 1;\n").unwrap();
        };
        package(&root.join("node_modules/hoisted"), "hoisted");
        let store = root.join("node_modules/.bun/stored@1.0.0/node_modules/stored");
        package(&store, "stored");
        std::os::unix::fs::symlink(&store, root.join("node_modules/stored")).unwrap();

        let scope = ResolveScope {
            files: JsRegex::new("").unwrap(),
            language: "typescript".to_owned(),
            options: Some(json!({ "tsconfig": "tsconfig.json" })),
        };
        let resolver = make_module_resolver(root.to_str().unwrap(), &[scope]).unwrap();
        for (specifier, path) in [
            ("hoisted", "node_modules/hoisted/index.js"),
            (
                "stored",
                "node_modules/.bun/stored@1.0.0/node_modules/stored/index.js",
            ),
        ] {
            assert_eq!(
                stated_target(StatedTarget::File(path)).unwrap(),
                resolver.resolve("src/a.ts", specifier).unwrap()
            );
        }
    }
}
