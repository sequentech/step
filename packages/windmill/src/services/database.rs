// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{anyhow, Result};
use celery::export::Arc;
use config::{Config, ConfigError, Environment};
use deadpool_postgres::{Client, Pool, PoolConfig, PoolError, Runtime, SslMode};
use serde::{Deserialize, Serialize};
use std::env;
use std::time::Duration;
use tracing::instrument;

use super::sql_utils::assert_standard_conforming_strings;

#[cfg(any(feature = "fips_core", feature = "fips_full"))]
use openssl::ssl::{SslConnector, SslMethod};

#[cfg(any(feature = "fips_core", feature = "fips_full"))]
use postgres_openssl::MakeTlsConnector;
use tokio::sync::OnceCell;

#[derive(Debug, Deserialize)]
pub struct PgConfig {
    pub keycloak_db: deadpool_postgres::Config,
    pub hasura_db: deadpool_postgres::Config,
    pub low_sql_limit: i32,
    pub default_sql_limit: i32,
    pub default_sql_batch_size: i32,
}

impl Default for PgConfig {
    fn default() -> Self {
        PgConfig {
            keycloak_db: deadpool_postgres::Config::default(),
            hasura_db: deadpool_postgres::Config::default(),
            low_sql_limit: 1000,
            default_sql_limit: 20,
            default_sql_batch_size: 1000,
        }
    }
}

impl PgConfig {
    pub fn from_env() -> Result<Self> {
        Config::builder()
            .add_source(Environment::default().separator("__"))
            .build()
            .map_err(|err| anyhow!("error building Config from Env: {}", err))?
            .try_deserialize()
            .map_err(|err| anyhow!("error deserializing PgConfig: {}", err))
    }
}

#[instrument(err)]
pub async fn generate_keycloak_pool() -> Result<Arc<Pool>> {
    let config: deadpool_postgres::Config = Config::builder()
        .add_source(Environment::default().separator("__"))
        .build()?
        .get("keycloak_db")?;

    cfg_if::cfg_if! {
        if #[cfg(any(feature = "fips_core", feature = "fips_full"))] {
            if  config.ssl_mode == Some(SslMode::Prefer) ||
                config.ssl_mode == Some(SslMode::Require)
            {
                let mut builder = SslConnector::builder(SslMethod::tls())
                    .map_err(|err|
                        anyhow!("error building SsslConnector: {}", err)
                    )?;
                builder.set_ca_file(
                    env::var("KEYCLOAK_DB_CA_PATH")
                    .map_err(|err|
                        anyhow!("error loading KEYCLOAK_DB_CA_PATH var: {}", err)
                    )?
                )
                .map_err(|err|
                    anyhow!("error in builder.set_ca_file(): {}", err)
                )?;
                let connector_tls = MakeTlsConnector::new(builder.build());

                let pool = config
                    .create_pool(Some(Runtime::Tokio1), connector_tls)
                    .map_err(|err|
                        anyhow!("error creating pool: {}", err)
                    )?;
                Ok(Arc::new(pool))
            } else {
                let pool = config
                    .create_pool(Some(Runtime::Tokio1), tokio_postgres::NoTls)
                    .map_err(|err|
                        anyhow!("error creating pool: {}", err)
                    )?;
                Ok(Arc::new(pool))
            }
        } else {
            let pool = config
                .create_pool(Some(Runtime::Tokio1), tokio_postgres::NoTls)
                .map_err(|err|
                    anyhow!("error creating pool: {}", err)
                )?;
            Ok(Arc::new(pool))
        }
    }
}

