// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the last reconciliation apply of an event left behind. Each apply
//! records its `Sequence` in the annotations of its own task execution, in the
//! transaction that applies the changes, and the event's state is read back
//! from those tasks.

use crate::postgres::tasks_execution::{
    get_task_annotations_with_highest_value, merge_task_execution_annotations,
};
use crate::types::tasks::ETasksExecution;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use serde::{Deserialize, Serialize};
use tracing::instrument;

const APPLIED_SEQUENCE_KEY: &str = "datafix:applied_sequence";

/// The `Sequence` of an applied reconciliation file and whether some of its
/// rows failed. Only that state permits another apply at the same `Sequence`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedSequence {
    #[serde(rename = "datafix:applied_sequence")]
    pub sequence: i64,
    #[serde(rename = "datafix:apply_had_failures")]
    pub had_failures: bool,
}

/// The highest `Sequence` applied to the event, as its most recent apply left
/// it. `None` means no reconciliation has ever been applied; this distinction
/// is required because the legitimate kickoff file uses `Sequence=0`.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_last_applied_sequence(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Option<AppliedSequence>> {
    get_task_annotations_with_highest_value(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &ETasksExecution::APPLY_RECONCILIATION_PATCH.to_string(),
        APPLIED_SEQUENCE_KEY,
    )
    .await?
    .map(|annotations| {
        serde_json::from_value(annotations).context("Invalid applied reconciliation Sequence")
    })
    .transpose()
}

/// Records the apply in its task execution. It is committed, or not, together
/// with the changes made by the same transaction. Refused if a newer file was
/// applied to the event in the meantime.
#[instrument(skip(hasura_transaction), err)]
pub async fn record_applied_sequence(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    task_execution_id: &str,
    applied: AppliedSequence,
) -> Result<()> {
    let last = get_last_applied_sequence(hasura_transaction, tenant_id, election_event_id).await?;
    if let Some(last) = last.filter(|last| last.sequence > applied.sequence) {
        return Err(anyhow!(
            "Sequence {} is older than the last applied Sequence {}",
            applied.sequence,
            last.sequence
        ));
    }
    merge_task_execution_annotations(
        hasura_transaction,
        tenant_id,
        task_execution_id,
        &serde_json::to_value(applied)?,
    )
    .await
}

#[cfg(test)]
mod postgres_tests {
    use super::*;
    use crate::services::database::generate_hasura_pool;
    use uuid::Uuid;

    const TASKS_EXECUTION_TABLE: &str = r#"
        CREATE SCHEMA IF NOT EXISTS sequent_backend;
        CREATE TABLE sequent_backend.tasks_execution (
            id UUID PRIMARY KEY,
            tenant_id UUID NOT NULL,
            election_event_id UUID,
            type TEXT NOT NULL,
            annotations JSONB,
            created_at TIMESTAMPTZ NOT NULL
        );
    "#;

    /// Adds a task created `minute` minutes into the hour and returns its id.
    async fn add_task(
        transaction: &Transaction<'_>,
        tenant: &Uuid,
        event: &Uuid,
        task_type: ETasksExecution,
        minute: i32,
    ) -> Result<String> {
        let id = Uuid::new_v4();
        transaction
            .execute(
                "INSERT INTO sequent_backend.tasks_execution
                    (id, tenant_id, election_event_id, type, annotations, created_at)
                 VALUES ($1, $2, $3, $4, NULL,
                    timestamptz '2026-01-01 00:00:00Z' + make_interval(mins => $5))",
                &[&id, tenant, event, &task_type.to_string(), &minute],
            )
            .await?;
        Ok(id.to_string())
    }

    #[tokio::test]
    #[ignore = "requires an empty PostgreSQL configured through HASURA_DB__*; exercised by the dedicated CI job"]
    async fn the_state_is_the_latest_apply_of_the_highest_sequence() -> Result<()> {
        let pool = generate_hasura_pool().await?;
        let mut client = pool.get().await?;
        let transaction = client.transaction().await?;
        transaction.batch_execute(TASKS_EXECUTION_TABLE).await?;
        let (tenant, event, other_event) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let (tenant_id, event_id) = (tenant.to_string(), event.to_string());
        let apply = ETasksExecution::APPLY_RECONCILIATION_PATCH;

        // An apply that never finished and another event's apply don't count.
        add_task(&transaction, &tenant, &event, apply.clone(), 0).await?;
        let other_task = add_task(&transaction, &tenant, &other_event, apply.clone(), 0).await?;
        let other_applied = AppliedSequence {
            sequence: 99,
            had_failures: false,
        };
        record_applied_sequence(
            &transaction,
            &tenant_id,
            &other_event.to_string(),
            &other_task,
            other_applied,
        )
        .await?;
        assert_eq!(
            get_last_applied_sequence(&transaction, &tenant_id, &event_id).await?,
            None
        );

        // The kickoff file, a file with failed rows and its retry.
        for (minute, sequence, had_failures) in [(1, 0, false), (2, 10, true), (3, 10, false)] {
            let task = add_task(&transaction, &tenant, &event, apply.clone(), minute).await?;
            let applied = AppliedSequence {
                sequence,
                had_failures,
            };
            record_applied_sequence(&transaction, &tenant_id, &event_id, &task, applied).await?;
            assert_eq!(
                get_last_applied_sequence(&transaction, &tenant_id, &event_id).await?,
                Some(applied)
            );
        }

        // An older file can't be recorded after a newer one.
        let task = add_task(&transaction, &tenant, &event, apply, 4).await?;
        let older = AppliedSequence {
            sequence: 9,
            had_failures: false,
        };
        assert!(
            record_applied_sequence(&transaction, &tenant_id, &event_id, &task, older)
                .await
                .is_err()
        );
        assert_eq!(
            get_last_applied_sequence(&transaction, &tenant_id, &event_id).await?,
            Some(AppliedSequence {
                sequence: 10,
                had_failures: false,
            })
        );

        transaction.rollback().await?;
        Ok(())
    }
}
