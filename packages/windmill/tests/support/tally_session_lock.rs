// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! A tally run writes into its session only while it holds the session's
//! lock: once another run took the session over, neither its result nor its
//! error may land there.

use super::{fixture, run, Tenant};
use chrono::{Duration, Local};
use sequent_core::types::ceremonies::TallyExecutionStatus;
use uuid::Uuid;
use windmill::services::ceremonies::tally_session_error::fail_tally_session_over_sealed_ballots;
use windmill::services::pg_lock::PgLock;
use windmill::tasks::execute_tally_session::transactions_wrapper;

const LOCK_LOST: &str = "is no longer held by this task";

/// The queued type of an initialization report. Queued without elections, the
/// run fails when it looks for the report's template, before it needs
/// anything but the database.
const INITIALIZATION_REPORT: &str = "INITIALIZATION_REPORT";

/// A committed tally session in progress, and the lock its task takes.
struct Session {
    tenant: Tenant,
    event: String,
    session: String,
    lock: PgLock,
}

impl Session {
    async fn new() -> Session {
        let [tenant, event, keys_ceremony, session] = [(); 4].map(|_| Uuid::new_v4().to_string());
        let tenant = Tenant::new(tenant).await;
        let client = fixture().await.get().await.unwrap();
        client
            .execute(
                "INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol)
                 VALUES ($1::text::uuid, $2::text::uuid, 'RSA256')",
                &[&event, &tenant.0],
            )
            .await
            .unwrap();
        client
            .execute(
                "INSERT INTO sequent_backend.keys_ceremony
                     (id, tenant_id, election_event_id, trustee_ids, threshold)
                 VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, '{}', 1)",
                &[&keys_ceremony, &tenant.0, &event],
            )
            .await
            .unwrap();
        client
            .execute(
                "INSERT INTO sequent_backend.tally_session
                     (id, tenant_id, election_event_id, keys_ceremony_id, threshold,
                      execution_status)
                 VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, $4::text::uuid, 1, $5)",
                &[
                    &session,
                    &tenant.0,
                    &event,
                    &keys_ceremony,
                    &TallyExecutionStatus::IN_PROGRESS.to_string(),
                ],
            )
            .await
            .unwrap();
        let lock = PgLock::acquire(
            format!("execute_tally_session-{}-{event}-{session}", tenant.0),
            "this run".into(),
            Local::now() + Duration::seconds(120),
        )
        .await
        .unwrap();
        Session {
            tenant,
            event,
            session,
            lock,
        }
    }

    async fn add_execution(&self) {
        let client = fixture().await.get().await.unwrap();
        client
            .execute(
                "INSERT INTO sequent_backend.tally_session_execution
                     (tenant_id, election_event_id, tally_session_id, current_message_id, status)
                 VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, 0,
                         '{\"logs\": [], \"trustees\": [], \"elections_status\": []}'::jsonb)",
                &[&self.tenant.0, &self.event, &self.session],
            )
            .await
            .unwrap();
    }

    /// Another run takes the session's lock over, as it can once the lock of
    /// a run that stopped renewing it has expired.
    async fn lose_lock(&self) {
        let client = fixture().await.get().await.unwrap();
        let taken = client
            .execute(
                "UPDATE sequent_backend.lock SET value = 'another run' WHERE key = $1",
                &[&self.lock.key],
            )
            .await
            .unwrap();
        assert_eq!(taken, 1);
    }

    async fn run(&self, tally_type: Option<&str>) -> Result<(), String> {
        transactions_wrapper(
            self.tenant.0.clone(),
            self.event.clone(),
            self.session.clone(),
            tally_type.map(str::to_string),
            None,
            false,
            self.lock.clone(),
        )
        .await
        .map_err(|error| error.full_message())
    }

    /// The last log line of every execution row, oldest row first.
    async fn logged(&self) -> Vec<Option<String>> {
        let client = fixture().await.get().await.unwrap();
        client
            .query(
                "SELECT status->'logs'->-1->>'log_text'
                 FROM sequent_backend.tally_session_execution
                 WHERE tally_session_id = $1::text::uuid ORDER BY created_at",
                &[&self.session],
            )
            .await
            .unwrap()
            .into_iter()
            .map(|row| row.get(0))
            .collect()
    }

    async fn execution_status(&self) -> String {
        let client = fixture().await.get().await.unwrap();
        client
            .query_one(
                "SELECT execution_status FROM sequent_backend.tally_session
                 WHERE id = $1::text::uuid",
                &[&self.session],
            )
            .await
            .unwrap()
            .get(0)
    }

    async fn delete(self) {
        let client = fixture().await.get().await.unwrap();
        client
            .execute(
                "DELETE FROM sequent_backend.lock WHERE key = $1",
                &[&self.lock.key],
            )
            .await
            .unwrap();
        for table in ["tally_session_execution", "tally_session", "keys_ceremony"] {
            client
                .execute(
                    &format!(
                        "DELETE FROM sequent_backend.{table} WHERE tenant_id = $1::text::uuid"
                    ),
                    &[&self.tenant.0],
                )
                .await
                .unwrap();
        }
        client
            .execute(
                "DELETE FROM sequent_backend.election_event WHERE tenant_id = $1::text::uuid",
                &[&self.tenant.0],
            )
            .await
            .unwrap();
        self.tenant.delete().await;
    }
}

