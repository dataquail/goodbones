//! `kernel::clock::parse_date` against `Date.parse`, over the table
//! `scripts/rust-parity/dump-date-parse.mjs` writes from Node in UTC.
#![forbid(unsafe_code)]

use goodbones_core::kernel::clock::parse_date;

#[test]
fn it_answers_every_case_as_date_parse_does_in_utc() {
    let cases: Vec<(String, Option<f64>)> =
        serde_json::from_str(include_str!("fixtures/date-parse/cases.json")).unwrap();
    let wrong: Vec<String> = cases
        .iter()
        .filter(|(text, expected)| parse_date(text) != *expected)
        .map(|(text, expected)| format!("{text:?}: {expected:?}, got {:?}", parse_date(text)))
        .collect();
    assert!(
        wrong.is_empty(),
        "{} of {} differ:\n{}",
        wrong.len(),
        cases.len(),
        wrong.join("\n")
    );
}
