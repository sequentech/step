// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The evidence of a contest area its tally counted from a sealed ballot box
//! (VOTE-FREEZE). The run recorded the hash of the seal it checked and
//! counted; the seal itself is stored once per ballot box and never changes.
//! The stored manifest whose hash is the recorded one lists every ballot the
//! run counted, so it answers for sealed cast votes too, whose content only
//! the HSM opens.

use super::decision::AreaEvidence;
use electoral_log::seal::{seal_hash, BallotBoxSealManifest, SealDisposition};

/// The ballot box a contest area counts.
#[derive(Debug, Clone, Copy)]
pub struct BoxScope<'a> {
    pub tenant_id: &'a str,
    pub election_event_id: &'a str,
    pub election_id: &'a str,
    pub area_id: &'a str,
}

/// Whether the manifest the run recorded counting holds `ballot_hash`, the
/// ballot hash its receipt signs, as a counted ballot. `recorded_seal_hash`
/// is the hex seal hash the run recorded for the area, `stored_manifest` the
/// bytes of the box's stored seal (`None` when it has none or it failed).
pub fn seal_evidence(
    recorded_seal_hash: &str,
    stored_manifest: Option<&[u8]>,
    scope: BoxScope<'_>,
    ballot_hash: &str,
) -> AreaEvidence {
    let Some(bytes) = stored_manifest else {
        return AreaEvidence::Incomplete;
    };
    let Ok(stored_hash) = seal_hash(bytes) else {
        return AreaEvidence::Incomplete;
    };
    let stored_hash = hex::encode(stored_hash);
    if !stored_hash.eq_ignore_ascii_case(recorded_seal_hash.trim()) {
        return AreaEvidence::Inconsistent;
    }
    let Ok(manifest) = BallotBoxSealManifest::from_bytes(bytes) else {
        return AreaEvidence::Incomplete;
    };
    if manifest.tenant_id != scope.tenant_id
        || manifest.election_event_id != scope.election_event_id
        || manifest.election_id != scope.election_id
        || manifest.area_id != scope.area_id
    {
        return AreaEvidence::Inconsistent;
    }
    let counted = manifest.entries.iter().any(|entry| {
        entry.ballot_id == ballot_hash
            && entry.disposition == SealDisposition::Counted
            && entry.weight > 0
    });
    if counted {
        AreaEvidence::Found
    } else {
        AreaEvidence::NotFound
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use electoral_log::seal::{build, BuiltSeal, SealEntry, SEAL_FORMAT_V3};

    const SCOPE: BoxScope<'static> = BoxScope {
        tenant_id: "tenant",
        election_event_id: "event",
        election_id: "election",
        area_id: "area",
    };

    fn entry(ballot_id: &str, disposition: SealDisposition, weight: u64) -> SealEntry {
        SealEntry {
            ballot_hash: [7u8; 64],
            ballot_id: ballot_id.to_string(),
            disposition,
            weight,
            channel: "ONLINE".to_string(),
        }
    }

    fn sealed(area_id: &str, entries: Vec<SealEntry>) -> BuiltSeal {
        build(BallotBoxSealManifest {
            format: SEAL_FORMAT_V3.to_string(),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            election_id: "election".to_string(),
            area_id: area_id.to_string(),
            closed_at: 1,
            grace_deadline: 2,
            sealed_at: 3,
            close_request_id: None,
            eligible_voters: 3,
            entries,
        })
        .expect("a manifest")
    }

    fn evidence(seal: &BuiltSeal, recorded: &str, ballot_hash: &str) -> AreaEvidence {
        seal_evidence(recorded, Some(&seal.bytes), SCOPE, ballot_hash)
    }

    #[test]
    fn a_counted_entry_of_the_recorded_seal_is_found() {
        let seal = sealed(
            "area",
            vec![
                entry("counted", SealDisposition::Counted, 1),
                entry("replaced", SealDisposition::Replaced, 0),
            ],
        );
        let recorded = hex::encode(seal.hash).to_uppercase();
        assert_eq!(evidence(&seal, &recorded, "counted"), AreaEvidence::Found);
    }

    #[test]
    fn a_ballot_the_seal_does_not_count_is_not_found() {
        let seal = sealed(
            "area",
            vec![
                entry("counted", SealDisposition::Counted, 1),
                entry("replaced", SealDisposition::Replaced, 0),
                entry("ineligible", SealDisposition::NotEligible, 0),
            ],
        );
        let recorded = hex::encode(seal.hash);
        for ballot_hash in ["replaced", "ineligible", "unknown"] {
            assert_eq!(
                evidence(&seal, &recorded, ballot_hash),
                AreaEvidence::NotFound,
                "{ballot_hash}"
            );
        }
    }

    #[test]
    fn a_seal_other_than_the_recorded_one_is_a_mismatch() {
        let seal = sealed("area", vec![entry("counted", SealDisposition::Counted, 1)]);
        let other = sealed("area", vec![]);
        let recorded = hex::encode(other.hash);
        assert_eq!(
            evidence(&seal, &recorded, "counted"),
            AreaEvidence::Inconsistent
        );
    }

    #[test]
    fn a_seal_of_another_ballot_box_is_a_mismatch() {
        let seal = sealed(
            "elsewhere",
            vec![entry("counted", SealDisposition::Counted, 1)],
        );
        let recorded = hex::encode(seal.hash);
        assert_eq!(
            evidence(&seal, &recorded, "counted"),
            AreaEvidence::Inconsistent
        );
    }

    #[test]
    fn a_missing_or_unreadable_seal_is_incomplete() {
        let recorded = "00".repeat(64);
        assert_eq!(
            seal_evidence(&recorded, None, SCOPE, "counted"),
            AreaEvidence::Incomplete
        );
        let garbage = b"not a manifest".to_vec();
        let recorded = hex::encode(seal_hash(&garbage).expect("a hash"));
        assert_eq!(
            seal_evidence(&recorded, Some(&garbage), SCOPE, "counted"),
            AreaEvidence::Incomplete
        );
    }
}