#[test]
fn a_failed_tally_logs_its_error_in_the_session() {
    run(async {
        let session = Session::new().await;
        session.add_execution().await;

        let error = session.run(Some(INITIALIZATION_REPORT)).await.unwrap_err();

        assert!(!error.contains(LOCK_LOST), "{error}");
        let logged = session.logged().await;
        assert_eq!(logged.len(), 2, "{logged:?}");
        assert_eq!(logged[0], None);
        assert!(
            logged[1]
                .as_deref()
                .is_some_and(|text| text.contains("initialization report")),
            "{logged:?}"
        );
        session.delete().await;
    })
}

#[test]
fn a_failed_tally_that_lost_its_lock_leaves_the_session_as_it_is() {
    run(async {
        let session = Session::new().await;
        session.add_execution().await;
        session.lose_lock().await;

        // The error comes from the first commit of an initialization report,
        // the publication of the cast vote key.
        let error = session.run(Some(INITIALIZATION_REPORT)).await.unwrap_err();

        assert!(error.contains(LOCK_LOST), "{error}");
        assert_eq!(session.logged().await, vec![None]);
        session.delete().await;
    })
}

#[test]
fn a_finished_tally_that_lost_its_lock_is_not_committed() {
    run(async {
        // Without an execution row there is nothing to tally, so the run gets
        // to its commit.
        let session = Session::new().await;
        assert_eq!(session.run(None).await, Ok(()));

        session.lose_lock().await;

        let error = session.run(None).await.unwrap_err();
        assert!(error.contains(LOCK_LOST), "{error}");
        session.delete().await;
    })
}

#[test]
fn sealed_ballots_fail_a_session_only_while_its_lock_is_held() {
    run(async {
        let session = Session::new().await;
        session.add_execution().await;
        let refuse = || {
            fail_tally_session_over_sealed_ballots(
                "ballot box 7 has no seal",
                &session.tenant.0,
                &session.event,
                &session.session,
                &session.lock,
            )
        };
        let in_progress = TallyExecutionStatus::IN_PROGRESS.to_string();

        session.lose_lock().await;
        refuse().await.unwrap();

        assert_eq!(session.execution_status().await, in_progress);
        assert_eq!(session.logged().await, vec![None]);

        let held = fixture().await.get().await.unwrap();
        held.execute(
            "UPDATE sequent_backend.lock SET value = $2 WHERE key = $1",
            &[&session.lock.key, &session.lock.value],
        )
        .await
        .unwrap();
        refuse().await.unwrap();

        assert_eq!(
            session.execution_status().await,
            TallyExecutionStatus::FAILED.to_string()
        );
        assert_eq!(session.logged().await.len(), 2);
        session.delete().await;
    })
}
