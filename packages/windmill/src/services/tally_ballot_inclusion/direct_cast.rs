// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! A full ballot hash an officer types names a ballot of the session either
//! through the receipt the ballot box signed for it or, in an event that
//! signs no receipts (the default `disabled` receipts policy), as the ballot
//! cast directly under that hash, the Ballot ID the cast checked against its
//! content.
//!
//! A directly cast ballot has no receipt to verify, so what names it is the
//! ballot box's own row, read narrowly (where it was cast, its stored form
//! and status, never its voter) and bound to the hash before any evidence
//! is looked at:
//! - a plaintext row's content must hash to it, under the session's contest
//!   encryption policy;
//! - a sealed row (`hsm-seal-v1`) must be an envelope sealed to this event's
//!   key whose Ballot ID and inner format are the row's. Its content opens
//!   only in the HSM and is never opened here.
//!
//! Naming the ballot proves nothing about the tally: inclusion is then
//! decided from the selected run's own evidence alone, as for a signed
//! receipt. A short Ballot ID is never resolved this way: it names a ballot
//! only through a stored signed receipt.

use super::decision::UnavailableReason;
use electoral_log::adapters::ballot_box::BallotStatus;
use electoral_log::adapters::ballot_box_reads::DirectCastEvidence;
use electoral_log::cast_vote_seal::{is_sealed_format, SealedBallot};
use sequent_core::ballot::{ContestEncryptionPolicy, ReceiptsPolicy};

/// Where a full ballot hash is resolved from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HashSource {
    /// The one received ballot of the session's elections with that hash:
    /// its signed receipt.
    SignedReceipt,
    /// No received ballot has that hash and the event signs no receipts:
    /// the ballot cast directly under it.
    DirectCast,
    /// More than one received ballot has it, or the event signs receipts
    /// and none has it.
    Unresolved,
}

/// Where a full ballot hash that `received` received ballots of the
/// session's elections have is resolved from, under the event's receipts
/// policy.
pub fn full_hash_source(received: usize, receipts: &ReceiptsPolicy) -> HashSource {
    match received {
        1 => HashSource::SignedReceipt,
        0 => match receipts {
            ReceiptsPolicy::DISABLED => HashSource::DirectCast,
            ReceiptsPolicy::SIGNED_BY_BALLOT_BOX => HashSource::Unresolved,
        },
        _ => HashSource::Unresolved,
    }
}

/// How the event stores cast ballots.
#[derive(Debug, Clone, Copy)]
pub enum StoredForm<'a> {
    /// As the voter's device sent them.
    Plaintext,
    /// Sealed to the event's HSM key.
    Sealed {
        tenant_id: &'a str,
        election_event_id: &'a str,
    },
}

/// Whether `cast`, read for `ballot_hash`, is a cast ballot stored under
/// that hash: `Unresolved` when it is stored under another, `NotCast` when
/// it is not a valid ballot, `Inconsistent` when its stored form is not the
/// ballot that hash names. `content_matches_hash` is the check a plaintext
/// ballot's content passes.
pub fn bound_to_hash(
    cast: &DirectCastEvidence,
    ballot_hash: &str,
    form: StoredForm<'_>,
    policy: &ContestEncryptionPolicy,
    content_matches_hash: impl Fn(&str, &str, &ContestEncryptionPolicy) -> bool,
) -> Result<(), UnavailableReason> {
    if cast.ballot_id != ballot_hash {
        return Err(UnavailableReason::Unresolved);
    }
    if cast.status != BallotStatus::Valid {
        return Err(UnavailableReason::NotCast);
    }
    let bound = match form {
        StoredForm::Plaintext => {
            let plaintext = !is_sealed_format(&cast.format);
            plaintext && content_matches_hash(&cast.content, ballot_hash, policy)
        }
        StoredForm::Sealed {
            tenant_id,
            election_event_id,
        } => match SealedBallot::from_row(&cast.content, &cast.format, ballot_hash) {
            Ok(envelope) => envelope.is_sealed_to_event(tenant_id, election_event_id),
            Err(_) => false,
        },
    };
    if bound {
        Ok(())
    } else {
        Err(UnavailableReason::Inconsistent)
    }
}

