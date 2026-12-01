// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! One electoral-log database per election event.
//!
//! An election event's board, the sealed logs it continues and its ballot box live in
//! a database of their own, named after the event: `<ELECTORAL_LOG_PG_DATABASE>_<event
//! ID as 32 hexadecimal digits>`. The database of `ELECTORAL_LOG_PG_DATABASE` holds the
//! catalog of these databases, `electoral_log_events`, and marks the events whose
//! ballot boxes have work for background tasks.
//!
//! A database is copied, backed up, restored and dropped with its event, and
//! everything a checkpoint commits to is in it.
//!
//! A tenant's log, which records what happens outside election events, has a
//! database of its own too: `<ELECTORAL_LOG_PG_DATABASE>_t<tenant ID as 32
//! hexadecimal digits>`, listed in `electoral_log_tenants`. A deleted election
//! event's database is retired instead of dropped: renamed, closed to connections
//! and listed in `electoral_log_retired_events` until it is erased.

use super::ballot_box::canonical_uuid;
use super::console::check_role_name;
use super::postgres::{
    LogScope, PostgresConnection, PostgresStore, BACKUP_USER_ENV, READER_USER_ENV,
};
use crate::{
    domain::{ElectoralLogMessage, LogEntry, LogQuery, StoredRecord},
    ports::ElectoralLogStore,
};
use anyhow::{anyhow, bail, ensure, Context, Result};
use async_trait::async_trait;
use std::{
    collections::HashMap,
    env,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::OnceCell;

/// Connections of each election event's pool.
pub const EVENT_POOL_SIZE_ENV: &str = "ELECTORAL_LOG_PG_EVENT_POOL_SIZE";
pub const DEFAULT_EVENT_POOL_SIZE: usize = 4;
/// Election event databases a process keeps pools of. Opening another one drops the
/// pool used least recently.
pub const OPEN_EVENTS_ENV: &str = "ELECTORAL_LOG_PG_OPEN_EVENTS";
pub const DEFAULT_OPEN_EVENTS: usize = 16;
/// Connections of the catalog's pool.
const CATALOG_POOL_SIZE: usize = 4;
/// Longest wait for another process's creation of an event database.
const CREATE_LOCK_TIMEOUT: &str = "120s";
/// PostgreSQL's limit on identifiers.
pub const MAX_DATABASE_NAME_BYTES: usize = 63;
/// Separates the base database's name from the event in an event database's name.
const DATABASE_NAME_SEPARATOR: &str = "_";
/// Text before the event ID at the end of an election event's board name.
const BOARD_EVENT_MARKER: &str = "event";
/// Text before the start of the tenant ID in an election event's board name.
const BOARD_TENANT_MARKER: &str = "tenant";
/// Length of an election event ID without hyphens.
const EVENT_HEX_LEN: usize = 32;
/// Text between the separator and the tenant in a tenant database's name. With it
/// the name is a digit longer than an event database's.
const TENANT_DATABASE_MARKER: &str = "t";
/// Text between the separator and the retirement time in a retired database's name.
const RETIRED_DATABASE_MARKER: &str = "r";
/// Prefix of a tenant's key among the open pools, which events key by their ID.
const TENANT_POOL_PREFIX: &str = "tenant:";
/// Connections idle for longer are closed.
const IDLE_CONNECTION: Duration = Duration::from_secs(60);
/// How often idle connections are looked for.
const IDLE_SWEEP: Duration = Duration::from_secs(30);
/// A process marks an event's ballot activity at most this often.
pub const ACTIVITY_MARK_INTERVAL: Duration = Duration::from_secs(10);
/// A mark is cleared only when older than this, which covers marks a process skipped
/// within `ACTIVITY_MARK_INTERVAL` and votes accepted while the event was checked.
pub const ACTIVITY_CLEAR_MARGIN: Duration = Duration::from_secs(60);
/// Session advisory lock that serializes the creation of event databases.
const CREATE_DATABASE_LOCK: i64 = 7_307_648_119_525_449_475;
/// Catalog of the event databases, applied to the base database.
pub const CATALOG_SCHEMA: &str = include_str!("../../catalog.sql");

/// How to mark an event's ballot activity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityMark {
    /// Unless this process marked the event in the last `ACTIVITY_MARK_INTERVAL`, as
    /// accepting a vote does.
    Throttled,
    /// Always, as before waiting for the sequencer.
    Immediate,
}

/// An election event with a database of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventDatabase {
    pub election_event_id: String,
    pub tenant_id: String,
    pub database_name: String,
}

/// A tenant with a log database of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenantDatabase {
    pub tenant_id: String,
    pub database_name: String,
}

/// A deleted election event's database, kept closed until it is erased.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetiredEventDatabase {
    pub election_event_id: String,
    pub tenant_id: String,
    pub database_name: String,
}

#[derive(Clone, Copy)]
enum RetiredAccess {
    ReadOnly,
    PrivacyPurge,
}

/// Whose log a board is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardOwner {
    /// An election event, by its ID.
    Event(String),
    /// A tenant, by its ID.
    Tenant(String),
}

/// An event marked as having ballots that may wait for the sequencer or for review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BallotActivity {
    pub election_event_id: String,
    pub tenant_id: String,
    pub marked_at: SystemTime,
    /// The server's time when the mark was read, before the event was checked.
    pub listed_at: SystemTime,
}

/// Pools of the event databases a process uses.
struct OpenEvents {
    stores: HashMap<String, (PostgresStore, Instant)>,
    swept: Instant,
}

struct Inner {
    connection: PostgresConnection,
    catalog: PostgresStore,
    catalog_ready: OnceCell<()>,
    pool_size: usize,
    capacity: usize,
    open: Mutex<OpenEvents>,
    marked: Mutex<HashMap<String, Instant>>,
}

/// The election events' databases on the electoral-log server, with a pool per event
/// in use. Cloning shares the pools.
#[derive(Clone)]
pub struct EventDatabases {
    inner: Arc<Inner>,
}

/// Read a positive count from `name`, or `default` when unset.
fn positive_env(name: &str, default: usize) -> Result<usize> {
    match env::var(name) {
        Ok(value) if !value.trim().is_empty() => {
            let count: usize = value
                .trim()
                .parse()
                .with_context(|| format!("{name} must be a positive integer"))?;
            ensure!(count > 0, "{name} must be a positive integer");
            Ok(count)
        }
        _ => Ok(default),
    }
}

