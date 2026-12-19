//! What an evaluation asks of the world beyond the files.

/// A `command` measure's output: what it printed, whatever its exit code, or `None` when it
/// could not be run.
pub trait MeasureCommandsClient {
    fn output_of(&self, command: &str) -> Option<String>;
}
