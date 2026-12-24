// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Real PostgreSQL contracts. The devenv runner owns the disposable schema;
//! each Rust test creates private fixtures and rolls its transaction back.

use super::super::*;
use crate::services::database::test_database_pool;
use serde_json::json;

#[derive(Clone)]
pub(in crate::services::insert_cast_vote) struct ElectionFixture {
    pub tenant: Uuid,
    pub event: Uuid,
    pub election: Uuid,
    pub area: Uuid,
}

impl ElectionFixture {
    async fn create(transaction: &Transaction<'_>) -> Self {
        Self::create_for_tenant(transaction, Uuid::new_v4()).await
    }

    /// An open election in a new election event of `tenant`.
    async fn create_for_tenant(transaction: &Transaction<'_>, tenant: Uuid) -> Self {
        let fixture = Self {
            tenant,
            event: Uuid::new_v4(),
            election: Uuid::new_v4(),
            area: Uuid::new_v4(),
        };
        transaction
            .execute(
                r#"
            INSERT INTO sequent_backend.election
                (id, tenant_id, election_event_id, num_allowed_revotes, status)
            VALUES ($1, $2, $3, 1, '{"voting_status":"OPEN"}')
            "#,
                &[&fixture.election, &fixture.tenant, &fixture.event],
            )
            .await
            .unwrap();
        fixture
    }

    async fn load(&self, transaction: &Transaction<'_>) -> CastVoteConfiguration {
        get_cast_vote_configuration(
            transaction,
            &self.tenant.to_string(),
            &self.event.to_string(),
            &self.election.to_string(),
        )
        .await
        .unwrap()
    }

    async fn insert(
        &self,
        transaction: &Transaction<'_>,
        content: &str,
        ciphertext_fingerprints: &[String],
    ) -> Result<CastVote> {
        self.insert_as(transaction, "voter", content, ciphertext_fingerprints)
            .await
    }

    async fn insert_as(
        &self,
        transaction: &Transaction<'_>,
        voter_id: &str,
        content: &str,
        ciphertext_fingerprints: &[String],
    ) -> Result<CastVote> {
        postgres::cast_vote::insert_cast_vote(
            transaction,
            &self.tenant,
            &self.event,
            &self.election,
            &self.area,
            content,
            voter_id,
            "ballot",
            &[0; 64],
            &None,
            &None,
            VotingStatusChannel::ONLINE,
            CastVoteStatus::Valid,
            ciphertext_fingerprints,
            None,
            false,
        )
        .await
    }

    async fn cast(
        &self,
        client: &mut DbClient,
        input: &InsertCastVoteInput,
        voter_id: &str,
    ) -> Result<CastVote, CastVoteError> {
        let (_, _, voter_signature_data, ciphertext_fingerprints) =
            deserialize_and_check_ballot(input, voter_id, &super::styles_of(input))?;
        let tenant_id = self.tenant.to_string();
        let election_event_id = self.event.to_string();
        let election_id = self.election.to_string();
        let area_id = self.area.to_string();
        let signing_key = StrandSignatureSk::gen().unwrap();
        let electoral_log =
            ElectoralLog::for_voter_with_signing_key("synthetic", voter_id, &signing_key);
        let pseudonym_h = PseudonymHash(HashWrapper::new(hash_voter_id(voter_id).unwrap()));
        let vote_h = CastVoteHash(HashWrapper::new([7u8; 64]));
        let audit = CastVoteAudit {
            electoral_log: &electoral_log,
            tenant_id: &tenant_id,
            election_event_id: &election_event_id,
            election_id: &election_id,
            pseudonym_h: &pseudonym_h,
            vote_h: &vote_h,
            ip: "ip: ",
            country: "country: ",
            voter_id,
            username: &None,
            area_id: &area_id,
        };
        let transaction = client.transaction().await.unwrap();
        insert_cast_vote_and_commit(
            input.clone(),
            transaction,
            super::election_event(None),
            VotingStatusChannel::ONLINE,
            CastVoteIds {
                election_event_id: &election_event_id,
                tenant_id: &tenant_id,
                voter_id,
                area_id: &area_id,
                notification_pending: false,
                vote_notification: None,
            },
            signing_key.clone(),
            &Some(ISO8601::now().timestamp()),
            &None,
            &None,
            &voter_signature_data,
            &ciphertext_fingerprints,
            false,
            CastVoteStatus::Valid,
            &audit,
        )
        .await
        .map(|(cast_vote, _, _)| cast_vote)
    }
}

