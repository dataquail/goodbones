//! Where a module's `console` prints. The TypeScript bin prints to standard output, as Node does;
//! this engine's hosts give standard error, so `--json` stays a document.

pub trait Console: Send + Sync {
    /// One call's text, without its newline.
    fn print(&self, text: &str);
}
