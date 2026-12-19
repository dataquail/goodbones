//! The per-sector record (`sector-record.root.ts`): what derivation cannot say about a sector —
//! the furthest phase it has reached, the phases attested for it, and the notes left for the next
//! person or agent to touch it.

use goodbones_core::kernel::clock::iso_instant;

/// Set when a concession sent the sector back below the phase: what was attested no longer
/// holds. Kept, not deleted, so the record says what happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revocation {
    pub at: String,
    pub by: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attestation {
    pub phase: String,
    pub reason: String,
    pub evidence: Option<String>,
    pub at: String,
    pub by: String,
    pub revoked: Option<Revocation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub at: String,
    pub by: String,
    /// The phase the sector stood at when the note was left.
    pub phase: Option<String>,
    pub text: String,
    /// Left by this run, not read back from a file. The oracle writes the keys of such a note as
    /// `phase`, `text`, `by`, `at`, and as `at`, `by`, `phase`, `text` ever after.
    pub fresh: bool,
}

/// `SectorRecord`, version 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectorRecord {
    pub campaign: String,
    pub sector: String,
    /// The furthest phase ever derived for the sector, by id; `None` before the first `clear`
    /// placed it.
    pub reached: Option<String>,
    /// When `reached` last advanced.
    pub since: String,
    pub attested: Vec<Attestation>,
    pub notes: Vec<Note>,
}

impl SectorRecord {
    /// `EMPTY_SECTOR_RECORD`.
    pub fn empty(campaign: &str, sector: &str, now: f64) -> Self {
        Self {
            campaign: campaign.to_owned(),
            sector: sector.to_owned(),
            reached: None,
            since: iso_instant(now),
            attested: Vec::new(),
            notes: Vec::new(),
        }
    }
}
