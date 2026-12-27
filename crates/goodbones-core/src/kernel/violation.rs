//! A broken rule, and the line-independent fingerprint a baseline keys it by.

use serde::{Deserialize, Serialize};

/// Which family reported a violation. `campaign` is the one kind whose entries live in a ledger
/// rather than the baseline: a hit is debt a campaign is paying down, not a rule being broken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViolationKind {
    Import,
    Export,
    Structure,
    Member,
    Surface,
    Graph,
    Campaign,
    /// What a `Cargo.toml` says (`goodbones-cargo`), a family only this engine carries (ADR 3).
    Cargo,
}

/// The word each kind is written as, once: the match over the kinds and the list of their words
/// are made of the same lines, so a kind left out of the list does not compile.
macro_rules! words {
    ($($kind:ident => $word:literal),+ $(,)?) => {
        impl ViolationKind {
            /// Every kind's word, which is what the published schema of a report admits.
            pub const WORDS: &'static [&'static str] = &[$($word),+];

            /// The word a fingerprint and `--json` write.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$kind => $word),+
                }
            }
        }
    };
}

words! {
    Import => "import",
    Export => "export",
    Structure => "structure",
    Member => "member",
    Surface => "surface",
    Graph => "graph",
    Campaign => "campaign",
    Cargo => "cargo",
}

/// One broken rule, in one file. Serialised as the TypeScript engine's `Violation`, with
/// `subject: null` written out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Violation {
    pub kind: ViolationKind,
    pub rule_name: String,
    pub message: String,
    /// Repo-relative, forward slashes.
    pub file: String,
    /// The other end of the violated relationship: the resolved import target, the restricted
    /// symbol, the missing sibling, the disallowed member. `None` when the file alone is the
    /// violation.
    pub subject: Option<String>,
}

/// The subject of a finding on a required file that is there without its `content`: who asks, and by
/// which rule. A missing file has the path alone, so the two never share a fingerprint, and a
/// ledger, which writes no rule, tells one text from another.
pub fn asked_by(asker: &str, rule_name: &str) -> String {
    format!("{asker}, by {rule_name}")
}

impl Violation {
    /// The file that asks, of a finding whose subject [`asked_by`] made.
    pub fn asker(&self) -> Option<&str> {
        let subject = self.subject.as_deref()?;
        let asker = subject.strip_suffix(self.rule_name.as_str())?;
        asker
            .strip_suffix(", by ")
            .filter(|_| self.kind == ViolationKind::Structure)
    }

    /// `kind|ruleName|file|subject`, the subject empty when there is none. Deliberately free of
    /// line and column, so an entry survives ordinary edits to the file it names. Byte-identical
    /// to the TypeScript engine's `fingerprintOf`, so a baseline written by either is read by the
    /// other.
    pub fn fingerprint(&self) -> String {
        fingerprint_of(
            self.kind,
            &self.rule_name,
            &self.file,
            self.subject.as_deref(),
        )
    }

    /// `[rule] message`, every `{name}` in the message replaced by the subject (empty when there
    /// is none), as `formatMessage` writes it. That is `String.prototype.replaceAll` with the
    /// subject as a replacement string, so a `$` pattern in the subject is expanded as JavaScript
    /// expands it: a Svelte `$$props` prints as `$props`.
    pub fn formatted_message(&self) -> String {
        format!(
            "[{}] {}",
            self.rule_name,
            replace_all_js(
                &self.message,
                "{name}",
                self.subject.as_deref().unwrap_or("")
            )
        )
    }
}

