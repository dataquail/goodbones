//! A fake per port.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeMap;

use crate::modules::site::domain::ports::{Page, PageFile, SiteFailed, SiteWriter};

/// A page held in memory, or one that is not there.
pub struct PageFake(Option<Vec<PageFile>>);

impl PageFake {
    pub fn of(files: &[(&str, &str)]) -> Self {
        let files = files.iter().map(|(path, text)| PageFile {
            path: (*path).to_owned(),
            bytes: Cow::Owned(text.as_bytes().to_vec()),
        });
        Self(Some(files.collect()))
    }

    pub fn missing() -> Self {
        Self(None)
    }
}

impl Page for PageFake {
    fn files(&self) -> Result<Vec<PageFile>, SiteFailed> {
        self.0
            .clone()
            .ok_or_else(|| SiteFailed("there is no page".to_owned()))
    }
}

/// A site kept in memory.
#[derive(Default)]
pub struct SiteWriterFake(RefCell<BTreeMap<String, Vec<u8>>>);

impl SiteWriterFake {
    pub fn paths(&self) -> Vec<String> {
        self.0.borrow().keys().cloned().collect()
    }

    pub fn text(&self, path: &str) -> Option<String> {
        let held = self.0.borrow();
        held.get(path)
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
    }
}

impl SiteWriter for SiteWriterFake {
    fn write(&self, path: &str, bytes: &[u8]) -> Result<(), SiteFailed> {
        self.0.borrow_mut().insert(path.to_owned(), bytes.to_vec());
        Ok(())
    }
}