#[instrument(err)]
pub async fn generate_hasura_pool() -> Result<Arc<Pool>> {
    let config = PgConfig::from_env()?;

    cfg_if::cfg_if! {
        if #[cfg(any(feature = "fips_core", feature = "fips_full"))] {
            if  config.hasura_db.ssl_mode == Some(SslMode::Prefer) ||
                config.hasura_db.ssl_mode == Some(SslMode::Require)
            {
                let mut builder = SslConnector::builder(SslMethod::tls())
                    .map_err(|err|
                        anyhow!("error building SsslConnector: {}", err)
                    )?;
                builder.set_ca_file(
                    env::var("HASURA_DB_CA_PATH")
                    .map_err(|err|
                        anyhow!("error loading HASURA_DB_CA_PATH var: {}", err)
                    )?
                )
                .map_err(|err|
                    anyhow!("error in builder.set_ca_file(): {}", err)
                )?;
                let connector_tls = MakeTlsConnector::new(builder.build());

                let pool = config
                    .hasura_db
                    .create_pool(Some(Runtime::Tokio1), connector_tls)
                    .map_err(|err|
                        anyhow!("error creating pool: {}", err)
                    )?;
                Ok(Arc::new(pool))
            } else {
                let pool = config
                    .hasura_db
                    .create_pool(Some(Runtime::Tokio1), tokio_postgres::NoTls)
                    .map_err(|err|
                        anyhow!("error creating pool: {}", err)
                    )?;
                Ok(Arc::new(pool))
            }
        } else {
            let pool = config
                .hasura_db
                .create_pool(Some(Runtime::Tokio1), tokio_postgres::NoTls)
                .map_err(|err|
                    anyhow!("error creating pool: {}", err)
                )?;
            Ok(Arc::new(pool))
        }
    }
}

/// Connection and pool limits of the task-queue database unless `QUEUE_DB__*` sets them, so
/// a request fails fast instead of waiting on an unreachable database.
const QUEUE_DB_TIMEOUT: Duration = Duration::from_secs(5);

/// The user of read-only queue inspection (the reader role), for Harvest.
pub const QUEUE_DB_READER_USER_ENV: &str = "QUEUE_DB_READER_USER";
pub const QUEUE_DB_READER_PASSWORD_ENV: &str = "QUEUE_DB_READER_PASSWORD";

fn queue_db_config() -> Result<deadpool_postgres::Config> {
    Ok(Config::builder()
        .add_source(Environment::default().separator("__"))
        .build()?
        .get("queue_db")?)
}

/// The environment's task-queue database (`QUEUE_DB__*`), where PGMQ keeps the queues.
#[instrument(err)]
pub async fn generate_queue_pool() -> Result<Arc<Pool>> {
    create_queue_pool(queue_db_config()?)
}

/// The task-queue database as its reader role (`QUEUE_DB_READER_USER` and
/// `QUEUE_DB_READER_PASSWORD`), for the Task Queues page.
#[instrument(err)]
pub async fn generate_queue_reader_pool() -> Result<Arc<Pool>> {
    let mut config = queue_db_config()?;
    // Compose passes an unset variable as an empty one.
    let required = |name: &str| {
        env::var(name)
            .ok()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| anyhow!("{name} is not set"))
    };
    config.user = Some(required(QUEUE_DB_READER_USER_ENV)?);
    config.password = Some(required(QUEUE_DB_READER_PASSWORD_ENV)?);
    create_queue_pool(config)
}

fn create_queue_pool(mut config: deadpool_postgres::Config) -> Result<Arc<Pool>> {
    config.connect_timeout.get_or_insert(QUEUE_DB_TIMEOUT);
    let timeouts = &mut config.pool.get_or_insert_with(PoolConfig::default).timeouts;
    timeouts.wait.get_or_insert(QUEUE_DB_TIMEOUT);
    timeouts.create.get_or_insert(QUEUE_DB_TIMEOUT);
    timeouts.recycle.get_or_insert(QUEUE_DB_TIMEOUT);
    cfg_if::cfg_if! {
        if #[cfg(any(feature = "fips_core", feature = "fips_full"))] {
            if  config.ssl_mode == Some(SslMode::Prefer) ||
                config.ssl_mode == Some(SslMode::Require)
            {
                let mut builder = SslConnector::builder(SslMethod::tls())
                    .map_err(|err|
                        anyhow!("error building SslConnector: {}", err)
                    )?;
                builder.set_ca_file(
                    env::var("QUEUE_DB_CA_PATH")
                    .map_err(|err|
                        anyhow!("error loading QUEUE_DB_CA_PATH var: {}", err)
                    )?
                )
                .map_err(|err|
                    anyhow!("error in builder.set_ca_file(): {}", err)
                )?;
                let connector_tls = MakeTlsConnector::new(builder.build());

                let pool = config
                    .create_pool(Some(Runtime::Tokio1), connector_tls)
                    .map_err(|err|
                        anyhow!("error creating pool: {}", err)
                    )?;
                Ok(Arc::new(pool))
            } else {
                let pool = config
                    .create_pool(Some(Runtime::Tokio1), tokio_postgres::NoTls)
                    .map_err(|err|
                        anyhow!("error creating pool: {}", err)
                    )?;
                Ok(Arc::new(pool))
            }
        } else {
            let pool = config
                .create_pool(Some(Runtime::Tokio1), tokio_postgres::NoTls)
                .map_err(|err|
                    anyhow!("error creating pool: {}", err)
                )?;
            Ok(Arc::new(pool))
        }
    }
}

