// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::{types::hasura_types::*, utils::read_config::read_config};
use chrono::{DateTime, SecondsFormat, Utc};
use clap::Args;
use graphql_client::{GraphQLQuery, QueryBody, Response};
use sequent_core::types::permissions::Permissions;
use serde::{de::DeserializeOwned, Serialize};
use std::path::PathBuf;
use windmill::services::vote_notifications::keys::KeyAlgorithm;

const HASURA_ROLE_HEADER: &str = "x-hasura-role";

type CommandResult<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Args)]
#[command(
    about = "Import a signing key for the tenant's vote notifications",
    long_about = None
)]
pub struct ImportVoteNotificationKey {
    /// Key id - the name the settings and the signatures give the key
    #[arg(long)]
    kid: String,

    /// Algorithm - RS256
    #[arg(long)]
    alg: KeyAlgorithm,

    /// Active from - when the key starts signing, as an RFC 3339 time
    #[arg(long)]
    active_from: DateTime<Utc>,

    /// Private key file - the private key in PEM, PKCS#8 or PKCS#1
    #[arg(long)]
    private_key_file: PathBuf,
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
    query_path = "src/graphql/import_vote_notification_key.graphql",
    response_derives = "Debug,Clone,Deserialize,Serialize"
)]
pub struct ImportVoteNotificationKeyMutation;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "src/graphql/schema.json",
    query_path = "src/graphql/get_vote_notification_reconciliation.graphql",
    response_derives = "Debug,Clone,Deserialize,Serialize"
)]
pub struct GetVoteNotificationReconciliation;

/// Sends an operation as an administrator who configures vote notifications.
fn send<V: Serialize, D: DeserializeOwned>(request_body: &QueryBody<V>) -> CommandResult<D> {
    let config = read_config()?;
    let response = reqwest::blocking::Client::new()
        .post(&config.endpoint_url)
        .bearer_auth(config.auth_token)
        .header(
            HASURA_ROLE_HEADER,
            Permissions::VOTE_NOTIFICATION_WRITE.to_string(),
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

impl ImportVoteNotificationKey {
    /// The mutation's variables, with the content of the private key file.
    fn variables(&self) -> CommandResult<import_vote_notification_key_mutation::Variables> {
        let private_key = std::fs::read_to_string(&self.private_key_file).map_err(|error| {
            format!("Error reading {}: {error}", self.private_key_file.display())
        })?;
        Ok(import_vote_notification_key_mutation::Variables {
            kid: self.kid.clone(),
            alg: self.alg.to_string(),
            active_from: self
                .active_from
                .to_rfc3339_opts(SecondsFormat::AutoSi, true),
            private_key,
        })
    }

    /// Execute the command, preserving failures for shell automation. The
    /// private key is sent once and never printed.
    pub fn run(&self) -> CommandResult<()> {
        let variables = self.variables()?;
        let data: import_vote_notification_key_mutation::ResponseData =
            send(&ImportVoteNotificationKeyMutation::build_query(variables))?;
        let key = data
            .import_vote_notification_key
            .ok_or("No key was returned")?;
        println!("{}", serde_json::to_string_pretty(&key)?);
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
    use clap::Parser;

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        import: ImportVoteNotificationKey,
    }

    fn import(file: &std::path::Path) -> ImportVoteNotificationKey {
        Cli::try_parse_from([
            "step",
            "--kid",
            "2026-01",
            "--alg",
            "RS256",
            "--active-from",
            "2026-01-02T03:04:05Z",
            "--private-key-file",
            file.to_str().unwrap(),
        ])
        .unwrap()
        .import
    }

    #[test]
    fn the_import_sends_the_content_of_the_private_key_file() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("key.pem");
        std::fs::write(&file, "-----BEGIN PRIVATE KEY-----\n").unwrap();
        let variables = import(&file).variables().unwrap();
        assert_eq!(variables.kid, "2026-01");
        assert_eq!(variables.alg, "RS256");
        assert_eq!(variables.active_from, "2026-01-02T03:04:05Z");
        assert_eq!(variables.private_key, "-----BEGIN PRIVATE KEY-----\n");
    }

    #[test]
    fn a_missing_private_key_file_is_an_error() {
        let directory = tempfile::tempdir().unwrap();
        let Err(error) = import(&directory.path().join("missing.pem")).variables() else {
            panic!("a missing file was read");
        };
        assert!(error.to_string().contains("missing.pem"));
    }
}
