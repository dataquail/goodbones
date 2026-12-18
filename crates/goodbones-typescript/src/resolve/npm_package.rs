//! The package a `node_modules/` path belongs to, as an `imports.external` entry names it:
//! `effect`, or `@scope/name`. The last `node_modules/` segment is the one that matters: under
//! pnpm the store path is `node_modules/.pnpm/effect@4.0.0/node_modules/effect/dist/…`.
//!
//! This is `npmPackageOf` in `packages/typescript/src/npm-package.ts`: the last match of
//! `/(?:^|\/)node_modules\/((?:@[^/]+\/)?[^/]+)/g`.

const MARKER: &str = "node_modules/";

/// The package named right after a `node_modules/` that starts at `at`, if any.
fn package_after(path: &str, at: usize) -> Option<(String, usize)> {
    let rest = path.get(at + MARKER.len()..)?;
    let first_end = rest.find('/').unwrap_or(rest.len());
    let first = rest.get(..first_end)?;

    if first.is_empty() {
        return None;
    }

    // `(?:@[^/]+\/)?` is optional: a scope with nothing after it backtracks to the scope alone.
    if first.starts_with('@') && first.len() > 1 {
        let after = rest.get(first_end + 1..).unwrap_or_default();
        let second_end = after.find('/').unwrap_or(after.len());

        if second_end > 0 && rest.len() > first_end {
            let length = first_end + 1 + second_end;
            return Some((rest.get(..length)?.to_owned(), at + MARKER.len() + length));
        }
    }

    Some((first.to_owned(), at + MARKER.len() + first_end))
}

pub fn npm_package_of(path: &str) -> Option<String> {
    let mut found = None;
    let mut from = 0;

    // The global regex resumes after each match, and a match starts at the path's start or
    // right after a `/`.
    while let Some(offset) = path.get(from..).and_then(|rest| rest.find(MARKER)) {
        let at = from + offset;
        let bounded = at == 0 || path.get(at - 1..at) == Some("/");

        match package_after(path, at).filter(|_| bounded) {
            Some((name, end)) => {
                found = Some(name);
                from = end;
            }
            None => from = at + 1,
        }
    }

    found
}

#[cfg(test)]
mod tests {
    use super::npm_package_of;

    #[test]
    fn names_the_package_of_the_last_node_modules_segment() {
        assert_eq!(
            npm_package_of("node_modules/effect/dist/index.js").as_deref(),
            Some("effect")
        );
        assert_eq!(
            npm_package_of("node_modules/.pnpm/@scope+a@1.0.0/node_modules/@scope/a/x.js")
                .as_deref(),
            Some("@scope/a"),
        );
        assert_eq!(
            npm_package_of("node_modules/.pnpm/effect@4.0.0/node_modules/effect/dist/x.js")
                .as_deref(),
            Some("effect"),
        );
        assert_eq!(npm_package_of("packages/core/src/index.ts"), None);
        assert_eq!(npm_package_of("my_node_modules/x/y.js"), None);
        assert_eq!(
            npm_package_of("node_modules/@scope").as_deref(),
            Some("@scope")
        );
    }
}
