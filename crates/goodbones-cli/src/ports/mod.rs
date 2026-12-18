//! What the CLI's use-cases and renderers talk through, as traits passed as arguments.

pub mod terminal;
pub mod workspace;
pub mod writer;

pub use terminal::Terminal;
pub use workspace::Workspace;
pub use writer::FileWriter;