static KEYCLOAK_POOL: OnceCell<Arc<Pool>> = OnceCell::const_new();

static QUEUE_POOL: OnceCell<Arc<Pool>> = OnceCell::const_new();

static QUEUE_READER_POOL: OnceCell<Arc<Pool>> = OnceCell::const_new();

static HASURA_POOL: OnceCell<Arc<Pool>> = OnceCell::const_new();

pub async fn get_keycloak_pool() -> Arc<Pool> {
    try_get_keycloak_pool()
        .await
        .expect("Keycloak DB: could not create the pool")
}

/// The Keycloak pool, or the error that kept it from being created; a later call tries again.
pub async fn try_get_keycloak_pool() -> Result<Arc<Pool>> {
    KEYCLOAK_POOL
        .get_or_try_init(|| async {
            let pool = generate_keycloak_pool().await?;
            assert_standard_conforming_strings(&pool)
                .await
                .map_err(|error| {
                    anyhow!("Keycloak DB: standard_conforming_strings check failed: {error}")
                })?;
            Ok::<_, anyhow::Error>(pool)
        })
        .await
        .cloned()
}

pub async fn get_queue_pool() -> Arc<Pool> {
    try_get_queue_pool()
        .await
        .expect("Task-queue DB: could not create the pool")
}

/// The task-queue pool, or the error that kept it from being created; a later call tries again.
pub async fn try_get_queue_pool() -> Result<Arc<Pool>> {
    QUEUE_POOL
        .get_or_try_init(|| async {
            let pool = generate_queue_pool().await?;
            tokio::time::timeout(QUEUE_DB_TIMEOUT, assert_standard_conforming_strings(&pool))
                .await
                .map_err(|_| anyhow!("Task-queue DB: standard_conforming_strings check timed out"))?
                .map_err(|error| {
                    anyhow!("Task-queue DB: standard_conforming_strings check failed: {error}")
                })?;
            Ok::<_, anyhow::Error>(pool)
        })
        .await
        .cloned()
}

/// The reader pool, or an error when the reader role is not configured; a later call
/// tries again.
pub async fn get_queue_reader_pool() -> Result<Arc<Pool>> {
    QUEUE_READER_POOL
        .get_or_try_init(|| async {
            let pool = generate_queue_reader_pool().await?;
            // Refuse a task-queue database of another environment, as the brokers do.
            let environment = env::var("ENV_SLUG").map_err(|_| anyhow!("ENV_SLUG is not set"))?;
            tokio::time::timeout(QUEUE_DB_TIMEOUT, async {
                let client = pool.get().await?;
                pgmq_broker::verify_environment(&**client, &environment)
                    .await
                    .map_err(|error| anyhow!("{error}"))
            })
            .await
            .map_err(|_| anyhow!("Task-queue DB: the environment check timed out"))??;
            Ok::<_, anyhow::Error>(pool)
        })
        .await
        .cloned()
}

pub async fn get_hasura_pool() -> Arc<Pool> {
    HASURA_POOL
        .get_or_init(|| async {
            let pool = generate_hasura_pool().await.unwrap();
            assert_standard_conforming_strings(&pool)
                .await
                .expect("Hasura DB: standard_conforming_strings check failed");
            pool
        })
        .await
        .clone()
}

