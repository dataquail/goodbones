//! Who a record is by.

use crate::modules::ledgers::domain::ports::clients::AuthorClient;

/// `authorOf`: the author a record names. `--by` as it was given, unless it is empty.
pub fn author_of(given: Option<&str>, client: &dyn AuthorClient) -> Option<String> {
    match given {
        Some(given) if !given.is_empty() => Some(given.to_owned()),
        _ => client.email(),
    }
}
