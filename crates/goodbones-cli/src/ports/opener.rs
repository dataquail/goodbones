//! The user's web browser.

pub(crate) trait Opener {
    /// Opens a page in it. Where there is none, nothing happens: the address is printed anyway.
    fn open(&self, url: &str);
}
