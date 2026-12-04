// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The notifications in `sequent_backend.notification_outbox`.

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use deadpool_postgres::{Client, Pool};
use serde::Serialize;
use std::time::Duration;
use strum_macros::{Display, EnumString};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, EnumString, Serialize)]
#[strum(serialize_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Waiting for its first or next attempt.
    Pending,
    Delivered,
    /// Refused for good by the endpoint or by the plugin.
    Failed,
    /// Not delivered within the retry window.
    Expired,
}

/// A notification taken for one delivery attempt.
#[derive(Debug, Clone)]
pub struct Claimed {
    pub id: Uuid,
    pub plugin: String,
    pub election_event_id: Uuid,
    pub event: serde_json::Value,
    /// Attempts so far, this one included.
    pub attempts: i32,
    pub created_at: DateTime<Utc>,
}

/// How an attempt ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttemptResult {
    Delivered,
    Failed,
    /// Send again after the delay, unless the retry window ends first.
    Retry(Duration),
}

/// What the endpoint or the attempt said, stored with the notification.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AttemptDetail {
    pub http_status: Option<u16>,
    pub code: Option<String>,
    pub error: Option<String>,
}

/// A notification as a reconciliation lists it.
#[derive(Debug, Clone, Serialize)]
pub struct Record {
    pub notification_id: Uuid,
    pub key: String,
    pub event: serde_json::Value,
    pub status: String,
    pub delivered_at: Option<DateTime<Utc>>,
}

/// What a scrape reports about the notifications waiting.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Backlog {
    pub pending: i64,
    pub oldest_pending_secs: f64,
}

#[derive(Clone)]
pub struct Store {
    pool: Pool,
}

impl Store {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub fn connect(database_url: &str) -> Result<Self> {
        let mut config = deadpool_postgres::Config::new();
        config.url = Some(database_url.to_string());
        let pool = config
            .create_pool(
                Some(deadpool_postgres::Runtime::Tokio1),
                tokio_postgres::NoTls,
            )
            .context("Error creating the database pool")?;
        Ok(Self::new(pool))
    }

    pub fn pool(&self) -> Pool {
        self.pool.clone()
    }

    async fn client(&self) -> Result<Client> {
        self.pool.get().await.context("Error getting DB pool")
    }

    /// Stores a notification unless the plugin already has one with this key
    /// for the election event. Returns whether it was stored.
    pub async fn insert(
        &self,
        plugin: &str,
        tenant_id: &Uuid,
        election_event_id: &Uuid,
        key: &str,
        event: &serde_json::Value,
        retry_window: Duration,
    ) -> Result<bool> {
        let inserted = self
            .client()
            .await?
            .execute(
                "INSERT INTO sequent_backend.notification_outbox \
                 (plugin, tenant_id, election_event_id, key, event, expires_at) \
                 VALUES ($1, $2, $3, $4, $5, now() + make_interval(secs => $6)) \
                 ON CONFLICT ON CONSTRAINT notification_outbox_key DO NOTHING",
                &[
                    &plugin,
                    tenant_id,
                    election_event_id,
                    &key,
                    event,
                    &retry_window.as_secs_f64(),
                ],
            )
            .await
            .context("Error storing a notification")?;
        Ok(inserted == 1)
    }

    /// Takes up to `limit` notifications that are due, counting an attempt on
    /// each and hiding it from other claims for `lease`. A notification
    /// whose attempt never reports back, because the process stopped, is due
    /// again when the lease ends.
    pub async fn claim(&self, limit: i64, lease: Duration) -> Result<Vec<Claimed>> {
        let pending = Status::Pending.to_string();
        let rows = self
            .client()
            .await?
            .query(
                "UPDATE sequent_backend.notification_outbox AS outbox \
                 SET attempts = outbox.attempts + 1, \
                     next_attempt_at = now() + make_interval(secs => $1) \
                 WHERE outbox.id IN ( \
                     SELECT id FROM sequent_backend.notification_outbox \
                     WHERE status = $2 AND next_attempt_at <= now() \
                     ORDER BY next_attempt_at LIMIT $3 FOR UPDATE SKIP LOCKED) \
                 RETURNING outbox.id, outbox.plugin, outbox.election_event_id, outbox.event, \
                           outbox.attempts, outbox.created_at",
                &[&lease.as_secs_f64(), &pending, &limit],
            )
            .await
            .context("Error claiming notifications")?;
        rows.iter()
            .map(|row| {
                Ok(Claimed {
                    id: row.try_get(0)?,
                    plugin: row.try_get(1)?,
                    election_event_id: row.try_get(2)?,
                    event: row.try_get(3)?,
                    attempts: row.try_get(4)?,
                    created_at: row.try_get(5)?,
                })
            })
            .collect()
    }

