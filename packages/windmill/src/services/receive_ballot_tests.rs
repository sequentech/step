// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use chrono::Duration;
use sequent_core::ballot_receipt::verify_received_ballot;
use voting_crypto::signing::VerificationKey;

fn envelope(public_key: Option<&str>, signature: Option<&str>) -> BallotEnvelope {
    BallotEnvelope {
        config: "style".into(),
        ballot_style_hash: "published-hash".into(),
        voter_signing_pk: public_key.map(str::to_owned),
        voter_ballot_signature: signature.map(str::to_owned),
    }
}

#[test]
fn only_events_with_signed_receipts_receive_ballots_and_never_by_telephone() {
    for channel in [
        VotingStatusChannel::ONLINE,
        VotingStatusChannel::KIOSK,
        VotingStatusChannel::EARLY_VOTING,
        VotingStatusChannel::TELEPHONE,
    ] {
        assert!(!must_be_received(&ReceiptsPolicy::DISABLED, channel));
        assert_eq!(
            must_be_received(&ReceiptsPolicy::SIGNED_BY_BALLOT_BOX, channel),
            channel != VotingStatusChannel::TELEPHONE,
            "{channel:?}"
        );
    }
}

#[test]
fn a_ballot_without_a_complete_voter_signature_is_refused() {
    assert_eq!(
        voter_signature(&envelope(Some("key"), Some("signature"))).unwrap(),
        ("key".to_string(), "signature".to_string())
    );
    for unsigned in [
        envelope(None, None),
        envelope(Some("key"), None),
        envelope(None, Some("signature")),
    ] {
        assert!(matches!(
            voter_signature(&unsigned),
            Err(CastVoteError::BallotVoterSignatureRequired)
        ));
    }
}

#[test]
fn a_ballot_of_another_ballot_style_is_refused() {
    let ballot = envelope(None, None);

    check_ballot_style_hash(&ballot, "published-hash").unwrap();
    assert!(matches!(
        check_ballot_style_hash(&ballot, "another-hash"),
        Err(CastVoteError::BallotStyleMismatch(message))
            if message.contains("published-hash") && message.contains("another-hash")
    ));
}

#[test]
fn a_ballot_style_that_does_not_parse_is_an_internal_error() {
    assert!(matches!(
        hash_published_ballot_eml("{}"),
        Err(CastVoteError::CheckStatusInternalFailed(_))
    ));
}

#[test]
fn the_envelope_reads_single_and_multi_contest_ballots() {
    for contests in [r#"["contest"]"#, r#""contests""#] {
        let content = format!(
            r#"{{"version":1,"issue_date":"today","contests":{contests},"config":"style",
                "ballot_style_hash":"hash","voter_signing_pk":"key","voter_ballot_signature":null}}"#
        );
        let envelope: BallotEnvelope = deserialize_str(&content).unwrap();

        assert_eq!(envelope.config, "style");
        assert_eq!(envelope.ballot_style_hash, "hash");
        assert_eq!(envelope.voter_signing_pk.as_deref(), Some("key"));
        assert_eq!(envelope.voter_ballot_signature, None);
    }
}

#[test]
fn the_received_time_is_signed_to_the_millisecond() {
    let time = Utc.timestamp_nanos(1_841_367_600_007_654_321);

    assert_eq!(
        format_signed_time(&truncate_to_milliseconds(time).unwrap()),
        "2028-05-08T03:00:00.007Z"
    );
}

#[test]
fn signed_times_keep_milliseconds_and_utc() {
    assert_eq!(
        format_signed_time(&Utc.timestamp_millis_opt(1_841_367_600_007).unwrap()),
        "2028-05-08T03:00:00.007Z"
    );
    assert_eq!(
        format_signed_time(&Utc.timestamp_millis_opt(1_841_367_600_000).unwrap()),
        "2028-05-08T03:00:00.000Z"
    );
}

