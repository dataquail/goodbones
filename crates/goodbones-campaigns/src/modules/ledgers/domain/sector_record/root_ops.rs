//! What may happen to a sector's record, where it places the sector, and when it last moved
//! (`sector-record.root-ops.ts`).

use goodbones_core::kernel::clock::iso_instant;

use super::root::{Attestation, Note, Revocation, SectorRecord};
use crate::kernel::stamps::latest;
use crate::modules::detectors::domain::compile::CompiledCampaign;
use crate::modules::phases::domain::phases::{
    RecordedPosition, SectorPosition, position_of_record,
};

/// How many notes a sector keeps, and how long each may be, in UTF-16 code units. The file is
/// reviewed like any other and the nudge hands its notes to an agent, so past either the note is
/// refused, never cut or made room for.
pub const NOTE_CAP: usize = 20;
pub const NOTE_LENGTH: usize = 500;

impl SectorRecord {
    /// What the phase logic reads of it.
    pub fn recorded(&self) -> RecordedPosition {
        RecordedPosition {
            reached: self.reached.clone(),
            attested: self
                .attested
                .iter()
                .filter(|one| one.revoked.is_none())
                .map(|one| one.phase.clone())
                .collect(),
        }
    }

    pub fn position(&self, rule: &CompiledCampaign) -> SectorPosition {
        position_of_record(rule, Some(&self.recorded()))
    }

    /// `reached` only advances.
    #[must_use]
    pub fn reaching(&self, rule: &CompiledCampaign, phase: usize, now: f64) -> SectorRecord {
        let current = self.position(rule).reached;
        match rule.phases.get(phase) {
            Some(at) if current.is_none_or(|reached| phase > reached) => SectorRecord {
                reached: Some(at.id.clone()),
                since: iso_instant(now),
                ..self.clone()
            },
            _ => self.clone(),
        }
    }

    /// The live attestations of `phases` revoked, each with why: a concession sent the sector
    /// back below them.
    #[must_use]
    pub fn revoking(&self, phases: &[String], at: f64, by: &str, reason: &str) -> SectorRecord {
        let mut out = self.clone();
        for one in &mut out.attested {
            if one.revoked.is_none() && phases.contains(&one.phase) {
                one.revoked = Some(Revocation {
                    at: iso_instant(at),
                    by: by.to_owned(),
                    reason: reason.to_owned(),
                });
            }
        }
        out
    }

    #[must_use]
    pub fn attesting(mut self, entry: Attestation) -> SectorRecord {
        self.attested.push(entry);
        self
    }

    /// The note left on the sector, or why it is refused.
    pub fn noting(mut self, note: Note) -> Result<SectorRecord, String> {
        let length = note.text.encode_utf16().count();
        if length > NOTE_LENGTH {
            return Err(format!(
                "a note is at most {NOTE_LENGTH} characters, and this one is {length}: split it, or say less. Nothing was recorded."
            ));
        }
        if self.notes.len() >= NOTE_CAP {
            return Err(format!(
                "{} already holds {NOTE_CAP} notes, the most a sector keeps: remove one from its record in its own commit, then leave this one. Nothing was recorded.",
                self.sector
            ));
        }
        self.notes.push(note);
        Ok(self)
    }

    /// The sector's own clock: when it last advanced, or was attested or noted.
    pub fn clock(&self) -> &str {
        let said = self
            .attested
            .iter()
            .map(|one| one.at.as_str())
            .chain(self.notes.iter().map(|one| one.at.as_str()));
        latest(std::iter::once(self.since.as_str()).chain(said)).unwrap_or(&self.since)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: f64 = 1_789_430_400_000.0;

    #[test]
    fn a_note_past_either_cap_is_refused() {
        let note = |text: String| Note {
            at: iso_instant(T0),
            by: "me".to_owned(),
            phase: None,
            text,
            fresh: true,
        };
        let empty = SectorRecord::empty("c", "s", T0);
        // Two code units each, so 251 of them are 502 characters.
        let refused = empty.clone().noting(note("😀".repeat(251))).unwrap_err();
        assert!(refused.contains("this one is 502"), "{refused}");
        let mut full = empty;
        for _ in 0..NOTE_CAP {
            full = full.noting(note("😀".repeat(250))).unwrap();
        }
        let refused = full.noting(note("one more".to_owned())).unwrap_err();
        assert!(refused.starts_with("s already holds 20 notes"), "{refused}");
    }

    #[test]
    fn a_revoked_attestation_is_kept_and_no_longer_counts() {
        let mut record = SectorRecord::empty("c", "s", T0);
        for phase in ["a", "b"] {
            record.attested.push(Attestation {
                phase: phase.to_owned(),
                reason: "ran".to_owned(),
                evidence: None,
                at: iso_instant(T0 + 5.0),
                by: "me".to_owned(),
                revoked: None,
            });
        }
        assert_eq!(record.clock(), iso_instant(T0 + 5.0));
        assert_eq!(record.recorded().attested, ["a", "b"]);

        let revoked = record.revoking(&["a".to_owned()], T0 + 9.0, "you", "back");
        assert_eq!(revoked.attested.len(), 2);
        assert_eq!(revoked.recorded().attested, ["b"]);
        // One already revoked keeps its first revocation.
        assert_eq!(
            revoked.revoking(&["a".to_owned()], T0 + 20.0, "x", "y"),
            revoked
        );
    }
}
