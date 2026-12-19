//! An author who is who the test says, or nobody.

use crate::modules::ledgers::domain::ports::clients::AuthorClient;

#[derive(Default)]
pub struct AuthorFake(pub Option<String>);

impl AuthorClient for AuthorFake {
    fn email(&self) -> Option<String> {
        self.0.clone()
    }
}
