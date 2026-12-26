//! The files a policy states a rule over and no pack reads (ADR 7): the rule judged nothing there,
//! and an answer without them would say that it held.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::kernel::paths::{dirname, extname};
use crate::modules::policy::domain::evaluate::file::PerFileRules;
use crate::modules::policy::domain::imports::rules_selecting;
use crate::modules::policy::domain::members::member_rules_selecting;
use crate::modules::policy::domain::surface::surface_rules_selecting;

/// The files of one folder that one node states a rule over and no pack reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadFolder {
    /// The folder that holds the files; `.` is the policy's root.
    pub folder: String,
    /// The node, by the keys that lead to it as the manifest writes them.
    pub node: String,
    pub rules: Vec<String>,
    /// The pack a scope hands the files to, which reads none of their ending. Absent where no
    /// scope covers them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub files: Vec<String>,
    /// Whether an allowlist is all that the node states over the files.
    #[serde(skip)]
    pub allowlist_alone: bool,
    /// The endings a key beneath the node can take out of its allowlist, and lose nothing: see
    /// [`settle`].
    #[serde(skip)]
    pub exempt: Vec<String>,
}

/// The rules that nodes state over a file: each with its node, its name and whether it is an
/// allowlist.
fn stated_over<'r>(rules: PerFileRules<'r>, file: &str) -> Vec<(&'r str, &'r str, bool)> {
    let mut found = Vec::new();
    for (rule, _) in rules_selecting(rules.imports, file) {
        found.push((rule.node.as_deref(), rule.name.as_str(), rule.to.is_empty()));
    }
    for (rule, _) in member_rules_selecting(rules.members, file) {
        found.push((rule.node.as_deref(), rule.name.as_str(), false));
    }
    for (rule, _) in surface_rules_selecting(rules.surface, file) {
        found.push((rule.node.as_deref(), rule.name.as_str(), false));
    }
    found
        .into_iter()
        .filter_map(|(node, rule, is_allowlist)| Some((node?, rule, is_allowlist)))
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
        for (node, rule, is_allowlist) in stated_over(rules, file) {
            let one = found
                .entry((folder.clone(), node.to_owned(), language))
                .or_insert_with(|| UnreadFolder {
                    folder: folder.clone(),
                    node: node.to_owned(),
                    rules: Vec::new(),
                    language: language.map(ToOwned::to_owned),
                    files: Vec::new(),
                    allowlist_alone: true,
                    exempt: Vec::new(),
                });
            if !one.rules.iter().any(|known| known == rule) {
                one.rules.push(rule.to_owned());
            }
            one.allowlist_alone &= is_allowlist;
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

/// A node that states a rule, as the manifest writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatingNode {
    /// The keys that lead to it.
    pub written: String,
    pub folder: bool,
}

/// Names the node of each of `unread` as the manifest writes it, and finds the endings that a key
/// beneath it can take out of its allowlist. The manifest alone decides that, and not the files of
/// one run: the node is a folder's, and `is_read` is true of no such ending, since then no scope's
/// pack reads a file the key could take. A file that some other rule keeps unread gets no key: it
/// would settle nothing.
pub fn settle(
    unread: &mut [UnreadFolder],
    nodes: &BTreeMap<String, StatingNode>,
    is_read: impl Fn(&str) -> bool,
) {
    for one in unread.iter_mut() {
        let node = nodes.get(&one.node);
        let endings: BTreeSet<String> = one.files.iter().map(|file| extname(file)).collect();
        if one.allowlist_alone
            && node.is_some_and(|node| node.folder)
            && !endings.iter().any(|ending| is_read(ending))
        {
            one.exempt = endings.into_iter().collect();
        }
        if let Some(node) = node {
            one.node.clone_from(&node.written);
        }
    }
    loop {
        let kept: BTreeSet<String> = unread
            .iter()
            .filter(|one| one.exempt.is_empty())
            .flat_map(|one| one.files.iter().cloned())
            .collect();
        let mut moved = false;
        for one in unread.iter_mut() {
            if !one.exempt.is_empty() && one.files.iter().any(|file| kept.contains(file)) {
                one.exempt.clear();
                moved = true;
            }
        }
        if !moved {
            return;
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

const PAGE: &str =
    "https://dataquail.github.io/goodbones/architecture-rules/enforcement/cli/#files-no-pack-reads";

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

/// The ways to settle it that lose nothing, whatever else is in the tree: a scope, and a key where
/// [`settle`] found one. The page has the others, with what each can lose.
pub fn ways_out<'u>(unread: impl IntoIterator<Item = &'u UnreadFolder>) -> String {
    let mut is_handed = false;
    let mut exempt: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for one in unread {
        is_handed |= one.language.is_some();
        if !one.exempt.is_empty() {
            let endings = exempt.entry(one.node.as_str()).or_default();
            endings.extend(one.exempt.iter().map(String::as_str));
        }
    }
    let mut by_key: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (node, endings) in exempt {
        let key = key_of_endings(endings.iter().copied());
        by_key.entry(key).or_default().push(format!("`{node}`"));
    }

    let mut out = "Cover them with a `resolve.scopes` entry of their language".to_owned();
    if is_handed {
        out.push_str(", before the scope that covers them now");
    }
    out.push('.');
    for (key, nodes) in by_key {
        let named: Vec<&str> = nodes.iter().map(String::as_str).take(NAMED_NODES).collect();
        out.push_str(" Or, since no scope is for their language, put `\"");
        out.push_str(&key);
        out.push_str("\": { imports: { unrestricted: true } }` beneath ");
        out.push_str(&named.join(", "));
        if nodes.len() > named.len() {
            out.push_str(" and ");
            out.push_str(&(nodes.len() - named.len()).to_string());
            out.push_str(" more");
        }
        out.push_str(", which `limits.unrestricted` counts.");
    }
    out.push_str(" Other ways, and what each can lose: ");
    out.push_str(PAGE);
    out
}
