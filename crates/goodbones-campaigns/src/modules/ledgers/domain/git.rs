//! What the family reads of git (`domain/git/*.value-object.ts`): a commit, and a diff — the
//! files it touches, and where in each. The diff is read with `-U0`, so a hunk is exactly the
//! lines that changed and "nearest your change" means something.

use std::collections::{HashMap, HashSet};

use goodbones_core::kernel::js_text::decode_text;
use thiserror::Error;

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
    /// Repo-relative paths with the hunks in each: none in a file that only has another name. A
    /// deleted file is not here.
    pub touched: HashMap<String, Vec<Hunk>>,
    /// Sorted, as `added` is. The old name of a renamed file is here.
    pub deleted: Vec<String>,
    pub added: Vec<String>,
}

/// The quoted path the text starts with, and what follows it. `None` where it starts with none.
/// Bytes that are not UTF-8 are replaced, as they are in the names a walk gives, so that such a
/// file is known by one name.
fn quoted_path_at(text: &str) -> Option<(String, &str)> {
    let mut bytes = Vec::new();
    let mut rest = text.strip_prefix('"')?.chars();
    loop {
        let byte = match rest.next()? {
            '"' => return Some((decode_text(&bytes), rest.as_str())),
            '\\' => match rest.next()? {
                'a' => 7,
                'b' => 8,
                't' => b'\t',
                'n' => b'\n',
                'v' => 11,
                'f' => 12,
                'r' => b'\r',
                '"' => b'"',
                '\\' => b'\\',
                first => {
                    let mut value = first.to_digit(8)?;
                    for _ in 0..2 {
                        value = value * 8 + rest.next()?.to_digit(8)?;
                    }
                    u8::try_from(value).ok()?
                }
            },
            plain => {
                bytes.extend_from_slice(plain.encode_utf8(&mut [0; 4]).as_bytes());
                continue;
            }
        };
        bytes.push(byte);
    }
}

/// A path as git prints it, which is all of the text. One with a quote, a backslash or a control
/// character in it, and under `core.quotePath` one that is not ASCII, comes as a C string:
/// `"src/\303\251.ts"`. `None` where the text is neither kind.
pub fn path_of(text: &str) -> Option<String> {
    if text.starts_with('"') {
        return quoted_path_at(text)
            .filter(|(_, rest)| rest.is_empty())
            .map(|(path, _)| path);
    }
    (!text.is_empty()).then(|| text.to_owned())
}

/// A line of what git printed that this does not know how to read. Passed over, it would be a
/// change nobody is told of.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("cannot read this line of what git printed: {0}")]
pub struct Unreadable(pub String);

const HEADER: &str = "diff --git ";

/// The path in `a/<old> b/<new>`, either of them quoted. Two bare paths have nothing between them
/// but ` b/`, which a path may hold too, so they are read only where they are the same; a rename
/// or a copy names its own below.
fn header_path_of(sides: &str) -> Option<String> {
    let in_new = |side: &str| {
        let path = path_of(side)?;
        let path = path.strip_prefix("b/")?;
        (!path.is_empty()).then(|| path.to_owned())
    };
    if sides.starts_with('"') {
        let (old, rest) = quoted_path_at(sides)?;
        return in_new(rest.strip_prefix(' ').filter(|_| old.starts_with("a/"))?);
    }
    let bare = sides.strip_prefix("a/")?;
    // A bare path holds no quote, so the first one opens the new path.
    if let Some((_, quoted)) = bare.split_once(" \"") {
        return in_new(&format!("\"{quoted}"));
    }
    // `<path> b/<path>`
    let (path, rest) = bare.split_at_checked(bare.len().checked_sub(3)? / 2)?;
    (!path.is_empty() && rest.strip_prefix(" b/") == Some(path)).then(|| path.to_owned())
}

