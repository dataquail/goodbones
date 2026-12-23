//! Specifiers to files, through `unrs_resolver`, the crate the oracle's `unrs-resolver` npm
//! package binds, configured as `packages/typescript/src/resolver.ts` configures it.

mod npm_package;
mod options;
mod paths;
mod reads;
mod stated;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use goodbones_core::kernel::errors::{ImportUnresolved, ScopeInvalid};
use goodbones_core::kernel::js_regex::JsRegex;
use goodbones_core::ports::{
    DependencyKind, ModuleResolver, ResolveScope, ResolvedTarget, StatedTarget,
};
use unrs_resolver::{
    ResolveError, ResolveOptions, ResolverGeneric, TsconfigDiscovery, TsconfigOptions,
    TsconfigReferences,
};

pub use npm_package::npm_package_of;
use stated::{Installed, stated_target};

pub use options::{TypescriptScopeOptions, decode_typescript_scope_options};

use reads::ReadFiles;
pub(crate) use reads::Reads;

type Resolver = ResolverGeneric<ReadFiles>;

/// The name a `resolve.scopes` entry selects this pack by.
pub const TYPESCRIPT: &str = "typescript";

/// A declaration comes last: what has code beside it is that code.
const DEFAULT_EXTENSIONS: [&str; 8] = [
    ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".json", ".d.ts",
];
const DEFAULT_CONDITION_NAMES: [&str; 4] = ["import", "require", "node", "default"];
const DEFAULT_MAIN_FIELDS: [&str; 2] = ["main", "types"];

/// `.js` in a NodeNext specifier points at a `.ts` on disk. Without this every relative import
/// resolves to nothing, and every path rule about it goes silently vacuous. The source comes first,
/// then the file as it is named, then a declaration that stands alone.
fn extension_alias() -> Vec<(String, Vec<String>)> {
    let alias = |from: &str, to: &[&str]| {
        (
            from.to_owned(),
            to.iter().map(|one| (*one).to_owned()).collect(),
        )
    };

    vec![
        alias(".js", &[".ts", ".tsx", ".js", ".jsx", ".d.ts"]),
        alias(".jsx", &[".tsx", ".jsx", ".d.ts"]),
        alias(".mjs", &[".mts", ".mjs", ".d.mts"]),
        alias(".cjs", &[".cts", ".cjs", ".d.cts"]),
    ]
}

fn owned(list: Option<&Vec<String>>, default: &[&str]) -> Vec<String> {
    list.cloned()
        .unwrap_or_else(|| default.iter().map(|one| (*one).to_owned()).collect())
}

fn resolver_of(repo_root: &str, options: &TypescriptScopeOptions, reads: &Reads) -> Resolver {
    let options = ResolveOptions {
        tsconfig: Some(TsconfigDiscovery::Manual(TsconfigOptions {
            config_file: paths::resolve(&[repo_root, &options.tsconfig]),
            references: TsconfigReferences::Disabled,
        })),
        extensions: owned(options.extensions.as_ref(), &DEFAULT_EXTENSIONS),
        extension_alias: extension_alias(),
        condition_names: owned(options.condition_names.as_ref(), &DEFAULT_CONDITION_NAMES),
        main_fields: owned(options.main_fields.as_ref(), &DEFAULT_MAIN_FIELDS),
        builtin_modules: true,
        ..ResolveOptions::default()
    };
    Resolver::new_with_file_system(ReadFiles(reads.clone()), options)
}

struct Scope {
    matches: JsRegex,
    resolver: Resolver,
}

type Outcome = Result<ResolvedTarget, ImportUnresolved>;

/// The resolver for the scopes handed in. A `Language` hands out one per scope; the oracle's
/// `makeModuleResolverLive` takes a list, and so does this.
pub struct TypescriptModuleResolver {
    repo_root: String,
    scopes: Vec<Scope>,
    cache: Mutex<HashMap<(usize, PathBuf, String), Outcome>>,
}

/// Every scope here is TypeScript's: a scope naming another language is one it cannot serve.
fn scope_of(repo_root: &str, scope: &ResolveScope, reads: &Reads) -> Result<Scope, ScopeInvalid> {
    if scope.language != TYPESCRIPT {
        return Err(ScopeInvalid {
            files: scope.files.source().to_owned(),
            language: scope.language.clone(),
            detail: format!(
                "the TypeScript resolver cannot serve a \"{}\" scope",
                scope.language
            ),
        });
    }

    let options = decode_typescript_scope_options(scope)?;

    Ok(Scope {
        matches: scope.files.clone(),
        resolver: resolver_of(repo_root, &options, reads),
    })
}