#[cfg(test)]
mod tests {
    //! Synthetic ballots only: generated keys and contests, no voter.
    use super::*;
    use crate::services::ceremonies::tally_boards::area_ballot;
    use crate::services::tally_ballot_inclusion::decision::{
        board_evidence, decide, posted_batches, AreaEvidence, Inclusion,
    };
    use crate::services::tally_ballot_inclusion::seal::{seal_evidence, BoxScope};
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use cryptography::context::RistrettoCtx;
    use cryptography::cryptosystem::naoryung::Ciphertext;
    use electoral_log::cast_vote_seal::{
        key_id, sealed_format, ENVELOPE_VERSION, MIN_SEALED_LEN, SEALED_VERSION,
    };
    use electoral_log::seal::{
        build, BallotBoxSealManifest, BuiltSeal, SealDisposition, SealEntry, SEAL_FORMAT_V3,
    };
    use sequent_core::ballot::{BallotStyle, HashableBallot, SignedHashableBallot};
    use sequent_core::encrypt::{
        encrypt_decoded_contest, encrypt_decoded_multi_contest, hash_ballot, hash_multi_ballot,
    };
    use sequent_core::fixtures::ballot_codec::{
        get_test_contest, get_test_decoded_vote_contest, get_writein_ballot_style,
    };
    use sequent_core::multi_ballot::{HashableMultiBallot, SignedHashableMultiBallot};
    use sequent_core::types::hasura::core::TallySessionContest;

    /// A ballot ciphertext, as the tally boards hold them.
    type BoardCiphertext = Ciphertext<RistrettoCtx, 1>;

    const TENANT: &str = "6f1c1b5e-8f0a-4d1e-9a51-0c3f6a2b7d10";
    const EVENT: &str = "8c2e4a61-3b5d-4f7a-9e1c-2d4b6a8f0c50";
    const OTHER_EVENT: &str = "1d3f5b72-4c6e-4a8b-8f2d-3e5c7b9a1d60";
    const ELECTION: &str = "3d2a9c41-7b6e-4f10-8c5d-2e9f1a0b6c70";
    const AREA: &str = "5a1f0e3d-2c4b-4a69-8d7e-6f5b4c3a2d10";
    /// The first batch of the contest area's boards.
    const BASE: i32 = 40;

    const POLICIES: [ContestEncryptionPolicy; 2] = [
        ContestEncryptionPolicy::SINGLE_CONTEST,
        ContestEncryptionPolicy::MULTIPLE_CONTESTS,
    ];

    const RECEIPTS: [ReceiptsPolicy; 2] = [
        ReceiptsPolicy::DISABLED,
        ReceiptsPolicy::SIGNED_BY_BALLOT_BOX,
    ];

