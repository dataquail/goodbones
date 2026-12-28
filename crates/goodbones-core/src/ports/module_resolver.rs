//! How a specifier becomes a target. The `imports` and `exports` families judge the target.

use serde::{Deserialize, Serialize};

use crate::kernel::errors::ImportUnresolved;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DependencyKind {
    Local,
    External,
    Builtin,
}

/// Where an import lands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedTarget {
    /// Repo-relative with forward slashes for a file, or the runtime's name for a builtin.
    pub path: String,
    pub kind: DependencyKind,
    /// For an `external`, the package the target belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
}

/// A target an author states instead of writing the import that reaches it. Nothing has to exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatedTarget<'t> {
    /// A repo-relative path.
    File(&'t str),
    /// A package, and the file in it where the language's targets have one.
    External {
        package: &'t str,
        path: Option<&'t str>,
    },
    /// A module of the runtime, by the runtime's name for it.
    Builtin(&'t str),
}

pub trait ModuleResolver {
    fn resolve(&self, from_file: &str, specifier: &str)
    -> Result<ResolvedTarget, ImportUnresolved>;
    /// The target [`ModuleResolver::resolve`] would answer with for an import of `stated` from
    /// `from_file`, spelled as it spells one, or why no import has such a target, with the
    /// spelling of the one that was meant. Neither the file nor the target has to exist.
    fn stated_target(
        &self,
        _from_file: &str,
        _stated: StatedTarget<'_>,
    ) -> Result<ResolvedTarget, String> {
        Err("this resolver answers for no target but one an import names".to_owned())
    }

    /// Whether a build starts at the file, as the language's own manifest says it: nothing has to
    /// import one. The file does not have to exist.
    fn is_build_target(&self, _file: &str) -> bool {
        false
    }

    /// Why no import from `from_file` can ever have this package or builtin for its target, whatever
    /// is installed: it is spelled as no target is. One that nothing depends on is no such name, since
    /// a rule may be there to keep it out.
    fn misnamed(&self, _from_file: &str, _named: StatedTarget<'_>) -> Option<String> {
        None
    }

    /// Why no import names what a pattern of `symbols` is about below such a target, and how to write
    /// what was meant: it begins as a path in the source does, and not below the target.
    fn misnamed_symbol(&self, _target: Option<StatedTarget<'_>>, _symbol: &str) -> Option<String> {
        None
    }

    /// How many segments of a path below a target are modules that the target's own file holds. The
    /// one after them is the name an import pulls.
    fn modules_within(&self, _target: &ResolvedTarget, _path: &[&str]) -> usize {
        0
    }

    /// The files it has read by itself to resolve with, and could not parse, repo-relative: a module
    /// that declares others, or a manifest that says where a package's files are. What it answered
    /// may be another once they are repaired, so nothing may be concluded from it (ADR 6). Asked once
    /// it has resolved all it is asked to.
    fn unparsed(&self) -> Vec<String> {
        Vec::new()
    }
}