pub fn make_module_resolver(
    repo_root: &str,
    scopes: &[ResolveScope],
) -> Result<TypescriptModuleResolver, ScopeInvalid> {
    make_recorded_resolver(repo_root, scopes, &Reads::default())
}

/// [`make_module_resolver`], which notes the files it reads.
pub(crate) fn make_recorded_resolver(
    repo_root: &str,
    scopes: &[ResolveScope],
    reads: &Reads,
) -> Result<TypescriptModuleResolver, ScopeInvalid> {
    Ok(TypescriptModuleResolver {
        repo_root: repo_root.to_owned(),
        scopes: scopes
            .iter()
            .map(|scope| scope_of(repo_root, scope, reads))
            .collect::<Result<_, _>>()?,
        cache: Mutex::new(HashMap::new()),
    })
}

impl TypescriptModuleResolver {
    /// A file under `node_modules/` is a third-party package, named as the policy names it.
    fn target_of(&self, absolute: &std::path::Path) -> ResolvedTarget {
        let relative = paths::relative(&self.repo_root, absolute);

        match npm_package_of(&relative) {
            Some(package) => ResolvedTarget {
                path: relative,
                kind: DependencyKind::External,
                package: Some(package),
            },
            None => ResolvedTarget {
                path: relative,
                kind: DependencyKind::Local,
                package: None,
            },
        }
    }

    fn resolve_uncached(
        &self,
        scope: &Scope,
        directory: &std::path::Path,
        from_file: &str,
        specifier: &str,
    ) -> Outcome {
        match scope.resolver.resolve(directory, specifier) {
            Ok(resolution) => Ok(self.target_of(&resolution.full_path())),
            Err(ResolveError::Builtin { resolved, .. }) => Ok(ResolvedTarget {
                path: resolved,
                kind: DependencyKind::Builtin,
                package: None,
            }),
            Err(error) => Err(ImportUnresolved {
                from_file: from_file.to_owned(),
                specifier: specifier.to_owned(),
                detail: error.to_string(),
            }),
        }
    }
}

impl ModuleResolver for TypescriptModuleResolver {
    fn stated_target(
        &self,
        from_file: &str,
        stated: StatedTarget<'_>,
    ) -> Result<ResolvedTarget, String> {
        let installed = Installed {
            resolver: self,
            repo_root: &self.repo_root,
        };
        stated_target(&installed, from_file, stated)
    }

    fn resolve(&self, from_file: &str, specifier: &str) -> Outcome {
        let Some((index, scope)) = self
            .scopes
            .iter()
            .enumerate()
            .find(|(_, scope)| scope.matches.test(from_file))
        else {
            return Err(ImportUnresolved {
                from_file: from_file.to_owned(),
                specifier: specifier.to_owned(),
                detail: "no resolve scope in the architecture config matches this file".to_owned(),
            });
        };

        let directory = paths::resolve(&[&self.repo_root, paths::dirname(from_file)]);
        let key = (index, directory, specifier.to_owned());

        if let Ok(cache) = self.cache.lock()
            && let Some(cached) = cache.get(&key)
        {
            return cached.clone();
        }

        let outcome = self.resolve_uncached(scope, &key.1, from_file, specifier);

        // A poisoned cache is only a slower one.
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(key, outcome.clone());
        }

        outcome
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use goodbones_core::kernel::js_regex::JsRegex;
    use goodbones_core::ports::{DependencyKind, ModuleResolver, ResolveScope};
    use serde_json::json;

    use super::make_module_resolver;

    fn scope(files: &str, language: &str) -> ResolveScope {
        ResolveScope {
            files: JsRegex::new(files).unwrap(),
            language: language.to_owned(),
            options: Some(json!({ "tsconfig": "tsconfig.json" })),
        }
    }

    #[test]
    fn refuses_a_scope_of_another_language() {
        let Err(refused) = make_module_resolver("/repo", &[scope("", "rust")]) else {
            panic!("a rust scope was served");
        };
        assert_eq!(
            refused.to_string(),
            "resolve scope \"\" (rust): the TypeScript resolver cannot serve a \"rust\" scope"
        );
    }

