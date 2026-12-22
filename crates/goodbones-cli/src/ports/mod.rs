//! What the CLI's use-cases and renderers talk through, as traits passed as arguments.

pub(crate) mod opener;
pub(crate) mod terminal;
pub(crate) mod workspace;
pub(crate) mod writer;

pub(crate) use opener::Opener;
pub(crate) use terminal::Terminal;
pub(crate) use workspace::Workspace;
pub(crate) use writer::FileWriter;