    const SEALED: StoredForm<'static> = StoredForm::Sealed {
        tenant_id: TENANT,
        election_event_id: EVENT,
    };

    const SCOPE: BoxScope<'static> = BoxScope {
        tenant_id: TENANT,
        election_event_id: EVENT,
        election_id: ELECTION,
        area_id: AREA,
    };

    fn ballot_style() -> BallotStyle {
        BallotStyle {
            contests: vec![get_test_contest()],
            ..get_writein_ballot_style()
        }
    }

    /// A synthetic ballot cast directly under `policy`: its full ballot
    /// hash and stored content, as the cast checks and stores them.
    fn synthetic_ballot(policy: &ContestEncryptionPolicy) -> (String, String) {
        let contests = vec![get_test_decoded_vote_contest()];
        let style = ballot_style();
        match policy {
            ContestEncryptionPolicy::SINGLE_CONTEST => {
                let encrypted = encrypt_decoded_contest(&RistrettoCtx, &contests, &style);
                let ballot = encrypted.unwrap();
                let signed = SignedHashableBallot::try_from(&ballot).unwrap();
                let hashable = HashableBallot::try_from(&signed).unwrap();
                let hash = hash_ballot(&hashable).unwrap();
                (hash, serde_json::to_string(&signed).unwrap())
            }
            ContestEncryptionPolicy::MULTIPLE_CONTESTS => {
                let encrypted = encrypt_decoded_multi_contest(&RistrettoCtx, &contests, &style);
                let ballot = encrypted.unwrap();
                let signed = SignedHashableMultiBallot::try_from(&ballot).unwrap();
                let hashable = HashableMultiBallot::try_from(&signed).unwrap();
                let hash = hash_multi_ballot(&hashable).unwrap();
                (hash, serde_json::to_string(&signed).unwrap())
            }
        }
    }

    fn inner_format(policy: &ContestEncryptionPolicy) -> &'static str {
        match policy {
            ContestEncryptionPolicy::SINGLE_CONTEST => "hashable-ballot",
            ContestEncryptionPolicy::MULTIPLE_CONTESTS => "hashable-multi-ballot",
        }
    }

    fn cast(ballot_id: &str, format: &str, content: &str) -> DirectCastEvidence {
        DirectCastEvidence {
            election_id: ELECTION.to_string(),
            area_id: AREA.to_string(),
            ballot_id: ballot_id.to_string(),
            format: format.to_string(),
            content: content.to_string(),
            status: BallotStatus::Valid,
        }
    }

    /// A directly cast plaintext ballot under `policy`.
    fn plaintext_cast(policy: &ContestEncryptionPolicy) -> DirectCastEvidence {
        let (hash, content) = synthetic_ballot(policy);
        cast(&hash, inner_format(policy), &content)
    }

    /// The envelope of a ballot sealed to `event`'s key: what the row
    /// stores, never opened here.
    fn envelope(event: &str, ballot_id: &str, inner: &str) -> String {
        let mut sealed = vec![0u8; MIN_SEALED_LEN];
        sealed[0] = SEALED_VERSION;
        sealed[1] = 0x04;
        SealedBallot {
            v: ENVELOPE_VERSION,
            key_id: key_id(TENANT, event).unwrap(),
            key_version: 1,
            inner_format: inner.to_string(),
            ballot_id: ballot_id.to_string(),
            cast_vote_hash: format!("{ballot_id}{}", "0".repeat(64)),
            sealed: STANDARD.encode(sealed),
        }
        .to_content()
        .unwrap()
    }

    /// A directly cast sealed ballot under `policy`.
    fn sealed_cast(policy: &ContestEncryptionPolicy) -> DirectCastEvidence {
        let (hash, _) = synthetic_ballot(policy);
        let inner = inner_format(policy);
        cast(&hash, &sealed_format(inner), &envelope(EVENT, &hash, inner))
    }

    fn bound(
        cast: &DirectCastEvidence,
        typed: &str,
        form: StoredForm<'_>,
        policy: &ContestEncryptionPolicy,
    ) -> Result<(), UnavailableReason> {
        let content_matches_hash = super::super::content_matches_hash;
        bound_to_hash(cast, typed, form, policy, content_matches_hash)
    }

    fn contest_area() -> TallySessionContest {
        TallySessionContest {
            id: "synthetic-contest-area".to_string(),
            tenant_id: TENANT.to_string(),
            election_event_id: EVENT.to_string(),
            area_id: AREA.to_string(),
            contest_id: Some(get_test_contest().id),
            session_id: BASE,
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            tally_session_id: "synthetic-session".to_string(),
            election_id: ELECTION.to_string(),
        }
    }

    /// What the ballot gives the contest area, as the boards hold it.
    fn area_ciphertext(
        cast: &DirectCastEvidence,
        policy: &ContestEncryptionPolicy,
    ) -> BoardCiphertext {
        area_ballot(&cast.content, policy, &contest_area())
            .unwrap()
            .into_ciphertext()
    }

    fn entry(ballot_id: &str, disposition: SealDisposition, weight: u64) -> SealEntry {
        SealEntry {
            ballot_hash: [7u8; 64],
            ballot_id: ballot_id.to_string(),
            disposition,
            weight,
            channel: "ONLINE".to_string(),
        }
    }

    fn seal_of(entries: Vec<SealEntry>) -> BuiltSeal {
        build(BallotBoxSealManifest {
            format: SEAL_FORMAT_V3.to_string(),
            tenant_id: TENANT.to_string(),
            election_event_id: EVENT.to_string(),
            election_id: ELECTION.to_string(),
            area_id: AREA.to_string(),
            closed_at: 1,
            grace_deadline: 2,
            sealed_at: 3,
            close_request_id: None,
            eligible_voters: 2,
            entries,
        })
        .unwrap()
    }

    #[test]
    fn a_full_hash_with_one_signed_receipt_resolves_through_it() {
        for receipts in RECEIPTS {
            assert_eq!(full_hash_source(1, &receipts), HashSource::SignedReceipt);
        }
    }

    #[test]
    fn only_an_event_without_receipts_resolves_a_direct_cast() {
        assert_eq!(
            full_hash_source(0, &ReceiptsPolicy::DISABLED),
            HashSource::DirectCast
        );
        // An event that signs receipts names ballots only through them.
        assert_eq!(
            full_hash_source(0, &ReceiptsPolicy::SIGNED_BY_BALLOT_BOX),
            HashSource::Unresolved
        );
        // Two received ballots with one hash name neither.
        for receipts in RECEIPTS {
            assert_eq!(full_hash_source(2, &receipts), HashSource::Unresolved);
        }
    }

    #[test]
    fn a_plaintext_direct_cast_is_bound_by_its_content_under_both_policies() {
        for policy in POLICIES {
            let ballot = plaintext_cast(&policy);
            let typed = ballot.ballot_id.clone();
            assert_eq!(
                bound(&ballot, &typed, StoredForm::Plaintext, &policy),
                Ok(())
            );

            // Read under the other contest encryption policy it hashes to
            // nothing the row names.
            let other = POLICIES.into_iter().find(|other| other != &policy);
            let other = other.unwrap();
            assert_eq!(
                bound(&ballot, &typed, StoredForm::Plaintext, &other),
                Err(UnavailableReason::Inconsistent)
            );

            // Another ballot's content under this row's Ballot ID.
            let (_, foreign) = synthetic_ballot(&policy);
            let swapped = cast(&typed, inner_format(&policy), &foreign);
            assert_eq!(
                bound(&swapped, &typed, StoredForm::Plaintext, &policy),
                Err(UnavailableReason::Inconsistent)
            );

            // A sealed row in an event that does not seal is not the ballot.
            let sealed = sealed_cast(&policy);
            let typed = sealed.ballot_id.clone();
            assert_eq!(
                bound(&sealed, &typed, StoredForm::Plaintext, &policy),
                Err(UnavailableReason::Inconsistent)
            );
        }
    }

    #[test]
    fn a_sealed_direct_cast_is_bound_by_its_envelope_without_opening_it() {
        for policy in POLICIES {
            let ballot = sealed_cast(&policy);
            let typed = ballot.ballot_id.clone();
            assert_eq!(bound(&ballot, &typed, SEALED, &policy), Ok(()));

            let inner = inner_format(&policy);
            // Sealed to another event's key.
            let elsewhere = cast(
                &typed,
                &sealed_format(inner),
                &envelope(OTHER_EVENT, &typed, inner),
            );
            assert_eq!(
                bound(&elsewhere, &typed, SEALED, &policy),
                Err(UnavailableReason::Inconsistent)
            );
            // The envelope of another Ballot ID under this row's.
            let other_id = "cd".repeat(32);
            let moved = cast(
                &typed,
                &sealed_format(inner),
                &envelope(EVENT, &other_id, inner),
            );
            assert_eq!(
                bound(&moved, &typed, SEALED, &policy),
                Err(UnavailableReason::Inconsistent)
            );
            // Plaintext in an event that seals.
            let plaintext = plaintext_cast(&policy);
            let typed = plaintext.ballot_id.clone();
            assert_eq!(
                bound(&plaintext, &typed, SEALED, &policy),
                Err(UnavailableReason::Inconsistent)
            );
        }
    }

    #[test]
    fn a_direct_cast_is_named_only_by_its_own_hash_and_only_when_valid() {
        let policy = ContestEncryptionPolicy::SINGLE_CONTEST;
        let ballot = plaintext_cast(&policy);
        // A short Ballot ID, or another hash, never names it.
        for typed in ["FTBE-MHRX".to_string(), "ab".repeat(32)] {
            assert_eq!(
                bound(&ballot, &typed, StoredForm::Plaintext, &policy),
                Err(UnavailableReason::Unresolved)
            );
        }
        let typed = ballot.ballot_id.clone();
        for status in [BallotStatus::Pending, BallotStatus::Rejected] {
            let uncounted = DirectCastEvidence {
                status,
                ..ballot.clone()
            };
            assert_eq!(
                bound(&uncounted, &typed, StoredForm::Plaintext, &policy),
                Err(UnavailableReason::NotCast)
            );
        }
    }

    #[test]
    fn a_readable_direct_cast_is_included_only_from_the_expected_batches() {
        for policy in POLICIES {
            let ballot = plaintext_cast(&policy);
            let typed = ballot.ballot_id.clone();
            assert_eq!(
                bound(&ballot, &typed, StoredForm::Plaintext, &policy),
                Ok(())
            );
            let mine = area_ciphertext(&ballot, &policy);
            let other = area_ciphertext(&plaintext_cast(&policy), &policy);
            let base = i64::from(BASE);
            // The run recorded posting batches 40 and 42.
            let expected = posted_batches(base, Some(0b101));
            let expected = Some(expected.as_slice());
            let evidence = |boards: &[(i64, Option<Vec<BoardCiphertext>>)]| {
                board_evidence(Some(&mine), expected, boards)
            };

            let counted = [
                (base, Some(vec![other.clone()])),
                (base + 2, Some(vec![mine.clone()])),
            ];
            assert_eq!(decide(&[evidence(&counted)]), Inclusion::Included);

            // An unrelated tally's boards: complete, without the ballot.
            let unrelated = [
                (base, Some(vec![other.clone()])),
                (base + 2, Some(Vec::new())),
            ];
            assert_eq!(decide(&[evidence(&unrelated)]), Inclusion::Absent);

            // On the area's batch 41, which the run did not record posting.
            let extra = [
                (base, Some(vec![other.clone()])),
                (base + 1, Some(vec![mine.clone()])),
                (base + 2, Some(vec![])),
            ];
            assert_eq!(
                decide(&[evidence(&extra)]),
                Inclusion::Unavailable(UnavailableReason::Inconsistent)
            );

            // An expected batch is missing or unreadable.
            let missing = [(base, Some(vec![other.clone()]))];
            let unreadable = [(base, Some(vec![other.clone()])), (base + 2, None)];
            for boards in [&missing[..], &unreadable[..]] {
                assert_eq!(
                    decide(&[evidence(boards)]),
                    Inclusion::Unavailable(UnavailableReason::Incomplete)
                );
            }

            // A run that recorded no batches proves nothing from its boards.
            assert_eq!(
                decide(&[board_evidence(Some(&mine), None, &counted)]),
                Inclusion::Unavailable(UnavailableReason::NoEvidence)
            );
        }
    }

    #[test]
    fn a_sealed_direct_cast_is_included_only_from_the_runs_counted_manifest() {
        for policy in POLICIES {
            let ballot = sealed_cast(&policy);
            let typed = ballot.ballot_id.clone();
            assert_eq!(bound(&ballot, &typed, SEALED, &policy), Ok(()));

            let counted = seal_of(vec![entry(&typed, SealDisposition::Counted, 1)]);
            let recorded = hex::encode(counted.hash);
            let evidence = seal_evidence(&recorded, Some(&counted.bytes), SCOPE, &typed);
            assert_eq!(decide(&[evidence]), Inclusion::Included);

            // Replaced in the box: the run did not count it.
            let replaced = seal_of(vec![entry(&typed, SealDisposition::Replaced, 0)]);
            let recorded = hex::encode(replaced.hash);
            let evidence = seal_evidence(&recorded, Some(&replaced.bytes), SCOPE, &typed);
            assert_eq!(decide(&[evidence]), Inclusion::Absent);

            // The seal another tally recorded is not this run's.
            let unrelated = seal_of(vec![]);
            let recorded = hex::encode(unrelated.hash);
            let evidence = seal_evidence(&recorded, Some(&counted.bytes), SCOPE, &typed);
            assert_eq!(
                decide(&[evidence]),
                Inclusion::Unavailable(UnavailableReason::Inconsistent)
            );

            // No stored seal: nothing to answer from.
            let evidence = seal_evidence(&recorded, None, SCOPE, &typed);
            assert_eq!(
                decide(&[evidence]),
                Inclusion::Unavailable(UnavailableReason::Incomplete)
            );

            // A run that kept no seal for a sealed ballot's area.
            assert_eq!(
                decide(&[AreaEvidence::Sealed]),
                Inclusion::Unavailable(UnavailableReason::Sealed)
            );
        }
    }
}
