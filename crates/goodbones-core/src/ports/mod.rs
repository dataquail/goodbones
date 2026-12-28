//! The ports a host and a language pack fill. Each is a trait passed as an argument; a fake per
//! port is in [`crate::testing`].

pub mod fact_extractor;
pub mod file_system;
pub mod language;
pub mod module_reader;
pub mod module_resolver;
pub mod syntax_matcher;

pub use fact_extractor::{Extraction, FactExtractor};
pub use file_system::{FileSystem, ReadError};
pub use language::{ExportFix, Language, NameOf, ResolveScope, Vocabulary};
pub use module_reader::{ModuleManifest, ModuleReader};
pub use module_resolver::{DependencyKind, ModuleResolver, ResolvedTarget, StatedTarget};
pub use syntax_matcher::{
    Position, QueryFailed, QueryLimits, Range, SyntaxMatch, SyntaxMatcher, SyntaxRuleInvalid,
    SyntaxTree,
};
