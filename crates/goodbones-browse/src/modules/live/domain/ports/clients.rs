//! What the server asks of its host: the repository, collected again.

use crate::modules::live::domain::watched::Watched;

/// One pass over the repository.
pub struct Collection<D> {
    /// The documents, or why there are none, in one message.
    pub documents: Result<D, String>,
    /// What to watch for the next one: all that is known of it, when the pass failed.
    pub watched: Watched,
}

/// The repository, collected again. Every call reads it afresh. It is called on one thread, for
/// a policy and the JavaScript it runs do not cross threads.
pub trait RepositoryClient<D> {
    /// `live` is whether a change will be heard of, which the documents say.
    fn collect(&self, live: bool) -> Collection<D>;
}