#[test]
fn a_stored_ballot_reads_back_as_the_receipt_the_ballot_box_signed() {
    let signing_key = SigningKey::generate().unwrap();
    let voter_key = SigningKey::generate().unwrap();
    let voter_signing_pk = VerificationKey::from_sk(&voter_key)
        .unwrap()
        .to_b64_string()
        .unwrap();
    let voter_ballot_signature = voter_key.sign(b"ballot").unwrap().to_b64_string().unwrap();
    let (tenant, event, election) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let scope = ReceivedBallotScope {
        tenant_id: &tenant,
        election_event_id: &event,
        election_id: &election,
        ballot_hash: "ballot-hash",
    };
    let received_at = truncate_to_milliseconds(Utc::now()).unwrap();
    let received = sign_received(
        &signing_key,
        &scope,
        &voter_signing_pk,
        &voter_ballot_signature,
        &received_at,
    )
    .unwrap();
    let stored = StoredReceivedBallot {
        id: Uuid::new_v4().to_string(),
        election_event_id: event.to_string(),
        election_id: election.to_string(),
        area_id: Uuid::new_v4().to_string(),
        voter_id: "voter".into(),
        ballot_id: received.ballot_id.clone(),
        ballot_hash: "ballot-hash".into(),
        content: "ciphertext".into(),
        voter_signing_pk,
        voter_ballot_signature,
        received_at,
        key_id: received.statement.key_id.clone(),
        received_signature: received.received_signature.clone(),
        status: electoral_log::adapters::ballot_box_received::ReceivedStatus::Received,
        cast_at: None,
        cast_signature: None,
        cast_receipt_signature: None,
        tracking: None, tracked_at: None, vitrine: None,
    };

    let read_back = stored_receipt(&tenant, stored);
    assert_eq!(read_back, received);
    verify_received_ballot(&published_key(&signing_key).unwrap(), &read_back).unwrap();
}

#[test]
fn the_ballot_box_signs_a_receipt_voters_can_check_with_its_published_key() {
    let signing_key = SigningKey::generate().unwrap();
    let voter_key = SigningKey::generate().unwrap();
    let voter_signing_pk = VerificationKey::from_sk(&voter_key)
        .unwrap()
        .to_b64_string()
        .unwrap();
    let voter_ballot_signature = voter_key.sign(b"ballot").unwrap().to_b64_string().unwrap();
    let (tenant, event, election) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let scope = ReceivedBallotScope {
        tenant_id: &tenant,
        election_event_id: &event,
        election_id: &election,
        ballot_hash: "ballot-hash",
    };
    let received_at = truncate_to_milliseconds(Utc::now()).unwrap();

    let received = sign_received(
        &signing_key,
        &scope,
        &voter_signing_pk,
        &voter_ballot_signature,
        &received_at,
    )
    .unwrap();
    let later = sign_received(
        &signing_key,
        &scope,
        &voter_signing_pk,
        &voter_ballot_signature,
        &(received_at + Duration::milliseconds(1)),
    )
    .unwrap();

    let key = published_key(&signing_key).unwrap();
    assert_eq!(
        verify_received_ballot(&key, &received).unwrap(),
        received.ballot_id
    );
    assert_eq!(received.statement.tenant_id, tenant.to_string());
    assert_eq!(received.statement.election_event_id, event.to_string());
    assert_eq!(received.statement.election_id, election.to_string());
    assert_eq!(received.statement.ballot_hash, "ballot-hash");
    assert_eq!(received.statement.key_id, key.key_id);
    assert_ne!(received.ballot_id, later.ballot_id);
}

#[test]
fn a_malformed_voter_key_cannot_be_signed_for() {
    let signing_key = SigningKey::generate().unwrap();
    let (tenant, event, election) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let scope = ReceivedBallotScope {
        tenant_id: &tenant,
        election_event_id: &event,
        election_id: &election,
        ballot_hash: "ballot-hash",
    };

    assert!(matches!(
        sign_received(
            &signing_key,
            &scope,
            "not a key",
            "not a signature",
            &Utc::now()
        ),
        Err(CastVoteError::BallotSignFailed(_))
    ));
}

