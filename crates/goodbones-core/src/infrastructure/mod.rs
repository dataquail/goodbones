//! What the core does on this host without a language: the live file system and the walker
//! (`packages/core/src/infrastructure/`). `std::fs` is named here and in the modules'
//! `infrastructure/`, never in a `domain/` or a use-case.

pub mod file_system_live;
pub mod walk;

pub use file_system_live::FileSystemLive;
pub use walk::{
    PackageRoot, ReadableFiles, WalkError, is_never_walked, list_package_roots,
    list_readable_source_files, list_source_files, walks_source_file,
};
