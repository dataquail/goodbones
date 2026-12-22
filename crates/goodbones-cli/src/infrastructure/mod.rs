//! The live adapters of the CLI's ports, and their fakes.

pub(crate) mod cargo_workspace_live;
pub(crate) mod file_system_recorded_live;
#[cfg(test)]
pub(crate) mod opener_fake;
pub(crate) mod opener_live;
#[cfg(test)]
pub(crate) mod terminal_fake;
pub(crate) mod terminal_live;
pub(crate) mod workspace_live;
#[cfg(test)]
pub(crate) mod writer_fake;
pub(crate) mod writer_live;

pub(crate) use cargo_workspace_live::CargoWorkspaceLive;
pub(crate) use file_system_recorded_live::FileSystemRecorded;
#[cfg(test)]
pub(crate) use opener_fake::OpenerFake;
pub(crate) use opener_live::OpenerLive;
#[cfg(test)]
pub(crate) use terminal_fake::TerminalFake;
pub(crate) use terminal_live::TerminalLive;
pub(crate) use workspace_live::WorkspaceLive;
#[cfg(test)]
pub(crate) use writer_fake::FileWriterFake;
pub(crate) use writer_live::FileWriterLive;
