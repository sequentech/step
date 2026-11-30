// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! A valid signature must bind the exact ballot, election and serialized
//! content. Each rejection starts from a signature that verifies successfully.

#![cfg(feature = "default_features")]

use cryptography::utils::serialization::Serializable;
use sequent_core::ballot::{
    ballot_voter_signing_bytes,
    sign_hashable_ballot_with_ephemeral_voter_signing_key,
    verify_ballot_signature, AuditableBallot, BallotStyle, HashableBallot,
    SignedHashableBallot, TYPES_VERSION,
};
use sequent_core::encrypt::{
    encrypt_decoded_contest, encrypt_decoded_multi_contest,
    recreate_encrypt_cyphertext, DEFAULT_PUBLIC_KEY_RISTRETTO_STR,
};
use sequent_core::fixtures::ballot_codec::get_test_contest;
use sequent_core::multi_ballot::{
    multi_ballot_voter_signing_bytes,
    sign_hashable_multi_ballot_with_ephemeral_voter_signing_key,
    verify_multi_ballot_signature, AuditableMultiBallot, HashableMultiBallot,
    RawHashableMultiBallot, SignedHashableMultiBallot,
};
use sequent_core::plaintext::{
    map_to_decoded_contest, map_to_decoded_multi_contest, DecodedVoteChoice,
    DecodedVoteContest,
};
use serde_json::json;
use voting_crypto::RistrettoCtx;

#[path = "support/borsh.rs"]
mod wire;

const BALLOT: &str = "fixture-ballot";
const ELECTION: &str = "fixture-election";

fn unsigned_multi_ballot() -> HashableMultiBallot {
    HashableMultiBallot {
        version: TYPES_VERSION,
        issue_date: "2026-09-12T10:00:00Z".into(),
        contests: "synthetic-serialized-contests".into(),
        config: "fixture-style".into(),
        ballot_style_hash: "synthetic-style-hash".into(),
    }
}

fn signed_multi_ballot() -> SignedHashableMultiBallot {
    let ballot = unsigned_multi_ballot();
    let signature =
        sign_hashable_multi_ballot_with_ephemeral_voter_signing_key(
            BALLOT, ELECTION, &ballot,
        )
        .unwrap();
    SignedHashableMultiBallot {
        version: ballot.version,
        issue_date: ballot.issue_date,
        contests: ballot.contests,
        config: ballot.config,
        ballot_style_hash: ballot.ballot_style_hash,
        voter_signing_pk: Some(signature.public_key),
        voter_ballot_signature: Some(signature.signature),
        voter_credential: None,
    }
}

#[test]
fn multi_ballot_signatures_reject_replay_and_every_changed_signed_field() {
    let signed = signed_multi_ballot();
    assert!(verify_multi_ballot_signature(BALLOT, ELECTION, &signed)
        .unwrap()
        .is_some());
    assert!(
        verify_multi_ballot_signature("another-ballot", ELECTION, &signed)
            .is_err()
    );
    assert!(
        verify_multi_ballot_signature(BALLOT, "another-election", &signed)
            .is_err()
    );

    for field in [
        "issue_date",
        "contests",
        "config",
        "ballot_style_hash",
        "version",
    ] {
        let mut altered = serde_json::to_value(&signed).unwrap();
        altered[field] = if field == "version" {
            json!(TYPES_VERSION + 1)
        } else {
            json!("tampered")
        };
        let altered = serde_json::from_value(altered).unwrap();
        assert!(
            verify_multi_ballot_signature(BALLOT, ELECTION, &altered).is_err(),
            "signature did not bind {field}"
        );
    }
}

