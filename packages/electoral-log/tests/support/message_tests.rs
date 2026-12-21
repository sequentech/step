// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn results_publication_message_keeps_actor_and_action_details() -> Result<()> {
    let signing_data = SigningData::new(SigningKey::generate()?, "admin", SigningKey::generate()?);
    let details = ResultsPublicationDetails {
        publication_id: ResultsPublicationIdString("publication-id".to_string()),
        action: ResultsPublicationAction::Revoke,
        route_scope: ResultsPublicationRouteScopeString("event".to_string()),
        route_election_id: ElectionIdString(None),
        access: ResultsPublicationAccessString("public".to_string()),
        visibility_scope: ResultsPublicationVisibilityScopeString("full_event".to_string()),
        contest_ids: vec![ContestIdString("contest-id".to_string())],
    };

    let message = Message::results_publication_action_message(
        EventIdString("event-id".to_string()),
        details,
        &signing_data,
        Some("user-id".to_string()),
        Some("username".to_string()),
    )?;

    assert_eq!(message.user_id.as_deref(), Some("user-id"));
    assert_eq!(message.username.as_deref(), Some("username"));
    assert!(matches!(
        message.statement.body,
        StatementBody::ResultsPublicationAction(ResultsPublicationDetails {
            action: ResultsPublicationAction::Revoke,
            ..
        })
    ));
    Ok(())
}

#[test]
fn only_channel_aware_cast_votes_use_schema_version_two() -> Result<()> {
    let signing_data =
        SigningData::new(SigningKey::generate()?, "windmill", SigningKey::generate()?);
    let legacy = Message::cast_vote_message(
        EventIdString("event-id".to_string()),
        ElectionIdString(Some("election-id".to_string())),
        PseudonymHash::new([1; 64]),
        CastVoteHash::new([2; 64]),
        &signing_data,
        VoterIpString("ip".to_string()),
        VoterCountryString("country".to_string()),
        Some("voter-id".to_string()),
        None,
        "area-id".to_string(),
    )?;
    let with_channel = Message::cast_vote_with_channel_message(
        EventIdString("event-id".to_string()),
        ElectionIdString(Some("election-id".to_string())),
        PseudonymHash::new([1; 64]),
        CastVoteHash::new([2; 64]),
        &signing_data,
        VoterIpString("ip".to_string()),
        VoterCountryString("country".to_string()),
        VotingChannelString("TELEPHONE".to_string()),
        Some("voter-id".to_string()),
        None,
        "area-id".to_string(),
    )?;

    let legacy_row: ElectoralLogMessage = (&legacy).try_into()?;
    let with_channel_row: ElectoralLogMessage = (&with_channel).try_into()?;
    assert_eq!(legacy_row.version, "1");
    assert_eq!(with_channel_row.version, "2");
    assert_eq!(
        with_channel.statement.head.description,
        "Inserted cast vote. Voting channel: TELEPHONE."
    );
    Ok(())
}

#[test]
fn publication_failures_are_signed_errors_with_task_and_publication_context() -> Result<()> {
    let system_sk = SigningKey::generate()?;
    let system_pk = VerificationKey::from_sk(&system_sk)?;
    let signing_data = SigningData::new(system_sk.clone(), "", system_sk);
    for stage in [
        BallotPublicationStage::Generate,
        BallotPublicationStage::Publish,
    ] {
        let mut message = Message::ballot_publication_failure_message(
            EventIdString("event-id".to_string()),
            BallotPublicationFailure {
                publication_id: BallotPublicationIdString("publication-id".to_string()),
                task_id: "task-id".to_string(),
                stage,
                error: ErrorMessageString("Publication failure reason".to_string()),
            },
            &signing_data,
            Some("Admin".to_string()),
        )?;
        message.verify(&system_pk)?;
        assert_eq!(message.statement.head.log_type.to_string(), "ERROR");
        assert_eq!(
            message.statement.head.kind.to_string(),
            "BallotPublicationFailure"
        );
        assert_eq!(message.username.as_deref(), Some("Admin"));
        assert!(message.statement.head.description.contains("task-id"));
        assert!(message
            .statement
            .head
            .description
            .contains("publication-id"));
        assert!(message
            .statement
            .head
            .description
            .contains("Publication failure reason"));
        let encoded = borsh::to_vec(&message)?;
        let decoded: Message = borsh::from_slice(&encoded)?;
        decoded.verify(&system_pk)?;
        let row: ElectoralLogMessage = (&message).try_into()?;
        let persisted: Message = borsh::from_slice(&row.message)?;
        persisted.verify(&system_pk)?;
        assert!(persisted
            .statement
            .head
            .description
            .contains("Publication failure reason"));
        if let StatementBody::BallotPublicationFailure(details) = &mut message.statement.body {
            details.error.0 = "Changed error".to_string();
        }
        assert!(message.verify(&system_pk).is_err());
    }
    Ok(())
}