/// What git may say of a file between its header and the name it now has.
fn is_before_name(line: &str) -> bool {
    ["old mode ", "new mode ", "similarity index ", "copy from "]
        .iter()
        .any(|one| line.starts_with(one))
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
    /// Every line of a file's content starts with `+`, `-` or a backslash, so one that starts
    /// otherwise is git's own: a header this cannot read is an error, and never no change. A file
    /// that changes type, as a link replaced by a file does, has two entries: deleted as the one
    /// and added as the other. It is there before and after, so it is touched, and neither of
    /// those.
    pub fn parse(text: &str) -> Result<Self, Unreadable> {
        let unreadable = |line: &str| Unreadable(line.to_owned());
        let mut touched: HashMap<String, Vec<Hunk>> = HashMap::new();
        let (mut deleted, mut added) = (HashSet::new(), HashSet::new());
        // The file's header, and its path once that is known.
        let mut header: Option<&str> = None;
        let mut current: Option<String> = None;
        let (mut in_hunks, mut deleting) = (false, false);
        // Only on `\n`: a line of content may hold any other line break.
        for line in text.split('\n') {
            if let Some(sides) = line.strip_prefix(HEADER) {
                if let (Some(before), None) = (header, &current) {
                    return Err(unreadable(before));
                }
                (header, current) = (Some(line), header_path_of(sides));
                (in_hunks, deleting) = (false, false);
                continue;
            }
            let Some(of) = header else {
                if line.is_empty() || line.starts_with("* Unmerged path ") {
                    continue;
                }
                return Err(unreadable(line));
            };
            if let Some(name) = line.strip_prefix("rename from ") {
                deleted.insert(path_of(name).ok_or_else(|| unreadable(line))?);
                continue;
            }
            let named = line
                .strip_prefix("rename to ")
                .or_else(|| line.strip_prefix("copy to "));
            if let Some(name) = named {
                let name = path_of(name).ok_or_else(|| unreadable(line))?;
                touched.entry(name.clone()).or_default();
                current = Some(name);
                continue;
            }
            let Some(file) = current.as_deref() else {
                if is_before_name(line) {
                    continue;
                }
                return Err(unreadable(of));
            };
            if let Some(hunk) = hunk_of(line) {
                in_hunks = true;
                if !deleting {
                    touched.entry(file.to_owned()).or_default().push(hunk);
                }
            } else if in_hunks {
                // An added line may be `++ /dev/null`.
            } else if line.starts_with("deleted file mode") || line == "+++ /dev/null" {
                deleted.insert(file.to_owned());
                deleting = true;
            } else if deleting {
                // Nothing more is asked of it.
            } else if line.starts_with("new file mode") {
                added.insert(file.to_owned());
                touched.entry(file.to_owned()).or_default();
            } else if line.starts_with("Binary files ") {
                // Binary, or marked `-diff`: git says that it changed, and not where.
                touched.insert(file.to_owned(), vec![Hunk::WHOLE]);
            } else if line.starts_with("+++ ") {
                touched.entry(file.to_owned()).or_default();
            }
        }
        if let (Some(before), None) = (header, &current) {
            return Err(unreadable(before));
        }
        // A file added whole with no hunk of its own (empty) covers itself.
        for file in &added {
            let hunks = touched.entry(file.clone()).or_default();
            if hunks.is_empty() {
                hunks.push(Hunk { start: 1, end: 1 });
            }
        }
        let retyped: Vec<String> = added.intersection(&deleted).cloned().collect();
        for file in &retyped {
            added.remove(file);
            deleted.remove(file);
        }
        // A name that one rename leaves and another takes is there before and after.
        deleted.retain(|file| !touched.contains_key(file));
        Ok(Self {
            touched,
            deleted: sorted_unique(deleted),
            added: sorted_unique(added),
            ..Self::default()
        })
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
+++ /dev/null
+\r@@ -1 +1 @@\u{2028}diff --git x y\u{c}rename to z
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
rename from old.ts
rename to new.ts
diff --git a/x b/y b/y b/x
similarity index 90%
rename from x b/y
rename to y b/x
--- a/x b/y
+++ b/y b/x
@@ -1 +1 @@
diff --git a/mode.ts b/mode.ts
old mode 100644
new mode 100755
diff --git a/logo.png b/logo.png
index 1..2 100644
Binary files a/logo.png and b/logo.png differ
diff --git a/gone.png b/gone.png
deleted file mode 100644
Binary files a/gone.png and /dev/null differ
diff --git \"a/\\303\\251\\t\\\"\\\\.ts\" \"b/\\303\\251\\t\\\"\\\\.ts\"
@@ -1 +2 @@
diff --git a/plain.ts \"b/q\\\"q.ts\"
similarity index 90%
rename from plain.ts
rename to \"q\\\"q.ts\"
@@ -1 +3 @@
diff --git \"a/p\\\"p.ts\" b/plain2.ts
@@ -1 +4 @@
diff --git a/z.ts b/z.ts
@@ -1 +1 @@";

    #[test]
    fn it_reads_each_files_hunks() {
        let diff = Diff::parse(TEXT)
            .unwrap()
            .with_untracked(["z.ts".to_owned(), "b.ts".to_owned()]);
        let hunk = |start, end| Hunk { start, end };
        assert_eq!(
            diff.touched["src/a b/c.ts"],
            [hunk(1, 1), hunk(7, 9), hunk(18, 18)]
        );
        assert_eq!(diff.touched["empty.ts"], [hunk(1, 1)]);
        assert_eq!(diff.touched["y b/x"], [hunk(1, 1)]);
        assert_eq!(diff.touched["logo.png"], [Hunk::WHOLE]);
        assert_eq!(diff.touched["\u{e9}\t\"\\.ts"], [hunk(2, 2)]);
        assert_eq!(diff.touched["q\"q.ts"], [hunk(3, 3)]);
        assert_eq!(diff.touched["plain2.ts"], [hunk(4, 4)]);
        assert_eq!(diff.touched["z.ts"], [hunk(1, 1)]);
        assert_eq!(diff.touched["b.ts"], [Hunk::WHOLE]);
        assert_eq!(diff.touched["new.ts"], []);
        assert_eq!(diff.distance("new.ts", 1, 1), None);
        assert!(!diff.touches("mode.ts"));
        assert_eq!(diff.touched.len(), 10);
        assert_eq!(
            diff.deleted,
            ["gone.png", "gone.ts", "old.ts", "plain.ts", "x b/y"]
        );
        assert_eq!(diff.added, ["b.ts", "empty.ts"]);

        let from = |start, end| diff.distance("src/a b/c.ts", start, end);
        assert_eq!(from(2, 3), Some(1));
        assert_eq!(from(8, 8), Some(0));
        assert_eq!(from(12, 14), Some(3));
        assert_eq!(diff.distance("gone.ts", 1, 1), None);
    }

    #[test]
    fn a_name_that_one_rename_leaves_and_another_takes_is_not_deleted() {
        let moved = |from: &str, to: &str| {
            format!(
                "diff --git a/{from} b/{to}\nsimilarity index 100%\nrename from {from}\nrename to {to}\n"
            )
        };
        let diff = Diff::parse(&(moved("a.ts", "b.ts") + &moved("b.ts", "c.ts"))).unwrap();
        assert_eq!(diff.deleted, ["a.ts"]);
        assert!(diff.touches("b.ts") && diff.touches("c.ts") && diff.added.is_empty());
    }

    #[test]
    fn a_file_that_changes_type_is_touched_and_neither_deleted_nor_added() {
        let deleted = "diff --git a/l.ts b/l.ts\ndeleted file mode 120000\n--- a/l.ts\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n";
        let added = "diff --git a/l.ts b/l.ts\nnew file mode 100644\n--- /dev/null\n+++ b/l.ts\n@@ -0,0 +1,3 @@\n+x\n";
        for text in [format!("{deleted}{added}"), format!("{added}{deleted}")] {
            let diff = Diff::parse(&text).unwrap();
            assert_eq!(diff.touched["l.ts"], [Hunk { start: 1, end: 3 }]);
            assert!(diff.deleted.is_empty() && diff.added.is_empty());
        }
    }

    #[test]
    fn what_it_cannot_read_is_an_error_that_names_the_line() {
        for (text, line) in [
            (
                "diff --git c/a.ts w/a.ts\n@@ -1 +1 @@",
                "diff --git c/a.ts w/a.ts",
            ),
            ("diff --git a.ts a.ts\nindex 1..2\n", "diff --git a.ts a.ts"),
            (
                "diff --git a/x b/y\nsimilarity index 100%\n",
                "diff --git a/x b/y",
            ),
            (
                "diff --git c/a w/a\ndiff --git a/b b/b\n",
                "diff --git c/a w/a",
            ),
            (
                "diff --git \"a/\\8.ts\" \"b/\\8.ts\"\nnew file mode 100644\n",
                "diff --git \"a/\\8.ts\" \"b/\\8.ts\"",
            ),
            (
                "diff --git a/x \"b/y\\\"\"\nrename to \"y\n",
                "rename to \"y",
            ),
            (
                "\u{1b}[1mdiff --git a/x b/x\n",
                "\u{1b}[1mdiff --git a/x b/x",
            ),
        ] {
            let refused = Diff::parse(text).unwrap_err();
            assert_eq!(refused, Unreadable(line.to_owned()));
            let said = format!("cannot read this line of what git printed: {line}");
            assert_eq!(refused.to_string(), said);
        }
        for nothing in ["", "\n", "* Unmerged path a.ts\n"] {
            assert!(Diff::parse(nothing).unwrap().touched.is_empty());
        }
    }

    #[test]
    fn a_path_is_read_as_git_quotes_it() {
        for (text, path) in [
            ("a b.ts ", Some("a b.ts ")),
            (
                r#""\a\b\t\n\v\f\r\"\\\001""#,
                Some("\u{7}\u{8}\t\n\u{b}\u{c}\r\"\\\u{1}"),
            ),
            (r#""\342\200\250\357\273\277""#, Some("\u{2028}\u{feff}")),
            (r#""\351""#, Some("\u{fffd}")),
            (
                r#""\360\237\222x\303\251\355\240\200\377""#,
                Some("\u{fffd}x\u{e9}\u{fffd}\u{fffd}\u{fffd}\u{fffd}"),
            ),
            (r#""\777""#, None),
            (r#""\8""#, None),
            (r#""open"#, None),
            (r#""a"b"#, None),
            ("", None),
        ] {
            assert_eq!(path_of(text).as_deref(), path, "{text}");
        }
    }
}