#[test]
fn malformed_signature_material_is_an_error_not_an_unsigned_result() {
    let signed = signed_multi_ballot();
    assert!(verify_multi_ballot_signature(BALLOT, ELECTION, &signed)
        .unwrap()
        .is_some());
    for field in ["voter_signing_pk", "voter_ballot_signature"] {
        // Removing either half of a valid signature must not downgrade it to
        // the unsigned result. Only the absence of both fields means unsigned.
        let mut partial = signed.clone();
        if field == "voter_signing_pk" {
            partial.voter_signing_pk = None;
        } else {
            partial.voter_ballot_signature = None;
        }
        assert_eq!(
            verify_multi_ballot_signature(BALLOT, ELECTION, &partial)
                .err()
                .expect("reject incomplete signature material"),
            "Incomplete ballot signature: public key and signature must both be present"
        );
        for malformed in ["", "!invalid-base64", "AAAA"] {
            let mut altered = serde_json::to_value(&signed).unwrap();
            altered[field] = json!(malformed);
            let altered = serde_json::from_value(altered).unwrap();
            assert!(
                verify_multi_ballot_signature(BALLOT, ELECTION, &altered)
                    .is_err(),
                "accepted malformed {field}"
            );
        }
    }

    // The helper reports absence; callers decide whether their protocol permits
    // unsigned ballots. None is deliberately distinct from a verified signature.
    let mut unsigned = signed;
    unsigned.voter_signing_pk = None;
    unsigned.voter_ballot_signature = None;
    assert!(verify_multi_ballot_signature(BALLOT, ELECTION, &unsigned)
        .unwrap()
        .is_none());
}

#[test]
fn single_contest_signatures_bind_identity_and_content_too() {
    let template = unsigned_multi_ballot();
    let ballot = HashableBallot {
        version: template.version,
        issue_date: template.issue_date,
        contests: vec![template.contests],
        config: template.config,
        ballot_style_hash: template.ballot_style_hash,
    };
    let signature = sign_hashable_ballot_with_ephemeral_voter_signing_key(
        BALLOT, ELECTION, &ballot,
    )
    .unwrap();
    let signed = SignedHashableBallot {
        version: ballot.version,
        issue_date: ballot.issue_date,
        contests: ballot.contests,
        config: ballot.config,
        ballot_style_hash: ballot.ballot_style_hash,
        voter_signing_pk: Some(signature.public_key),
        voter_ballot_signature: Some(signature.signature),
        voter_credential: None,
    };
    assert!(verify_ballot_signature(BALLOT, ELECTION, &signed)
        .unwrap()
        .is_some());
    for missing_key in [true, false] {
        let mut partial = signed.clone();
        if missing_key {
            partial.voter_signing_pk = None;
        } else {
            partial.voter_ballot_signature = None;
        }
        assert_eq!(
            verify_ballot_signature(BALLOT, ELECTION, &partial)
                .err()
                .expect("reject incomplete signature material"),
            "Incomplete ballot signature: public key and signature must both be present"
        );
    }
    // Preserve the genuinely unsigned control alongside both rejected pairs.
    let mut unsigned = signed.clone();
    unsigned.voter_signing_pk = None;
    unsigned.voter_ballot_signature = None;
    assert!(verify_ballot_signature(BALLOT, ELECTION, &unsigned)
        .unwrap()
        .is_none());
    assert!(
        verify_ballot_signature("another-ballot", ELECTION, &signed).is_err()
    );
    assert!(
        verify_ballot_signature(BALLOT, "another-election", &signed).is_err()
    );

    for field in [
        "issue_date",
        "contests",
        "config",
        "ballot_style_hash",
        "version",
        "voter_signing_pk",
        "voter_ballot_signature",
    ] {
        let mut altered = serde_json::to_value(&signed).unwrap();
        altered[field] = match field {
            "version" => json!(TYPES_VERSION + 1),
            "contests" => json!(["tampered"]),
            _ => json!("tampered"),
        };
        assert!(
            verify_ballot_signature(
                BALLOT,
                ELECTION,
                &serde_json::from_value(altered).unwrap()
            )
            .is_err(),
            "accepted changed {field}"
        );
    }
}

/// The voting portal's WebCrypto key: ECDSA P-256 with SHA-256, the public
/// key as its uncompressed point and the signature as `r || s`.
fn p256_signed<T>(
    signing_bytes: impl Fn(&T) -> Result<Vec<u8>, String>,
    ballot: &T,
) -> (String, String) {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use p256::ecdsa::signature::Signer as _;
    let key = p256::ecdsa::SigningKey::from_slice(&[5; 32]).unwrap();
    let signature: p256::ecdsa::Signature =
        key.sign(&signing_bytes(ballot).unwrap());
    (
        STANDARD.encode(key.verifying_key().to_sec1_bytes()),
        STANDARD.encode(signature.to_bytes()),
    )
}

