//! The built page, and the folder a site is written to.

use std::borrow::Cow;

/// One file of the built page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageFile {
    /// Relative to the page's root, with forward slashes.
    pub path: String,
    pub bytes: Cow<'static, [u8]>,
}

/// Why the page could not be read, or the site not written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct SiteFailed(pub String);

/// The page as `astro build` left it: `index.html` and what it loads.
pub trait Page {
    fn files(&self) -> Result<Vec<PageFile>, SiteFailed>;
}

/// The folder a site is written to.
pub trait SiteWriter {
    /// Writes the file at `path`, relative to the site's root, making the folders above it.
    fn write(&self, path: &str, bytes: &[u8]) -> Result<(), SiteFailed>;
}