    // A pnpm layout: the link is followed to the store, and the package is named by the last
    // `node_modules/` segment of the realpath'd answer.
    #[cfg(unix)]
    #[test]
    fn names_a_linked_package_by_its_store_path() {
        let repo = tempfile::tempdir().unwrap();
        let root = repo.path().canonicalize().unwrap();
        let store = root.join("node_modules/.pnpm/@scope+pkg@1.0.0/node_modules/@scope/pkg");
        fs::create_dir_all(&store).unwrap();
        fs::write(
            store.join("package.json"),
            r#"{ "name": "@scope/pkg", "main": "index.js" }"#,
        )
        .unwrap();
        fs::write(store.join("index.js"), "module.exports = 1;\n").unwrap();
        fs::create_dir_all(root.join("node_modules/@scope")).unwrap();
        std::os::unix::fs::symlink(&store, root.join("node_modules/@scope/pkg")).unwrap();
        fs::write(root.join("tsconfig.json"), "{}").unwrap();

        let root = root.to_str().unwrap();
        let resolver = make_module_resolver(root, &[scope("", "typescript")]).unwrap();

        let target = resolver.resolve("src/a.ts", "@scope/pkg").unwrap();
        assert_eq!(
            target.path,
            "node_modules/.pnpm/@scope+pkg@1.0.0/node_modules/@scope/pkg/index.js"
        );
        assert_eq!(target.kind, DependencyKind::External);
        assert_eq!(target.package.as_deref(), Some("@scope/pkg"));

        let builtin = resolver.resolve("src/a.ts", "fs").unwrap();
        assert_eq!(
            (builtin.path.as_str(), builtin.kind),
            ("node:fs", DependencyKind::Builtin)
        );

        let unresolved = resolver.resolve("src/a.ts", "./missing.js").unwrap_err();
        assert_eq!(unresolved.detail, "Cannot find module './missing.js'");
    }

    #[test]
    fn a_file_is_resolved_by_the_scope_that_holds_it_and_its_options() {
        let repo = tempfile::tempdir().unwrap();
        let root = repo.path().canonicalize().unwrap();
        for (at, text) in [
            (
                "tsconfig.json",
                r##"{ "compilerOptions": { "paths": { "#lib": ["./src/lib/index.ts"], "#lib/*": ["./src/lib/*.ts"] } } }"##,
            ),
            (
                "web/tsconfig.json",
                r##"{ "compilerOptions": { "paths": { "#lib": ["./src/own.ts"] } } }"##,
            ),
            ("src/lib/index.ts", ""),
            ("src/lib/deep.ts", ""),
            ("web/src/own.ts", ""),
        ] {
            let full = root.join(at);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, text).unwrap();
        }
        let root = root.to_str().unwrap();
        let with = |files: &str, options: serde_json::Value| ResolveScope {
            options: Some(options),
            ..scope(files, "typescript")
        };
        let resolver = make_module_resolver(
            root,
            &[
                with("^src/", json!({ "tsconfig": "tsconfig.json" })),
                with("^web/", json!({ "tsconfig": "web/tsconfig.json" })),
            ],
        )
        .unwrap();
        for (file, specifier, path) in [
            ("src/a.ts", "#lib", "src/lib/index.ts"),
            ("src/a.ts", "#lib/deep", "src/lib/deep.ts"),
            ("web/src/a.ts", "#lib", "web/src/own.ts"),
        ] {
            let target = resolver.resolve(file, specifier).unwrap();
            assert_eq!(
                (target.path.as_str(), target.kind),
                (path, DependencyKind::Local)
            );
            assert_eq!(target.package, None);
        }
        assert_eq!(
            resolver
                .resolve("vendor/a.ts", "node:path")
                .unwrap_err()
                .detail,
            "no resolve scope in the architecture config matches this file"
        );

        for (extension, found) in [(".ts", true), (".json", false)] {
            let options = json!({ "tsconfig": "tsconfig.json", "extensions": [extension] });
            let resolver = make_module_resolver(root, &[with("", options)]).unwrap();
            let answer = resolver.resolve("src/a.ts", "./lib/deep");
            assert_eq!(answer.is_ok(), found, "{extension}");
        }
    }
}
