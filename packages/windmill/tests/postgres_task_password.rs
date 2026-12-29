// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The password harvest stores in the vault for a Celery task, such as the
//! trustee export and the election-event import passwords, against the
//! migrated schema with a synthetic `EnvVarMasterSecret`: the vault holds it
//! encrypted, a task reads back only the password stored for its own task
//! execution and tenant, and a task execution stores one password.
//!
//! [`store_task_password`] and [`load_task_password`], which open their own
//! connection, are tested with the other global-pool adapters in
//! `postgres_task_adapters_global_pool.rs`.
//!
//! [`store_task_password`]: windmill::services::task_password::store_task_password
//! [`load_task_password`]: windmill::services::task_password::load_task_password
#[path = "support/schema.rs"]
mod schema;

use anyhow::Result;
use deadpool_postgres::Transaction;
use sequent_core::types::secret::SecretString;
use uuid::Uuid;
use windmill::services::task_password::{read_task_password, save_task_password};

const PASSWORD: &str = "the-task-password";

fn check_env() -> Result<()> {
    assert_eq!(std::env::var("SECRETS_BACKEND")?, "EnvVarMasterSecret");
    assert_eq!(std::env::var("MASTER_SECRET")?, "11".repeat(32));
    Ok(())
}

async fn tenant(tx: &Transaction<'_>) -> Result<String> {
    let tenant = Uuid::new_v4().to_string();
    tx.execute(
        "INSERT INTO sequent_backend.tenant(id,slug) VALUES($1::text::uuid,$1)",
        &[&tenant],
    )
    .await?;
    Ok(tenant)
}

#[tokio::test]
#[ignore = "isolated migrated PostgreSQL and synthetic EnvVarMasterSecret only"]
async fn a_task_reads_back_the_password_stored_for_it() -> Result<()> {
    check_env()?;
    let pool = schema::pool().await;
    let mut db = pool.get().await?;
    let tx = db.transaction().await?;
    let tenant_id = tenant(&tx).await?;
    let task_execution_id = Uuid::new_v4().to_string();

    let secret_id = save_task_password(
        &tx,
        &tenant_id,
        &task_execution_id,
        &SecretString::from(PASSWORD),
    )
    .await?;

    let row = tx
        .query_one(
            "SELECT key, value FROM sequent_backend.secret WHERE id = $1::text::uuid",
            &[&secret_id],
        )
        .await?;
    assert_eq!(
        row.get::<_, String>("key"),
        format!("task-password-{task_execution_id}")
    );
    let value: Vec<u8> = row.get("value");
    assert!(
        !value
            .windows(PASSWORD.len())
            .any(|window| window == PASSWORD.as_bytes()),
        "the vault stores the password encrypted"
    );

    let password = read_task_password(&tx, &tenant_id, &task_execution_id, &secret_id).await?;
    assert_eq!(password.expose_secret(), PASSWORD);
    tx.rollback().await?;
    Ok(())
}

#[tokio::test]
#[ignore = "isolated migrated PostgreSQL and synthetic EnvVarMasterSecret only"]
async fn another_task_or_tenant_cannot_read_the_password() -> Result<()> {
    check_env()?;
    let pool = schema::pool().await;
    let mut db = pool.get().await?;
    let tx = db.transaction().await?;
    let tenant_id = tenant(&tx).await?;
    let other_tenant_id = tenant(&tx).await?;
    let task_execution_id = Uuid::new_v4().to_string();
    let secret_id = save_task_password(
        &tx,
        &tenant_id,
        &task_execution_id,
        &SecretString::from(PASSWORD),
    )
    .await?;

    let refusals = [
        // Another task execution of the same tenant.
        read_task_password(&tx, &tenant_id, &Uuid::new_v4().to_string(), &secret_id).await,
        // The same task execution named under another tenant.
        read_task_password(&tx, &other_tenant_id, &task_execution_id, &secret_id).await,
        // A secret id that doesn't exist.
        read_task_password(
            &tx,
            &tenant_id,
            &task_execution_id,
            &Uuid::new_v4().to_string(),
        )
        .await,
    ];
    for refusal in refusals {
        let error = refusal.expect_err("only its own task execution reads the password");
        assert!(!format!("{error:#}").contains(PASSWORD), "{error:#}");
    }
    tx.rollback().await?;
    Ok(())
}

#[tokio::test]
#[ignore = "isolated migrated PostgreSQL and synthetic EnvVarMasterSecret only"]
async fn a_task_execution_stores_one_password() -> Result<()> {
    check_env()?;
    let pool = schema::pool().await;
    let mut db = pool.get().await?;
    let tx = db.transaction().await?;
    let tenant_id = tenant(&tx).await?;
    let task_execution_id = Uuid::new_v4().to_string();
    let secret_id = save_task_password(
        &tx,
        &tenant_id,
        &task_execution_id,
        &SecretString::from(PASSWORD),
    )
    .await?;

    let error = save_task_password(
        &tx,
        &tenant_id,
        &task_execution_id,
        &SecretString::from("a-replacement"),
    )
    .await
    .expect_err("the first password is never replaced");
    assert!(!format!("{error:#}").contains("a-replacement"), "{error:#}");
    let password = read_task_password(&tx, &tenant_id, &task_execution_id, &secret_id).await?;
    assert_eq!(password.expose_secret(), PASSWORD);
    tx.rollback().await?;
    Ok(())
}
