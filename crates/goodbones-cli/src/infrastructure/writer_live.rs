//! Writing to the disk.

use crate::ports::FileWriter;

pub(crate) struct FileWriterLive;

impl FileWriter for FileWriterLive {
    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "`io::ErrorKind` is `#[non_exhaustive]`, so a match on it cannot list every kind"
    )]
    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        std::fs::write(path, text).map_err(|error| {
            let (code, words) = match error.kind() {
                std::io::ErrorKind::NotFound => ("ENOENT", "no such file or directory".to_owned()),
                std::io::ErrorKind::PermissionDenied => ("EACCES", "permission denied".to_owned()),
                std::io::ErrorKind::IsADirectory => {
                    ("EISDIR", "illegal operation on a directory".to_owned())
                }
                _ => ("EIO", error.to_string()),
            };
            format!("{code}: {words}, open '{path}'")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::FileWriterLive;
    use crate::ports::FileWriter;

    #[test]
    fn it_writes_and_words_a_failure_as_node_does() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("a.yaml");
        FileWriterLive.write(&at.to_string_lossy(), "x").unwrap();
        assert_eq!(std::fs::read_to_string(&at).unwrap(), "x");
        let missing = dir.path().join("no/a.yaml");
        let error = FileWriterLive
            .write(&missing.to_string_lossy(), "x")
            .unwrap_err();
        assert!(error.starts_with("ENOENT: no such file or directory, open '"));
    }
}
