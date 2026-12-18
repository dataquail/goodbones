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
}

impl ViolationKind {
    /// The word a fingerprint and `--json` write.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Import => "import",
            Self::Export => "export",
            Self::Structure => "structure",
            Self::Member => "member",
            Self::Surface => "surface",
            Self::Graph => "graph",
            Self::Campaign => "campaign",
        }
    }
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

impl Violation {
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
    /// is none), as `formatMessage` writes it.
    pub fn formatted_message(&self) -> String {
        format!(
            "[{}] {}",
            self.rule_name,
            self.message
                .replace("{name}", self.subject.as_deref().unwrap_or(""))
        )
    }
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
    fn serialises_as_the_typescript_violation() {
        assert_eq!(
            serde_json::to_string(&violation(None)).unwrap(),
            r#"{"kind":"member","ruleName":"ports/members","message":"`{name}` is not camelCase, and neither is {name}.","file":"packages/core/src/ports/a.ts","subject":null}"#
        );
    }
}
