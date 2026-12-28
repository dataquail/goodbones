//! The files a policy states a rule over and no pack reads (ADR 7): the rule judged nothing there,
//! and an answer without them would say that it held.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::kernel::paths::{dirname, extname};
use crate::modules::policy::domain::evaluate::file::PerFileRules;
use crate::modules::policy::domain::imports::{is_prohibition, rules_selecting};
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
    /// What the node states over the files, by how it lets go of them.
    #[serde(skip)]
    pub stated: Stated,
    /// The endings a key beneath the node can take out of its allowlist, and lose nothing: see
    /// [`settle`].
    #[serde(skip)]
    pub exempt: Vec<String>,
    /// The endings that `except` can take out of the entries of `stated`, and lose nothing.
    #[serde(skip)]
    pub excepted: Vec<String>,
}

/// What a node states over files, by how it lets go of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stated {
    pub allowlist: bool,
    /// The entries of `members`, `surface` and `lines`, by their place, each with the ending of the file that
    /// proves it.
    pub entries: BTreeMap<String, String>,
    /// Something else, which neither a key nor the `except` of an entry ends.
    pub other: bool,
}

enum Way {
    Key,
    Except { place: String, proof: String },
    Neither,
}

/// An entry with several patterns proves each of them, and only one file of it is known here.
fn way_of_entry(place: &str, patterns: usize, probe: &str) -> Way {
    if patterns == 1 {
        Way::Except {
            place: place.to_owned(),
            proof: extname(probe),
        }
    } else {
        Way::Neither
    }
}

/// The rules that nodes state over a file and that judge nothing there: each with its node, its name
/// and what ends it there. `lines` needs no pack, and is one only where the file is not judged at all.
fn stated_over<'r>(
    rules: PerFileRules<'r>,
    file: &str,
    is_judged: bool,
) -> Vec<(&'r str, &'r str, Way)> {
    let mut found = Vec::new();
    for (rule, _) in rules_selecting(rules.imports, file) {
        let way = if is_prohibition(rule) {
            Way::Neither
        } else {
            Way::Key
        };
        found.push((rule.node.as_deref(), rule.name.as_str(), way));
    }
    for (rule, _) in member_rules_selecting(rules.members, file) {
        let way = way_of_entry(&rule.place, rule.from.len(), &rule.probe.from);
        found.push((rule.node.as_deref(), rule.name.as_str(), way));
    }
    for (rule, _) in surface_rules_selecting(rules.surface, file) {
        let way = way_of_entry(&rule.place, rule.from.len(), &rule.probe.from);
        found.push((rule.node.as_deref(), rule.name.as_str(), way));
    }
    let lines = rules.structure.lines.iter();
    for rule in lines.filter(|rule| !is_judged && rule.selects(file)) {
        let way = way_of_entry(&rule.place, rule.file.len(), &rule.probe);
        found.push((Some(rule.node.as_str()), rule.name.as_str(), way));
    }
    found
        .into_iter()
        .filter_map(|(node, rule, way)| Some((node?, rule, way)))
        .collect()
}

/// Whether some node states a rule that a file no pack reads could be under.
pub fn states_a_rule(rules: PerFileRules<'_>) -> bool {
    rules.imports.iter().any(|one| one.node.is_some())
        || rules.members.iter().any(|one| one.node.is_some())
        || rules.surface.iter().any(|one| one.node.is_some())
        || !rules.structure.lines.is_empty()
}

