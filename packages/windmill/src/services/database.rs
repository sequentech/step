// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{anyhow, Result};
use celery::export::Arc;
use config::{Config, ConfigError, Environment};
use deadpool_postgres::{
    Client, ManagerConfig, Pool, PoolConfig, PoolError, RecyclingMethod, Runtime, SslMode,
};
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

    /// Bounds a requested page size to `low_sql_limit`, rejecting values that
    /// are not positive, as well as a `low_sql_limit` that is not.
    pub fn page_limit(&self, requested: i64) -> Result<usize> {
        if requested <= 0 {
            return Err(anyhow!(
                "Invalid page limit {requested}: it must be positive"
            ));
        }
        if self.low_sql_limit <= 0 {
            return Err(anyhow!(
                "Invalid low_sql_limit {}: it must be positive",
                self.low_sql_limit
            ));
        }
        let limit = std::cmp::min(requested, i64::from(self.low_sql_limit));
        usize::try_from(limit).map_err(|err| anyhow!("Invalid page limit {limit}: {err}"))
    }
}

#[instrument(err)]
pub async fn generate_keycloak_pool() -> Result<Arc<Pool>> {
    let config = PgConfig::from_env()?;

    cfg_if::cfg_if! {
        if #[cfg(any(feature = "fips_core", feature = "fips_full"))] {
            if  config.keycloak_db.ssl_mode == Some(SslMode::Prefer) ||
                config.keycloak_db.ssl_mode == Some(SslMode::Require)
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
                    .keycloak_db
                    .create_pool(Some(Runtime::Tokio1), connector_tls)
                    .map_err(|err|
                        anyhow!("error creating pool: {}", err)
                    )?;
                Ok(Arc::new(pool))
            } else {
                let pool = config
                    .keycloak_db
                    .create_pool(Some(Runtime::Tokio1), tokio_postgres::NoTls)
                    .map_err(|err|
                        anyhow!("error creating pool: {}", err)
                    )?;
                Ok(Arc::new(pool))
            }
        } else {
            let pool = config
                .keycloak_db
                .create_pool(Some(Runtime::Tokio1), tokio_postgres::NoTls)
                .map_err(|err|
                    anyhow!("error creating pool: {}", err)
                )?;
            Ok(Arc::new(pool))
        }
    }
}

fn create_hasura_pool(hasura_db: &deadpool_postgres::Config) -> Result<Arc<Pool>> {
    cfg_if::cfg_if! {
        if #[cfg(any(feature = "fips_core", feature = "fips_full"))] {
            if  hasura_db.ssl_mode == Some(SslMode::Prefer) ||
                hasura_db.ssl_mode == Some(SslMode::Require)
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

                let pool = hasura_db
                    .create_pool(Some(Runtime::Tokio1), connector_tls)
                    .map_err(|err|
                        anyhow!("error creating pool: {}", err)
                    )?;
                Ok(Arc::new(pool))
            } else {
                let pool = hasura_db
                    .create_pool(Some(Runtime::Tokio1), tokio_postgres::NoTls)
                    .map_err(|err|
                        anyhow!("error creating pool: {}", err)
                    )?;
                Ok(Arc::new(pool))
            }
        } else {
            let pool = hasura_db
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
    create_hasura_pool(&PgConfig::from_env()?.hasura_db)
}

/// Creates a pool of the Hasura database apart from the shared one, so that
/// its users cannot take the connections that others need.
#[instrument(err)]
pub async fn generate_separate_hasura_pool(
    pool: PoolConfig,
    statement_timeout: Duration,
) -> Result<Arc<Pool>> {
    let hasura_db = PgConfig::from_env()?.hasura_db;
    create_hasura_pool(&separate_pool_config(hasura_db, pool, statement_timeout))
}

/// The server ends the statements that exceed the timeout, and a connection is
/// used again without a test query first. Both keep a statement to one round
/// trip.
fn separate_pool_config(
    mut hasura_db: deadpool_postgres::Config,
    pool: PoolConfig,
    statement_timeout: Duration,
) -> deadpool_postgres::Config {
    let timeout_option = format!("-c statement_timeout={}", statement_timeout.as_millis());
    hasura_db.options = Some(match hasura_db.options {
        Some(options) => format!("{options} {timeout_option}"),
        None => timeout_option,
    });
    hasura_db.manager = Some(ManagerConfig {
        recycling_method: RecyclingMethod::Fast,
    });
    hasura_db.pool = Some(pool);
    hasura_db
}

static KEYCLOAK_POOL: OnceCell<Arc<Pool>> = OnceCell::const_new();

static HASURA_POOL: OnceCell<Arc<Pool>> = OnceCell::const_new();

pub async fn get_keycloak_pool() -> Arc<Pool> {
    KEYCLOAK_POOL
        .get_or_init(|| async {
            let pool = generate_keycloak_pool().await.unwrap();
            assert_standard_conforming_strings(&pool)
                .await
                .expect("Keycloak DB: standard_conforming_strings check failed");
            pool
        })
        .await
        .clone()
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

/// A pool on the disposable test database that `CAST_VOTE_TEST_DATABASE_URL`
/// names, for the tests that need PostgreSQL.
#[cfg(test)]
pub(crate) fn test_database_pool() -> Pool {
    let mut config = deadpool_postgres::Config::new();
    config.url = Some(
        env::var("CAST_VOTE_TEST_DATABASE_URL")
            .expect("run scripts/test_cast_vote_scalability.py --rust-tests inside devenv"),
    );
    config
        .create_pool(Some(Runtime::Tokio1), tokio_postgres::NoTls)
        .unwrap()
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_postgres::error::SqlState;

    #[test]
    fn a_separate_pool_has_its_own_size_and_statement_timeout() {
        let shared = deadpool_postgres::Config {
            host: Some("db".to_string()),
            pool: Some(PoolConfig::new(50)),
            ..Default::default()
        };
        let separate = separate_pool_config(shared, PoolConfig::new(3), Duration::from_secs(2));
        assert_eq!(separate.host.as_deref(), Some("db"));
        assert_eq!(separate.get_pool_config().max_size, 3);
        assert_eq!(
            separate.options.as_deref(),
            Some("-c statement_timeout=2000")
        );
    }

    #[test]
    fn a_separate_pool_keeps_the_options_of_the_environment() {
        let shared = deadpool_postgres::Config {
            options: Some("-c search_path=public".to_string()),
            ..Default::default()
        };
        let separate = separate_pool_config(shared, PoolConfig::new(1), Duration::from_millis(100));
        assert_eq!(
            separate.options.as_deref(),
            Some("-c search_path=public -c statement_timeout=100")
        );
    }

    #[tokio::test]
    #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
    async fn a_separate_pool_ends_slow_statements() {
        let config = separate_pool_config(
            hasura_test_config(),
            PoolConfig::new(1),
            Duration::from_millis(100),
        );
        let pool = create_hasura_pool(&config).expect("a database pool");
        let client = pool.get().await.expect("a database connection");
        let error = client
            .batch_execute("SELECT pg_sleep(10)")
            .await
            .expect_err("a statement that is ended");
        assert_eq!(error.code(), Some(&SqlState::QUERY_CANCELED));
    }
}
