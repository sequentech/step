// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::{types::hasura_types::*, utils::read_config::read_config};
use chrono::{DateTime, SecondsFormat, Utc};
use clap::Args;
use graphql_client::{GraphQLQuery, QueryBody, Response};
use sequent_core::types::permissions::Permissions;
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use windmill::services::vote_notifications::keys::KeyAlgorithm;

const HASURA_ROLE_HEADER: &str = "x-hasura-role";

type CommandResult<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Args)]
#[command(
    about = "Generate a signing key for an election event's vote notifications",
    long_about = None
)]
pub struct GenerateVoteNotificationKey {
    /// Election event id - the election event the key signs for
    #[arg(long)]
    election_event_id: String,

    /// Key id - the name the settings and the signatures give the key
    #[arg(long)]
    kid: String,

    /// Algorithm - RS256 or ES256
    #[arg(long)]
    alg: KeyAlgorithm,

    /// Active from - when the key starts signing, as an RFC 3339 time
    #[arg(long)]
    active_from: DateTime<Utc>,
}

#[derive(Args)]
#[command(
    about = "Print the public keys of an election event's vote notifications",
    long_about = None
)]
pub struct VoteNotificationKeys {
    /// Election event id - the election event the keys sign for
    #[arg(long)]
    election_event_id: String,
}

#[derive(Args)]
#[command(
    about = "Write the signed reconciliation of an election event's vote notifications",
    long_about = None
)]
pub struct VoteNotificationReconciliation {
    /// Election event id - the election event to reconcile
    #[arg(long)]
    election_event_id: String,

    /// Output - the file the signed document is written to
    #[arg(long)]
    output: PathBuf,
}

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "src/graphql/schema.json",
    query_path = "src/graphql/generate_vote_notification_key.graphql",
    response_derives = "Debug,Clone,Deserialize,Serialize"
)]
pub struct GenerateVoteNotificationKeyMutation;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "src/graphql/schema.json",
    query_path = "src/graphql/get_vote_notification_keys.graphql",
    response_derives = "Debug,Clone,Deserialize,Serialize"
)]
pub struct GetVoteNotificationKeys;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "src/graphql/schema.json",
    query_path = "src/graphql/get_vote_notification_reconciliation.graphql",
    response_derives = "Debug,Clone,Deserialize,Serialize"
)]
pub struct GetVoteNotificationReconciliation;

type GeneratedKey =
    generate_vote_notification_key_mutation::GenerateVoteNotificationKeyMutationGenerateVoteNotificationKey;
type ListedKey = get_vote_notification_keys::GetVoteNotificationKeysVoteNotificationKeysKeys;

/// A public key as the receiving side is given it.
fn public_key(kid: &str, alg: &str, active_from: &str, pem: &str, sha256: &str) -> Value {
    json!({
        "kid": kid,
        "alg": alg,
        "active_from": active_from,
        "pem": pem,
        "sha256": sha256,
    })
}

/// A generated key's entry for the `keys` setting and its public key.
fn generated(key: &GeneratedKey) -> Value {
    json!({
        "key": {
            "kid": key.kid,
            "alg": key.alg,
            "active_from": key.active_from,
        },
        "public_key": public_key(
            &key.kid,
            &key.alg,
            &key.active_from,
            &key.public_key,
            &key.public_key_sha256,
        ),
    })
}

fn listed(keys: &[ListedKey]) -> Value {
    keys.iter()
        .map(|key| {
            public_key(
                &key.kid,
                &key.alg,
                &key.active_from,
                &key.public_key,
                &key.public_key_sha256,
            )
        })
        .collect()
}

