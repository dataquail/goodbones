//! The files a policy states a rule over and no pack reads (ADR 7): the rule judged nothing there,
//! and an answer without them would say that it held.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::kernel::paths::dirname;
use crate::modules::policy::domain::evaluate::file::PerFileRules;
use crate::modules::policy::domain::imports::rules_selecting;
use crate::modules::policy::domain::members::member_rules_selecting;
use crate::modules::policy::domain::surface::surface_rules_selecting;

/// What a node states over a file, as far as it decides how the file is taken out of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stated {
    Allowlist,
    Denial,
    Members,
    Surface,
}

/// The files of one folder that one node states a rule over and no pack reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadFolder {
    /// The folder that holds the files; `.` is the policy's root.
    pub folder: String,
    /// The node, by the name its rules go by.
    pub node: String,
    pub rules: Vec<String>,
    /// The pack a scope hands the files to, which reads none of their ending. Absent where no
    /// scope covers them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub files: Vec<String>,
    #[serde(skip)]
    pub stated: Vec<Stated>,
}

/// The rules that nodes state over a file: each with its node, its name and what it is.
fn stated_over<'r>(rules: PerFileRules<'r>, file: &str) -> Vec<(&'r str, &'r str, Stated)> {
    let mut found = Vec::new();
    for (rule, _) in rules_selecting(rules.imports, file) {
        let stated = if rule.to.is_empty() {
            Stated::Allowlist
        } else {
            Stated::Denial
        };
        found.push((rule.node.as_deref(), rule.name.as_str(), stated));
    }
    for rule in member_rules_selecting(rules.members, file) {
        found.push((rule.node.as_deref(), rule.name.as_str(), Stated::Members));
    }
    for rule in surface_rules_selecting(rules.surface, file) {
        found.push((rule.node.as_deref(), rule.name.as_str(), Stated::Surface));
    }
    found
        .into_iter()
        .filter_map(|(node, rule, stated)| Some((node?, rule, stated)))
        .collect()
}

/// Whether some node states a rule that a file no pack reads could be under.
pub fn states_a_rule(rules: PerFileRules<'_>) -> bool {
    rules.imports.iter().any(|one| one.node.is_some())
        || rules.members.iter().any(|one| one.node.is_some())
        || rules.surface.iter().any(|one| one.node.is_some())
}

/// `unread`, each with the pack it is handed to if there is one, less those no node states a rule
/// over. Sorted by folder, and then by node.
pub fn unread_folders_of<'f>(
    rules: PerFileRules<'_>,
    unread: impl Iterator<Item = (&'f str, Option<&'f str>)>,
) -> Vec<UnreadFolder> {
    let mut found: BTreeMap<(String, String, Option<&str>), UnreadFolder> = BTreeMap::new();
    for (file, language) in unread {
        let folder = dirname(file);
        for (node, rule, stated) in stated_over(rules, file) {
            let one = found
                .entry((folder.clone(), node.to_owned(), language))
                .or_insert_with(|| UnreadFolder {
                    folder: folder.clone(),
                    node: node.to_owned(),
                    rules: Vec::new(),
                    language: language.map(ToOwned::to_owned),
                    files: Vec::new(),
                    stated: Vec::new(),
                });
            if !one.rules.iter().any(|known| known == rule) {
                one.rules.push(rule.to_owned());
            }
            if !one.stated.contains(&stated) {
                one.stated.push(stated);
            }
            if one.files.last().is_none_or(|last| last != file) {
                one.files.push(file.to_owned());
            }
        }
    }
    found
        .into_values()
        .map(|mut one| {
            one.files.sort();
            one.files.dedup();
            one
        })
        .collect()
}

fn reason(language: Option<&str>, files: usize) -> String {
    let (them, endings) = if files == 1 {
        ("it", "that ending")
    } else {
        ("them", "those endings")
    };
    match language {
        None => format!("no resolve scope covers {them}"),
        Some(language) => format!(
            "the resolve scope that covers {them} is for {language}, whose pack reads no file of {endings}"
        ),
    }
}

/// Why no pack reads a file, given the pack its scope names.
pub fn why_unread(language: Option<&str>) -> String {
    reason(language, 1)
}

/// The files, the rules over them, and why nobody reads them, in a line.
pub fn unread_line(one: &UnreadFolder) -> String {
    let first = one.files.first().map_or("", String::as_str);
    let count = one.files.len();
    let files = if count == 1 {
        first.to_owned()
    } else {
        format!("{}/ ({count} files, such as {first})", one.folder)
    };
    format!(
        "{files}: under {}, and {}",
        one.rules.join(", "),
        reason(one.language.as_deref(), count)
    )
}

/// What takes the files out of the rules stated over them. It names what works for those rules
/// alone: a `members` entry has no `except`.
pub fn ways_out<'u>(unread: impl IntoIterator<Item = &'u UnreadFolder>) -> String {
    let stated: Vec<Stated> = unread
        .into_iter()
        .flat_map(|one| one.stated.iter().copied())
        .collect();
    let mut out = "Cover them with a `resolve.scopes` entry of their language, or state the rule at the key of the files it is meant for (`\"*.ts\"`) and not at the folder's.".to_owned();
    if stated.contains(&Stated::Allowlist) {
        out.push_str(
            " An allowlist also ends at a key that says `imports: { unrestricted: true }`.",
        );
    }
    let excepted: Vec<&str> = [
        (Stated::Denial, "`imports.deny`"),
        (Stated::Surface, "`surface`"),
    ]
    .into_iter()
    .filter(|(one, _)| stated.contains(one))
    .map(|(_, key)| key)
    .collect();
    if !excepted.is_empty() {
        out.push_str(" An entry of ");
        out.push_str(&excepted.join(" or "));
        out.push_str(" can leave them out with `except`.");
    }
    out
}