/// `haystack.replaceAll(search, replacement)` for a non-empty string `search`: each match is
/// replaced by `replacement` with its `$` patterns expanded (`GetSubstitution` with no captures).
/// `$$` is `$`, `$&` the match, `` $` `` what precedes it, `$'` what follows it; anything else,
/// `$1` and `$<name>` included, stays as written.
fn replace_all_js(haystack: &str, search: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(haystack.len());
    let mut copied = 0;
    for (position, matched) in haystack.match_indices(search) {
        out.push_str(haystack.get(copied..position).unwrap_or(""));
        let before = haystack.get(..position).unwrap_or("");
        let after = haystack.get(position + matched.len()..).unwrap_or("");
        let mut chars = replacement.chars().peekable();
        while let Some(one) = chars.next() {
            if one != '$' {
                out.push(one);
                continue;
            }
            match chars.peek() {
                Some('$') => out.push('$'),
                Some('&') => out.push_str(matched),
                Some('`') => out.push_str(before),
                Some('\'') => out.push_str(after),
                _ => {
                    out.push('$');
                    continue;
                }
            }
            chars.next();
        }
        copied = position + matched.len();
    }
    out.push_str(haystack.get(copied..).unwrap_or(""));
    out
}

/// The fingerprint of a violation's parts, for a host that holds them apart.
pub fn fingerprint_of(
    kind: ViolationKind,
    rule_name: &str,
    file: &str,
    subject: Option<&str>,
) -> String {
    [kind.as_str(), rule_name, file, subject.unwrap_or("")].join("|")
}

#[cfg(test)]
mod tests {
    use super::{Violation, ViolationKind};

    fn violation(subject: Option<&str>) -> Violation {
        Violation {
            kind: ViolationKind::Member,
            rule_name: "ports/members".to_owned(),
            message: "`{name}` is not camelCase, and neither is {name}.".to_owned(),
            file: "packages/core/src/ports/a.ts".to_owned(),
            subject: subject.map(ToOwned::to_owned),
        }
    }

    #[test]
    fn a_kind_is_printed_as_its_word() {
        for word in ViolationKind::WORDS {
            let kind: ViolationKind = serde_json::from_value(serde_json::json!(word)).unwrap();
            assert_eq!(kind.as_str(), *word);
            assert_eq!(serde_json::to_value(kind).unwrap(), serde_json::json!(word));
        }
    }

    #[test]
    fn fingerprints_kind_rule_file_and_subject() {
        assert_eq!(
            violation(Some("Read_File")).fingerprint(),
            "member|ports/members|packages/core/src/ports/a.ts|Read_File"
        );
        assert_eq!(
            violation(None).fingerprint(),
            "member|ports/members|packages/core/src/ports/a.ts|"
        );
    }

    #[test]
    fn fingerprints_keep_pipes_in_their_parts_as_written() {
        let mut one = violation(Some("a|b"));
        one.rule_name = "x|y".to_owned();
        assert_eq!(
            one.fingerprint(),
            "member|x|y|packages/core/src/ports/a.ts|a|b"
        );
    }

    #[test]
    fn formats_every_name_with_the_subject() {
        assert_eq!(
            violation(Some("Read_File")).formatted_message(),
            "[ports/members] `Read_File` is not camelCase, and neither is Read_File."
        );
        assert_eq!(
            violation(None).formatted_message(),
            "[ports/members] `` is not camelCase, and neither is ."
        );
    }

    #[test]
    fn expands_replacement_patterns_in_the_subject_as_javascript_does() {
        // Each expected line is what `"a {name} b {name} c".replaceAll("{name}", subject)` gives.
        for (subject, expected) in [
            ("x#$$props", "a x#$props b x#$props c"),
            ("$&!", "a {name}! b {name}! c"),
            ("[$`]", "a [a ] b [a {name} b ] c"),
            ("[$']", "a [ b {name} c] b [ c] c"),
            ("$1$<n>$", "a $1$<n>$ b $1$<n>$ c"),
            ("$", "a $ b $ c"),
        ] {
            let mut one = violation(Some(subject));
            one.message = "a {name} b {name} c".to_owned();
            assert_eq!(
                one.formatted_message(),
                format!("[ports/members] {expected}")
            );
        }
    }

    #[test]
    fn serialises_as_the_typescript_violation() {
        assert_eq!(
            serde_json::to_string(&violation(None)).unwrap(),
            r#"{"kind":"member","ruleName":"ports/members","message":"`{name}` is not camelCase, and neither is {name}.","file":"packages/core/src/ports/a.ts","subject":null}"#
        );
    }
}