/// Quote a name generated here as a PostgreSQL identifier.
fn quote_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Refuse new connections to a database and end the ones it has.
async fn close_database(client: &tokio_postgres::Client, database: &str) -> Result<()> {
    client
        .batch_execute(&format!(
            "ALTER DATABASE {} WITH ALLOW_CONNECTIONS false",
            quote_identifier(database)
        ))
        .await
        .with_context(|| format!("Error closing database {database}"))?;
    client
        .execute(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
             WHERE datname = $1 AND pid <> pg_backend_pid()",
            &[&database],
        )
        .await
        .with_context(|| format!("Error ending the connections to {database}"))?;
    Ok(())
}

/// The election event whose board this is: its name ends with `event` and the event
/// ID without hyphens.
pub fn event_of_board(board: &str) -> Result<String> {
    let invalid = || anyhow!("{board:?} is not an election event's board");
    let split = board
        .len()
        .checked_sub(EVENT_HEX_LEN)
        .filter(|split| board.is_char_boundary(*split))
        .ok_or_else(invalid)?;
    let (prefix, hex) = board.split_at(split);
    ensure!(prefix.ends_with(BOARD_EVENT_MARKER), invalid());
    canonical_uuid(hex).map_err(|_| invalid())
}

/// The tenant whose log this board is: its name ends with `tenant` and the tenant ID
/// without hyphens.
pub fn tenant_of_board(board: &str) -> Result<String> {
    let invalid = || anyhow!("{board:?} is not a tenant's board");
    let split = board
        .len()
        .checked_sub(EVENT_HEX_LEN)
        .filter(|split| board.is_char_boundary(*split))
        .ok_or_else(invalid)?;
    let (prefix, hex) = board.split_at(split);
    ensure!(prefix.ends_with(BOARD_TENANT_MARKER), invalid());
    canonical_uuid(hex).map_err(|_| invalid())
}

/// Whose log a board is: an election event's or a tenant's.
pub fn owner_of_board(board: &str) -> Result<BoardOwner> {
    if let Ok(event) = event_of_board(board) {
        return Ok(BoardOwner::Event(event));
    }
    tenant_of_board(board)
        .map(BoardOwner::Tenant)
        .map_err(|_| anyhow!("{board:?} is neither an election event's board nor a tenant's"))
}

/// Whether a board name names the tenant: the text between its last `tenant` and
/// `event` is the start of the tenant ID without hyphens.
fn board_names_tenant(board: &str, tenant_id: &str) -> bool {
    let Some(end) = board.rfind(BOARD_EVENT_MARKER) else {
        return false;
    };
    let Some(start) = board[..end].rfind(BOARD_TENANT_MARKER) else {
        return false;
    };
    let prefix = &board[start + BOARD_TENANT_MARKER.len()..end];
    !prefix.is_empty() && tenant_id.replace('-', "").starts_with(prefix)
}

/// Whether `database` is named as an election event's database of base database
/// `base`.
fn is_event_database_of(base: &str, database: &str) -> bool {
    database
        .strip_prefix(base)
        .and_then(|rest| rest.strip_prefix(DATABASE_NAME_SEPARATOR))
        .is_some_and(|hex| {
            hex.len() == EVENT_HEX_LEN
                && hex
                    .chars()
                    .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
        })
}

/// Whether `database` is named as a tenant's log database of base database `base`.
fn is_tenant_database_of(base: &str, database: &str) -> bool {
    database
        .strip_prefix(base)
        .and_then(|rest| rest.strip_prefix(DATABASE_NAME_SEPARATOR))
        .and_then(|rest| rest.strip_prefix(TENANT_DATABASE_MARKER))
        .is_some_and(|hex| {
            hex.len() == EVENT_HEX_LEN
                && hex
                    .chars()
                    .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
        })
}

impl EventDatabases {
    /// Read the `ELECTORAL_LOG_PG_*` variables. Refuses reader and backup roles that
    /// event databases could not be granted to, before any is created.
    pub fn from_env() -> Result<Self> {
        for role in PostgresConnection::read_roles() {
            check_role_name(&role).with_context(|| {
                format!("{READER_USER_ENV} and {BACKUP_USER_ENV} must be lowercase role names")
            })?;
        }
        Self::new(
            PostgresConnection::from_env()?,
            positive_env(EVENT_POOL_SIZE_ENV, DEFAULT_EVENT_POOL_SIZE)?,
            positive_env(OPEN_EVENTS_ENV, DEFAULT_OPEN_EVENTS)?,
        )
    }

    /// Event databases on the server of `connection`, whose database is the base: it
    /// names the event databases and holds their catalog.
    pub fn new(connection: PostgresConnection, pool_size: usize, capacity: usize) -> Result<Self> {
        let base = connection.database();
        ensure!(
            !base.is_empty()
                && base
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
            "ELECTORAL_LOG_PG_DATABASE must hold only lowercase letters, digits and \
             underscores, as event databases are named after it"
        );
        ensure!(
            base.len() + DATABASE_NAME_SEPARATOR.len() + EVENT_HEX_LEN <= MAX_DATABASE_NAME_BYTES,
            "ELECTORAL_LOG_PG_DATABASE is too long to name event databases after it: at most \
             {} bytes",
            MAX_DATABASE_NAME_BYTES - DATABASE_NAME_SEPARATOR.len() - EVENT_HEX_LEN
        );
        let catalog = connection.store_of(base, CATALOG_POOL_SIZE)?;
        Ok(Self {
            inner: Arc::new(Inner {
                connection,
                catalog,
                catalog_ready: OnceCell::new(),
                pool_size,
                capacity,
                open: Mutex::new(OpenEvents {
                    stores: HashMap::new(),
                    swept: Instant::now(),
                }),
                marked: Mutex::new(HashMap::new()),
            }),
        })
    }

    /// Connection settings of the server.
    pub fn connection(&self) -> &PostgresConnection {
        &self.inner.connection
    }

    /// The store of the base database, which holds the catalog.
    pub fn catalog(&self) -> &PostgresStore {
        &self.inner.catalog
    }

    /// Name of an election event's database.
    pub fn database_name(&self, election_event_id: &str) -> Result<String> {
        let event = canonical_uuid(election_event_id)?.replace('-', "");
        Ok(format!(
            "{}{DATABASE_NAME_SEPARATOR}{event}",
            self.inner.connection.database()
        ))
    }

    /// Whether a database of the server is named as an election event's database.
    pub fn is_event_database(&self, database: &str) -> bool {
        is_event_database_of(self.inner.connection.database(), database)
    }

    /// Create the catalog in the base database. Idempotent; run by provisioning and
    /// before the first event database a process creates.
    pub async fn initialize(&self) -> Result<()> {
        self.inner
            .catalog_ready
            .get_or_try_init(|| async {
                self.inner
                    .catalog
                    .client()
                    .await?
                    .batch_execute(CATALOG_SCHEMA)
                    .await
                    .context("Error creating the electoral-log catalog")
            })
            .await?;
        Ok(())
    }

