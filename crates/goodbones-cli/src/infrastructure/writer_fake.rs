//! A writer that keeps what it was asked to write.

use std::cell::RefCell;

use crate::ports::FileWriter;

#[derive(Debug, Default)]
pub(crate) struct FileWriterFake {
    pub written: RefCell<Vec<(String, String)>>,
    /// The failure every write answers, when it fails.
    failure: Option<String>,
}

impl FileWriterFake {
    /// A writer every write of which fails with `message`.
    pub(crate) fn failing(message: &str) -> Self {
        Self {
            failure: Some(message.to_owned()),
            ..Self::default()
        }
    }
}

impl FileWriter for FileWriterFake {
    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        if let Some(failure) = &self.failure {
            return Err(failure.clone());
        }
        self.written
            .borrow_mut()
            .push((path.to_owned(), text.to_owned()));
        Ok(())
    }
}
