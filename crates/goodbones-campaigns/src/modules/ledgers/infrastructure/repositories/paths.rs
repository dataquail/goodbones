//! Where the files are, repo-relative, so both engines agree.

use std::fmt::Write as _;

use crate::modules::ledgers::domain::ports::repositories::LedgerId;

/// `encodeURIComponent`: any name is a file name.
pub fn encode_sector_name(sector: &str) -> String {
    let mut out = String::new();
    for byte in sector.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// An objective's ledger, or the campaign's one file in the family's first layout.
pub fn ledger_path_of(dir: &str, id: LedgerId<'_>) -> String {
    match id.objective {
        Some(objective) => format!("{dir}/{}/{objective}.json", id.campaign),
        None => format!("{dir}/{}.json", id.campaign),
    }
}

pub fn sector_records_dir_of(dir: &str, campaign: &str) -> String {
    format!("{dir}/{campaign}/sectors")
}

pub fn sector_record_path_of(dir: &str, campaign: &str, sector: &str) -> String {
    format!(
        "{}/{}.json",
        sector_records_dir_of(dir, campaign),
        encode_sector_name(sector)
    )
}

pub fn plan_path_of(dir: &str, campaign: &str) -> String {
    format!("{dir}/{campaign}/plan.json")
}

#[cfg(test)]
mod tests {
    use super::encode_sector_name;

    #[test]
    fn a_sectors_name_is_encoded_as_encode_uri_component_does() {
        assert_eq!(
            encode_sector_name("a/b c!'()*~é😀"),
            "a%2Fb%20c!'()*~%C3%A9%F0%9F%98%80"
        );
    }
}