    /// The store of a registered event's database, refusing an event of another
    /// tenant.
    fn registered_store(&self, entry: &EventDatabase, tenant: &str) -> Result<PostgresStore> {
        ensure!(
            entry.tenant_id == tenant,
            "Election event {} is registered to tenant {}, not {tenant}",
            entry.election_event_id,
            entry.tenant_id
        );
        self.open(&entry.election_event_id, &entry.database_name)
    }

    /// Create an election event's database, its schema and its catalog entry, and let
    /// the roles of `ELECTORAL_LOG_PG_READER_USER` and `ELECTORAL_LOG_PG_BACKUP_USER`
    /// read it. Needs a role that may create databases.
    ///
    /// An event already registered to the tenant is returned as it is, without running
    /// any DDL on its database; one registered to another tenant is refused.
    /// `apply_schema` upgrades an existing event's database.
    pub async fn create_event(
        &self,
        tenant_id: &str,
        election_event_id: &str,
    ) -> Result<PostgresStore> {
        self.initialize().await?;
        let event = canonical_uuid(election_event_id)?;
        let tenant = canonical_uuid(tenant_id)?;
        if let Some(entry) = self.event(&event).await? {
            return self.registered_store(&entry, &tenant);
        }
        let client = self.locked_client().await?;
        if let Some(entry) = self.event(&event).await? {
            return self.registered_store(&entry, &tenant);
        }
        let database = self.database_name(&event)?;
        self.provision_database(&client, &database).await?;
        client
            .execute(
                "INSERT INTO electoral_log_events (election_event_id, tenant_id, database_name) \
                 VALUES ($1::text::uuid, $2::text::uuid, $3)",
                &[&event, &tenant, &database],
            )
            .await
            .with_context(|| format!("Error registering the database of election event {event}"))?;
        Self::release(client).await;
        self.open(&event, &database)
    }

    /// Create a log database unless it exists, close it to other roles and apply the
    /// schema, on a connection that holds the creation lock. Also completes a creation
    /// that stopped before its database was registered.
    async fn provision_database(
        &self,
        client: &tokio_postgres::Client,
        database: &str,
    ) -> Result<()> {
        let quoted = quote_identifier(database);
        let exists = client
            .query_opt("SELECT 1 FROM pg_database WHERE datname = $1", &[&database])
            .await?
            .is_some();
        if !exists {
            client
                .batch_execute(&format!(
                    "CREATE DATABASE {quoted} OWNER {}",
                    quote_identifier(self.inner.connection.user()?)
                ))
                .await
                .with_context(|| format!("Error creating database {database}"))?;
        }
        self.act_as_owner(client).await?;
        client
            .batch_execute(&format!(
                "REVOKE CONNECT, TEMPORARY ON DATABASE {quoted} FROM PUBLIC"
            ))
            .await?;
        // Cached only once registered, so a failed creation leaves no store behind.
        let schema_store = self.inner.connection.store_of(database, 1)?;
        let applied = self.apply_schema_to(client, &schema_store, database).await;
        schema_store.close();
        applied
    }

    /// Name of a tenant's log database.
    pub fn tenant_database_name(&self, tenant_id: &str) -> Result<String> {
        let tenant = canonical_uuid(tenant_id)?.replace('-', "");
        let name = format!(
            "{}{DATABASE_NAME_SEPARATOR}{TENANT_DATABASE_MARKER}{tenant}",
            self.inner.connection.database()
        );
        ensure!(
            name.len() <= MAX_DATABASE_NAME_BYTES,
            "ELECTORAL_LOG_PG_DATABASE is too long to name tenant databases after it: at \
             most {} bytes",
            MAX_DATABASE_NAME_BYTES
                - DATABASE_NAME_SEPARATOR.len()
                - TENANT_DATABASE_MARKER.len()
                - EVENT_HEX_LEN
        );
        Ok(name)
    }

    /// Whether a database of the server is named as a tenant's log database.
    pub fn is_tenant_database(&self, database: &str) -> bool {
        is_tenant_database_of(self.inner.connection.database(), database)
    }

    /// Create a tenant's log database, its schema and its catalog entry, as
    /// `create_event` does for an election event. A tenant already registered is
    /// returned as it is.
    pub async fn create_tenant(&self, tenant_id: &str) -> Result<PostgresStore> {
        self.initialize().await?;
        let tenant = canonical_uuid(tenant_id)?;
        if let Some(entry) = self.tenant(&tenant).await? {
            return self.open_tenant(&entry);
        }
        let client = self.locked_client().await?;
        if let Some(entry) = self.tenant(&tenant).await? {
            return self.open_tenant(&entry);
        }
        let database = self.tenant_database_name(&tenant)?;
        self.provision_database(&client, &database).await?;
        client
            .execute(
                "INSERT INTO electoral_log_tenants (tenant_id, database_name) \
                 VALUES ($1::text::uuid, $2)",
                &[&tenant, &database],
            )
            .await
            .with_context(|| format!("Error registering the log database of tenant {tenant}"))?;
        Self::release(client).await;
        self.open_tenant(&TenantDatabase {
            tenant_id: tenant,
            database_name: database,
        })
    }

    /// The catalog entry of a tenant's log database.
    pub async fn tenant(&self, tenant_id: &str) -> Result<Option<TenantDatabase>> {
        let tenant = canonical_uuid(tenant_id)?;
        self.initialize().await?;
        let row = self
            .inner
            .catalog
            .client()
            .await?
            .query_opt(
                "SELECT tenant_id::text, database_name FROM electoral_log_tenants \
                 WHERE tenant_id = $1::text::uuid",
                &[&tenant],
            )
            .await?;
        row.map(|row| {
            Ok(TenantDatabase {
                tenant_id: row.try_get(0)?,
                database_name: row.try_get(1)?,
            })
        })
        .transpose()
    }

    /// Every tenant with a log database, by tenant ID.
    pub async fn tenants(&self) -> Result<Vec<TenantDatabase>> {
        self.initialize().await?;
        let rows = self
            .inner
            .catalog
            .client()
            .await?
            .query(
                "SELECT tenant_id::text, database_name FROM electoral_log_tenants \
                 ORDER BY tenant_id",
                &[],
            )
            .await?;
        rows.into_iter()
            .map(|row| {
                Ok(TenantDatabase {
                    tenant_id: row.try_get(0)?,
                    database_name: row.try_get(1)?,
                })
            })
            .collect()
    }

