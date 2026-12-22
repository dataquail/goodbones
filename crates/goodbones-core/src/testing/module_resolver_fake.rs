use std::collections::HashMap;

use crate::kernel::errors::ImportUnresolved;
use crate::ports::{DependencyKind, ModuleResolver, ResolvedTarget, StatedTarget};

/// Keyed by specifier alone: a test states the edges it is about, never the resolution
/// algorithm. A specifier not staged does not resolve.
#[derive(Debug, Clone, Default)]
pub struct ModuleResolverFake {
    targets: HashMap<String, ResolvedTarget>,
}

impl ModuleResolverFake {
    pub fn new() -> Self {
        Self::default()
    }

    /// Stages a target by its path alone, its kind and package read the way the TypeScript
    /// resolver reports them: `node:` is a builtin, a path under `node_modules/` is the external
    /// package after the last one, anything else is local.
    #[must_use]
    pub fn path(self, specifier: &str, path: &str) -> Self {
        self.target(specifier, target_of_path(path))
    }

    /// Stages the whole target, for a test about another language.
    #[must_use]
    pub fn target(mut self, specifier: &str, target: ResolvedTarget) -> Self {
        self.targets.insert(specifier.to_owned(), target);
        self
    }
}

impl ModuleResolver for ModuleResolverFake {
    fn resolve(
        &self,
        from_file: &str,
        specifier: &str,
    ) -> Result<ResolvedTarget, ImportUnresolved> {
        self.targets
            .get(specifier)
            .cloned()
            .ok_or_else(|| ImportUnresolved {
                from_file: from_file.to_owned(),
                specifier: specifier.to_owned(),
                detail: "not staged in the fake".to_owned(),
            })
    }

    fn stated_target(
        &self,
        _from_file: &str,
        stated: StatedTarget<'_>,
    ) -> Result<ResolvedTarget, String> {
        match stated {
            StatedTarget::File(path) => Ok(target_of_path(path)),
            StatedTarget::External { package, path } => Ok(target_of_path(&format!(
                "node_modules/{package}/{}",
                path.unwrap_or("index.js")
            ))),
            StatedTarget::Builtin(name) if name.starts_with("node:") => Ok(target_of_path(name)),
            StatedTarget::Builtin(name) => Err(format!("`{name}` is no builtin")),
        }
    }
}

/// `/(?:^|\/)node_modules\/((?:@[^/]+\/)?[^/]+)/g`, the last match.
fn package_of(path: &str) -> Option<String> {
    let segments: Vec<&str> = path.split('/').collect();
    let mut found = None;
    let mut index = 0;
    while let Some(segment) = segments.get(index) {
        if *segment == "node_modules"
            && let Some(first) = segments.get(index + 1).filter(|one| !one.is_empty())
        {
            let scoped = segments
                .get(index + 2)
                .filter(|second| first.starts_with('@') && first.len() > 1 && !second.is_empty());
            if let Some(second) = scoped {
                found = Some(format!("{first}/{second}"));
                index += 3;
            } else {
                found = Some((*first).to_owned());
                index += 2;
            }
            continue;
        }
        index += 1;
    }
    found
}

fn target_of_path(path: &str) -> ResolvedTarget {
    if path.starts_with("node:") {
        return ResolvedTarget {
            path: path.to_owned(),
            kind: DependencyKind::Builtin,
            package: None,
        };
    }
    match package_of(path) {
        Some(package) => ResolvedTarget {
            path: path.to_owned(),
            kind: DependencyKind::External,
            package: Some(package),
        },
        None => ResolvedTarget {
            path: path.to_owned(),
            kind: DependencyKind::Local,
            package: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::package_of;

    #[test]
    fn reads_the_package_after_the_last_node_modules() {
        assert_eq!(
            package_of("node_modules/.pnpm/effect@4/node_modules/effect/dist/Schema.js").as_deref(),
            Some("effect")
        );
        assert_eq!(
            package_of("a/node_modules/@scope/name/index.js").as_deref(),
            Some("@scope/name")
        );
        assert_eq!(package_of("packages/a/src/x.ts"), None);
        assert_eq!(package_of("xnode_modules/a/b.js"), None);
    }
}
