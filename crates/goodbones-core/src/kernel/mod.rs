//! Primitives every module of the core shares: the facts a language pack reads, and the
//! errors a load or a resolution fails with.

pub mod clock;
pub mod errors;
pub mod facts;
pub mod js_regex;
pub mod js_text;
pub mod manifest_path;
pub mod ordering;
pub mod paths;
pub mod text_regex;
pub mod value;
pub mod violation;
pub mod walked;