#[test]
fn browser_keys_sign_single_and_multi_contest_ballots() {
    let multi = unsigned_multi_ballot();
    let (public_key, signature) = p256_signed(
        |ballot| multi_ballot_voter_signing_bytes(BALLOT, ELECTION, ballot),
        &multi,
    );
    let signed_multi = SignedHashableMultiBallot {
        voter_signing_pk: Some(public_key),
        voter_ballot_signature: Some(signature),
        ..signed_multi_ballot()
    };
    assert!(
        verify_multi_ballot_signature(BALLOT, ELECTION, &signed_multi)
            .unwrap()
            .is_some()
    );
    assert!(verify_multi_ballot_signature(
        "another-ballot",
        ELECTION,
        &signed_multi
    )
    .is_err());
    let mut changed = signed_multi.clone();
    changed.contests = "tampered".into();
    assert!(verify_multi_ballot_signature(BALLOT, ELECTION, &changed).is_err());

    let single = HashableBallot {
        version: multi.version,
        issue_date: multi.issue_date,
        contests: vec![multi.contests],
        config: multi.config,
        ballot_style_hash: multi.ballot_style_hash,
    };
    let (public_key, signature) = p256_signed(
        |ballot| ballot_voter_signing_bytes(BALLOT, ELECTION, ballot),
        &single,
    );
    let signed = SignedHashableBallot {
        version: single.version,
        issue_date: single.issue_date.clone(),
        contests: single.contests.clone(),
        config: single.config.clone(),
        ballot_style_hash: single.ballot_style_hash.clone(),
        voter_signing_pk: Some(public_key),
        voter_ballot_signature: Some(signature),
        voter_credential: None,
    };
    assert!(verify_ballot_signature(BALLOT, ELECTION, &signed)
        .unwrap()
        .is_some());
    assert!(
        verify_ballot_signature(BALLOT, "another-election", &signed).is_err()
    );
    let mut changed = signed.clone();
    changed.issue_date = "tampered".into();
    assert!(verify_ballot_signature(BALLOT, ELECTION, &changed).is_err());
}

fn ballot_input() -> (BallotStyle, Vec<DecodedVoteContest>) {
    let contest = get_test_contest();
    let vote = DecodedVoteContest {
        contest_id: contest.id.clone(),
        is_explicit_invalid: false,
        is_decline_to_vote: false,
        is_blank_ballot: false,
        invalid_errors: vec![],
        invalid_alerts: vec![],
        choices: contest
            .candidates
            .iter()
            .enumerate()
            .map(|(index, candidate)| DecodedVoteChoice {
                id: candidate.id.clone(),
                selected: if index == 0 { 0 } else { -1 },
                write_in_text: None,
            })
            .collect(),
    };
    let style = serde_json::from_value(json!({
        "id": "fixture-style", "tenant_id": "fixture-tenant",
        "election_event_id": "fixture-event", "election_id": ELECTION,
        "area_id": "fixture-area", "contests": [contest],
        "public_key": {"public_key": DEFAULT_PUBLIC_KEY_RISTRETTO_STR, "is_demo": true}
    })).unwrap();
    (style, vec![vote])
}

#[test]
fn cryptographic_ballot_records_reject_truncation_and_propagate_sink_errors() {
    let (style, votes) = ballot_input();
    let single =
        encrypt_decoded_contest(&RistrettoCtx, &votes, &style).unwrap();
    let audit = single.deserialize_contests().unwrap();
    let signed = SignedHashableBallot::try_from(&single).unwrap();
    let public = HashableBallot::try_from(&signed).unwrap();
    let raw =
        sequent_core::ballot::RawHashableBallot::try_from(&public).unwrap();

    // Start with real, valid synthetic ciphertext/proof/scalar records. Cutting
    // every byte exercises failures in each nested cryptographic component, not
    // just the outer Base64 parser. Explicit wire vectors live in the codec tests.
    wire::assert_canonical_contract(&audit[0], &audit[0].ser());
    wire::assert_canonical_contract(&raw, &raw.ser());
    wire::assert_writer_contract(&public, &borsh::to_vec(&public).unwrap());

    let multi =
        encrypt_decoded_multi_contest(&RistrettoCtx, &votes, &style).unwrap();
    let audit = multi.deserialize_contests().unwrap();
    let public = HashableMultiBallot::try_from(&multi).unwrap();
    let raw = RawHashableMultiBallot::try_from(&public).unwrap();
    wire::assert_canonical_contract(&audit, &audit.ser());
    wire::assert_canonical_contract(&raw, &raw.ser());
    wire::assert_writer_contract(&public, &borsh::to_vec(&public).unwrap());
}

