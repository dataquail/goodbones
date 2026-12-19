//! What an evaluation asks of the world beyond the files.

/// A `command` measure's output: what it printed, whatever its exit code, or `None` when it
/// could not be run.
pub trait MeasureCommandsClient {
    fn output_of(&self, command: &str) -> Option<String>;
}

/// Who is at the keyboard: the email git is configured with, else the one the environment
/// carries. `None` when neither says.
pub trait AuthorClient {
    fn email(&self) -> Option<String>;
}

/// `authorOf`: the author a record names. `--by` as it was given, unless it is empty.
pub fn author_of(given: Option<&str>, client: &dyn AuthorClient) -> Option<String> {
    match given {
        Some(given) if !given.is_empty() => Some(given.to_owned()),
        _ => client.email(),
    }
}
