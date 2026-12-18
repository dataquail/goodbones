//! The per-file families evaluated: given facts and the compiled rules beside this module, each
//! returns violations and never reads a file. The `structure` family asks the `FileSystem` port
//! whether a sibling exists, and nothing else.

pub mod exports;
pub mod file;
pub mod imports;
pub mod members;
pub mod structure;
pub mod surface;