#[test]
fn multi_ballot_hashing_rejects_malformed_contests_instead_of_hashing_the_text()
{
    use sequent_core::encrypt::{hash_multi_ballot, hash_multi_ballot_sha512};
    let (style, votes) = ballot_input();
    let audit =
        encrypt_decoded_multi_contest(&RistrettoCtx, &votes, &style).unwrap();
    let mut public = HashableMultiBallot::try_from(&audit).unwrap();
    assert_eq!(hash_multi_ballot(&public).unwrap(), audit.ballot_hash);
    hash_multi_ballot_sha512(&public).unwrap();
    for malformed in ["!invalid-base64", "AAAA"] {
        public.contests = malformed.into();
        assert!(public.deserialize_contests().is_err());
        assert!(hash_multi_ballot(&public).is_err());
        assert!(hash_multi_ballot_sha512(&public).is_err());
    }
}

#[test]
fn auditable_multi_ballots_preserve_selection_but_strip_private_replication_data(
) {
    let (style, votes) = ballot_input();
    let ballot =
        encrypt_decoded_multi_contest(&RistrettoCtx, &votes, &style).unwrap();
    let decoded = map_to_decoded_multi_contest(&ballot).unwrap();
    assert_eq!(decoded[0].choices, votes[0].choices);

    let auditable = ballot.deserialize_contests().unwrap();
    let hashable = HashableMultiBallot::try_from(&ballot).unwrap();
    let public = hashable.deserialize_contests().unwrap();
    assert_eq!(public.contest_ids, vec![votes[0].contest_id.clone()]);
    assert_eq!(public.ciphertext, auditable.choice.ciphertext);
    assert_eq!(public.ciphertext, auditable.choice.ciphertext);
    let raw = RawHashableMultiBallot::try_from(&hashable).unwrap();
    assert_eq!(raw.contests, public);

    let signed = SignedHashableMultiBallot::try_from(&ballot).unwrap();
    assert_eq!(signed.deserialize_contests().unwrap(), public);
    assert_eq!(
        SignedHashableMultiBallot::serialize_contests(&public).unwrap(),
        hashable.contests
    );
    assert_eq!(
        AuditableMultiBallot::serialize_contests(&auditable).unwrap(),
        ballot.contests
    );

    let mut invalid = ballot.clone();
    invalid.version = TYPES_VERSION + 1;
    assert!(HashableMultiBallot::try_from(&invalid).is_err());
    assert!(SignedHashableMultiBallot::try_from(&invalid).is_err());
    invalid = ballot;
    invalid.contests = "!invalid".into();
    assert!(HashableMultiBallot::try_from(&invalid).is_err());
    assert!(map_to_decoded_multi_contest(&invalid).is_err());
}

#[test]
fn single_contest_audits_reproduce_ciphertext_from_disclosed_randomness() {
    let (style, votes) = ballot_input();
    let ballot =
        encrypt_decoded_contest(&RistrettoCtx, &votes, &style).unwrap();
    let original = ballot.deserialize_contests().unwrap();
    let reproduced =
        recreate_encrypt_cyphertext(&RistrettoCtx, &ballot).unwrap();
    assert_eq!(reproduced[0], original[0].choice);
    // The single-contest wire format uses candidate-id order. The input fixture
    // is deliberately unsorted, so compare with the independently sorted input.
    let mut expected_choices = votes[0].choices.clone();
    expected_choices.sort_by(|left, right| left.id.cmp(&right.id));
    assert_eq!(
        map_to_decoded_contest(&ballot).unwrap()[0].choices,
        expected_choices
    );
    assert_eq!(
        AuditableBallot::serialize_contests(&original).unwrap(),
        ballot.contests
    );

    let mut invalid = ballot.clone();
    invalid.config.public_key = None;
    assert!(recreate_encrypt_cyphertext(&RistrettoCtx, &invalid).is_err());
    invalid = ballot.clone();
    invalid.contests.clear();
    assert!(recreate_encrypt_cyphertext(&RistrettoCtx, &invalid).is_err());
    invalid = ballot;
    invalid.contests[0] = "!invalid".into();
    assert!(recreate_encrypt_cyphertext(&RistrettoCtx, &invalid).is_err());
}

