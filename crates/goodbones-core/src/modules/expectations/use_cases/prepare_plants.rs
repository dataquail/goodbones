//! The expectations that plant, made ready for the passes over them: the files each leaves, and a
//! refusal of one that names what is not there.

use std::collections::BTreeSet;

use indexmap::IndexMap;

use crate::kernel::errors::{ConfigInvalid, LoadError};
use crate::kernel::manifest_path::Segment;
use crate::modules::expectations::domain::expectations::Expectations;
use crate::modules::expectations::domain::planting::{PlantedFiles, plant_files};
use crate::modules::expectations::domain::plants::{Operation, Over, PlantExpectation, PlantedIn};
use crate::modules::manifest::domain::lower::expand_aliases;
use crate::ports::FileSystem;

/// What an entry may name.
pub struct Nameable<'p> {
    /// Every rule that reports into a pass, by the name its violations have.
    pub rules: &'p BTreeSet<String>,
    /// The ids of the campaigns.
    pub campaigns: &'p BTreeSet<String>,
    pub aliases: Option<&'p IndexMap<String, String>>,
}

/// One entry, with the files its operations leave.
#[derive(Debug, Clone)]
pub struct PreparedPlant {
    pub file: String,
    pub line: Option<usize>,
    pub place: PlantedIn,
    pub expectation: PlantExpectation,
    pub files: PlantedFiles,
}

/// The tree an entry is over, or why there is none.
pub type TreeOf<'t> = &'t dyn Fn(&Over) -> Result<Box<dyn FileSystem>, String>;

fn misnamed(nameable: &Nameable<'_>, rule: &str) -> Option<String> {
    if nameable.rules.contains(rule) {
        return None;
    }
    let campaign = rule.split('/').next().unwrap_or_default();
    Some(if nameable.campaigns.contains(campaign) {
        format!(
            "{campaign} is a campaign, which compares a tree with a ledger and not with a rule, so nothing planted can test it. The probes of its objectives do"
        )
    } else {
        format!(
            "the policy has no rule named {rule}. A rule is named as `check --json` prints it, `ruleName`"
        )
    })
}

fn aliased(nameable: &Nameable<'_>, path: &str) -> Option<String> {
    let expanded = expand_aliases(path, nameable.aliases?);
    (expanded != path).then(|| {
        format!(
            "{path} starts with an alias of the manifest, which does not apply here. Write {expanded}"
        )
    })
}

fn issues_of(
    nameable: &Nameable<'_>,
    one: &PlantExpectation,
    place: &PlantedIn,
) -> Vec<(Vec<Segment>, String)> {
    let mut out = Vec::new();
    for (key, rules) in [("refused", &one.refused), ("allowed", &one.allowed)] {
        for (index, rule) in rules.iter().enumerate() {
            let at = vec![Segment::from(key), Segment::from(index)];
            out.extend(misnamed(nameable, rule).map(|detail| (at, detail)));
        }
    }
    for (index, (word, path)) in one.plant.iter().map(Operation::target).enumerate() {
        let at = vec!["plant".into(), index.into(), word.into()];
        out.extend(aliased(nameable, path).map(|detail| (at, detail)));
    }
    if let Over::Folder(folder) = &place.over {
        out.extend(aliased(nameable, folder).map(|detail| (vec!["over".into()], detail)));
    }
    out
}

