// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The VoterView connection of a Datafix event. It is stored encrypted as one
//! secret of the event. The URL is kept with the password, and not in the
//! annotations, so that nobody who can only edit annotations can point the
//! password to another server.

use super::types::VoterviewTransportPolicy;
use crate::postgres::secret::get_secret_by_key;
use crate::services::database::get_hasura_pool;
use crate::services::vault::{decrypt_stored_secret, replace_event_secret};
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Local};
use deadpool_postgres::Transaction;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::fmt;
use tracing::instrument;

const HTTPS_SCHEME: &str = "https";
const HTTP_SCHEME: &str = "http";

#[derive(Deserialize, Serialize, Clone, PartialEq, Eq)]
pub struct VoterviewConnection {
    pub url: String,
    pub usr: String,
    pub psw: String,
    #[serde(default)]
    pub transport_policy: VoterviewTransportPolicy,
}

/// Leaves the credentials out, so that they never reach a log.
impl fmt::Debug for VoterviewConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VoterviewConnection")
            .field("url", &self.url)
            .field("transport_policy", &self.transport_policy)
            .finish_non_exhaustive()
    }
}

impl VoterviewConnection {
    /// Checks that no field is empty and that the transport policy accepts the
    /// URL. The messages name the problem without any of the values.
    #[instrument(skip_all, err)]
    pub fn validate(&self) -> Result<()> {
        for (name, value) in [("user", &self.usr), ("password", &self.psw)] {
            if value.trim().is_empty() {
                return Err(anyhow!("The VoterView {name} is empty"));
            }
        }
        let url = Url::parse(&self.url).context("Invalid VoterView URL")?;
        let accepted = match self.transport_policy {
            VoterviewTransportPolicy::HttpsOnly => url.scheme() == HTTPS_SCHEME,
            VoterviewTransportPolicy::AllowPlaintext => {
                matches!(url.scheme(), HTTPS_SCHEME | HTTP_SCHEME)
            }
        };
        if !accepted {
            return Err(anyhow!(
                "VoterView URL scheme {} is not accepted by transport policy {}",
                url.scheme(),
                self.transport_policy
            ));
        }
        Ok(())
    }
}

/// Secret keys are unique across tenants and events, so it carries both ids.
fn secret_key(tenant_id: &str, election_event_id: &str) -> String {
    format!("datafix_voterview_connection-{tenant_id}-{election_event_id}")
}

/// Saves the whole connection of the event, replacing the one it had.
#[instrument(skip(hasura_transaction, connection), err)]
pub async fn save_voterview_connection(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    connection: &VoterviewConnection,
) -> Result<()> {
    connection.validate()?;
    replace_event_secret(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &secret_key(tenant_id, election_event_id),
        &serde_json::to_string(connection)?,
    )
    .await
}

/// The connection of the event and when it was saved, `None` if it has none.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_voterview_connection(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Option<(VoterviewConnection, Option<DateTime<Local>>)>> {
    let Some(secret) = get_secret_by_key(
        hasura_transaction,
        tenant_id,
        Some(election_event_id),
        &secret_key(tenant_id, election_event_id),
    )
    .await?
    else {
        return Ok(None);
    };
    let connection = serde_json::from_str(&decrypt_stored_secret(&secret).await?)
        .map_err(|_| anyhow!("The stored VoterView connection is not valid"))?;
    Ok(Some((connection, secret.created_at)))
}