/// `unread`, each with the pack it is handed to if there is one, less those no node states a rule
/// over. `is_judged` is true of a file that the rules which need no pack do judge. Sorted by folder,
/// and then by node.
pub fn unread_folders_of<'f>(
    rules: PerFileRules<'_>,
    unread: impl Iterator<Item = (&'f str, Option<&'f str>)>,
    is_judged: impl Fn(&str) -> bool,
) -> Vec<UnreadFolder> {
    let mut found: BTreeMap<(String, String, Option<&str>), UnreadFolder> = BTreeMap::new();
    for (file, language) in unread {
        let folder = dirname(file);
        for (node, rule, way) in stated_over(rules, file, is_judged(file)) {
            let one = found
                .entry((folder.clone(), node.to_owned(), language))
                .or_insert_with(|| UnreadFolder {
                    folder: folder.clone(),
                    node: node.to_owned(),
                    rules: Vec::new(),
                    language: language.map(ToOwned::to_owned),
                    files: Vec::new(),
                    stated: Stated::default(),
                    exempt: Vec::new(),
                    excepted: Vec::new(),
                });
            if !one.rules.iter().any(|known| known == rule) {
                one.rules.push(rule.to_owned());
            }
            match way {
                Way::Key => one.stated.allowlist = true,
                Way::Except { place, proof } => {
                    one.stated.entries.insert(place, proof);
                }
                Way::Neither => one.stated.other = true,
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

/// A node that states a rule, as the manifest writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatingNode {
    /// The keys that lead to it.
    pub written: String,
    pub folder: bool,
}

fn has_a_way(one: &UnreadFolder) -> bool {
    !one.exempt.is_empty() || !one.excepted.is_empty()
}

/// Names the node of each of `unread` as the manifest writes it, and finds the endings that a key
/// beneath it can take out of its allowlist, and `except` out of its entries. The manifest alone
/// decides that, and not the files of one run: `is_read` is true of no such ending, since then no
/// scope's pack reads a file that is taken. A key needs a folder, and an entry a file that proves it
/// still. A file that some other rule keeps unread gets neither: it would settle nothing.
pub fn settle(
    unread: &mut [UnreadFolder],
    nodes: &BTreeMap<String, StatingNode>,
    is_read: impl Fn(&str) -> bool,
) {
    for one in unread.iter_mut() {
        let node = nodes.get(&one.node);
        let endings: BTreeSet<String> = one.files.iter().map(|file| extname(file)).collect();
        let stated = &one.stated;
        let is_settled = !stated.other
            && (!stated.allowlist || node.is_some_and(|node| node.folder))
            // One without an ending is of a folder that no scope covers.
            && stated.entries.values().all(|proof| proof.is_empty() || is_read(proof))
            && !endings.iter().any(|ending| is_read(ending));
        if is_settled {
            let endings: Vec<String> = endings.into_iter().collect();
            if !stated.entries.is_empty() {
                one.excepted.clone_from(&endings);
            }
            if stated.allowlist {
                one.exempt = endings;
            }
        }
        if let Some(node) = node {
            one.node.clone_from(&node.written);
        }
    }
    loop {
        let kept: BTreeSet<String> = unread
            .iter()
            .filter(|one| !has_a_way(one))
            .flat_map(|one| one.files.iter().cloned())
            .collect();
        let mut moved = false;
        for one in unread.iter_mut() {
            if has_a_way(one) && one.files.iter().any(|file| kept.contains(file)) {
                one.exempt.clear();
                one.excepted.clear();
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

/// How many nodes or entries a way out names for one key or one `except`.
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

/// The first few of a list, and how many more there are.
fn a_few(all: &[String]) -> String {
    let named: Vec<&str> = all.iter().map(String::as_str).take(NAMED_NODES).collect();
    let rest = all.len() - named.len();
    let named = named.join(", ");
    if rest == 0 {
        named
    } else {
        format!("{named} and {rest} more")
    }
}

/// The ways to settle it that lose nothing, whatever else is in the tree: a scope, and a key or an
/// `except` where [`settle`] found one. The page has the others, with what each can lose.
pub fn ways_out<'u>(unread: impl IntoIterator<Item = &'u UnreadFolder>) -> String {
    let mut is_handed = false;
    let mut exempt: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut excepted: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for one in unread {
        is_handed |= one.language.is_some();
        if !one.exempt.is_empty() {
            let endings = exempt.entry(one.node.as_str()).or_default();
            endings.extend(one.exempt.iter().map(String::as_str));
        }
        if !one.excepted.is_empty() {
            for place in one.stated.entries.keys() {
                let endings = excepted.entry(place).or_default();
                endings.extend(one.excepted.iter().map(String::as_str));
            }
        }
    }
    let mut by_key: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (node, endings) in exempt {
        let key = key_of_endings(endings.iter().copied());
        by_key.entry(key).or_default().push(format!("`{node}`"));
    }
    let mut by_globs: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (place, endings) in excepted {
        // A leading `**/` takes no file at the root.
        let globs: Vec<String> = endings
            .iter()
            .flat_map(|one| [format!("\"*{one}\""), format!("\"**/*{one}\"")])
            .collect();
        let entries = by_globs.entry(globs.join(", ")).or_default();
        entries.push(format!("`{place}`"));
    }

    let mut out = "Cover them with a `resolve.scopes` entry of their language".to_owned();
    if is_handed {
        out.push_str(", before the scope that covers them now");
    }
    out.push('.');
    let mut lead = " Or, since no scope is for their language,";
    for (key, nodes) in by_key {
        out.push_str(lead);
        out.push_str(" put `\"");
        out.push_str(&key);
        out.push_str("\": { imports: { unrestricted: true } }` beneath ");
        out.push_str(&a_few(&nodes));
        out.push_str(", which `limits.unrestricted` counts.");
        lead = " And";
    }
    for (globs, entries) in by_globs {
        out.push_str(lead);
        out.push_str(" add `");
        out.push_str(&globs);
        out.push_str("` to the `except` of ");
        out.push_str(&a_few(&entries));
        out.push('.');
        lead = " And";
    }
    out.push_str(" Other ways, and what each can lose: ");
    out.push_str(PAGE);
    out
}