#[test]
fn private_received_envelope_drops_unsigned_identity_fields_without_changing_hash() {
    use sequent_core::ballot::{HashableBallot, SignedHashableBallot};
    use sequent_core::encrypt::hash_ballot;
    use sequent_core::types::vote_privacy::BallotIdentity;
    let raw=serde_json::json!({"version":sequent_core::ballot::TYPES_VERSION,
        "issue_date":"2028-05-08T03:00:00Z","contests":[],"config":"published-style", "ballot_style_hash":"published-hash",
        "voter_signing_pk":"public-key","voter_ballot_signature":"signature",
        "voter_id":"private-account","ip":"198.51.100.7","user_agent":"private device"}).to_string();
    let before: SignedHashableBallot = serde_json::from_str(&raw).unwrap();
    let stored = storage_ballot_content(&raw, BallotIdentity::Pseudonym, false).unwrap();
    let after: SignedHashableBallot = serde_json::from_str(&stored).unwrap();
    assert_eq!(before, after);
    assert_eq!(
        hash_ballot(&HashableBallot::try_from(&before).unwrap()).unwrap(),
        hash_ballot(&HashableBallot::try_from(&after).unwrap()).unwrap()
    );
    for forbidden in ["voter_id", "198.51.100.7", "private-account", "user_agent"] {
        assert!(!stored.contains(forbidden));
    }
    assert_eq!(
        storage_ballot_content(&raw, BallotIdentity::VoterId, false).unwrap(),
        raw
    );
    let mut multi: serde_json::Value = serde_json::from_str(&raw).unwrap();
    multi["contests"] = serde_json::json!("opaque encrypted contests");
    let clean =
        storage_ballot_content(&multi.to_string(), BallotIdentity::Pseudonym, true).unwrap();
    let typed: sequent_core::multi_ballot::SignedHashableMultiBallot =
        serde_json::from_str(&clean).unwrap();
    assert_eq!(typed.contests, "opaque encrypted contests");
    assert!(!clean.contains("private-account"));
}

mod tracking_v3 {
    use super::*;
    use crate::services::ballot_checks::public_part;
    use crate::services::insert_cast_vote::{device_head, stored_tracking, tracking_answer};
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use electoral_log::adapters::ballot_box_received::AuditedPublic;
    use electoral_log::vitrine::note::key_hash;
    use sequent_core::ballot::{AuditableBallot, HashableBallot, SignedHashableBallot};
    use sequent_core::encrypt::{
        encrypt_decoded_contest, encrypt_decoded_multi_contest, hash_ballot, hash_multi_ballot,
    };
    use sequent_core::fixtures::ballot_codec::{
        get_test_contest, get_test_decoded_vote_contest, get_writein_ballot_style,
    };
    use sequent_core::multi_ballot::{
        AuditableMultiBallot, HashableMultiBallot, SignedHashableMultiBallot,
    };
    use sequent_core::vrf::VrfSecretKey;
    use voting_crypto::RistrettoCtx;

    // spike/vectors-v43.json
    const ORIGIN: &str = "example.org/ballots";
    const LOG_TIME_KEY: &str = "fd1724385aa0c75b64fb78cd602fa1d991fdebf76b13c58ed702eac835e9f618";
    const ROOT: &str = "95f23ff119d0dd0ad4f0201aa43cd2fe9de892e214e45f6ab2a4cd7f3655b3fd";
    const HEAD_SIG: &str = "1e41cba010d81d9b0b9134d778e6fdcc74256b42d9535f3988c87d80d42b37e03f261f613ebbbfce611628cc9fd6f1ba3d69ae0a669362ef470566196a6fc60d";
    const LOG_KEY: &str = "66be7e332c7a453332bd9d0a7f7db055f5c5ef1a06ada66d98b39fb6810c473a";
    const HEAD_LOG_SIG: &str = "71004a90daac5d0b586f4689931bd68cf189968f4c5adb14dd93bc316678f74af4f660a60a9edd54067bfa13c8672e27139f96bd291121a0574e33a621879101";
    const HEAD_TIME: u64 = 1_793_001_700;
    const VRF_SECRET: &str = "0643cee9d93b438a2882ec6b92d602fb6477319a5b9ce83bde6db68511dc0246";

