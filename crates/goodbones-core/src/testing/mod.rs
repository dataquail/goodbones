//! A fake per port, as `@goodbones/core/testing` exports. Tests drive them.

mod baseline_repository_fake;
mod fact_extractor_fake;
mod file_system_fake;
mod language_fake;
mod module_resolver_fake;
mod syntax_matcher_fake;

pub use baseline_repository_fake::BaselineRepositoryFake;
pub use fact_extractor_fake::FactExtractorFake;
pub use file_system_fake::FileSystemFake;
pub use language_fake::LanguageFake;
pub use module_resolver_fake::ModuleResolverFake;
pub use syntax_matcher_fake::{StagedMatch, SyntaxMatcherFake};
