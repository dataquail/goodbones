//! A fake per port, as `@goodbones/core/testing` exports. Tests drive them.

mod fact_extractor_fake;
mod file_system_fake;

pub use fact_extractor_fake::FactExtractorFake;
pub use file_system_fake::FileSystemFake;