    fn vkey_text(alg: u8, key: &str) -> String {
        let key = hex::decode(key).unwrap();
        let mut data = vec![alg];
        data.extend_from_slice(&key);
        format!(
            "{ORIGIN}+{}+{}",
            hex::encode(key_hash(ORIGIN, alg, &key)),
            STANDARD.encode(data)
        )
    }

    fn log_time_vkey() -> String {
        vkey_text(0x04, LOG_TIME_KEY)
    }

    fn log_vkey() -> String {
        vkey_text(0x01, LOG_KEY)
    }

    /// The vector's head0, as the device sends the checkpoint note.
    fn head0_note() -> String {
        let key = hex::decode(LOG_TIME_KEY).unwrap();
        let mut line = key_hash(ORIGIN, 0x04, &key).to_vec();
        line.extend_from_slice(&HEAD_TIME.to_be_bytes());
        line.extend_from_slice(&hex::decode(HEAD_SIG).unwrap());
        let log_key = hex::decode(LOG_KEY).unwrap();
        let mut log_line = key_hash(ORIGIN, 0x01, &log_key).to_vec();
        log_line.extend_from_slice(&hex::decode(HEAD_LOG_SIG).unwrap());
        format!(
            "{ORIGIN}\n1234\n{}\n\n\u{2014} {ORIGIN} {}\n\u{2014} {ORIGIN} {}\n",
            STANDARD.encode(hex::decode(ROOT).unwrap()),
            STANDARD.encode(log_line),
            STANDARD.encode(line)
        )
    }

    #[test]
    fn a_fresh_head0_is_the_devices_and_a_stale_one_falls_back_to_the_box() {
        let vkey = log_time_vkey();
        let log = log_vkey();
        let note = head0_note();
        let device_head = |note: Option<&str>, origin: &str, vkey: &str, at: u64| {
            device_head(note, origin, &log, vkey, None, at).map(|(head, _)| head)
        };
        let fresh = device_head(Some(&note), ORIGIN, &vkey, HEAD_TIME + 600).unwrap();
        assert_eq!((fresh.size, fresh.time), (1234, HEAD_TIME));
        assert_eq!(hex::encode(fresh.root), ROOT);
        assert_eq!(hex::encode(fresh.log_sig), HEAD_LOG_SIG);
        // A head0 the log itself did not sign is not the log's.
        let unsigned: String = note
            .lines()
            .enumerate()
            .filter(|(i, _)| *i != 4)
            .map(|(_, line)| format!("{line}\n"))
            .collect();
        assert_eq!(device_head(Some(&unsigned), ORIGIN, &vkey, HEAD_TIME), None);
        // Older than 600 s, more than 60 s in the future, of another log or
        // changed: the ballot box uses its own latest checkpoint.
        assert_eq!(device_head(Some(&note), ORIGIN, &vkey, HEAD_TIME + 601), None);
        assert_eq!(device_head(Some(&note), ORIGIN, &vkey, HEAD_TIME - 61), None);
        assert_eq!(device_head(Some(&note), "example.org/events", &vkey, HEAD_TIME), None);
        let changed = note.replace("\n1234\n", "\n1235\n");
        assert_eq!(device_head(Some(&changed), ORIGIN, &vkey, HEAD_TIME), None);
        assert_eq!(device_head(None, ORIGIN, &vkey, HEAD_TIME), None);
        assert_eq!(device_head(Some(""), ORIGIN, &vkey, HEAD_TIME), None);
    }