/// The PostgreSQL server that `HASURA_DB__*` names, for the tests that need
/// one. It reads no other variable, unlike `PgConfig::from_env`.
#[cfg(test)]
fn hasura_test_config() -> deadpool_postgres::Config {
    #[derive(Deserialize)]
    struct HasuraDb {
        hasura_db: deadpool_postgres::Config,
    }
    Config::builder()
        .add_source(Environment::default().separator("__"))
        .build()
        .and_then(|config| config.try_deserialize::<HasuraDb>())
        .expect("HASURA_DB__* names a PostgreSQL server")
        .hasura_db
}

#[cfg(test)]
pub(crate) fn hasura_test_pool() -> Pool {
    hasura_test_config()
        .create_pool(Some(Runtime::Tokio1), tokio_postgres::NoTls)
        .expect("a database pool")
}

/// An empty database for one test, on the server that `HASURA_DB__*` names.
/// The test can create the tables it needs without touching the database that
/// other tests share. Dropping the value, also when the test fails, drops it.
#[cfg(test)]
pub(crate) struct ThrowawayDatabase {
    pub(crate) name: String,
    pub(crate) pool: Pool,
}

#[cfg(test)]
impl ThrowawayDatabase {
    pub(crate) async fn create() -> anyhow::Result<Self> {
        let name = format!("windmill_throwaway_{}", uuid::Uuid::new_v4().simple());
        hasura_test_pool()
            .get()
            .await?
            .batch_execute(&format!("CREATE DATABASE {name}"))
            .await?;
        let mut config = hasura_test_config();
        config.dbname = Some(name.clone());
        let pool = config.create_pool(Some(Runtime::Tokio1), tokio_postgres::NoTls)?;
        Ok(Self { name, pool })
    }
}

#[cfg(test)]
impl Drop for ThrowawayDatabase {
    fn drop(&mut self) {
        let statement = format!("DROP DATABASE {} WITH (FORCE)", self.name);
        // The test's runtime can't be blocked on from here.
        let dropped = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(async {
                    let server = hasura_test_pool().get().await?;
                    anyhow::Ok(server.batch_execute(&statement).await?)
                })
        })
        .join();
        if !matches!(dropped, Ok(Ok(()))) {
            eprintln!("{} was left behind: {dropped:?}", self.name);
        }
    }
}

/// Runs `test`, the calling test, again in a process of its own whose Hasura
/// and Keycloak pools connect to one throwaway database, and expects it to
/// pass. `true` in that process, where the test does its work: the pools of
/// `get_hasura_pool` and `get_keycloak_pool` serve the whole process, so here
/// they would reach the database that other tests share.
#[cfg(test)]
pub(crate) async fn has_own_database(test: &str) -> bool {
    const CHILD: &str = "WINDMILL_OWN_DATABASE_TEST";
    if std::env::var(CHILD).as_deref() == Ok(test) {
        return true;
    }
    let database = ThrowawayDatabase::create()
        .await
        .expect("a throwaway database");
    let mut command = tokio::process::Command::new(std::env::current_exe().expect("test binary"));
    command
        .args([test, "--exact", "--include-ignored", "--nocapture"])
        .env(CHILD, test)
        .kill_on_drop(true);
    for (key, _) in std::env::vars().filter(|(key, _)| key.starts_with("KEYCLOAK_DB__")) {
        command.env_remove(key);
    }
    for (key, value) in std::env::vars() {
        if let Some(setting) = key.strip_prefix("HASURA_DB__") {
            command.env(format!("KEYCLOAK_DB__{setting}"), value);
        }
    }
    command
        .env("HASURA_DB__DBNAME", &database.name)
        .env("KEYCLOAK_DB__DBNAME", &database.name);
    let output = tokio::time::timeout(Duration::from_secs(300), command.output())
        .await
        .expect("the test takes too long")
        .expect("the test's own process");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed; 0 failed"),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    false
}
