//! What several modules of the family share: the digest a phase is hashed by, the hash a match's
//! text is keyed by, the object a ledger keeps its sectors in, and the JSON the files are in.

pub mod digest;
pub mod json;
pub mod record;
pub mod stamps;
pub mod value;