    #[test]
    fn a_head0_from_the_logs_clock_ahead_or_frozen_in_a_quiet_period_is_used() {
        let (vkey, log, note) = (log_time_vkey(), log_vkey(), head0_note());
        // Up to 60 s ahead of the box: accepted at head0's own time, so the
        // entry's head is never after its accepted_at.
        let (head, at) =
            device_head(Some(&note), ORIGIN, &log, &vkey, None, HEAD_TIME - 60).unwrap();
        assert_eq!((head.time, at), (HEAD_TIME, HEAD_TIME));
        let (_, at) = device_head(Some(&note), ORIGIN, &log, &vkey, None, HEAD_TIME + 5).unwrap();
        assert_eq!(at, HEAD_TIME + 5);
        // Long stale, but the policy's quiet period started at or before
        // head_time + 600: the log's frozen head.
        let late = HEAD_TIME + 7_200;
        assert!(device_head(Some(&note), ORIGIN, &log, &vkey, None, late).is_none());
        let (_, at) =
            device_head(Some(&note), ORIGIN, &log, &vkey, Some(HEAD_TIME + 600), late).unwrap();
        assert_eq!(at, late);
        assert!(device_head(Some(&note), ORIGIN, &log, &vkey, Some(HEAD_TIME + 601), late).is_none());
        // A quiet period that starts later doesn't freeze anything yet.
        assert!(device_head(Some(&note), ORIGIN, &log, &vkey, Some(late + 1), late).is_none());
    }

    #[test]
    fn a_retry_with_the_same_ballot_and_head0_gets_the_same_tracking() {
        let key = VrfSecretKey::from_hex(VRF_SECRET).unwrap();
        let head = device_head(
            Some(&head0_note()),
            ORIGIN,
            &log_vkey(),
            &log_time_vkey(),
            None,
            HEAD_TIME,
        )
        .unwrap()
        .0;
        let head = sequent_core::ballot_receipt::HeadZero {
            size: head.size,
            root: head.root,
            time: head.time,
            sig: head.sig,
            log_sig: head.log_sig,
        };
        let pk = voter_key();
        let track = || {
            sequent_core::ballot_receipt::tracking_v3(
                &key,
                "6f1d2c3b-4a59-4e87-9d10-2b3c4d5e6f70",
                "0a1b2c3d-4e5f-4061-8273-8495a6b7c8d9",
                &"ab".repeat(32),
                Some(&pk),
                &head,
            )
            .unwrap()
        };
        let (first, second) = (track(), track());
        assert_eq!(first, second);
        assert!(first.verify(&key.public_key()));
        // What is stored answers the same as what was computed.
        assert_eq!(tracking_answer(&stored_tracking(&first)), first.answer());
        let answer = first.answer();
        assert_eq!(answer.tracking_id.len(), 52);
        assert!(!answer.tracking_id.contains('-'));
        assert_eq!(answer.head_size, "1234");
        assert_eq!(answer.head_time, HEAD_TIME.to_string());
        assert_eq!(answer.short_len, 8);
    }

    fn style() -> BallotStyle {
        BallotStyle {
            contests: vec![get_test_contest()],
            ..get_writein_ballot_style()
        }
    }

    fn voter_key() -> String {
        VerificationKey::from_sk(&SigningKey::generate().unwrap())
            .unwrap()
            .to_b64_string()
            .unwrap()
    }

    /// A ballot the voter signed, as the portal keeps it.
    fn single_ballot() -> AuditableBallot {
        let mut ballot = encrypt_decoded_contest(
            &RistrettoCtx,
            &vec![get_test_decoded_vote_contest()],
            &style(),
        )
        .unwrap();
        ballot.voter_signing_pk = Some(voter_key());
        ballot.voter_ballot_signature = Some("the-voters-signature".into());
        let signed = SignedHashableBallot::try_from(&ballot).unwrap();
        ballot.ballot_hash = hash_ballot(&HashableBallot::try_from(&signed).unwrap()).unwrap();
        ballot
    }