pub(in crate::services::insert_cast_vote) async fn test_client() -> DbClient {
    test_database_pool().get().await.unwrap()
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn materialized_dates_match_schedule_contract_and_remain_tenant_scoped() {
    let mut client = test_client().await;
    let transaction = client.transaction().await.unwrap();
    let fixture = ElectionFixture::create(&transaction).await;
    let task = generate_manage_date_task_name(
        &fixture.tenant.to_string(),
        &fixture.event.to_string(),
        Some(&fixture.election.to_string()),
        &EventProcessors::END_VOTING_PERIOD,
    );
    transaction
        .execute(
            r#"
        INSERT INTO sequent_backend.scheduled_event
            (tenant_id, election_event_id, task_id, event_payload, cron_config)
        VALUES ($1, $2, $3, $4, $5)
        "#,
            &[
                &fixture.tenant,
                &fixture.event,
                &task,
                &json!({"election_id": fixture.election.to_string()}),
                &json!({"scheduled_date": "2026-10-01T12:00:00Z"}),
            ],
        )
        .await
        .unwrap();

    // The migration projects the exact task/payload matching used by imports.
    let schedules = postgres::scheduled_event::find_scheduled_event_by_election_event_id(
        &transaction,
        &fixture.tenant.to_string(),
        &fixture.event.to_string(),
    )
    .await
    .unwrap();
    let expected = generate_voting_period_dates(
        schedules,
        &fixture.tenant.to_string(),
        &fixture.event.to_string(),
        Some(&fixture.election.to_string()),
    )
    .unwrap();
    let loaded = fixture.load(&transaction).await;
    assert_eq!(loaded.dates.start_date, expected.start_date);
    assert_eq!(loaded.dates.end_date, expected.end_date);

    transaction
        .execute(
            "UPDATE sequent_backend.election SET status = $1 WHERE id = $2",
            &[&json!({"voting_status": "PAUSED"}), &fixture.election],
        )
        .await
        .unwrap();
    assert_eq!(
        fixture.load(&transaction).await.status.unwrap()["voting_status"],
        "PAUSED"
    );

    transaction
        .execute(
            "UPDATE sequent_backend.scheduled_event SET archived_at = now() WHERE task_id = $1",
            &[&task],
        )
        .await
        .unwrap();
    assert!(fixture.load(&transaction).await.dates.end_date.is_none());
    assert!(get_cast_vote_configuration(
        &transaction,
        &Uuid::new_v4().to_string(),
        &fixture.event.to_string(),
        &fixture.election.to_string(),
    )
    .await
    .is_err());
    transaction.rollback().await.unwrap();
}

/// Adds an END_VOTING_PERIOD for `election`, or for the whole event of
/// `fixture` when `election` is `None`, and returns its task name.
async fn insert_end_schedule(
    transaction: &Transaction<'_>,
    fixture: &ElectionFixture,
    election: Option<&str>,
    payload: serde_json::Value,
    date: &str,
) -> String {
    let task = generate_manage_date_task_name(
        &fixture.tenant.to_string(),
        &fixture.event.to_string(),
        election,
        &EventProcessors::END_VOTING_PERIOD,
    );
    transaction
        .execute(
            r#"
        INSERT INTO sequent_backend.scheduled_event
            (tenant_id, election_event_id, task_id, event_payload, cron_config)
        VALUES ($1, $2, $3, $4, $5)
        "#,
            &[
                &fixture.tenant,
                &fixture.event,
                &task,
                &payload,
                &json!({ "scheduled_date": date }),
            ],
        )
        .await
        .unwrap();
    task
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn event_wide_close_is_read_next_to_the_election_close() {
    let mut client = test_client().await;
    let transaction = client.transaction().await.unwrap();
    let fixture = ElectionFixture::create(&transaction).await;
    let election = fixture.election.to_string();
    let event_close = "2026-10-01T12:00:00Z";
    let own_close = "2026-10-01T11:00:00Z";
    // The cast check orders the event-wide closes itself.
    let closes = |loaded: CastVoteConfiguration| {
        let mut event_closes = loaded.event_end_dates;
        event_closes.sort();
        (loaded.dates.end_date, event_closes)
    };
    let some = |date: &str| Some(date.to_string());
    let all = |dates: &[&str]| {
        dates
            .iter()
            .map(|date| date.to_string())
            .collect::<Vec<_>>()
    };

    insert_end_schedule(
        &transaction,
        &fixture,
        None,
        json!({ "election_id": null, "voting_channels": ["ONLINE", "KIOSK"] }),
        event_close,
    )
    .await;
    assert_eq!(
        closes(fixture.load(&transaction).await),
        (None, all(&[event_close]))
    );

    // The election's own close is the close date; the event's stays apart.
    let own = insert_end_schedule(
        &transaction,
        &fixture,
        Some(&election),
        json!({ "election_id": election }),
        own_close,
    )
    .await;
    assert_eq!(
        closes(fixture.load(&transaction).await),
        (some(own_close), all(&[event_close]))
    );
    transaction
        .execute(
            "UPDATE sequent_backend.scheduled_event SET archived_at = now() WHERE task_id = $1",
            &[&own],
        )
        .await
        .unwrap();
    assert_eq!(
        closes(fixture.load(&transaction).await),
        (None, all(&[event_close]))
    );

    // Every event-wide close is read: each one runs.
    let later_close = "2026-10-01T13:00:00Z";
    insert_end_schedule(&transaction, &fixture, None, json!({}), later_close).await;
    assert_eq!(
        closes(fixture.load(&transaction).await),
        (None, all(&[event_close, later_close]))
    );

    // An event close without ONLINE, or an archived one, doesn't apply, and
    // another event's close never does.
    let kiosk_only = ElectionFixture::create_for_tenant(&transaction, fixture.tenant).await;
    insert_end_schedule(
        &transaction,
        &kiosk_only,
        None,
        json!({ "voting_channels": ["KIOSK"] }),
        event_close,
    )
    .await;
    assert_eq!(
        closes(kiosk_only.load(&transaction).await),
        (None, all(&[]))
    );
    let archived = ElectionFixture::create_for_tenant(&transaction, fixture.tenant).await;
    let archived_task =
        insert_end_schedule(&transaction, &archived, None, json!({}), event_close).await;
    transaction
        .execute(
            "UPDATE sequent_backend.scheduled_event SET archived_at = now() WHERE task_id = $1",
            &[&archived_task],
        )
        .await
        .unwrap();
    assert_eq!(closes(archived.load(&transaction).await), (None, all(&[])));
    transaction.rollback().await.unwrap();
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn insert_preserves_response_and_maps_trigger_error_without_retrying() {
    let mut client = test_client().await;
    let transaction = client.transaction().await.unwrap();
    let fixture = ElectionFixture::create(&transaction).await;
    let content = "encrypted-ballot".repeat(1000);

    let inserted = fixture.insert(&transaction, &content, &[]).await.unwrap();
    assert_eq!(inserted.content.as_deref(), Some(content.as_str()));
    assert_eq!(inserted.status, CastVoteStatus::Valid);
    assert_eq!(inserted.area_id, Some(fixture.area.to_string()));
    assert_eq!(inserted.ballot_id.as_deref(), Some("ballot"));

    let error = fixture
        .insert(&transaction, &content, &[])
        .await
        .unwrap_err();
    let mapped = map_insert_error(error);
    assert_eq!(
        serde_json::to_value(&mapped).unwrap(),
        "insert_failed_exceeds_allowed_revotes"
    );
    assert!(matches!(
        skip_or_propagate(mapped),
        Ok(InsertCastVoteResult::SkipRetryFailure(
            CastVoteError::InsertFailedExceedsAllowedRevotes
        ))
    ));
    transaction.rollback().await.unwrap();
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_vote_is_inserted_with_its_pending_vote_notification() {
    let mut client = test_client().await;
    let transaction = client.transaction().await.unwrap();
    let fixture = ElectionFixture::create(&transaction).await;
    let marker = json!({"authorized_election_ids": [fixture.election]});
    let cast_vote = postgres::cast_vote::insert_cast_vote(
        &transaction,
        &fixture.tenant,
        &fixture.event,
        &fixture.election,
        &fixture.area,
        "content",
        "voter",
        "ballot",
        &[0; 64],
        &Some("203.0.113.1".to_string()),
        &None,
        VotingStatusChannel::ONLINE,
        CastVoteStatus::Valid,
        &[],
        Some(&marker),
        true,
    )
    .await
    .unwrap();
    let row = transaction
        .query_one(
            "SELECT annotations, notification_status, notification_next_attempt_at \
             FROM sequent_backend.cast_vote WHERE id = $1::text::uuid",
            &[&cast_vote.id],
        )
        .await
        .unwrap();
    let annotations: serde_json::Value = row.get(0);
    let status: Option<String> = row.get(1);
    let next_attempt_at: Option<chrono::DateTime<chrono::Utc>> = row.get(2);
    assert_eq!(status.as_deref(), Some("pending"));
    assert_eq!(next_attempt_at, None);
    assert_eq!(annotations["vote_notification"], marker);
    assert_eq!(annotations["ip"], "203.0.113.1");
    assert_eq!(annotations["voting_channel"], "ONLINE");
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_vote_that_is_not_notified_of_does_not_need_the_notification_columns() {
    let mut client = test_client().await;
    let transaction = client.transaction().await.unwrap();
    let fixture = ElectionFixture::create(&transaction).await;
    // As before the columns' migrations. Rolled back with the test.
    transaction
        .batch_execute(
            "ALTER TABLE sequent_backend.cast_vote \
                 DROP COLUMN notification_status, \
                 DROP COLUMN notification_next_attempt_at, \
                 DROP COLUMN notification_id",
        )
        .await
        .unwrap();
    fixture.insert(&transaction, "content", &[]).await.unwrap();
    transaction.rollback().await.unwrap();
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn channel_enablement_and_pause_are_rechecked_from_the_writer() {
    let mut client = test_client().await;
    let transaction = client.transaction().await.unwrap();
    let fixture = ElectionFixture::create(&transaction).await;
    let event = super::election_event(None);
    let auth_time = Some(ISO8601::now().timestamp());
    for (channel, key, status_key) in [
        (VotingStatusChannel::ONLINE, "online", "voting_status"),
        (VotingStatusChannel::KIOSK, "kiosk", "kiosk_voting_status"),
        (
            VotingStatusChannel::TELEPHONE,
            "telephone",
            "telephone_voting_status",
        ),
    ] {
        for (enabled, paused) in [(true, false), (false, false), (true, true), (true, false)] {
            let mut channels = json!({"online": true, "kiosk": true, "telephone": true});
            channels[key] = json!(enabled);
            let mut status = json!({"voting_status": "OPEN", "kiosk_voting_status": "OPEN", "telephone_voting_status": "OPEN"});
            if paused {
                status[status_key] = json!("PAUSED");
            }
            transaction
                .execute(
                    "UPDATE sequent_backend.election SET voting_channels=$1, status=$2 WHERE id=$3",
                    &[&channels, &status, &fixture.election],
                )
                .await
                .unwrap();
            let result = check_status(
                &fixture.tenant.to_string(),
                &fixture.event.to_string(),
                &fixture.election.to_string(),
                &transaction,
                &event,
                &auth_time,
                channel,
                false,
            )
            .await;
            if !enabled {
                assert!(matches!(
                    result,
                    Err(CastVoteError::VotingChannelNotEnabled(_))
                ));
            } else if paused {
                assert!(matches!(result, Err(CastVoteError::CheckStatusFailed(_))));
            } else {
                assert_eq!(result.unwrap(), channel);
            }
        }
    }
    transaction.rollback().await.unwrap();
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn ciphertext_cast_by_another_voter_is_rejected() {
    let mut client = test_client().await;
    let transaction = client.transaction().await.unwrap();
    let fixture = ElectionFixture::create(&transaction).await;
    transaction.commit().await.unwrap();

    let original = super::encrypted_contest("contest");
    let first = super::cast_input(fixture.election, "2026-01-01", vec![original.clone()]);
    let copy = super::cast_input(
        fixture.election,
        "2026-01-02",
        vec![HashableBallotContest {
            contest_id: "other-contest".to_string(),
            ..original
        }],
    );

    fixture.cast(&mut client, &first, "first").await.unwrap();
    assert!(matches!(
        fixture.cast(&mut client, &copy, "second").await,
        Err(CastVoteError::CiphertextAlreadyCast)
    ));
    // The same voter is not refused for its own ciphertext; the revote
    // limit still applies.
    assert!(matches!(
        fixture.cast(&mut client, &copy, "first").await,
        Err(CastVoteError::InsertFailedExceedsAllowedRevotes)
    ));
    let fresh = super::cast_input(
        fixture.election,
        "2026-01-03",
        vec![super::encrypted_contest("contest")],
    );
    fixture.cast(&mut client, &fresh, "second").await.unwrap();

    // Another election event of the tenant does not share ciphertexts.
    let (_, _, _, fingerprints) =
        deserialize_and_check_ballot(&first, "first", &super::styles_of(&first)).unwrap();
    let transaction = client.transaction().await.unwrap();
    let other_event = ElectionFixture::create_for_tenant(&transaction, fixture.tenant).await;
    other_event
        .insert_as(&transaction, "second", "ballot", &fingerprints)
        .await
        .unwrap();
    transaction.rollback().await.unwrap();
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn concurrent_casts_of_one_ciphertext_by_two_voters_accept_one() {
    let mut first_client = test_client().await;
    let mut second_client = test_client().await;
    let setup = first_client.transaction().await.unwrap();
    let fixture = ElectionFixture::create(&setup).await;
    setup.commit().await.unwrap();
    let fingerprints = vec![Uuid::new_v4().to_string()];

    let first = first_client.transaction().await.unwrap();
    fixture
        .insert_as(&first, "first", "ballot", &fingerprints)
        .await
        .unwrap();

    // The second voter inserts the same ciphertext before the first commits.
    let second = tokio::spawn({
        let fixture = fixture.clone();
        let fingerprints = fingerprints.clone();
        async move {
            let transaction = second_client.transaction().await.unwrap();
            let result = fixture
                .insert_as(&transaction, "second", "ballot", &fingerprints)
                .await
                .map_err(map_insert_error);
            if result.is_ok() {
                transaction.commit().await.unwrap();
            }
            result.map(|_| ())
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(
        !second.is_finished(),
        "the second insert must wait for the first transaction"
    );
    first.commit().await.unwrap();

    assert!(matches!(
        second.await.unwrap(),
        Err(CastVoteError::CiphertextAlreadyCast)
    ));
}

pub(in crate::services::insert_cast_vote) mod electoral_log_outbox {
    use super::*;
    use crate::services::electoral_log_outbox::PendingLogEvent;
    use crate::services::electoral_log_queue::{
        drain_log_event_queue, AmqpLogEventQueue, BoardDelivery, LogEventPreparation, LogEventStore,
    };
    use crate::tasks::electoral_log::persist_board_deliveries;
    use async_trait::async_trait;
    use electoral_log::client::board_client::{BoardClient, DeliveryReceipt, ElectoralLogMessage};
    use lapin::{Connection, ConnectionProperties};

    const VOTER: &str = "synthetic-voter";

    /// An open election with the online channel, committed so that the vote's
    /// own transaction sees it.
    pub(in crate::services::insert_cast_vote) async fn open_election(
        client: &mut DbClient,
    ) -> ElectionFixture {
        let transaction = client.transaction().await.unwrap();
        let fixture = ElectionFixture::create(&transaction).await;
        transaction
            .execute(
                "UPDATE sequent_backend.election SET voting_channels = $1 WHERE id = $2",
                &[&json!({"online": true}), &fixture.election],
            )
            .await
            .unwrap();
        transaction.commit().await.unwrap();
        fixture
    }

    pub(in crate::services::insert_cast_vote) async fn remove(
        client: &DbClient,
        fixture: &ElectionFixture,
    ) {
        for table in ["cast_vote", "electoral_log_outbox", "election"] {
            let column = if table == "election" {
                "id"
            } else {
                "election_event_id"
            };
            let value = if table == "election" {
                fixture.election
            } else {
                fixture.event
            };
            client
                .execute(
                    &format!("DELETE FROM sequent_backend.{table} WHERE {column} = $1"),
                    &[&value],
                )
                .await
                .unwrap();
        }
    }

    pub(in crate::services::insert_cast_vote) async fn count(
        client: &DbClient,
        table: &str,
        fixture: &ElectionFixture,
    ) -> i64 {
        client
            .query_one(
                &format!(
                    "SELECT count(*) FROM sequent_backend.{table} WHERE election_event_id = $1"
                ),
                &[&fixture.event],
            )
            .await
            .unwrap()
            .get(0)
    }

    /// Casts a synthetic vote through the production insert and commit.
    pub(in crate::services::insert_cast_vote) async fn cast(
        client: &mut DbClient,
        fixture: &ElectionFixture,
        signing_key: &StrandSignatureSk,
    ) -> Result<(CastVote, VotingStatusChannel, PendingLogEvent), CastVoteError> {
        let tenant = fixture.tenant.to_string();
        let event = fixture.event.to_string();
        let election = fixture.election.to_string();
        let area = fixture.area.to_string();
        let electoral_log =
            ElectoralLog::for_voter_with_signing_key("synthetic", VOTER, signing_key);
        let pseudonym_h = PseudonymHash(HashWrapper::new(hash_voter_id(VOTER).unwrap()));
        let vote_h = CastVoteHash(HashWrapper::new([7u8; 64]));
        let audit = CastVoteAudit {
            electoral_log: &electoral_log,
            tenant_id: &tenant,
            election_event_id: &event,
            election_id: &election,
            pseudonym_h: &pseudonym_h,
            vote_h: &vote_h,
            ip: "ip: ",
            country: "country: ",
            voter_id: VOTER,
            username: &None,
            area_id: &area,
        };
        let transaction = client.transaction().await.unwrap();
        insert_cast_vote_and_commit(
            InsertCastVoteInput {
                ballot_id: "synthetic-ballot".to_string(),
                election_id: fixture.election,
                content: "synthetic-encrypted-ballot".to_string(),
            },
            transaction,
            super::super::election_event(None),
            VotingStatusChannel::ONLINE,
            CastVoteIds {
                election_event_id: &event,
                tenant_id: &tenant,
                voter_id: VOTER,
                area_id: &area,
                notification_pending: false,
                vote_notification: None,
            },
            signing_key.clone(),
            &Some(ISO8601::now().timestamp()),
            &None,
            &None,
            &None,
            &[],
            false,
            CastVoteStatus::Valid,
            &audit,
        )
        .await
    }

    #[tokio::test]
    #[ignore = "requires the disposable devenv database fixture"]
    async fn accepted_vote_commits_with_its_signed_event_and_a_refused_vote_with_none() {
        let mut client = test_client().await;
        let fixture = open_election(&mut client).await;
        let signing_key = StrandSignatureSk::gen().unwrap();

        let (_, channel, pending) = cast(&mut client, &fixture, &signing_key).await.unwrap();
        let stored: serde_json::Value = client
            .query_one(
                "SELECT input FROM sequent_backend.electoral_log_outbox WHERE id = $1",
                &[&pending.id],
            )
            .await
            .unwrap()
            .get(0);
        let message: ElectoralLogMessage =
            serde_json::from_str(&pending.input.body.as_raw()).unwrap();
        println!(
            "accepted: channel {channel}, votes {}, outbox events {}, kind {}",
            count(&client, "cast_vote", &fixture).await,
            count(&client, "electoral_log_outbox", &fixture).await,
            message.statement_kind
        );
        assert_eq!(stored, serde_json::to_value(&pending.input).unwrap());
        assert_eq!(message.statement_kind, "CastVote");
        assert_eq!(count(&client, "cast_vote", &fixture).await, 1);
        assert_eq!(count(&client, "electoral_log_outbox", &fixture).await, 1);

        // One vote is allowed: the database refuses the second and rolls back
        // the event stored before it.
        let refused = cast(&mut client, &fixture, &signing_key).await;
        println!(
            "refused: {:?}, votes {}, outbox events {}",
            refused.as_ref().err(),
            count(&client, "cast_vote", &fixture).await,
            count(&client, "electoral_log_outbox", &fixture).await
        );
        assert!(matches!(
            refused,
            Err(CastVoteError::InsertFailedExceedsAllowedRevotes)
        ));
        assert_eq!(count(&client, "cast_vote", &fixture).await, 1);
        assert_eq!(count(&client, "electoral_log_outbox", &fixture).await, 1);
        remove(&client, &fixture).await;
    }
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn discarding_a_voters_ballots_returns_the_ids_it_discarded() {
    let mut client = test_client().await;
    let transaction = client.transaction().await.unwrap();
    let tenant = Uuid::new_v4();
    let event = Uuid::new_v4();
    let mut expected = Vec::new();
    for (voter, status) in [
        ("voter", CastVoteStatus::Valid),
        ("voter", CastVoteStatus::InProgress),
        ("voter", CastVoteStatus::Discarded),
        ("other-voter", CastVoteStatus::Valid),
    ] {
        let row = transaction
            .query_one(
                r#"
            INSERT INTO sequent_backend.cast_vote
                (tenant_id, election_event_id, election_id, voter_id_string, status)
            VALUES ($1, $2, $3, $4, $5)
            RETURNING id
            "#,
                &[
                    &tenant,
                    &event,
                    &Uuid::new_v4(),
                    &voter,
                    &status.to_string(),
                ],
            )
            .await
            .unwrap();
        if voter == "voter" && status != CastVoteStatus::Discarded {
            expected.push(row.get::<_, Uuid>("id"));
        }
    }

    let mut discarded =
        postgres::cast_vote::discard_voter_cast_votes(&transaction, &tenant, &event, "voter")
            .await
            .unwrap();
    discarded.sort();
    expected.sort();
    assert_eq!(discarded, expected);
    assert!(
        postgres::cast_vote::discard_voter_cast_votes(&transaction, &tenant, &event, "voter")
            .await
            .unwrap()
            .is_empty()
    );
    transaction.rollback().await.unwrap();
}

/// The cast check and the tally read only the ballot styles of published
/// publications. A generated draft keeps its styles live until it is
/// published, so filtering on the style alone would also return the draft's.
#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn only_published_ballot_styles_are_read() {
    use sequent_core::ballot::Contest;
    use sequent_core::fixtures::ballot_codec::{get_test_contest, get_writein_ballot_style};

    let mut client = test_client().await;
    let transaction = client.transaction().await.unwrap();
    let fixture = ElectionFixture::create(&transaction).await;
    let other_area = Uuid::new_v4();
    // Each style has a single contest named after its case:
    // (contest, area, published, publication deleted, style deleted).
    let cases = [
        ("published", fixture.area, true, false, false),
        ("draft", fixture.area, false, false, false),
        ("deleted-publication", fixture.area, true, true, false),
        ("deleted-style", fixture.area, true, false, true),
        ("other-area", other_area, true, false, false),
    ];
    for (contest_id, area, published, publication_deleted, style_deleted) in cases {
        let publication = Uuid::new_v4();
        transaction
            .execute(
                "INSERT INTO sequent_backend.ballot_publication
                    (id, tenant_id, election_event_id, is_generated, published_at, deleted_at)
                VALUES ($1, $2, $3, true, CASE WHEN $4 THEN now() END, CASE WHEN $5 THEN now() END)",
                &[
                    &publication,
                    &fixture.tenant,
                    &fixture.event,
                    &published,
                    &publication_deleted,
                ],
            )
            .await
            .unwrap();
        let ballot_style = BallotStyle {
            contests: vec![Contest {
                id: contest_id.to_string(),
                ..get_test_contest()
            }],
            ..get_writein_ballot_style()
        };
        transaction
            .execute(
                "INSERT INTO sequent_backend.ballot_style
                    (id, tenant_id, election_event_id, election_id, area_id, ballot_eml,
                     deleted_at, ballot_publication_id)
                VALUES ($1, $2, $3, $4, $5, $6, CASE WHEN $7 THEN now() END, $8)",
                &[
                    &Uuid::new_v4(),
                    &fixture.tenant,
                    &fixture.event,
                    &fixture.election,
                    &area,
                    &serde_json::to_string(&ballot_style).unwrap(),
                    &style_deleted,
                    &publication,
                ],
            )
            .await
            .unwrap();
    }

    let cast_styles = get_published_style_contest_ids(
        &transaction,
        &fixture.tenant.to_string(),
        &fixture.event.to_string(),
        &fixture.election.to_string(),
        &fixture.area.to_string(),
    )
    .await
    .unwrap();
    assert_eq!(cast_styles, vec![HashSet::from(["published".to_string()])]);

    let mut tally_contests: Vec<String> = get_ballot_styles_by_elections(
        &transaction,
        &fixture.tenant.to_string(),
        &fixture.event.to_string(),
        &vec![fixture.election.to_string()],
        None,
    )
    .await
    .unwrap()
    .iter()
    .flat_map(|style| read_style_contest_ids(style).unwrap())
    .collect();
    tally_contests.sort();
    assert_eq!(tally_contests, ["other-area", "published"]);
    transaction.rollback().await.unwrap();
}
