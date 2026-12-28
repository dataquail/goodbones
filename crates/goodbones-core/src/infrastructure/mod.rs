//! What the core does on this host without a language: the live file system and the walker
//! (`packages/core/src/infrastructure/`). `std::fs` is named here and in the modules'
//! `infrastructure/`, never in a `domain/` or a use-case.

pub mod entries;
pub mod file_system_live;
pub mod file_system_planted;
mod git_ignores;
pub mod walk;

pub use crate::kernel::walked::is_never_walked;
pub use entries::{ReadableEntries, list_entries, list_readable_entries, standing_of, still_holds};
pub use file_system_live::FileSystemLive;
pub use file_system_planted::{FileSystemEmpty, FileSystemPlanted};
pub use git_ignores::gitignores_above;
pub use walk::{
    ReadableFiles, list_links, list_package_roots, list_readable_source_files,
    list_readable_unreached_files, list_source_files, list_unreached_files, walks_source_file,
    walks_unreached_file,
};
