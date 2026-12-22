//! What a redraw is due for: the places a collection read, as the host names them.

use std::collections::BTreeSet;

/// A file name that matters wherever the walk goes, whatever its extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Named {
    Is(String),
    /// `tsconfig` to `.json`.
    Between {
        starts: String,
        ends: String,
    },
}

impl Named {
    pub fn is(&self, name: &str) -> bool {
        match self {
            Self::Is(one) => name == one,
            Self::Between { starts, ends } => name
                .strip_prefix(starts.as_str())
                .is_some_and(|rest| rest.ends_with(ends.as_str())),
        }
    }
}

/// Every path is absolute and normalized.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Watched {
    /// The repository.
    pub top: String,
    /// What the walk is given. Under them, a file counts by its extension or its name, and the
    /// folders the walk never enters do not count.
    pub roots: Vec<String>,
    /// With their dots.
    pub extensions: Vec<String>,
    pub named: Vec<Named>,
    /// Folders everything in counts: the ledgers'.
    pub folders: Vec<String>,
    /// Files that count wherever they are, there or not: every one the collection asked for.
    pub files: BTreeSet<String>,
    /// Folders whose names were listed: one that comes or goes counts, whatever it is.
    pub listed: BTreeSet<String>,
    /// The collection failed, and may have met what it could not read before it could say so:
    /// everything counts where the walk goes.
    pub is_partial: bool,
}

fn join<T: Clone + PartialEq>(into: &mut Vec<T>, more: &[T]) {
    for one in more {
        if !into.contains(one) {
            into.push(one.clone());
        }
    }
}

impl Watched {
    /// This, and what was watched before: for a collection that failed, which may not have got
    /// as far as saying where the ledgers or the baseline are.
    #[must_use]
    pub fn and(mut self, earlier: &Self) -> Self {
        join(&mut self.roots, &earlier.roots);
        join(&mut self.extensions, &earlier.extensions);
        join(&mut self.named, &earlier.named);
        join(&mut self.folders, &earlier.folders);
        self.files.extend(earlier.files.iter().cloned());
        self.listed.extend(earlier.listed.iter().cloned());
        self.is_partial = true;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::{Named, Watched};

    #[test]
    fn a_name_is_matched_whole_or_by_both_ends() {
        assert!(Named::Is("package.json".to_owned()).is("package.json"));
        assert!(!Named::Is("package.json".to_owned()).is("my-package.json"));
        let config = Named::Between {
            starts: "tsconfig".to_owned(),
            ends: ".json".to_owned(),
        };
        assert!(config.is("tsconfig.json"));
        assert!(config.is("tsconfig.build.json"));
        assert!(!config.is("tsconfig.ts"));
    }

    #[test]
    fn a_failed_collection_keeps_what_was_watched_before() {
        let of = |files: &[&str]| Watched {
            files: files.iter().map(|one| (*one).to_owned()).collect(),
            ..Watched::default()
        };
        let all = Watched {
            is_partial: true,
            ..of(&["/a", "/b", "/c"])
        };
        assert_eq!(of(&["/a", "/b"]).and(&of(&["/b", "/c"])), all);
    }
}
