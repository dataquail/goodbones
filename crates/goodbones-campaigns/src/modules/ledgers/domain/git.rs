//! What the family reads of git (`domain/git/*.value-object.ts`): a commit, and a diff — the
//! files it touches, and where in each. The diff is read with `-U0`, so a hunk is exactly the
//! lines that changed and "nearest your change" means something.

use std::collections::{HashMap, HashSet};

use crate::kernel::stamps::sorted_unique;

/// A commit that touched the paths a reader asked after, as git's log has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub sha: String,
    pub at: String,
    pub subject: String,
    pub files: Vec<String>,
}

/// One-based, inclusive, in the new file; a pure deletion is a zero-length hunk at the line after
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hunk {
    pub start: i64,
    pub end: i64,
}

impl Hunk {
    /// A file taken whole: `Number.MAX_SAFE_INTEGER` lines.
    pub const WHOLE: Hunk = Hunk {
        start: 1,
        end: 9_007_199_254_740_991,
    };
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Diff {
    /// The ref the diff was taken against, as it was given; `None` for the working tree against
    /// HEAD.
    pub base: Option<String>,
    /// The commit that names.
    pub against: String,
    /// Repo-relative paths with the hunks in each. A deleted file is not here.
    pub touched: HashMap<String, Vec<Hunk>>,
    /// Sorted, as `added` is.
    pub deleted: Vec<String>,
    pub added: Vec<String>,
}

/// The two paths' second in `diff --git a/<old> b/<new>`: the old one is as short as it can be.
fn header_of(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("diff --git a/")?;
    if rest.contains(['\r', '\u{2028}', '\u{2029}']) {
        return None;
    }
    let first = rest.chars().next()?.len_utf8();
    let (_, new) = rest.get(first..)?.split_once(" b/")?;
    (!new.is_empty()).then_some(new)
}

/// `<digits>[,<digits>]` at the head of the text, and what follows it.
fn numbers_of(text: &str) -> Option<(i64, Option<i64>, &str)> {
    fn digits(text: &str) -> Option<(i64, &str)> {
        let end = text
            .find(|one: char| !one.is_ascii_digit())
            .unwrap_or(text.len());
        let (number, rest) = text.split_at_checked(end)?;
        Some((number.parse().ok()?, rest))
    }
    let (first, rest) = digits(text)?;
    match rest.strip_prefix(',').and_then(digits) {
        Some((second, rest)) => Some((first, Some(second), rest)),
        None => Some((first, None, rest)),
    }
}

/// The new file's side of `@@ -<old> +<new> @@`.
fn hunk_of(line: &str) -> Option<Hunk> {
    let (_, _, rest) = numbers_of(line.strip_prefix("@@ -")?)?;
    let (start, count, rest) = numbers_of(rest.strip_prefix(" +")?)?;
    rest.strip_prefix(" @@")?;
    Some(Hunk {
        start,
        end: match count.unwrap_or(1) {
            0 => start,
            count => start.saturating_add(count - 1),
        },
    })
}

impl Diff {
    /// Reads `git diff -U0`: one entry per file header, one hunk per `@@`. An empty file added or
    /// deleted has a header and a mode line and nothing else, so the mode lines are read too.
    // A header git quotes — a path that is not ASCII — is not one this reads, and its hunks are
    // the file's before it, as the oracle has it.
    pub fn parse(text: &str) -> Self {
        let mut touched: HashMap<String, Vec<Hunk>> = HashMap::new();
        let (mut deleted, mut added) = (HashSet::new(), HashSet::new());
        let mut current: Option<&str> = None;
        for line in text.split('\n') {
            if let Some(file) = header_of(line) {
                current = Some(file);
                continue;
            }
            let Some(file) = current else {
                continue;
            };
            if line.starts_with("deleted file mode") || line == "+++ /dev/null" {
                deleted.insert(file.to_owned());
                touched.remove(file);
            } else if line.starts_with("new file mode") {
                added.insert(file.to_owned());
                touched.entry(file.to_owned()).or_default();
            } else if line.starts_with("+++ ") {
                if !deleted.contains(file) {
                    touched.entry(file.to_owned()).or_default();
                }
            } else if let Some(hunk) = hunk_of(line).filter(|_| !deleted.contains(file)) {
                touched.entry(file.to_owned()).or_default().push(hunk);
            }
        }
        // A file added whole with no hunk of its own (empty) covers itself.
        for file in &added {
            let hunks = touched.entry(file.clone()).or_default();
            if hunks.is_empty() {
                hunks.push(Hunk { start: 1, end: 1 });
            }
        }
        Self {
            touched,
            deleted: sorted_unique(deleted),
            added: sorted_unique(added),
            ..Self::default()
        }
    }

    /// The files git does not track, as added whole.
    #[must_use]
    pub fn with_untracked(mut self, files: impl IntoIterator<Item = String>) -> Self {
        for file in files {
            if !self.touched.contains_key(&file) {
                self.touched.insert(file.clone(), vec![Hunk::WHOLE]);
                self.added.push(file);
            }
        }
        self.added = sorted_unique(self.added);
        self
    }

    pub fn touches(&self, file: &str) -> bool {
        self.touched.contains_key(file)
    }

    /// The distance, in lines, from a range to the nearest hunk of a file: zero when they
    /// overlap, `None` for a file with no hunk.
    pub fn distance(&self, file: &str, start: i64, end: i64) -> Option<i64> {
        let hunks = self.touched.get(file)?.iter();
        hunks
            .map(|hunk| (start - hunk.end).max(hunk.start - end).max(0))
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "\
diff --git a/src/a b/c.ts b/src/a b/c.ts
index 1..2 100644
--- a/src/a b/c.ts
+++ b/src/a b/c.ts
@@ -1,2 +1 @@ function x
-diff --git a/no b/no
@@ -9 +7,3 @@
@@ -20,2 +18,0 @@
diff --git a/gone.ts b/gone.ts
deleted file mode 100644
--- a/gone.ts
+++ /dev/null
@@ -1 +0,0 @@
diff --git a/empty.ts b/empty.ts
new file mode 100644
diff --git a/old.ts b/new.ts
similarity index 100%
diff --git a/mode.ts b/mode.ts
old mode 100644
diff --git a/z.ts b/z.ts
@@ -1 +1 @@";

    #[test]
    fn it_reads_each_files_hunks() {
        let diff = Diff::parse(TEXT).with_untracked(["z.ts".to_owned(), "b.ts".to_owned()]);
        let hunk = |start, end| Hunk { start, end };
        // The old path is as short as it can be, so the new one starts at the first ` b/`.
        assert_eq!(
            diff.touched["c.ts b/src/a b/c.ts"],
            [hunk(1, 1), hunk(7, 9), hunk(18, 18)]
        );
        assert_eq!(diff.touched["empty.ts"], [hunk(1, 1)]);
        assert_eq!(diff.touched["z.ts"], [hunk(1, 1)]);
        assert_eq!(diff.touched["b.ts"], [Hunk::WHOLE]);
        assert!(!diff.touches("new.ts") && !diff.touches("mode.ts"));
        assert_eq!(diff.deleted, ["gone.ts"]);
        assert_eq!(diff.added, ["b.ts", "empty.ts"]);

        let from = |start, end| diff.distance("c.ts b/src/a b/c.ts", start, end);
        assert_eq!(from(2, 3), Some(1));
        assert_eq!(from(8, 8), Some(0));
        assert_eq!(from(12, 14), Some(3));
        assert_eq!(diff.distance("gone.ts", 1, 1), None);
    }
}
