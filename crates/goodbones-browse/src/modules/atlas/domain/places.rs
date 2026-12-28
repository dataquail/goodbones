//! The folders the files stand in.

use std::collections::HashSet;

use goodbones_core::kernel::ordering::compare_utf16;
use goodbones_core::modules::policy::domain::structure::{basename_of, dirname_of};

use super::document::{AtlasFile, AtlasFolder};
use super::nodes::{PlacedNode, chain_of};

/// Every folder above a file, sorted.
pub fn folders_of(files: &[AtlasFile], strays: &[&str], nodes: &[PlacedNode]) -> Vec<AtlasFolder> {
    let mut seen: HashSet<&str> = HashSet::new();
    let of_files = files.iter().map(|one| one.folder.as_str());
    for mut folder in of_files.chain(strays.iter().map(|one| dirname_of(one))) {
        while !folder.is_empty() && seen.insert(folder) {
            folder = dirname_of(folder);
        }
    }
    let mut paths: Vec<&str> = seen.into_iter().collect();
    paths.sort_by(|left, right| compare_utf16(left, right));
    paths
        .into_iter()
        .map(|path| {
            // What would govern a file here.
            let chain = chain_of(nodes, &format!("{path}/zzprobe"));
            let parent = dirname_of(path);
            AtlasFolder {
                path: path.to_owned(),
                name: basename_of(path).to_owned(),
                parent: (!parent.is_empty()).then(|| parent.to_owned()),
                depth: path.matches('/').count(),
                node: chain
                    .last()
                    .and_then(|index| nodes.get(*index))
                    .map(|one| one.node.id.clone()),
                declares: nodes
                    .iter()
                    .filter(|one| one.is_exactly(path))
                    .map(|one| one.node.id.clone())
                    .collect(),
            }
        })
        .collect()
}
