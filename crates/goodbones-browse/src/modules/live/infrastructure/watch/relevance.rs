//! Whether a change to a path is one to redraw for.

use goodbones_core::infrastructure::is_never_walked;
use goodbones_core::kernel::paths::{basename, extname};
use goodbones_core::modules::manifest::domain::file_names::MANIFEST_FILENAMES;

use crate::modules::live::domain::watched::Watched;

/// What is left of `path` below `folder`: nothing for the folder itself.
pub fn under<'p>(folder: &str, path: &'p str) -> Option<&'p str> {
    let rest = path.strip_prefix(folder)?;
    if rest.is_empty() || folder.ends_with('/') {
        Some(rest)
    } else {
        rest.strip_prefix('/')
    }
}

/// Under a root, by a way the walk takes. What the walk never enters is asked of the path below
/// the root alone: the repository may itself be in a folder named `build`.
fn is_walked(watched: &Watched, path: &str) -> bool {
    watched
        .roots
        .iter()
        .filter_map(|root| under(root, path))
        .any(|rest| !is_never_walked(rest))
}

pub fn takes_file(watched: &Watched, path: &str) -> bool {
    watched.files.contains(path)
        || takes_unnamed(watched, path)
        || (watched.is_partial && is_walked(watched, path))
}

/// Whether a file counts for where it is and what it is called, asked for or not.
pub fn takes_unnamed(watched: &Watched, path: &str) -> bool {
    if watched.roots.iter().any(|one| one == path)
        || watched.folders.iter().any(|one| under(one, path).is_some())
    {
        return true;
    }
    let name = basename(path);
    (watched.extensions.contains(&extname(path))
        || watched.named.iter().any(|one| one.is(&name))
        || MANIFEST_FILENAMES.contains(&name.as_str()))
        && is_walked(watched, path)
}

/// A folder made, removed or moved: it takes what is in it along, and what is watched may be.
pub fn takes_folder(watched: &Watched, path: &str) -> bool {
    fn holds<'a>(path: &str, all: impl IntoIterator<Item = &'a String>) -> bool {
        all.into_iter().any(|one| under(path, one).is_some())
    }
    is_walked(watched, path)
        || watched.folders.iter().any(|one| under(one, path).is_some())
        || holds(path, &watched.roots)
        || holds(path, &watched.folders)
        || holds(path, &watched.files)
        || holds(path, &watched.listed)
}

#[cfg(test)]
mod tests {
    use super::{takes_file, takes_folder};
    use crate::modules::live::domain::watched::{Named, Watched};

    fn watched() -> Watched {
        let of = |all: &[&str]| all.iter().map(|one| (*one).to_owned()).collect();
        Watched {
            roots: of(&["/build/repo/packages"]),
            extensions: of(&[".ts"]),
            named: vec![Named::Is("package.json".to_owned())],
            folders: of(&["/build/repo/.ledgers"]),
            files: ["architecture.yaml", "state/base.json"]
                .map(|one| format!("/build/repo/{one}"))
                .into(),
            ..Watched::default()
        }
    }

    #[test]
    fn a_file_counts_where_the_walk_goes_or_where_it_is_named() {
        for path in [
            "/build/repo/packages/a/src/x.ts",
            "/build/repo/packages/a/package.json",
            "/build/repo/packages/a/architecture.yaml",
            "/build/repo/.ledgers/c/o.json",
            "/build/repo/.ledgers/build/o.json",
            "/build/repo/architecture.yaml",
            "/build/repo/state/base.json",
        ] {
            assert!(takes_file(&watched(), path), "{path}");
        }
        for path in [
            "/build/repo/packages/a/README.md",
            "/build/repo/packages/a/node_modules/b/x.ts",
            "/build/repo/packages/a/build/x.ts",
            "/build/repo/packages-old/x.ts",
            "/build/repo/target/x.ts",
            "/build/repo/state/other.json",
        ] {
            assert!(!takes_file(&watched(), path), "{path}");
        }
    }

    #[test]
    fn after_a_failure_anything_counts_where_the_walk_goes() {
        let partial = Watched {
            is_partial: true,
            ..watched()
        };
        assert!(takes_file(&partial, "/build/repo/packages/a/dangling"));
        assert!(!takes_file(&partial, "/build/repo/packages/node_modules/x"));
        assert!(!takes_file(&partial, "/build/repo/other"));
    }

    #[test]
    fn a_folder_counts_with_what_is_in_it() {
        for path in [
            "/build/repo/packages/a",
            "/build/repo/packages",
            "/build/repo/state",
            "/build/repo/.ledgers/c",
        ] {
            assert!(takes_folder(&watched(), path), "{path}");
        }
        for path in ["/build/repo/target", "/build/repo/packages/a/node_modules"] {
            assert!(!takes_folder(&watched(), path), "{path}");
        }
    }
}