#[test]
fn audit_evidence_signs_persisted_occurrence_time() -> Result<()> {
    use crate::messages::privacy::{pseudonym_hash, PrivateBallotEvent, PrivateBallotOutcome};
    let key = SigningKey::generate()?;
    let evidence = PrivateBallotEvent {
        election_id: "election".into(),
        pseudonym_hash: pseudonym_hash("7QKM-2HXD").unwrap(),
        ballot_id: Some("ABCD-1234".into()),
        outcome: PrivateBallotOutcome::Audited,
    };
    let build = || {
        Message::private_ballot_event_message_at(
            "event",
            "7QKM-2HXD",
            evidence.clone(),
            1_700_000_000,
            &key,
        )
    };
    let mut message = build()?;
    assert_eq!(message.statement.head.timestamp, 1_700_000_000);
    assert_eq!(message.statement.head.kind.to_string(), "BallotAudited");
    assert_eq!(borsh::to_vec(&message)?, borsh::to_vec(&build()?)?);
    let pk = VerificationKey::from_sk(&key)?;
    message.verify(&pk)?;
    message.statement.head.timestamp += 1;
    assert!(
        message.verify(&pk).is_err(),
        "occurrence time must be signed"
    );
    Ok(())
}

/// A signer whose key is "held elsewhere": here a key behind a counter.
struct Elsewhere {
    key: SigningKey,
    calls: std::sync::atomic::AtomicUsize,
}

impl crate::signer::MessageSigner for Elsewhere {
    fn public_key(&self) -> Result<VerificationKey> {
        VerificationKey::from_sk(&self.key)
    }
    fn sign(&self, bytes: &[u8]) -> Result<Signature> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.key.sign(bytes)
    }
}

#[test]
fn a_signer_held_elsewhere_signs_the_same_bytes_the_same_way() -> Result<()> {
    let system_key = SigningKey::generate()?;
    let system = std::sync::Arc::new(Elsewhere {
        key: system_key.clone(),
        calls: std::sync::atomic::AtomicUsize::new(0),
    });
    let signing_data = SigningData::with_signers(system.clone(), "", system.clone());
    let details = ResultsPublicationDetails {
        publication_id: ResultsPublicationIdString("publication-id".to_string()),
        action: ResultsPublicationAction::Revoke,
        route_scope: ResultsPublicationRouteScopeString("event".to_string()),
        route_election_id: ElectionIdString(None),
        access: ResultsPublicationAccessString("public".to_string()),
        visibility_scope: ResultsPublicationVisibilityScopeString("full_event".to_string()),
        contest_ids: vec![ContestIdString("contest-id".to_string())],
    };
    let message = Message::results_publication_action_message(
        EventIdString("event-id".to_string()),
        details,
        &signing_data,
        None,
        None,
    )?;
    // One call: sender and system are the same signer here...
    assert_eq!(system.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    // ...are exactly what the key itself gives over the statement's v3
    // signed message (Ed25519 is deterministic), and verify as before.
    let bytes = crate::signature::signed_message(
        crate::signature::Domain::Statement,
        &message.statement.record_serialize()?,
    );
    assert_eq!(message.system_signature, system_key.sign(&bytes)?);
    assert_eq!(message.sender_signature, system_key.sign(&bytes)?);
    message.verify(&VerificationKey::from_sk(&system_key)?)?;
    assert_eq!(
        signing_data.system_public_key()?,
        VerificationKey::from_sk(&system_key)?
    );
    Ok(())
}

#[test]
fn a_ballot_status_change_names_the_ballot_its_voter_and_the_new_status() -> Result<()> {
    let signing_data = SigningData::new(SigningKey::generate()?, "system", SigningKey::generate()?);
    let message = Message::ballot_status_changed_message(
        EventIdString("event".to_string()),
        "election",
        "area",
        "voter",
        "ballot",
        BallotStatusChange::Rejected,
        "Datafix rejected the vote".to_string(),
        &signing_data,
    )?;
    assert_eq!(message.user_id.as_deref(), Some("voter"));
    assert_eq!(message.ballot_id.as_deref(), Some("ballot"));
    assert_eq!(message.election_id.as_deref(), Some("election"));
    assert_eq!(message.area_id.as_deref(), Some("area"));
    assert_eq!(
        message.statement.head.kind.to_string(),
        "BallotStatusChanged"
    );
    assert!(matches!(
        &message.statement.body,
        StatementBody::BallotStatusChanged(_, _, ballot, BallotStatusChange::Rejected, reason)
            if ballot == "ballot" && reason == "Datafix rejected the vote"
    ));
    let record: ElectoralLogMessage = (&message).try_into()?;
    assert_eq!(record.statement_kind, "BallotStatusChanged");
    Ok(())
}