    /// Expires the notifications that were attempted, are due again and
    /// whose retry window has ended: an attempt that never reported back must
    /// not be repeated after the window. A notification that was never
    /// attempted is left for its first attempt. Returns each one's plugin.
    pub async fn expire_overdue(&self) -> Result<Vec<String>> {
        let rows = self
            .client()
            .await?
            .query(
                "UPDATE sequent_backend.notification_outbox SET status = $1 \
                 WHERE status = $2 AND attempts > 0 \
                   AND next_attempt_at <= now() AND expires_at <= now() \
                 RETURNING plugin",
                &[&Status::Expired.to_string(), &Status::Pending.to_string()],
            )
            .await
            .context("Error expiring notifications")?;
        rows.iter().map(|row| Ok(row.try_get(0)?)).collect()
    }

    /// Records how an attempt ended and returns the notification's status,
    /// or nothing when another attempt, started after this one's lease
    /// ended, already settled it. A retry that would start after the retry
    /// window expires the notification instead.
    pub async fn record(
        &self,
        id: &Uuid,
        result: &AttemptResult,
        detail: &AttemptDetail,
    ) -> Result<Option<Status>> {
        let (status, delay) = match result {
            AttemptResult::Delivered => (Status::Delivered, Duration::ZERO),
            AttemptResult::Failed => (Status::Failed, Duration::ZERO),
            AttemptResult::Retry(delay) => (Status::Pending, *delay),
        };
        let row = self
            .client()
            .await?
            .query_opt(
                "UPDATE sequent_backend.notification_outbox SET \
                     status = CASE \
                         WHEN $2 = $6 AND now() + make_interval(secs => $3) >= expires_at \
                         THEN $7 ELSE $2 END, \
                     next_attempt_at = now() + make_interval(secs => $3), \
                     delivered_at = CASE WHEN $2 = $8 THEN now() END, \
                     last_http_status = $4, last_code = $5, last_error = $9 \
                 WHERE id = $1 AND status = $6 \
                 RETURNING status",
                &[
                    id,
                    &status.to_string(),
                    &delay.as_secs_f64(),
                    &detail.http_status.map(i32::from),
                    &detail.code,
                    &Status::Pending.to_string(),
                    &Status::Expired.to_string(),
                    &Status::Delivered.to_string(),
                    &detail.error,
                ],
            )
            .await
            .context("Error recording a delivery attempt")?;
        row.map(|row| Ok(row.try_get::<_, String>(0)?.parse()?))
            .transpose()
    }

    /// The notifications of a plugin for an election event, oldest first.
    pub async fn records(&self, plugin: &str, election_event_id: &Uuid) -> Result<Vec<Record>> {
        let rows = self
            .client()
            .await?
            .query(
                "SELECT id, key, event, status, delivered_at \
                 FROM sequent_backend.notification_outbox \
                 WHERE plugin = $1 AND election_event_id = $2 ORDER BY created_at, id",
                &[&plugin, election_event_id],
            )
            .await
            .context("Error reading notifications")?;
        rows.iter()
            .map(|row| {
                Ok(Record {
                    notification_id: row.try_get(0)?,
                    key: row.try_get(1)?,
                    event: row.try_get(2)?,
                    status: row.try_get(3)?,
                    delivered_at: row.try_get(4)?,
                })
            })
            .collect()
    }

    pub async fn backlog(&self) -> Result<Backlog> {
        let row = self
            .client()
            .await?
            .query_one(
                "SELECT count(*), \
                        coalesce(extract(epoch FROM now() - min(created_at)), 0)::float8 \
                 FROM sequent_backend.notification_outbox WHERE status = $1",
                &[&Status::Pending.to_string()],
            )
            .await
            .context("Error reading the notification backlog")?;
        Ok(Backlog {
            pending: row.try_get(0)?,
            oldest_pending_secs: row.try_get(1)?,
        })
    }
}