/// Whether the event has a connection, without decrypting it.
#[instrument(skip(hasura_transaction), err)]
pub async fn has_voterview_connection(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<bool> {
    Ok(get_secret_by_key(
        hasura_transaction,
        tenant_id,
        Some(election_event_id),
        &secret_key(tenant_id, election_event_id),
    )
    .await?
    .is_some())
}

/// Reads the connection in its own short transaction, so that none is open
/// while VoterView is being called.
#[instrument(err)]
pub(super) async fn load_voterview_connection(
    tenant_id: &str,
    election_event_id: &str,
) -> Result<VoterviewConnection> {
    let mut client = get_hasura_pool()
        .await
        .get()
        .await
        .context("Error getting Hasura DB client")?;
    let transaction = client
        .transaction()
        .await
        .context("Error starting Hasura transaction")?;
    let (connection, _) = get_voterview_connection(&transaction, tenant_id, election_event_id)
        .await?
        .ok_or_else(|| anyhow!("The election event has no VoterView connection"))?;
    Ok(connection)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection(url: &str, transport_policy: Option<&str>) -> VoterviewConnection {
        let mut value = serde_json::json!({
            "url": url,
            "usr": "voterview-user",
            "psw": "voterview-password",
        });
        if let Some(policy) = transport_policy {
            value["transport_policy"] = policy.into();
        }
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn https_is_accepted_by_default_and_http_is_not() {
        assert!(connection("https://voterview.example/mvv", None)
            .validate()
            .is_ok());
        assert!(connection("http://voterview.example/mvv", None)
            .validate()
            .is_err());
    }

    #[test]
    fn http_is_accepted_when_plaintext_is_allowed() {
        assert!(
            connection("http://voterview.example/mvv", Some("allow-plaintext"))
                .validate()
                .is_ok()
        );
    }

    #[test]
    fn other_schemes_and_invalid_urls_are_refused() {
        for url in [
            "",
            "file:///etc/hosts",
            "ftp://voterview.example/mvv",
            "not a url",
        ] {
            for policy in [None, Some("https-only"), Some("allow-plaintext")] {
                assert!(
                    connection(url, policy).validate().is_err(),
                    "{url} accepted with {policy:?}"
                );
            }
        }
    }

    #[test]
    fn empty_credentials_are_refused() {
        let valid = connection("https://voterview.example/mvv", None);
        for (usr, psw) in [("", "password"), ("user", ""), ("user", "  ")] {
            let incomplete = VoterviewConnection {
                usr: usr.to_string(),
                psw: psw.to_string(),
                ..valid.clone()
            };
            assert!(incomplete.validate().is_err());
        }
    }

    #[test]
    fn debug_output_has_no_credentials() {
        let debug = format!("{:?}", connection("https://voterview.example/mvv", None));
        assert!(debug.contains("voterview.example"), "{debug}");
        assert!(!debug.contains("voterview-user"), "{debug}");
        assert!(!debug.contains("voterview-password"), "{debug}");
    }
}

#[cfg(test)]
mod postgres_tests {
    use super::*;
    use crate::postgres::secret::get_secret_by_key;
    use crate::services::database::generate_hasura_pool;
    use uuid::Uuid;

    const SECRET_TABLE: &str = r#"
        CREATE SCHEMA IF NOT EXISTS sequent_backend;
        CREATE TABLE sequent_backend.secret (
            id UUID NOT NULL DEFAULT gen_random_uuid(),
            tenant_id UUID NOT NULL,
            election_event_id UUID,
            labels JSONB,
            annotations JSONB,
            key TEXT NOT NULL UNIQUE,
            value BYTEA NOT NULL,
            created_at TIMESTAMPTZ DEFAULT now(),
            PRIMARY KEY (id, tenant_id, key)
        );
    "#;

    fn connection(psw: &str) -> VoterviewConnection {
        VoterviewConnection {
            url: "https://voterview.example/mvv".to_string(),
            usr: "voterview-user".to_string(),
            psw: psw.to_string(),
            transport_policy: VoterviewTransportPolicy::HttpsOnly,
        }
    }

    #[tokio::test]
    #[ignore = "requires an empty PostgreSQL configured through HASURA_DB__*; exercised by the dedicated CI job"]
    async fn the_connection_is_stored_encrypted_and_saving_replaces_it() -> Result<()> {
        let pool = generate_hasura_pool().await?;
        let mut client = pool.get().await?;
        let transaction = client.transaction().await?;
        transaction.batch_execute(SECRET_TABLE).await?;
        let (tenant, event, other_event) = (
            Uuid::new_v4().to_string(),
            Uuid::new_v4().to_string(),
            Uuid::new_v4().to_string(),
        );

        assert!(!has_voterview_connection(&transaction, &tenant, &event).await?);
        assert!(get_voterview_connection(&transaction, &tenant, &event)
            .await?
            .is_none());

        for psw in ["first-password", "second-password"] {
            save_voterview_connection(&transaction, &tenant, &event, &connection(psw)).await?;
            let (stored, _) = get_voterview_connection(&transaction, &tenant, &event)
                .await?
                .expect("stored connection");
            assert_eq!(stored, connection(psw));

            let secret = get_secret_by_key(
                &transaction,
                &tenant,
                Some(&event),
                &secret_key(&tenant, &event),
            )
            .await?
            .expect("stored secret");
            let raw = String::from_utf8_lossy(&secret.value).into_owned();
            assert!(!raw.contains(psw) && !raw.contains("voterview"));
        }
        assert!(has_voterview_connection(&transaction, &tenant, &event).await?);
        assert!(!has_voterview_connection(&transaction, &tenant, &other_event).await?);

        // An incomplete connection is refused and the stored one is kept.
        assert!(
            save_voterview_connection(&transaction, &tenant, &event, &connection(""))
                .await
                .is_err()
        );
        let (stored, _) = get_voterview_connection(&transaction, &tenant, &event)
            .await?
            .expect("stored connection");
        assert_eq!(stored.psw, "second-password");

        // A key held by another event is never overwritten.
        assert!(replace_event_secret(
            &transaction,
            &tenant,
            &other_event,
            &secret_key(&tenant, &event),
            "other",
        )
        .await
        .is_err());

        transaction.rollback().await?;
        Ok(())
    }
}