    /// The store of a tenant's log database.
    pub async fn tenant_store(&self, tenant_id: &str) -> Result<PostgresStore> {
        let tenant = canonical_uuid(tenant_id)?;
        if let Some(store) = self.cached(&format!("{TENANT_POOL_PREFIX}{tenant}")) {
            return Ok(store);
        }
        let entry = self
            .tenant(&tenant)
            .await?
            .with_context(|| format!("Tenant {tenant} has no log database"))?;
        self.open_tenant(&entry)
    }

    fn open_tenant(&self, entry: &TenantDatabase) -> Result<PostgresStore> {
        self.open(
            &format!("{TENANT_POOL_PREFIX}{}", entry.tenant_id),
            &entry.database_name,
        )
    }

    /// Name of an election event's database once retired at `retired_at` (seconds
    /// since the epoch).
    pub fn retired_database_name(
        &self,
        election_event_id: &str,
        retired_at: u64,
    ) -> Result<String> {
        let event = canonical_uuid(election_event_id)?.replace('-', "");
        let name = format!(
            "{}{DATABASE_NAME_SEPARATOR}{RETIRED_DATABASE_MARKER}{retired_at}\
             {DATABASE_NAME_SEPARATOR}{event}",
            self.inner.connection.database()
        );
        ensure!(
            name.len() <= MAX_DATABASE_NAME_BYTES,
            "ELECTORAL_LOG_PG_DATABASE is too long to name retired databases after it"
        );
        Ok(name)
    }

    /// Retire a deleted election event's database instead of dropping it: close every
    /// connection to it, those of other processes included, refuse new ones, rename it
    /// after `retired_at` (seconds since the epoch) and move its catalog entry to
    /// `electoral_log_retired_events`. Its records stay as they were until the
    /// database is erased. Returns `None` for an event without a database. Refuses an
    /// event registered to another tenant.
    pub async fn retire_event(
        &self,
        tenant_id: &str,
        election_event_id: &str,
        retired_at: u64,
    ) -> Result<Option<RetiredEventDatabase>> {
        self.initialize().await?;
        let event = canonical_uuid(election_event_id)?;
        let tenant = canonical_uuid(tenant_id)?;
        let client = self.locked_client().await?;
        let Some(entry) = self.event(&event).await? else {
            Self::release(client).await;
            return Ok(None);
        };
        ensure!(
            entry.tenant_id == tenant,
            "Election event {event} is registered to tenant {}, not {tenant}",
            entry.tenant_id
        );
        let retired = self.retired_database_name(&event, retired_at)?;
        self.forget(&event);
        // Renaming needs the right to create databases, which only the connection's
        // own role has: the owner's rights come from its membership.
        close_database(&client, &entry.database_name).await?;
        client
            .batch_execute(&format!(
                "ALTER DATABASE {} RENAME TO {}",
                quote_identifier(&entry.database_name),
                quote_identifier(&retired)
            ))
            .await
            .with_context(|| format!("Error retiring database {}", entry.database_name))?;
        self.act_as_owner(&client).await?;
        client
            .batch_execute("BEGIN")
            .await
            .context("Error recording a retired event database")?;
        client
            .execute(
                "INSERT INTO electoral_log_retired_events \
                 (database_name, election_event_id, tenant_id) \
                 VALUES ($1, $2::text::uuid, $3::text::uuid)",
                &[&retired, &event, &tenant],
            )
            .await?;
        client
            .execute(
                "DELETE FROM electoral_log_events WHERE election_event_id = $1::text::uuid",
                &[&event],
            )
            .await?;
        client.batch_execute("COMMIT").await?;
        // A request of this process may have opened the database again meanwhile.
        self.forget(&event);
        Self::release(client).await;
        Ok(Some(RetiredEventDatabase {
            election_event_id: event,
            tenant_id: tenant,
            database_name: retired,
        }))
    }

    /// The retired databases of a tenant's deleted election events, oldest first.
    pub async fn retired_events(&self, tenant_id: &str) -> Result<Vec<RetiredEventDatabase>> {
        let tenant = canonical_uuid(tenant_id)?;
        self.initialize().await?;
        let rows = self
            .inner
            .catalog
            .client()
            .await?
            .query(
                "SELECT election_event_id::text, tenant_id::text, database_name \
                 FROM electoral_log_retired_events WHERE tenant_id = $1::text::uuid \
                 ORDER BY retired_at, database_name",
                &[&tenant],
            )
            .await?;
        rows.into_iter()
            .map(|row| {
                Ok(RetiredEventDatabase {
                    election_event_id: row.try_get(0)?,
                    tenant_id: row.try_get(1)?,
                    database_name: row.try_get(2)?,
                })
            })
            .collect()
    }

