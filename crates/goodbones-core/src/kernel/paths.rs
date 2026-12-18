//! Lexical path arithmetic, as Node's `path` does it on POSIX, without touching a disk. The
//! manifest reader names files through the `FileSystem` port, so its paths are strings.

/// `path.dirname`.
pub fn dirname(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) => "/".to_owned(),
        Some(at) => trimmed.get(..at).unwrap_or("").to_owned(),
        None => ".".to_owned(),
    }
}

/// `path.basename`.
pub fn basename(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit('/').next().unwrap_or(trimmed).to_owned()
}

/// `path.extname(path)`: from the last dot of the name, unless that dot leads it. Case kept.
pub fn extname(path: &str) -> String {
    let name = basename(path);
    match name.rfind('.') {
        Some(0) | None => String::new(),
        Some(at) => name.get(at..).unwrap_or("").to_owned(),
    }
}

/// `path.extname(path).toLowerCase()`.
pub fn extension(path: &str) -> String {
    let name = basename(path);
    match name.rfind('.') {
        Some(0) | None => String::new(),
        Some(at) => name.get(at..).unwrap_or("").to_lowercase(),
    }
}

/// Normalizes `.` and `..` away; a relative path stays relative (`.` for nothing).
pub fn normalize(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if segments.last().is_some_and(|last| *last != "..") {
                    segments.pop();
                } else if !absolute {
                    segments.push("..");
                }
            }
            other => segments.push(other),
        }
    }
    let joined = segments.join("/");
    if absolute {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".to_owned()
    } else {
        joined
    }
}

/// `path.resolve(base, relative)`, lexically: an absolute `relative` wins.
pub fn resolve(base: &str, relative: &str) -> String {
    if relative.starts_with('/') {
        normalize(relative)
    } else {
        normalize(&format!("{base}/{relative}"))
    }
}

/// `path.relative(from, to)`, for two paths normalized against the same base.
pub fn relative(from: &str, to: &str) -> String {
    let from = normalize(from);
    let to = normalize(to);
    let split = |path: &str| -> Vec<String> {
        path.split('/')
            .filter(|one| !one.is_empty() && *one != ".")
            .map(ToOwned::to_owned)
            .collect()
    };
    let from_segments = split(&from);
    let to_segments = split(&to);
    let common = from_segments
        .iter()
        .zip(&to_segments)
        .take_while(|(a, b)| a == b)
        .count();
    let mut parts: Vec<String> = Vec::new();
    for _ in common..from_segments.len() {
        parts.push("..".to_owned());
    }
    parts.extend(to_segments.into_iter().skip(common));
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::{basename, dirname, extension, normalize, relative, resolve};

    #[test]
    fn computes_as_node_path_does() {
        assert_eq!(dirname("architecture.yaml"), ".");
        assert_eq!(dirname("packages/core/architecture.yaml"), "packages/core");
        assert_eq!(dirname("/repo/a.yaml"), "/repo");
        assert_eq!(
            basename("packages/core/architecture.yaml"),
            "architecture.yaml"
        );
        assert_eq!(extension("a/B.YAML"), ".yaml");
        assert_eq!(extension("a/.yaml"), "");
        assert_eq!(normalize("./a/../b/./c"), "b/c");
        assert_eq!(resolve(".", "packages/core/x.yaml"), "packages/core/x.yaml");
        assert_eq!(resolve("packages/core", "../x.yaml"), "packages/x.yaml");
        assert_eq!(resolve("/repo", "../x.yaml"), "/x.yaml");
        assert_eq!(
            relative(".", "packages/core/x.yaml"),
            "packages/core/x.yaml"
        );
        assert_eq!(relative("/repo", "/repo/a/b.yaml"), "a/b.yaml");
        assert_eq!(relative("a", "b/c.yaml"), "../b/c.yaml");
    }
}
