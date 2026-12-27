//! A ceiling on the lines of the files of a node, lowered: each entry of `lines` as a rule of its own.

use crate::modules::manifest::domain::entry_files::{Doubt, EntryNode, unshown};
use crate::modules::manifest::domain::glob::GlobError;
use crate::modules::manifest::domain::manifest::{LinesSpec, ManifestNode};
use crate::modules::manifest::domain::rules::{PathProbe, StructureLines, Unshown, named};

/// A node that states `lines`, where the walk of the tree placed it.
pub struct MeasuredNode<'n> {
    pub name: &'n str,
    /// The files it is about where an entry states none of its own.
    pub scope: &'n str,
    pub files: &'n EntryNode<'n>,
}

#[derive(Default)]
pub struct LoweredLines {
    pub lines: Vec<StructureLines>,
    pub refusals: Vec<String>,
    pub unshown: Vec<Unshown>,
}

pub fn lower_lines(node: &ManifestNode, at: &MeasuredNode<'_>) -> Result<LoweredLines, GlobError> {
    let mut out = LoweredLines::default();
    for (index, entry) in node.lines.iter().flatten().enumerate() {
        let place = format!("{}/lines-{index}", at.name);
        match at.lower_entry(entry, &place)? {
            Ok((rule, doubts)) => {
                out.lines.push(rule);
                out.unshown.extend(unshown("lines", &place, doubts));
            }
            Err(refusal) => out
                .refusals
                .push(format!("lines rule \"{place}\" {refusal}")),
        }
    }
    Ok(out)
}

impl MeasuredNode<'_> {
    fn lower_entry(
        &self,
        entry: &LinesSpec,
        place: &str,
    ) -> Result<Result<(StructureLines, Vec<Doubt>), String>, GlobError> {
        // A file key may name a file that is never judged.
        if entry.files.is_none()
            && let Err(refusal) = self.files.select(None)?
        {
            return Ok(Err(refusal));
        }
        let about =
            match self
                .files
                .scoped(self.scope, entry.files.as_ref(), entry.except.as_ref())?
            {
                Ok(about) => about,
                Err(refusal) => return Ok(Err(refusal)),
            };
        let (name, place) = named(entry.id.as_ref(), place.to_owned());
        let rule = StructureLines {
            name,
            place,
            node: self.name.to_owned(),
            message: entry.message.clone(),
            probe: PathProbe { path: about.probe },
            file: about.from,
            file_not: about.from_not,
            max: entry.ceiling(),
        };
        Ok(Ok((rule, about.doubts)))
    }
}
