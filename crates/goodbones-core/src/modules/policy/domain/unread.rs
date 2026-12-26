//! The files a policy states a rule over and no pack reads (ADR 7): the rule judged nothing there,
//! and an answer without them would say that it held.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::kernel::paths::{dirname, extname};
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
    /// The endings of the files under the node's rules that a pack does read, sorted.
    #[serde(skip)]
    pub read: Vec<String>,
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
                    read: Vec::new(),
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

/// Gives each of `unread` the endings that a pack reads under the rules of its node, by `read`:
/// the files those rules do judge.
pub fn note_what_is_read<'f>(
    rules: PerFileRules<'_>,
    unread: &mut [UnreadFolder],
    read: impl Iterator<Item = &'f str>,
) {
    if unread.is_empty() {
        return;
    }
    let mut endings: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for file in read {
        for (node, _, _) in stated_over(rules, file) {
            let of_node = endings.entry(node.to_owned()).or_default();
            of_node.insert(extname(file));
        }
    }
    for one in unread {
        if let Some(found) = endings.get(&one.node) {
            one.read = found.iter().cloned().collect();
        }
    }
}

/// The key that takes every file of `endings` beneath a folder, at whatever depth.
pub fn key_of_endings<'e>(endings: impl Iterator<Item = &'e str> + Clone) -> String {
    let beside = endings.clone().map(|one| format!("*{one}"));
    let beneath = endings.map(|one| format!("**/*{one}"));
    beside.chain(beneath).collect::<Vec<_>>().join("|")
}

/// How many nodes a way out names for one key.
const NAMED_NODES: usize = 3;

/// Each key, as it is written, with the nodes it is for.
fn keys_at(nodes: &BTreeMap<&str, BTreeSet<String>>) -> Vec<String> {
    let mut by_key: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for (node, endings) in nodes {
        let key = key_of_endings(endings.iter().map(String::as_str));
        by_key.entry(key).or_default().push(node);
    }
    by_key
        .into_iter()
        .map(|(key, nodes)| {
            let named: Vec<&str> = nodes.iter().copied().take(NAMED_NODES).collect();
            let more = nodes.len() - named.len();
            let more = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            format!("`\"{key}\"` at {}{more}", named.join(", "))
        })
        .collect()
}

fn reason(language: Option<&str>, files: usize) -> String {
    let (them, its) = if files == 1 {
        ("it", "its ending")
    } else {
        ("them", "their endings")
    };
    match language {
        None => format!("no resolve scope covers {them}"),
        Some(language) => format!(
            "the resolve scope that covers {them} is for {language}, and another pack reads {its}"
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
/// alone: a `members` entry has no `except`. None of it lets a file go that the rules do judge.
pub fn ways_out<'u>(unread: impl IntoIterator<Item = &'u UnreadFolder>) -> String {
    let mut stated: Vec<Stated> = Vec::new();
    let mut is_handed = false;
    let mut out_of_allowlists: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    let mut meant_for: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for one in unread {
        stated.extend(&one.stated);
        is_handed |= one.language.is_some();
        if one.stated.contains(&Stated::Allowlist) {
            let endings = out_of_allowlists.entry(one.node.as_str()).or_default();
            endings.extend(one.files.iter().map(|file| extname(file)));
        }
        if !one.read.is_empty() {
            let endings = meant_for.entry(one.node.as_str()).or_default();
            endings.extend(one.read.iter().cloned());
        }
    }

    let mut out = "Cover them with a `resolve.scopes` entry of their language".to_owned();
    if is_handed {
        out.push_str(", before the scope that covers them now");
    }
    out.push('.');
    if !out_of_allowlists.is_empty() {
        out.push_str(
            " Or take them out of an allowlist with a key beneath the node that says `imports: { unrestricted: true }`: ",
        );
        out.push_str(&keys_at(&out_of_allowlists).join("; "));
        out.push('.');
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
    out.push_str(" Or state the rule at a key of the files it is meant for");
    if !meant_for.is_empty() {
        out.push_str(", ");
        out.push_str(&keys_at(&meant_for).join("; "));
    }
    out.push_str(
        ", and at each key beside that one too: it does not reach the files those keys take.",
    );
    out
}
