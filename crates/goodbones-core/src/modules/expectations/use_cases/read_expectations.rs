//! A file of expectations, read as the manifest's data files are, so that a fault names its line.

use crate::kernel::errors::LoadError;
use crate::modules::expectations::domain::expectations::{Expectations, decode_expectations};
use crate::modules::manifest::infrastructure::manifest_file::parse_data_file_as;
use crate::ports::FileSystem;

pub fn read_expectations_use_case(
    file_system: &dyn FileSystem,
    path: &str,
) -> Result<Expectations, LoadError> {
    let read = parse_data_file_as(file_system, path, "the file of expectations")?;
    Ok(decode_expectations(path, &read.value, read.locate)?)
}

#[cfg(test)]
mod tests {
    use super::read_expectations_use_case;
    use crate::testing::FileSystemFake;

    fn refusal(text: &str) -> String {
        let fs = FileSystemFake::new(Vec::<String>::new(), &[("/r/t.yaml", text)]);
        read_expectations_use_case(&fs, "/r/t.yaml")
            .err()
            .map_or_else(|| "reads".to_owned(), |error| error.to_string())
    }

    #[test]
    fn a_fault_names_its_line() {
        assert_eq!(
            refusal("graph:\n  - name: a\n    files: [a.ts]\n    expects: refused\n"),
            "/r/t.yaml: the expectations do not decode:\n  t.yaml:4:5  graph[0].expects: Unexpected key with value \"refused\"\n  t.yaml:2:5  graph[0].expect: Missing key"
        );
        let said = refusal("graph: [\n");
        assert!(
            said.contains("the file of expectations does not parse"),
            "{said}"
        );
    }

    #[test]
    fn json_reads_too_and_each_expectation_has_a_line() {
        let text = "{\n  \"graph\": [\n    { \"name\": \"a\", \"files\": [\"a.ts\"], \"expect\": \"allowed\" }\n  ]\n}\n";
        let fs = FileSystemFake::new(Vec::<String>::new(), &[("/r/t.json", text)]);
        let read = read_expectations_use_case(&fs, "/r/t.json").ok().unwrap();
        assert_eq!(read.line_of("graph", 0), Some(3));
    }
}