    fn multi_ballot() -> AuditableMultiBallot {
        let mut ballot = encrypt_decoded_multi_contest(
            &RistrettoCtx,
            &vec![get_test_decoded_vote_contest()],
            &style(),
        )
        .unwrap();
        ballot.voter_signing_pk = Some(voter_key());
        ballot.voter_ballot_signature = Some("the-voters-signature".into());
        let signed = SignedHashableMultiBallot::try_from(&ballot).unwrap();
        ballot.ballot_hash =
            hash_multi_ballot(&HashableMultiBallot::try_from(&signed).unwrap()).unwrap();
        ballot
    }

    fn audited(content: String, ballot_hash: &str, voter_signing_pk: &str) -> AuditedPublic {
        let key = VrfSecretKey::from_hex(VRF_SECRET).unwrap();
        let head = sequent_core::ballot_receipt::HeadZero {
            size: 1234,
            root: [1; 32],
            time: HEAD_TIME,
            sig: [2; 64],
            log_sig: [3; 64],
        };
        let tracking = sequent_core::ballot_receipt::tracking_v3(
            &key,
            "6f1d2c3b-4a59-4e87-9d10-2b3c4d5e6f70",
            "0a1b2c3d-4e5f-4061-8273-8495a6b7c8d9",
            ballot_hash,
            Some(voter_signing_pk),
            &head,
        )
        .unwrap();
        AuditedPublic {
            ballot_hash: ballot_hash.into(),
            content,
            voter_signing_pk: voter_signing_pk.into(),
            area_id: Uuid::new_v4().to_string(),
            audited_at: Utc::now(),
            tracking: stored_tracking(&tracking),
        }
    }

    #[test]
    fn an_audited_ballots_public_part_has_no_signature_and_no_plaintext() {
        let ballot = single_ballot();
        let signed = SignedHashableBallot::try_from(&ballot).unwrap();
        let pk = ballot.voter_signing_pk.clone().unwrap();
        let part = public_part(
            &audited(serde_json::to_string(&signed).unwrap(), &ballot.ballot_hash, &pk),
            serde_json::to_value(style()).unwrap(),
        )
        .unwrap();
        let text = part.to_string();
        assert!(!text.contains("the-voters-signature"));
        assert!(!text.contains("voter_ballot_signature"));
        for private in ["plaintext", "randomness", "decoded", "choices"] {
            assert!(!text.contains(private), "{private} in {text}");
        }
        let mut keys: Vec<_> = part.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "ballot_hash",
                "ballot_style",
                "hashable_ballot",
                "suite",
                "tracking",
                "version",
                "voter_signing_pk"
            ]
        );
        assert_eq!(part["version"], 1);
        assert_eq!(part["suite"], 1);
        // The hashable ballot hashes to the ballot's hash, so a device can open it.
        let hashable: HashableBallot =
            serde_json::from_str(part["hashable_ballot"].as_str().unwrap()).unwrap();
        assert_eq!(hash_ballot(&hashable).unwrap(), ballot.ballot_hash);
        assert_eq!(
            STANDARD
                .decode(part["voter_signing_pk"].as_str().unwrap())
                .unwrap(),
            sequent_core::ballot_receipt::voter_key_der(Some(&pk)).unwrap()
        );
        assert_eq!(part["tracking"]["tracking_id"].as_str().unwrap().len(), 52);
    }

    #[test]
    fn a_multi_contest_ballots_public_part_is_its_hashable_ballot() {
        let ballot = multi_ballot();
        let signed = SignedHashableMultiBallot::try_from(&ballot).unwrap();
        let pk = ballot.voter_signing_pk.clone().unwrap();
        let part = public_part(
            &audited(serde_json::to_string(&signed).unwrap(), &ballot.ballot_hash, &pk),
            serde_json::to_value(style()).unwrap(),
        )
        .unwrap();
        assert!(!part.to_string().contains("the-voters-signature"));
        let hashable: HashableMultiBallot =
            serde_json::from_str(part["hashable_ballot"].as_str().unwrap()).unwrap();
        assert_eq!(hash_multi_ballot(&hashable).unwrap(), ballot.ballot_hash);
    }
}
