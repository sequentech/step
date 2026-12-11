// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use clap::{Parser, Subcommand};
use dotenv::dotenv;
use serde_json::json;
use std::path::PathBuf;
use uuid::Uuid;
use windmill::services::database::get_hasura_pool;
use windmill::services::vote_notifications::keys::{
    generate_and_store, KeyAlgorithm, KeyConfig, KeyRing,
};
use windmill::services::vote_notifications::reconcile::reconcile;
use windmill::services::vote_notifications::settings;

/// Runs with windmill's environment: its database and secrets backend.
#[derive(Parser)]
#[command(
    name = "vote_notifications",
    about = "Signing keys and reconciliation of an election event's vote notifications."
)]
struct Cli {
    #[arg(long)]
    tenant_id: Uuid,
    #[arg(long)]
    election_event_id: Uuid,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Generate a signing key, store its private key in the secrets and
    /// print its entry for the settings and its public key, as JSON.
    GenerateKey {
        #[arg(long)]
        kid: String,
        #[arg(long)]
        alg: KeyAlgorithm,
        /// When the key starts signing.
        #[arg(long)]
        active_from: DateTime<Utc>,
    },
    /// Print the public key of every key in the settings, as JSON.
    Keys,
    /// Write the election event's signed reconciliation document.
    Reconcile {
        #[arg(long)]
        output: PathBuf,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    dotenv().ok();
    // Logs go to standard error: the commands print JSON.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    let (tenant_id, election_event_id) = (cli.tenant_id, cli.election_event_id);
    let pool = get_hasura_pool().await;
    match cli.command {
        Command::GenerateKey {
            kid,
            alg,
            active_from,
        } => {
            let mut client = pool.get().await.context("Error getting DB pool")?;
            let transaction = client.transaction().await?;
            let key = KeyConfig {
                kid,
                alg,
                active_from,
            };
            let public_key =
                generate_and_store(&transaction, &tenant_id, &election_event_id, &key).await?;
            transaction.commit().await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({"key": key, "public_key": public_key}))?
            );
        }
        Command::Keys => {
            let mut client = pool.get().await.context("Error getting DB pool")?;
            let transaction = client.transaction().await?;
            let settings = settings::load(&transaction, &tenant_id, &election_event_id)
                .await?
                .ok_or_else(|| anyhow!("The election event has no vote notification settings"))?;
            let keys =
                KeyRing::load(&transaction, &tenant_id, &election_event_id, &settings.keys).await?;
            println!("{}", serde_json::to_string_pretty(&keys.public_keys())?);
        }
        // Takes its own connections, one at a time.
        Command::Reconcile { output } => {
            let document = Box::pin(reconcile(&pool, &tenant_id, &election_event_id)).await?;
            std::fs::write(&output, document)
                .with_context(|| format!("Error writing {}", output.display()))?;
        }
    }
    Ok(())
}
