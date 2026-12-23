//! A browser that remembers what it was asked to open.

use std::cell::RefCell;

use crate::ports::Opener;

#[derive(Debug, Default)]
pub(crate) struct OpenerFake(pub RefCell<Vec<String>>);

impl Opener for OpenerFake {
    fn open(&self, url: &str) {
        self.0.borrow_mut().push(url.to_owned());
    }
}
