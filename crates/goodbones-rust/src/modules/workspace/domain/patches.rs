//! Which dependencies `[patch]` and `[replace]` turn into a crate of the repository, as Cargo
//! decides it: by the source a dependency comes from, its package name, and whether the version
//! it asks for takes the version that crate has.

use semver::{Version, VersionReq};

use crate::modules::workspace::domain::cargo_manifest::{CRATES_IO, DependencySpec, PatchSpec};

/// A patch whose crate lies in the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Patched {
    source: String,
    package: String,
    /// What `[replace]` asks of the replaced version, or `[patch]` of its own crate.
    asked: Option<String>,
    version: Option<Version>,
    /// The folder of the crate that stands in.
    pub dir: String,
}

/// A git repository's URL, without what Cargo takes to say nothing.
fn repository(url: &str) -> String {
    let url = url.trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    if url.contains("github.com") {
        url.to_lowercase()
    } else {
        url.to_owned()
    }
}

fn is_crates_io(source: &str) -> bool {
    source == CRATES_IO
        || source.ends_with("github.com/rust-lang/crates.io-index")
        || source.contains("index.crates.io")
}

/// Whether a dependency comes from the source a patch names.
fn from_source(source: &str, spec: &DependencySpec) -> bool {
    if let Some(git) = &spec.git {
        return repository(git) == repository(source);
    }
    match spec.registry.as_deref() {
        Some(registry) if registry != CRATES_IO => registry == source,
        _ => is_crates_io(source),
    }
}

/// Whether a requirement takes a version; one that cannot be read takes any.
fn takes(asked: Option<&str>, version: Option<&Version>) -> bool {
    let requirement = asked.and_then(|one| VersionReq::parse(one).ok());
    match (requirement, version) {
        (Some(requirement), Some(version)) => requirement.matches(version),
        _ => true,
    }
}

impl Patched {
    /// `version` is the one the crate in `dir` has.
    pub fn new(patch: &PatchSpec, dir: String, version: &str) -> Self {
        Self {
            source: patch.source.clone(),
            package: patch
                .spec
                .package
                .clone()
                .unwrap_or_else(|| patch.spec.key.clone()),
            asked: patch.spec.version.clone(),
            version: Version::parse(version).ok(),
            dir,
        }
    }
}

/// The patch that stands in for a dependency: of several, the highest version, as Cargo picks.
pub fn patch_for<'p>(patches: &'p [Patched], spec: &DependencySpec) -> Option<&'p Patched> {
    if spec.path.is_some() {
        return None;
    }
    let package = spec.package.as_ref().unwrap_or(&spec.key);
    patches
        .iter()
        .filter(|one| {
            one.package == *package
                && from_source(&one.source, spec)
                && takes(one.asked.as_deref(), one.version.as_ref())
                && takes(spec.version.as_deref(), one.version.as_ref())
        })
        .max_by(|left, right| left.version.cmp(&right.version))
}

#[cfg(test)]
mod tests {
    use super::{Patched, patch_for};
    use crate::modules::workspace::domain::cargo_manifest::read_cargo_manifest;

    /// The folder that stands in for the dependency `d`, the crate in each `path` having the
    /// version written as the path.
    fn standing_in(dependency: &str, patches: &str) -> Option<String> {
        let manifest = read_cargo_manifest(&format!(
            "[package]\nname = \"p\"\n[dependencies]\nd = {dependency}\n{patches}"
        ))
        .unwrap();
        assert_eq!(manifest.limits, Vec::<String>::new());
        let patched: Vec<Patched> = manifest
            .patches
            .iter()
            .filter_map(|one| {
                let path = one.spec.path.clone()?;
                Some(Patched::new(one, path.clone(), &path))
            })
            .collect();
        let package = manifest.package.unwrap();
        patch_for(&patched, package.dependencies.first().unwrap()).map(|one| one.dir.clone())
    }

    #[test]
    fn a_patch_goes_by_source_name_and_version() {
        let crates_io = "[patch.crates-io]\nd = { path = \"1.4.0\" }\n";
        assert_eq!(standing_in("\"1.2\"", crates_io).unwrap(), "1.4.0");
        assert_eq!(standing_in("\"2\"", crates_io), None);
        assert_eq!(standing_in("{ git = \"https://x.y/d\" }", crates_io), None);
        assert_eq!(
            standing_in("{ registry = \"mine\", version = \"1\" }", crates_io),
            None
        );
        let git = "[patch.\"https://github.com/O/d\"]\nd = { path = \"1.4.0\" }\n";
        assert_eq!(
            standing_in("{ git = \"https://github.com/o/d.git\" }", git).unwrap(),
            "1.4.0"
        );
        assert_eq!(standing_in("\"1\"", git), None);
    }

    #[test]
    fn a_patch_may_be_renamed_and_the_highest_version_wins() {
        let two = "[patch.crates-io]\na = { package = \"d\", path = \"1.4.0\" }\nb = { package = \"d\", path = \"2.1.0\" }\n";
        assert_eq!(standing_in("\"1\"", two).unwrap(), "1.4.0");
        assert_eq!(standing_in("\"2\"", two).unwrap(), "2.1.0");
        assert_eq!(standing_in("\"*\"", two).unwrap(), "2.1.0");
    }

    #[test]
    fn a_replacement_stands_in_for_the_version_it_names() {
        for id in ["d:1.4.0", "d@1.4.0"] {
            let replace = format!("[replace]\n\"{id}\" = {{ path = \"1.4.0\" }}\n");
            assert_eq!(standing_in("\"1\"", &replace).unwrap(), "1.4.0");
        }
        let other = "[replace]\n\"d:1.4.0\" = { path = \"1.5.0\" }\n";
        assert_eq!(standing_in("\"1\"", other), None);
    }
}