    /// Read a retired election event's database with `read`, given a store of one
    /// read-only connection to it. A retired database refuses every connection, and
    /// PostgreSQL reads no database through another's connection, so it is opened for
    /// the read alone: under the lock that makes creations, retirements and drops take
    /// turns, which also makes reads take turns, and closed again afterwards, its
    /// connections ended, also when the read fails. Retired databases a stopped
    /// process left open are closed first. Refuses a database the catalog does not
    /// list as the tenant's retired one.
    pub async fn read_retired_event<T, F, Fut>(
        &self,
        retired: &RetiredEventDatabase,
        read: F,
    ) -> Result<T>
    where
        F: FnOnce(PostgresStore) -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        self.with_retired_store(retired, RetiredAccess::ReadOnly, read)
            .await
    }

    /// The ballots in the tenant's retired event databases: those of election
    /// events deleted earlier, kept until erased. A tenant reset drops these
    /// databases, so it counts them as ballots it would erase. Each copy is
    /// read the way historical verification reads it.
    pub async fn retired_ballots(&self, tenant_id: &str) -> Result<u64> {
        let mut ballots = 0u64;
        for retired in self.retired_events(tenant_id).await? {
            let count = self
                .read_retired_event(&retired, |store| async move {
                    let client = store.client().await?;
                    // A copy older than the ballot box has none.
                    let exists: bool = client
                        .query_one("SELECT to_regclass('ballot_box_ballot') IS NOT NULL", &[])
                        .await?
                        .get(0);
                    if !exists {
                        return Ok(0i64);
                    }
                    Ok(client
                        .query_one("SELECT count(*) FROM ballot_box_ballot", &[])
                        .await?
                        .get(0))
                })
                .await
                .with_context(|| {
                    format!("Error counting the ballots of {}", retired.database_name)
                })?;
            ballots += count as u64;
        }
        Ok(ballots)
    }

    /// Visit the active database and every retained copy of this event. Each
    /// copy uses its own bounded transaction; retries finish partially purged
    /// copies without changing their public ballot/log evidence.
    pub async fn purge_event_privacy(
        &self,
        tenant: &str,
        event: &str,
        scope: super::privacy::PrivacyPurge,
        limit_per_copy: i64,
    ) -> Result<u64> {
        let tenant = canonical_uuid(tenant)?;
        let event = canonical_uuid(event)?;
        let active = self.event(&event).await?;
        if let Some(active) = &active {
            ensure!(
                active.tenant_id == tenant,
                "Retention event does not belong to tenant"
            );
        }
        let retired = self
            .retired_events(&tenant)
            .await?
            .into_iter()
            .filter(|copy| copy.election_event_id == event)
            .collect::<Vec<_>>();
        ensure!(
            active.is_some() || !retired.is_empty(),
            "No active or retired event for privacy retention"
        );
        let mut removed = 0;
        if active.is_some() {
            removed += self
                .store(&event)
                .await?
                .purge_privacy_batch(&event, scope.clone(), limit_per_copy)
                .await?;
        }
        for copy in retired {
            removed += self
                .purge_retired_privacy(&copy, scope.clone(), limit_per_copy)
                .await?;
        }
        Ok(removed)
    }

    /// A retention worker can remove private data without exposing a writable
    /// retired store to callers. The catalog lock and connection closure are
    /// identical to read-only historical verification.
    pub async fn purge_retired_privacy(
        &self,
        retired: &RetiredEventDatabase,
        scope: super::privacy::PrivacyPurge,
        limit: i64,
    ) -> Result<u64> {
        let event = retired.election_event_id.clone();
        self.with_retired_store(retired, RetiredAccess::PrivacyPurge, |store| async move {
            let exists: bool = store
                .client()
                .await?
                .query_one(
                    "SELECT to_regclass('sequent_backend.ballot_identity') IS NOT NULL",
                    &[],
                )
                .await?
                .get(0);
            if !exists {
                return Ok(0);
            }
            store.purge_privacy_batch(&event, scope, limit).await
        })
        .await
    }

    async fn with_retired_store<T, F, Fut>(
        &self,
        retired: &RetiredEventDatabase,
        access: RetiredAccess,
        read: F,
    ) -> Result<T>
    where
        F: FnOnce(PostgresStore) -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        let tenant = canonical_uuid(&retired.tenant_id)?;
        let event = canonical_uuid(&retired.election_event_id)?;
        self.initialize().await?;
        let listed = self
            .inner
            .catalog
            .client()
            .await?
            .query_opt(
                "SELECT 1 FROM electoral_log_retired_events WHERE database_name = $1 \
                 AND tenant_id = $2::text::uuid AND election_event_id = $3::text::uuid",
                &[&retired.database_name, &tenant, &event],
            )
            .await?
            .is_some();
        ensure!(
            listed,
            "{} is not a retired database of tenant {tenant}",
            retired.database_name
        );
        let client = self.locked_client().await?;
        let read = async {
            for left_open in client
                .query(
                    "SELECT r.database_name FROM electoral_log_retired_events r \
                     JOIN pg_database d ON d.datname = r.database_name WHERE d.datallowconn",
                    &[],
                )
                .await?
            {
                close_database(&client, left_open.try_get(0)?).await?;
            }
            client
                .batch_execute(&format!(
                    "ALTER DATABASE {} WITH ALLOW_CONNECTIONS true",
                    quote_identifier(&retired.database_name)
                ))
                .await
                .with_context(|| format!("Error opening database {}", retired.database_name))?;
            let store = match access {
                RetiredAccess::ReadOnly => self
                    .inner
                    .connection
                    .read_only_store_of(&retired.database_name, 1)?,
                RetiredAccess::PrivacyPurge => {
                    self.inner.connection.store_of(&retired.database_name, 1)?
                }
            };
            let result = read(store.clone()).await;
            store.close();
            result
        }
        .await;
        let closed = close_database(&client, &retired.database_name).await;
        Self::release(client).await;
        let value = read?;
        closed?;
        Ok(value)
    }

    /// A connection of its own to the base database, as the role that creates and drops
    /// databases, holding the lock that makes the creations and drops of event
    /// databases take turns. The lock ends with the connection, also when a call is
    /// dropped half way.
    async fn locked_client(&self) -> Result<tokio_postgres::Client> {
        let client = self
            .inner
            .connection
            .provisioning_client_of(self.inner.connection.database())
            .await?;
        client
            .batch_execute(&format!("SET lock_timeout = '{CREATE_LOCK_TIMEOUT}'"))
            .await?;
        client
            .execute("SELECT pg_advisory_lock($1)", &[&CREATE_DATABASE_LOCK])
            .await
            .context("Error waiting for another creation or drop of an event database")?;
        Ok(client)
    }

    /// Act as the application role, which owns the event databases, on a connection of
    /// the provisioning role, which can only create databases.
    async fn act_as_owner(&self, client: &tokio_postgres::Client) -> Result<()> {
        if !self.inner.connection.has_provisioning_role() {
            return Ok(());
        }
        let owner = self.inner.connection.user()?;
        client
            .batch_execute(&format!("SET ROLE {}", quote_identifier(owner)))
            .await
            .with_context(|| format!("The provisioning role must be a member of {owner}"))
    }

    /// Release the lock of `locked_client`. Closing the connection releases it too, so
    /// a failed unlock only logs.
    async fn release(client: tokio_postgres::Client) {
        if let Err(error) = client
            .execute("SELECT pg_advisory_unlock($1)", &[&CREATE_DATABASE_LOCK])
            .await
        {
            tracing::warn!("Error releasing the event database lock: {error}");
        }
    }

    /// Apply the schema to a registered event's database again, and let the reader
    /// and backup roles read it, as an upgrade does. Takes locks that wait for the
    /// event's appends and audits.
    pub async fn apply_schema(&self, election_event_id: &str) -> Result<()> {
        let event = canonical_uuid(election_event_id)?;
        let entry = self
            .event(&event)
            .await?
            .with_context(|| format!("Election event {event} has no electoral-log database"))?;
        let client = self
            .inner
            .connection
            .client_of(self.inner.connection.database())
            .await?;
        let store = self.open(&event, &entry.database_name)?;
        self.apply_schema_to(&client, &store, &entry.database_name)
            .await
    }

    async fn apply_schema_to(
        &self,
        base: &tokio_postgres::Client,
        store: &PostgresStore,
        database: &str,
    ) -> Result<()> {
        let readers = PostgresConnection::read_roles();
        for reader in &readers {
            base.batch_execute(&format!(
                "GRANT CONNECT ON DATABASE {} TO {}",
                quote_identifier(database),
                quote_identifier(reader)
            ))
            .await
            .with_context(|| format!("Error letting {reader} connect to {database}"))?;
        }
        store.initialize().await?;
        store.upgrade_ballot_boxes().await?;
        store.backfill_statement_heads().await?;
        for reader in &readers {
            store.grant_read(reader).await?;
        }
        Ok(())
    }

    /// Drop an election event's database and its catalog entry, closing every
    /// connection to it, those of other processes included. Idempotent. Refuses an
    /// event registered to another tenant.
    pub async fn drop_event(&self, tenant_id: &str, election_event_id: &str) -> Result<()> {
        self.initialize().await?;
        let event = canonical_uuid(election_event_id)?;
        let tenant = canonical_uuid(tenant_id)?;
        let client = self.locked_client().await?;
        let database = match self.event(&event).await? {
            Some(entry) => {
                ensure!(
                    entry.tenant_id == tenant,
                    "Election event {event} is registered to tenant {}, not {tenant}",
                    entry.tenant_id
                );
                entry.database_name
            }
            None => self.database_name(&event)?,
        };
        self.act_as_owner(&client).await?;
        self.forget(&event);
        client
            .batch_execute(&format!(
                "DROP DATABASE IF EXISTS {} WITH (FORCE)",
                quote_identifier(&database)
            ))
            .await
            .with_context(|| format!("Error dropping database {database}"))?;
        client
            .execute(
                "DELETE FROM electoral_log_events WHERE election_event_id = $1::text::uuid",
                &[&event],
            )
            .await?;
        // A request of this process may have opened the database again meanwhile.
        self.forget(&event);
        Self::release(client).await;
        Ok(())
    }

    /// Drop a retired election event's database and its catalog entry: what a tenant
    /// reset does with the events it deletes, whose records the reset erases.
    /// Idempotent. Refuses a database the catalog does not list as the tenant's retired
    /// one.
    pub async fn drop_retired(&self, retired: &RetiredEventDatabase) -> Result<()> {
        self.initialize().await?;
        let tenant = canonical_uuid(&retired.tenant_id)?;
        let event = canonical_uuid(&retired.election_event_id)?;
        let client = self.locked_client().await?;
        // The catalog belongs to the application role.
        self.act_as_owner(&client).await?;
        let listed = client
            .query_opt(
                "SELECT tenant_id::text, election_event_id::text \
                 FROM electoral_log_retired_events WHERE database_name = $1",
                &[&retired.database_name],
            )
            .await?;
        let Some(listed) = listed else {
            // Already dropped by an earlier attempt.
            Self::release(client).await;
            return Ok(());
        };
        let (owner, listed_event): (String, String) = (listed.get(0), listed.get(1));
        if owner != tenant || listed_event != event {
            Self::release(client).await;
            bail!(
                "Database {} is not a retired database of tenant {tenant}",
                retired.database_name
            );
        }
        let failure = format!("Error dropping database {}", retired.database_name);
        client
            .batch_execute(&format!(
                "DROP DATABASE IF EXISTS {} WITH (FORCE)",
                quote_identifier(&retired.database_name)
            ))
            .await
            .context(failure)?;
        client
            .execute(
                "DELETE FROM electoral_log_retired_events WHERE database_name = $1",
                &[&retired.database_name],
            )
            .await?;
        Self::release(client).await;
        Ok(())
    }

    /// Drop a tenant's log database and its catalog entry, closing every connection to
    /// it, those of other processes included: what deleting the tenant does. Idempotent:
    /// a tenant without a log database has nothing to drop.
    pub async fn drop_tenant(&self, tenant_id: &str) -> Result<()> {
        self.initialize().await?;
        let tenant = canonical_uuid(tenant_id)?;
        let pool = format!("{TENANT_POOL_PREFIX}{tenant}");
        let client = self.locked_client().await?;
        let database = match self.tenant(&tenant).await? {
            Some(entry) => entry.database_name,
            // Unregistered: a database may still exist under the derived name
            // (created before its registration), unless that name can't exist.
            None => match self.tenant_database_name(&tenant) {
                Ok(name) => name,
                Err(_) => {
                    Self::release(client).await;
                    return Ok(());
                }
            },
        };
        self.act_as_owner(&client).await?;
        self.forget(&pool);
        client
            .batch_execute(&format!(
                "DROP DATABASE IF EXISTS {} WITH (FORCE)",
                quote_identifier(&database)
            ))
            .await
            .with_context(|| format!("Error dropping database {database}"))?;
        client
            .execute(
                "DELETE FROM electoral_log_tenants WHERE tenant_id = $1::text::uuid",
                &[&tenant],
            )
            .await?;
        // A request of this process may have opened the database again meanwhile.
        self.forget(&pool);
        Self::release(client).await;
        Ok(())
    }

    /// Close and drop the cached pool of an event and its ballot activity throttle.
    fn forget(&self, event: &str) {
        if let Some((store, _)) = self.lock_open().stores.remove(event) {
            store.close();
        }
        self.lock_marked().remove(event);
    }

    /// The catalog entry of an election event.
    pub async fn event(&self, election_event_id: &str) -> Result<Option<EventDatabase>> {
        let event = canonical_uuid(election_event_id)?;
        self.initialize().await?;
        let row = self
            .inner
            .catalog
            .client()
            .await?
            .query_opt(
                "SELECT election_event_id::text, tenant_id::text, database_name \
                 FROM electoral_log_events WHERE election_event_id = $1::text::uuid",
                &[&event],
            )
            .await?;
        row.map(|row| {
            Ok(EventDatabase {
                election_event_id: row.try_get(0)?,
                tenant_id: row.try_get(1)?,
                database_name: row.try_get(2)?,
            })
        })
        .transpose()
    }

    /// Every election event with a database, by event ID.
    pub async fn events(&self) -> Result<Vec<EventDatabase>> {
        self.initialize().await?;
        let rows = self
            .inner
            .catalog
            .client()
            .await?
            .query(
                "SELECT election_event_id::text, tenant_id::text, database_name \
                 FROM electoral_log_events ORDER BY election_event_id",
                &[],
            )
            .await?;
        rows.into_iter()
            .map(|row| {
                Ok(EventDatabase {
                    election_event_id: row.try_get(0)?,
                    tenant_id: row.try_get(1)?,
                    database_name: row.try_get(2)?,
                })
            })
            .collect()
    }

    /// Whether an election event has a database. An event whose pool this process
    /// keeps has one, unless another process dropped it since.
    pub async fn has_event(&self, election_event_id: &str) -> Result<bool> {
        let event = canonical_uuid(election_event_id)?;
        if self.cached(&event).is_some() {
            return Ok(true);
        }
        Ok(self.event(&event).await?.is_some())
    }

    /// The store of an election event's database.
    pub async fn store(&self, election_event_id: &str) -> Result<PostgresStore> {
        let event = canonical_uuid(election_event_id)?;
        if let Some(store) = self.cached(&event) {
            return Ok(store);
        }
        let entry = self
            .event(&event)
            .await?
            .with_context(|| format!("Election event {event} has no electoral-log database"))?;
        self.open(&event, &entry.database_name)
    }

    /// The store of the election event or the tenant whose board this is.
    pub async fn board_store(&self, board: &str) -> Result<PostgresStore> {
        match owner_of_board(board)? {
            BoardOwner::Event(event) => self.store(&event).await,
            BoardOwner::Tenant(tenant) => self.tenant_store(&tenant).await,
        }
    }

    /// The store of the election event or the tenant whose board this is, when the
    /// board is in it. A board name of another tenant with the same event ID reads
    /// nothing.
    async fn existing_board_store(&self, board: &str) -> Result<Option<PostgresStore>> {
        let store = match owner_of_board(board)? {
            BoardOwner::Event(event) => {
                if !self.has_event(&event).await? {
                    return Ok(None);
                }
                self.store(&event).await?
            }
            BoardOwner::Tenant(tenant) => {
                if self.tenant(&tenant).await?.is_none() {
                    return Ok(None);
                }
                self.tenant_store(&tenant).await?
            }
        };
        Ok(store.has_board(board).await?.then_some(store))
    }

    /// A connection of its own to an election event's database as the reader role.
    pub async fn reader_client(&self, election_event_id: &str) -> Result<tokio_postgres::Client> {
        let event = canonical_uuid(election_event_id)?;
        let entry = self
            .event(&event)
            .await?
            .with_context(|| format!("Election event {event} has no electoral-log database"))?;
        self.inner
            .connection
            .reader_client_of(&entry.database_name)
            .await
    }

    /// Mark that an event's ballot box may have ballots waiting for the sequencer or
    /// for review. Mark before accepting a vote, so that no accepted vote goes
    /// unmarked.
    pub async fn mark_ballot_activity(
        &self,
        election_event_id: &str,
        mark: ActivityMark,
    ) -> Result<()> {
        let event = canonical_uuid(election_event_id)?;
        if mark == ActivityMark::Throttled {
            let marked = self.lock_marked().get(&event).copied();
            if marked.is_some_and(|at| at.elapsed() < ACTIVITY_MARK_INTERVAL) {
                return Ok(());
            }
        }
        let started = Instant::now();
        self.inner
            .catalog
            .client()
            .await?
            .execute(
                "UPDATE electoral_log_events SET ballots_accepted_at = now() \
                 WHERE election_event_id = $1::text::uuid",
                &[&event],
            )
            .await
            .context("Error marking the ballot activity of an election event")?;
        self.lock_marked().insert(event, started);
        Ok(())
    }

    /// Events marked as having ballot activity.
    pub async fn events_with_ballot_activity(&self) -> Result<Vec<BallotActivity>> {
        self.initialize().await?;
        let rows = self
            .inner
            .catalog
            .client()
            .await?
            .query(
                "SELECT election_event_id::text, tenant_id::text, ballots_accepted_at, \
                 now() AS listed_at FROM electoral_log_events \
                 WHERE ballots_accepted_at IS NOT NULL ORDER BY ballots_accepted_at",
                &[],
            )
            .await?;
        rows.into_iter()
            .map(|row| {
                Ok(BallotActivity {
                    election_event_id: row.try_get(0)?,
                    tenant_id: row.try_get(1)?,
                    marked_at: row.try_get(2)?,
                    listed_at: row.try_get(3)?,
                })
            })
            .collect()
    }

    /// Clear an event's mark, read as `marked_at` at `listed_at`, after finding no
    /// ballot waiting for the sequencer or for review. Nothing changes when the event
    /// was marked again since, or when the mark was younger than
    /// `ACTIVITY_CLEAR_MARGIN` when it was read: a vote accepted under it may have
    /// been stored after the check. Returns whether the mark was cleared.
    pub async fn clear_ballot_activity(&self, activity: &BallotActivity) -> Result<bool> {
        let margin = f64::from(u32::try_from(ACTIVITY_CLEAR_MARGIN.as_secs())?);
        let cleared = self
            .inner
            .catalog
            .client()
            .await?
            .execute(
                "UPDATE electoral_log_events SET ballots_accepted_at = NULL \
                 WHERE election_event_id = $1::text::uuid AND ballots_accepted_at = $2 \
                 AND ballots_accepted_at < $3::timestamptz - make_interval(secs => $4)",
                &[
                    &activity.election_event_id,
                    &activity.marked_at,
                    &activity.listed_at,
                    &margin,
                ],
            )
            .await?;
        Ok(cleared > 0)
    }

    fn lock_open(&self) -> std::sync::MutexGuard<'_, OpenEvents> {
        // A panic while holding the lock leaves the map usable.
        self.inner
            .open
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_marked(&self) -> std::sync::MutexGuard<'_, HashMap<String, Instant>> {
        self.inner
            .marked
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// A cached store, also closing idle connections of every cached store now and
    /// then.
    fn cached(&self, event: &str) -> Option<PostgresStore> {
        let mut open = self.lock_open();
        if open.swept.elapsed() >= IDLE_SWEEP {
            open.swept = Instant::now();
            for (store, _) in open.stores.values() {
                store.close_idle(IDLE_CONNECTION);
            }
        }
        let (store, used) = open.stores.get_mut(event)?;
        *used = Instant::now();
        Some(store.clone())
    }

    /// Open a pool to an event's database, or return the one open, dropping the pool
    /// used least recently when too many are open. Requests holding a dropped pool's
    /// store finish with it.
    fn open(&self, event: &str, database: &str) -> Result<PostgresStore> {
        let mut open = self.lock_open();
        if let Some((store, used)) = open.stores.get_mut(event) {
            *used = Instant::now();
            return Ok(store.clone());
        }
        while open.stores.len() >= self.inner.capacity {
            let Some(oldest) = open
                .stores
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(event, _)| event.clone())
            else {
                break;
            };
            open.stores.remove(&oldest);
        }
        let store = self
            .inner
            .connection
            .store_of(database, self.inner.pool_size)?;
        open.stores
            .insert(event.to_string(), (store.clone(), Instant::now()));
        Ok(store)
    }
}

