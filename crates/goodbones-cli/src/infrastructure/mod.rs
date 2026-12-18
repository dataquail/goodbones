//! The live adapters of the CLI's ports, and their fakes.

#[cfg(test)]
pub mod terminal_fake;
pub mod terminal_live;
pub mod workspace_live;
#[cfg(test)]
pub mod writer_fake;
pub mod writer_live;

#[cfg(test)]
pub use terminal_fake::TerminalFake;
pub use terminal_live::TerminalLive;
pub use workspace_live::WorkspaceLive;
#[cfg(test)]
pub use writer_fake::FileWriterFake;
pub use writer_live::FileWriterLive;
