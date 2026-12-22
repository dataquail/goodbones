//! Node's `path.resolve`, `path.relative` and `path.dirname` on POSIX paths, lexically, as the
//! oracle's resolver uses them. Nothing here touches the disk.

use std::path::{Component, Path, PathBuf};

/// `path.resolve(base, …rest)`: joined, made absolute against the working directory, and
/// normalised without reading the disk.
pub(crate) fn resolve(parts: &[&str]) -> PathBuf {
    let mut joined = PathBuf::new();

    for part in parts {
        if !part.is_empty() {
            joined.push(part);
        }
    }

    if !joined.is_absolute() {
        joined = std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(joined);
    }

    normalize(&joined)
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::from("/");

    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(name) => out.push(name),
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }

    out
}

fn segments(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            Component::Prefix(_)
            | Component::RootDir
            | Component::CurDir
            | Component::ParentDir => None,
        })
        .collect()
}

/// `path.relative(from, to)`, with forward slashes.
pub(crate) fn relative(from: &str, to: &Path) -> String {
    let from = segments(&resolve(&[from]));
    let to = segments(&normalize(to));
    let common = from
        .iter()
        .zip(&to)
        .take_while(|(left, right)| left == right)
        .count();

    let mut parts: Vec<&str> = Vec::new();
    parts.extend(std::iter::repeat_n("..", from.len().saturating_sub(common)));
    parts.extend(to.iter().skip(common).map(String::as_str));
    parts.join("/")
}

/// `path.dirname(file)` for a repo-relative POSIX path.
pub(crate) fn dirname(file: &str) -> &str {
    let trimmed = file.trim_end_matches('/');

    match trimmed.rfind('/') {
        Some(0) => "/",
        Some(at) => trimmed.get(..at).unwrap_or("."),
        None => ".",
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{dirname, relative, resolve};

    #[test]
    fn answers_as_node_does() {
        assert_eq!(
            relative("/repo", Path::new("/repo/packages/a.ts")),
            "packages/a.ts"
        );
        assert_eq!(relative("/repo/", Path::new("/repo")), "");
        assert_eq!(
            relative("/repo/x/../y", Path::new("/other/z.ts")),
            "../../other/z.ts"
        );
        assert_eq!(resolve(&["/repo", "./a/../b"]), Path::new("/repo/b"));
        assert_eq!(dirname("packages/a.ts"), "packages");
        assert_eq!(dirname("a.ts"), ".");
        assert_eq!(dirname("/a.ts"), "/");
    }
}