/// Sends an operation as an administrator who configures election events.
fn send<V: Serialize, D: DeserializeOwned>(request_body: &QueryBody<V>) -> CommandResult<D> {
    let config = read_config()?;
    let response = reqwest::blocking::Client::new()
        .post(&config.endpoint_url)
        .bearer_auth(config.auth_token)
        .header(
            HASURA_ROLE_HEADER,
            Permissions::ELECTION_EVENT_WRITE.to_string(),
        )
        .json(request_body)
        .send()?;
    if !response.status().is_success() {
        let status = response.status();
        let error_message = response.text()?;
        return Err(Box::from(format!(
            "HTTP Status: {status}\nError Message: {error_message}"
        )));
    }
    let response_body: Response<D> = response.json()?;
    if let Some(errors) = response_body.errors {
        let error_messages: Vec<String> = errors.into_iter().map(|e| e.message).collect();
        return Err(Box::from(error_messages.join(", ")));
    }
    response_body
        .data
        .ok_or_else(|| Box::from("The response has no data"))
}

impl GenerateVoteNotificationKey {
    /// Execute the command, preserving failures for shell automation.
    pub fn run(&self) -> CommandResult<()> {
        let variables = generate_vote_notification_key_mutation::Variables {
            election_event_id: self.election_event_id.clone(),
            kid: self.kid.clone(),
            alg: self.alg.to_string(),
            active_from: self
                .active_from
                .to_rfc3339_opts(SecondsFormat::AutoSi, true),
        };
        let data: generate_vote_notification_key_mutation::ResponseData =
            send(&GenerateVoteNotificationKeyMutation::build_query(variables))?;
        let key = data
            .generate_vote_notification_key
            .ok_or("No key was returned")?;
        println!("{}", serde_json::to_string_pretty(&generated(&key))?);
        Ok(())
    }
}

impl VoteNotificationKeys {
    /// Execute the command, preserving failures for shell automation.
    pub fn run(&self) -> CommandResult<()> {
        let variables = get_vote_notification_keys::Variables {
            election_event_id: self.election_event_id.clone(),
        };
        let data: get_vote_notification_keys::ResponseData =
            send(&GetVoteNotificationKeys::build_query(variables))?;
        let keys = data
            .vote_notification_keys
            .ok_or("No keys were returned")?
            .keys;
        println!("{}", serde_json::to_string_pretty(&listed(&keys))?);
        Ok(())
    }
}

impl VoteNotificationReconciliation {
    /// Execute the command, preserving failures for shell automation.
    pub fn run(&self) -> CommandResult<()> {
        let variables = get_vote_notification_reconciliation::Variables {
            election_event_id: self.election_event_id.clone(),
        };
        let data: get_vote_notification_reconciliation::ResponseData =
            send(&GetVoteNotificationReconciliation::build_query(variables))?;
        let document = data
            .vote_notification_reconciliation
            .ok_or("No document was returned")?
            .document;
        std::fs::write(&self.output, document)
            .map_err(|error| format!("Error writing {}: {error}", self.output.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KID: &str = "2026-02";
    const ACTIVE_FROM: &str = "2026-02-01T00:00:00Z";
    const PEM: &str = "-----BEGIN PUBLIC KEY-----\n";
    const SHA256: &str = "ab";

    fn expected_public_key() -> Value {
        json!({
            "kid": KID,
            "alg": "ES256",
            "active_from": ACTIVE_FROM,
            "pem": PEM,
            "sha256": SHA256,
        })
    }

    #[test]
    fn a_generated_key_prints_its_settings_entry_and_its_public_key() {
        let key = GeneratedKey {
            kid: KID.to_string(),
            alg: KeyAlgorithm::ES256.to_string(),
            active_from: ACTIVE_FROM.to_string(),
            public_key: PEM.to_string(),
            public_key_sha256: SHA256.to_string(),
        };
        assert_eq!(
            generated(&key),
            json!({
                "key": {"kid": KID, "alg": "ES256", "active_from": ACTIVE_FROM},
                "public_key": expected_public_key(),
            })
        );
    }

    #[test]
    fn the_keys_print_as_a_list_of_public_keys() {
        let key = ListedKey {
            kid: KID.to_string(),
            alg: KeyAlgorithm::ES256.to_string(),
            active_from: ACTIVE_FROM.to_string(),
            public_key: PEM.to_string(),
            public_key_sha256: SHA256.to_string(),
        };
        assert_eq!(listed(&[key]), json!([expected_public_key()]));
        assert_eq!(listed(&[]), json!([]));
    }
}