/// Boards route to their election event's database, or to their tenant's. Reads cover
/// every record of the database, the event's board and the sealed logs it continues,
/// when the board is in it; reads of a board that is not read nothing.
#[async_trait]
impl ElectoralLogStore for EventDatabases {
    /// Refuses a board that names another tenant than its event's.
    async fn create_board(&self, board: &str) -> Result<()> {
        let event = match owner_of_board(board)? {
            BoardOwner::Event(event) => event,
            BoardOwner::Tenant(tenant) => {
                return self.tenant_store(&tenant).await?.create_board(board).await
            }
        };
        let entry = self
            .event(&event)
            .await?
            .with_context(|| format!("Election event {event} has no electoral-log database"))?;
        ensure!(
            board_names_tenant(board, &entry.tenant_id),
            "Board {board} does not name tenant {} of election event {event}",
            entry.tenant_id
        );
        self.open(&event, &entry.database_name)?
            .create_board(board)
            .await
    }

    async fn delete_board(&self, board: &str) -> Result<()> {
        match self.existing_board_store(board).await? {
            Some(store) => store.delete_board(board).await,
            None => Ok(()),
        }
    }

    async fn has_board(&self, board: &str) -> Result<bool> {
        Ok(self.existing_board_store(board).await?.is_some())
    }

