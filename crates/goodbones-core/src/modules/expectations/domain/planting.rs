//! The files an expectation's operations leave, over the tree they are for.

use std::collections::BTreeMap;

use crate::kernel::manifest_path::Segment;
use crate::kernel::value::json_quote;
use crate::modules::expectations::domain::plants::Operation;
use crate::ports::FileSystem;

/// What a plant leaves at each path it touches: the text, or `None` for a file it takes away.
pub type PlantedFiles = BTreeMap<String, Option<String>>;

/// What is wrong with an operation, and where below the list of them.
type Refused = (Vec<Segment>, String);

/// The folders a path is in, the nearest first.
fn folders_of(path: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(path.rsplit_once('/'), |(above, _)| above.rsplit_once('/'))
        .map(|(above, _)| above)
}

struct Planting<'t> {
    tree: &'t dyn FileSystem,
    files: PlantedFiles,
}

impl Planting<'_> {
    /// The file as the operations so far leave it.
    fn text_of(&self, path: &str) -> Option<String> {
        match self.files.get(path) {
            Some(planted) => planted.clone(),
            None => self.tree.read_text(path).ok(),
        }
    }

    /// Why a file cannot stand at a path: it is a link or beneath one, beneath a file, or a folder.
    fn unplaced(&self, path: &str) -> Option<String> {
        if self.tree.is_link(path) {
            return Some(format!(
                "{} is a symbolic link. Plant in the file it names",
                json_quote(path)
            ));
        }
        for folder in folders_of(path) {
            if self.tree.is_link(folder) {
                return Some(format!(
                    "{} is a symbolic link. Plant in the folder it names",
                    json_quote(folder)
                ));
            }
            if self.text_of(folder).is_some() {
                return Some(format!("{} is a file, not a folder", json_quote(folder)));
            }
        }
        let beneath = format!("{path}/");
        let holds = !self.tree.list(path).is_empty()
            || self
                .files
                .iter()
                .any(|(at, text)| at.starts_with(&beneath) && text.is_some());
        holds.then(|| format!("{} is a folder, not a file", json_quote(path)))
    }

    fn apply(&mut self, one: &Operation) -> Result<(), (&'static str, String)> {
        let (word, path) = one.target();
        if let Some(detail) = self.unplaced(path) {
            return Err((word, detail));
        }
        let there = self.text_of(path);
        let missing = || (word, format!("the tree has no file {}", json_quote(path)));
        let after = match one {
            Operation::Write { text, .. } => Some(text.clone()),
            Operation::Append { text, .. } => Some(there.ok_or_else(missing)? + text),
            Operation::Replace { text, with, .. } => {
                let there = there.ok_or_else(missing)?;
                match there.matches(text.as_str()).count() {
                    1 => Some(there.replacen(text.as_str(), with, 1)),
                    0 => return Err(("text", format!("{path} does not hold it"))),
                    found => {
                        return Err((
                            "text",
                            format!(
                                "{path} holds it {found} times. Write more of what is around the one"
                            ),
                        ));
                    }
                }
            }
            Operation::Remove { .. } => {
                there.ok_or_else(missing)?;
                None
            }
        };
        if after.is_some() && after == self.text_of(path) {
            return Err((word, format!("it leaves {} as it was", json_quote(path))));
        }
        self.files.insert(path.to_owned(), after);
        Ok(())
    }
}

/// What the operations leave, applied in order over `tree`: the files that differ from it, of which
/// there is one at least where there is an operation.
pub fn plant_files(tree: &dyn FileSystem, plant: &[Operation]) -> Result<PlantedFiles, Refused> {
    let mut planting = Planting {
        tree,
        files: PlantedFiles::new(),
    };
    for (index, one) in plant.iter().enumerate() {
        planting
            .apply(one)
            .map_err(|(key, detail)| (vec![Segment::from(index), Segment::from(key)], detail))?;
    }
    let mut files = planting.files;
    files.retain(|path, text| *text != tree.read_text(path).ok());
    if files.is_empty() && !plant.is_empty() {
        let detail = "together they leave the tree as it was, so there is nothing to judge";
        return Err((Vec::new(), detail.to_owned()));
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::{Operation, plant_files};
    use crate::testing::FileSystemFake;

    fn operation(value: &serde_json::Value) -> Operation {
        serde_json::from_value(value.clone()).unwrap()
    }

    fn planted(all: &serde_json::Value) -> Result<Vec<(String, Option<String>)>, String> {
        let tree = FileSystemFake::new(
            Vec::<String>::new(),
            &[("src/a.ts", "one two one"), ("src/b.ts", "b")],
        );
        let all: Vec<Operation> = all.as_array().unwrap().iter().map(operation).collect();
        plant_files(&tree, &all)
            .map(|files| files.into_iter().collect())
            .map_err(|(at, detail)| {
                let at = crate::kernel::manifest_path::render_manifest_path(&at);
                format!("{at}: {detail}")
            })
    }

    #[test]
    fn each_operation_is_over_what_the_ones_before_it_left() {
        let files = planted(&serde_json::json!([
            { "append": "src/a.ts", "text": "!" },
            { "replace": "src/a.ts", "text": "two", "with": "2" },
            { "write": "new/c.ts", "text": "c" },
            { "append": "new/c.ts", "text": "d" },
            { "remove": "src/b.ts" }
        ]));
        assert_eq!(
            files.unwrap(),
            [
                ("new/c.ts".to_owned(), Some("cd".to_owned())),
                ("src/a.ts".to_owned(), Some("one 2 one!".to_owned())),
                ("src/b.ts".to_owned(), None),
            ]
        );
    }

    #[test]
    fn what_the_tree_does_not_hold_is_refused() {
        for (all, said) in [
            (
                serde_json::json!([{ "append": "c.ts", "text": "" }]),
                "[0].append: the tree has no file",
            ),
            (
                serde_json::json!([{ "remove": "c.ts" }]),
                "[0].remove: the tree has no file",
            ),
            (
                serde_json::json!([{ "remove": "src/a.ts" }, { "append": "src/a.ts", "text": "" }]),
                "[1].append: the tree has no file",
            ),
            (
                serde_json::json!([{ "replace": "src/a.ts", "text": "three", "with": "" }]),
                "[0].text: src/a.ts does not hold it",
            ),
            (
                serde_json::json!([{ "replace": "src/a.ts", "text": "one", "with": "" }]),
                "[0].text: src/a.ts holds it 2 times",
            ),
            (
                serde_json::json!([{ "append": "src/a.ts", "text": "" }]),
                "[0].append: it leaves \"src/a.ts\" as it was",
            ),
            (
                serde_json::json!([{ "replace": "src/a.ts", "text": "two", "with": "two" }]),
                "[0].replace: it leaves",
            ),
            (
                serde_json::json!([{ "write": "src/b.ts", "text": "b" }]),
                "[0].write: it leaves",
            ),
            (
                serde_json::json!([{ "write": "c.ts", "text": "" }, { "remove": "c.ts" }]),
                "together they leave the tree as it was",
            ),
            (
                serde_json::json!([{ "write": "src", "text": "" }]),
                "\"src\" is a folder",
            ),
            (
                serde_json::json!([{ "write": "src/a.ts/b.ts", "text": "" }]),
                "\"src/a.ts\" is a file",
            ),
        ] {
            let refused = planted(&all).unwrap_err();
            assert!(refused.contains(said), "{refused}");
        }
    }
}