#[test]
fn public_single_ballot_payloads_preserve_proofs_and_reject_malformed_contests()
{
    use sequent_core::encrypt::hash_ballot;

    let (style, votes) = ballot_input();
    let audit = encrypt_decoded_contest(&RistrettoCtx, &votes, &style).unwrap();
    let original = audit.deserialize_contests().unwrap();
    let signed = SignedHashableBallot::try_from(&audit).unwrap();
    let hashable = HashableBallot::try_from(&signed).unwrap();
    let public = signed.deserialize_contests().unwrap();
    assert_eq!(public[0].contest_ids, vec![votes[0].contest_id.clone()]);
    assert_eq!(public[0].ciphertext, original[0].choice.ciphertext);
    assert_eq!(public[0].ciphertext, original[0].choice.ciphertext);
    assert_eq!(
        SignedHashableBallot::serialize_contests(&public).unwrap(),
        hashable.contests
    );
    assert_eq!(hash_ballot(&hashable).unwrap(), audit.ballot_hash);

    // Both invalid Base64 and syntactically valid but truncated Borsh must
    // fail. Otherwise a caller could hash or publish a partial public ballot.
    for malformed in ["!invalid", "AAAA"] {
        let mut invalid = hashable.clone();
        invalid.contests[0] = malformed.into();
        assert!(invalid.deserialize_contests().is_err());
        assert!(hash_ballot(&invalid).is_err());
    }
}

#[test]
fn unsupported_versions_cannot_be_converted_from_single_or_multi_audits() {
    let (style, votes) = ballot_input();
    let mut single =
        encrypt_decoded_contest(&RistrettoCtx, &votes, &style).unwrap();
    let mut public = SignedHashableBallot::try_from(&single).unwrap();
    assert!(HashableBallot::try_from(&public).is_ok());
    single.version = TYPES_VERSION + 1;
    assert!(SignedHashableBallot::try_from(&single)
        .unwrap_err()
        .to_string()
        .contains("Unexpected version"));
    public.version = TYPES_VERSION + 1;
    assert!(public.deserialize_contests().is_err());

    let multi =
        encrypt_decoded_multi_contest(&RistrettoCtx, &votes, &style).unwrap();
    let mut public = SignedHashableMultiBallot::try_from(&multi).unwrap();
    assert!(public.deserialize_contests().is_ok());
    public.version = TYPES_VERSION + 1;
    assert!(public.deserialize_contests().is_err());
}

#[test]
fn malformed_audit_payloads_are_errors_at_both_publication_and_display_boundaries(
) {
    let (style, votes) = ballot_input();
    let single =
        encrypt_decoded_contest(&RistrettoCtx, &votes, &style).unwrap();
    let multi =
        encrypt_decoded_multi_contest(&RistrettoCtx, &votes, &style).unwrap();
    assert!(map_to_decoded_contest(&single).is_ok());
    assert!(map_to_decoded_multi_contest(&multi).is_ok());
    for malformed in ["!invalid", "AAAA"] {
        let mut invalid = single.clone();
        invalid.contests[0] = malformed.into();
        assert!(SignedHashableBallot::try_from(&invalid).is_err());
        assert!(map_to_decoded_contest(&invalid)
            .unwrap_err()
            .contains("Error deserializing auditable ballot contest"));
        let mut invalid = multi.clone();
        invalid.contests = malformed.into();
        assert!(SignedHashableMultiBallot::try_from(&invalid).is_err());
        assert!(map_to_decoded_multi_contest(&invalid)
            .unwrap_err()
            .contains("Error deserializing auditable multi ballot contest"));
    }
}

#[test]
fn audit_plaintext_with_an_invalid_envelope_cannot_be_displayed_as_a_vote() {
    let (style, votes) = ballot_input();
    let mut single =
        encrypt_decoded_contest(&RistrettoCtx, &votes, &style).unwrap();
    let mut multi =
        encrypt_decoded_multi_contest(&RistrettoCtx, &votes, &style).unwrap();
    assert!(map_to_decoded_contest(&single).is_ok());
    assert!(map_to_decoded_multi_contest(&multi).is_ok());
    // Keep valid canonical encoding, contest identities, ciphertext and proofs. Only the
    // disclosed plaintext length is impossible for the 30-byte envelope.
    let mut contests = single.deserialize_contests().unwrap();
    contests[0].choice.plaintext[0] = 30;
    single.contests = AuditableBallot::serialize_contests(&contests).unwrap();
    assert!(map_to_decoded_contest(&single).is_err());
    let mut contests = multi.deserialize_contests().unwrap();
    contests.choice.plaintext[0] = 30;
    multi.contests =
        AuditableMultiBallot::serialize_contests(&contests).unwrap();
    assert!(map_to_decoded_multi_contest(&multi)
        .unwrap_err()
        .contains("Invalid audit opening"));
}