    async fn append(
        &self,
        board: &str,
        entries: &mut (dyn Iterator<Item = Result<LogEntry>> + Send),
    ) -> Result<Vec<StoredRecord>> {
        self.board_store(board).await?.append(board, entries).await
    }

    async fn query(&self, board: &str, query: &LogQuery) -> Result<Vec<ElectoralLogMessage>> {
        match self.existing_board_store(board).await? {
            Some(store) => store.query_scope(LogScope::Database, query).await,
            None => Ok(vec![]),
        }
    }

    async fn count(&self, board: &str, query: &LogQuery) -> Result<i64> {
        match self.existing_board_store(board).await? {
            Some(store) => store.count_scope(LogScope::Database, query).await,
            None => Ok(0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boards_name_their_election_event() {
        assert_eq!(
            event_of_board("devtenant90505c8a23a94cdf2event0d1b2c3d4e5f40718293a4b5c6d7e8f9")
                .unwrap(),
            "0d1b2c3d-4e5f-4071-8293-a4b5c6d7e8f9"
        );
    }

    #[test]
    fn boards_name_their_tenant_by_the_start_of_its_id() {
        let board = "devtenant90505c8a23a94cdf2event0d1b2c3d4e5f40718293a4b5c6d7e8f9";
        assert!(board_names_tenant(
            board,
            "90505c8a-23a9-4cdf-2b1e-0123456789ab"
        ));
        for tenant in [
            "90505c8a-23a9-4cdf-3b1e-0123456789ab",
            "10505c8a-23a9-4cdf-2b1e-0123456789ab",
        ] {
            assert!(!board_names_tenant(board, tenant), "{tenant}");
        }
        for board in [
            "devevent0d1b2c3d4e5f40718293a4b5c6d7e8f9",
            "devtenantevent0d1b2c3d4e5f40718293a4b5c6d7e8f9",
        ] {
            assert!(
                !board_names_tenant(board, "90505c8a-23a9-4cdf-2b1e-0123456789ab"),
                "{board}"
            );
        }
    }

    #[test]
    fn boards_without_an_event_are_refused() {
        for board in [
            "",
            "event",
            "tenantabcelection0d1b2c3d4e5f40718293a4b5c6d7e8f9",
            "tenantabcevent0d1b2c3d4e5f40718293a4b5c6d7e8fz",
            "tenantabcevent0d1b2c3d4e5f40718293a4b5c6d7e8f",
            "tenantabcévent0d1b2c3d4e5f40718293a4b5c6d7e8f9",
        ] {
            assert!(event_of_board(board).is_err(), "{board:?}");
        }
    }

    #[test]
    fn boards_name_their_tenant_when_they_end_with_it() {
        let tenant = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
        let board = "devtenant90505c8a23a94cdfa26b4e19f6a097d5";
        assert_eq!(tenant_of_board(board).unwrap(), tenant);
        assert_eq!(
            owner_of_board(board).unwrap(),
            BoardOwner::Tenant(tenant.to_string())
        );
        assert_eq!(
            owner_of_board("devtenant90505c8a23a94cdf2event0d1b2c3d4e5f40718293a4b5c6d7e8f9")
                .unwrap(),
            BoardOwner::Event("0d1b2c3d-4e5f-4071-8293-a4b5c6d7e8f9".to_string())
        );
        for board in [
            "",
            "tenant",
            "dev90505c8a23a94cdfa26b4e19f6a097d5",
            "devtenant90505c8a23a94cdfa26b4e19f6a097d",
            "devtenant90505c8a23a94cdfa26b4e19f6a097dz",
            "devtenant90505c8a23a94cdf2election0d1b2c3d4e5f40718293a4b5c6d7e8f9",
        ] {
            assert!(tenant_of_board(board).is_err(), "{board:?}");
            assert!(owner_of_board(board).is_err(), "{board:?}");
        }
    }

    #[test]
    fn tenant_databases_are_told_apart_from_event_databases() {
        let base = "electoral_log";
        let tenant = "electoral_log_t90505c8a23a94cdfa26b4e19f6a097d5";
        assert!(is_tenant_database_of(base, tenant));
        assert!(!is_event_database_of(base, tenant));
        for other in [
            "electoral_log_0d1b2c3d4e5f40718293a4b5c6d7e8f9",
            "electoral_log_r1791000000_0d1b2c3d4e5f40718293a4b5c6d7e8f9",
            "electoral_log_t90505c8a23a94cdfa26b4e19f6a097d",
            "other_t90505c8a23a94cdfa26b4e19f6a097d5",
        ] {
            assert!(!is_tenant_database_of(base, other), "{other}");
        }
        assert!(!is_event_database_of(
            base,
            "electoral_log_r1791000000_0d1b2c3d4e5f40718293a4b5c6d7e8f9"
        ));
    }

    #[test]
    fn event_databases_are_told_apart_by_name() {
        let base = "electoral_log";
        assert!(is_event_database_of(
            base,
            "electoral_log_0d1b2c3d4e5f40718293a4b5c6d7e8f9"
        ));
        for other in [
            "electoral_log",
            "electoral_log_shared",
            "electoral_logdev90505c8a23a94cdfa",
            "electoral_log_0d1b2c3d4e5f40718293a4b5c6d7e8f",
            "electoral_log_0D1B2C3D4E5F40718293A4B5C6D7E8F9",
            "other_0d1b2c3d4e5f40718293a4b5c6d7e8f9",
        ] {
            assert!(!is_event_database_of(base, other), "{other}");
        }
    }

    #[test]
    fn identifiers_are_quoted() {
        assert_eq!(quote_identifier("a_b"), "\"a_b\"");
        assert_eq!(quote_identifier("a\"b"), "\"a\"\"b\"");
    }
}