/// Every entry of `plants`, or a refusal of a file that asks what no pass could answer.
pub fn prepare_plants_use_case(
    stated: &[Expectations],
    nameable: &Nameable<'_>,
    tree_of: TreeOf<'_>,
) -> Result<Vec<PreparedPlant>, LoadError> {
    let mut out = Vec::new();
    for file in stated {
        let mut refusals = Vec::new();
        for (index, one) in file.plants.iter().enumerate() {
            let mut refuse = |below: Vec<Segment>, detail: &str| {
                let mut at = vec![Segment::from("plants"), Segment::from(index)];
                at.extend(below);
                refusals.push(file.describe(&at, detail));
            };
            let place = file.place_of(one);
            let issues = issues_of(nameable, one, &place);
            let is_sound = issues.is_empty();
            for (at, detail) in issues {
                refuse(at, &detail);
            }
            let tree = match tree_of(&place.over) {
                Ok(tree) => tree,
                Err(detail) => {
                    refuse(Vec::new(), &detail);
                    continue;
                }
            };
            match plant_files(tree.as_ref(), &one.plant) {
                Ok(files) if is_sound => out.push(PreparedPlant {
                    file: file.path.clone(),
                    line: file.line_of("plants", index),
                    place,
                    expectation: one.clone(),
                    files,
                }),
                Ok(_) => {}
                Err((below, detail)) => {
                    let mut at = vec![Segment::from("plant")];
                    at.extend(below);
                    refuse(at, &detail);
                }
            }
        }
        if !refusals.is_empty() {
            return Err(LoadError::Config(ConfigInvalid {
                config_path: file.path.clone(),
                detail: format!(
                    "these expectations cannot be planted:\n{}",
                    refusals.join("\n")
                ),
            }));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::expectations::use_cases::read_expectations::read_expectations_use_case;
    use crate::testing::FileSystemFake;

    fn prepared(text: &str) -> Result<Vec<PreparedPlant>, String> {
        let none = Vec::<String>::new();
        let fs = FileSystemFake::new(none, &[("/r/t.yaml", text)]);
        let stated = read_expectations_use_case(&fs, "/r/t.yaml").map_err(|one| one.to_string())?;
        let named = |all: &[&str]| all.iter().map(|one| (*one).to_owned()).collect();
        let nameable = Nameable {
            rules: &named(&["r"]),
            campaigns: &named(&["errors"]),
            aliases: Some(&IndexMap::from([("@a".to_owned(), "src/a".to_owned())])),
        };
        let tree_of = |over: &Over| -> Result<Box<dyn FileSystem>, String> {
            match over {
                Over::Folder(folder) if folder == "gone" => Err("no such folder".to_owned()),
                Over::Folder(_) => {
                    let none = Vec::<String>::new();
                    Ok(Box::new(FileSystemFake::new(none, &[("a.ts", "a")])))
                }
                Over::Nothing => Ok(Box::new(FileSystemFake::new(Vec::<String>::new(), &[]))),
            }
        };
        prepare_plants_use_case(&[stated], &nameable, &tree_of).map_err(|one| one.to_string())
    }

    #[test]
    fn an_entry_is_ready_with_the_files_it_leaves() {
        let text =
            "plants:\n  - name: n\n    plant: [{ append: a.ts, text: b }]\n    refused: [r]\n";
        let one = &prepared(text).unwrap()[0];
        assert_eq!(one.line, Some(2));
        assert_eq!(one.files.get("a.ts"), Some(&Some("ab".to_owned())));
    }

    #[test]
    fn what_no_pass_could_answer_is_refused_with_its_line() {
        for (text, said) in [
            (
                "refused: [q]",
                "t.yaml:3:15  plants[0].refused[0]: the policy has no rule named q",
            ),
            ("allowed: [errors/throws]", "errors is a campaign"),
            ("refused: [r]\n    over: gone", "no such folder"),
            ("refused: [r]\n    over: \"@a\"", "Write src/a"),
            (
                "refused: [r]\n    plant: [{ write: \"@a/b.ts\", text: \"\" }]",
                "Write src/a/b.ts",
            ),
            (
                "refused: [r]\n    plant: [{ remove: b.ts }]",
                "plants[0].plant[0].remove: the tree has no file",
            ),
            (
                "refused: [r]\n    over: nothing\n    plant: [{ remove: a.ts }]",
                "the tree has no file",
            ),
        ] {
            let refused = prepared(&format!("plants:\n  - name: n\n    {text}\n")).unwrap_err();
            assert!(refused.contains(said), "{text}: {refused}");
        }
    }
}