#[test]
fn encryption_rejects_ballot_flags_disabled_by_the_election() {
    use sequent_core::ballot::{
        BlankBallotsPolicy, DeclineToVotePolicy, ElectionPresentation,
    };
    use sequent_core::encrypt::encode_to_plaintext_decoded_multi_contest;

    let (mut style, votes) = ballot_input();
    style.election_presentation = Some(ElectionPresentation {
        blank_ballots_policy: Some(BlankBallotsPolicy::DISABLED),
        decline_to_vote_policy: Some(DeclineToVotePolicy::DISABLED),
        ..Default::default()
    });
    assert!(
        encrypt_decoded_multi_contest(&RistrettoCtx, &votes, &style).is_ok()
    );
    for flag in ["decline", "blank"] {
        let mut invalid = votes.clone();
        invalid[0].is_decline_to_vote = flag == "decline";
        invalid[0].is_blank_ballot = flag == "blank";
        for choice in &mut invalid[0].choices {
            choice.selected = -1;
        }
        let encode =
            encode_to_plaintext_decoded_multi_contest(&invalid, &style)
                .unwrap_err();
        let encrypt =
            encrypt_decoded_multi_contest(&RistrettoCtx, &invalid, &style)
                .unwrap_err();
        for error in [encode, encrypt] {
            assert!(error
                .to_string()
                .contains("not enabled for this election"));
        }
    }
}

#[test]
fn multi_encryption_rejects_conflicting_ballot_flags_and_wrong_contest_sets() {
    use sequent_core::ballot::{BlankBallotsPolicy, DeclineToVotePolicy};
    use sequent_core::ballot_codec::multi_ballot::{
        BallotChoices, ContestChoices,
    };
    use sequent_core::encrypt::{
        encode_to_plaintext_decoded_multi_contest, encrypt_multi_ballot,
    };
    use sequent_core::types::ceremonies::CountingAlgType;

    let (mut style, mut votes) = ballot_input();
    style.election_presentation =
        Some(sequent_core::ballot::ElectionPresentation {
            blank_ballots_policy: Some(BlankBallotsPolicy::ENABLED),
            decline_to_vote_policy: Some(DeclineToVotePolicy::ENABLED),
            ..Default::default()
        });
    let mut second = style.contests[0].clone();
    second.id = "second-contest".into();
    style.contests.push(second);
    let mut second_vote = votes[0].clone();
    second_vote.contest_id = "second-contest".into();
    votes.push(second_vote);

    // Only one declined contest cannot represent a declined whole ballot.
    votes[0].is_decline_to_vote = true;
    assert!(encode_to_plaintext_decoded_multi_contest(&votes, &style).is_err());
    assert!(
        encrypt_decoded_multi_contest(&RistrettoCtx, &votes, &style).is_err()
    );
    votes[0].is_decline_to_vote = false;
    votes[0].is_blank_ballot = true;
    assert!(
        encrypt_decoded_multi_contest(&RistrettoCtx, &votes, &style).is_err()
    );
    for vote in &mut votes {
        vote.is_blank_ballot = true;
        vote.is_decline_to_vote = true;
    }
    assert!(
        encrypt_decoded_multi_contest(&RistrettoCtx, &votes, &style).is_err()
    );

    let original =
        ContestChoices::new(style.contests[0].id.clone(), vec![], false);
    for contests in [
        vec![],
        vec![original.clone(), original],
        vec![ContestChoices::new("unknown".into(), vec![], false)],
    ] {
        let choices = BallotChoices::new(
            false,
            false,
            contests,
            CountingAlgType::PluralityAtLarge,
        );
        assert!(encrypt_multi_ballot(&RistrettoCtx, &choices, &style).is_err());
    }
}
