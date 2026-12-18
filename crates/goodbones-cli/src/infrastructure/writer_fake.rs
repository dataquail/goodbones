//! A writer that keeps what it was asked to write.

use std::cell::RefCell;

use crate::ports::FileWriter;

#[derive(Debug, Default)]
pub struct FileWriterFake {
    pub written: RefCell<Vec<(String, String)>>,
}

impl FileWriter for FileWriterFake {
    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        self.written
            .borrow_mut()
            .push((path.to_owned(), text.to_owned()));
        Ok(())
    }
}
