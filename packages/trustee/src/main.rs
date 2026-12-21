// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `trustee`: one trustee of the platform's ceremonies on the crypto core.
//!
//! `trustee generate` makes the trustee's keys file; `trustee start` runs the
//! trustee. It asks harvest which boards are its own, runs braid's session
//! over each of them against the board service, and reports to harvest a
//! session that halted.

mod config;
mod daemon;
// Inert RFC 8628 device login model; nothing at runtime builds it yet.
#[cfg(test)]
mod device;
// Inert RFC 8628 transport for Keycloak's device grant; not wired either.
#[cfg(test)]
mod device_transport;
mod hsm;
mod identity;
mod login;
mod platform;
mod verify;

use std::env;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{anyhow, Context as _, Result};
use clap::{Parser, Subcommand};
use tracing::info;
use tracing_subscriber::EnvFilter;

use crate::config::{Config, SealedConfig, StartConfig};
use crate::daemon::SealedRunner;
use crate::hsm::HsmClient;
use crate::login::Login;
use crate::platform::PlatformClient;
use protocol_board::trustee_sessions::{B4Boards, SessionSet, SessionStores};
use protocol_board::KeyRing;

/// The variable the log level is read from, as by the platform's services.
const LOG_LEVEL: &str = "LOG_LEVEL";
const DEFAULT_LOG_LEVEL: &str = "info";

/// Where the sessions' stores are kept, under the working directory.
const STORE_DIRECTORY: &str = "message_store";

#[derive(Parser)]
#[command(about = "A trustee of the platform's ceremonies")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Verify a public DKG/tally transcript without trustee keys.
    Verify(verify::Verify),
    /// Print both public keys of an existing local keys file as JSON.
    PublicKeys {
        #[arg(long)]
        trustee_config: PathBuf,
    },
    /// Confirm custody without sending private keys to the platform.
    Attest {
        /// Public custody request downloaded from the administration portal.
        #[arg(long)]
        request: PathBuf,
        #[arg(long)]
        trustee_config: PathBuf,
        /// Bind the proof to this tally's restore step.
        #[arg(long)]
        tally_session_id: Option<String>,
        /// A new proof file to upload to the portal.
        #[arg(long)]
        output: PathBuf,
    },
    /// Generate a keys file and print its public keys.
    Generate {
        /// Write the keys file here, readable by its owner only; without it,
        /// the keys file is printed to standard output.
        #[arg(long)]
        trustee_config: Option<PathBuf>,
    },
    /// Create distinct private initial password files for one installation.
    BootstrapPasswords {
        /// New private directory outside the release media.
        #[arg(long)]
        output: PathBuf,
        /// At least six distinct, explicitly listed trustee identities.
        #[arg(required = true)]
        trustees: Vec<String>,
    },
    /// Run the trustee.
    Start {
        /// The board service; B4_URL when absent.
        #[arg(long)]
        b4_url: Option<String>,
        /// The keys file; TRUSTEE_CONFIG_PATH when absent.
        #[arg(long)]
        trustee_config: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Verify(verify) => verify.run(),
        Command::PublicKeys { trustee_config } => {
            let keys = identity::load(&trustee_config)?.public_keys()?;
            println!(
                "{}",
                serde_json::json!({
                    "signing_public_key": keys.signing_public_key,
                    "share_encryption_public_key": keys.share_encryption_public_key,
                })
            );
            Ok(())
        }
        Command::Attest {
            request,
            trustee_config,
            tally_session_id,
            output,
        } => {
            let mut request: protocol_board::CustodyRequest =
                serde_json::from_str(
                    &std::fs::read_to_string(&request)
                        .context("reading custody request")?,
                )
                .context("invalid custody request")?;
            if tally_session_id.is_some() {
                request.tally_session_id = tally_session_id;
            }
            let proof = request.attest(&identity::load(&trustee_config)?)?;
            identity::write_new(&output, &proof)
        }
        Command::Generate { trustee_config } => {
            identity::generate(trustee_config.as_deref())
        }
        Command::BootstrapPasswords { output, trustees } => {
            identity::bootstrap_passwords(&output, &trustees)?;
            println!(
                "Prepared {} private trustee password files",
                trustees.len()
            );
            Ok(())
        }
        Command::Start {
            b4_url,
            trustee_config,
        } => {
            init_logging()?;
            let config = StartConfig::read(b4_url, trustee_config)?;
            // braid's transport and persistence futures are not `Send`.
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .context("building the runtime")?;
            match config {
                StartConfig::SelfHeld(config) => {
                    runtime.block_on(start(config))
                }
                StartConfig::HsmSealed(config) => {
                    runtime.block_on(start_sealed(config))
                }
            }
        }
    }
}

/// A runner whose keys are sealed to the HSM: no keys file, and a ring with
/// one fresh identity, registered on the first cycles.
async fn start_sealed(config: SealedConfig) -> Result<()> {
    let hsm = HsmClient::new(&config.hsm)?;
    let store_directory = env::current_dir()
        .context("reading the working directory")?
        .join(STORE_DIRECTORY);
    info!(
        trustee = %config.trustee_name,
        board_service = %config.b4_url,
        platform = %config.platform_url,
        hsm_service = %config.hsm.url,
        "keys sealed to the HSM; session stores in {}",
        store_directory.display()
    );
    let platform = PlatformClient::with_login(
        &config.platform_url,
        Login::ClientCredentials(config.service_account),
    )?;
    let boards =
        B4Boards::new(config.b4_url, SessionStores::new(store_directory)?)
            .with_headers(Arc::new(platform.board_headers()));
    let mut sessions = SessionSet::with_keyring(
        config.trustee_name.clone(),
        KeyRing::default(),
        boards,
    );
    let runner = SealedRunner::start(
        config.trustee_name,
        config.max_hold,
        sessions.keyring_mut(),
    )?;
    daemon::run_sealed(platform, sessions, hsm, runner).await
}

async fn start(config: Config) -> Result<()> {
    let secrets = identity::load(&config.keys_file)?;
    let store_directory = env::current_dir()
        .context("reading the working directory")?
        .join(STORE_DIRECTORY);
    info!(
        trustee = %config.trustee_name,
        board_service = %config.b4_url,
        platform = %config.platform_url,
        "session stores in {}",
        store_directory.display()
    );
    let platform =
        PlatformClient::new(&config.platform_url, config.credentials)?;
    let boards =
        B4Boards::new(config.b4_url, SessionStores::new(store_directory)?)
            .with_headers(Arc::new(platform.board_headers()));
    daemon::run(
        platform,
        SessionSet::new(config.trustee_name.clone(), secrets.clone(), boards),
        config.trustee_name,
        secrets,
    )
    .await
}

fn init_logging() -> Result<()> {
    let level = env::var(LOG_LEVEL)
        .ok()
        .filter(|level| !level.is_empty())
        .unwrap_or_else(|| DEFAULT_LOG_LEVEL.to_string());
    let filter = EnvFilter::try_new(&level)
        .with_context(|| format!("{LOG_LEVEL} {level:?}"))?;
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .try_init()
        .map_err(|err| anyhow!(err).context("setting up the log"))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::hsm::HsmSettings;
    use crate::login::ServiceAccount;

    #[tokio::test]
    async fn a_sealed_start_stops_at_an_hsm_ca_file_it_cannot_read() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing.pem");

        let error = start_sealed(SealedConfig {
            b4_url: "http://127.0.0.1:1".into(),
            trustee_name: "trustee1".into(),
            platform_url: "http://127.0.0.1:1/v1/graphql".into(),
            service_account: ServiceAccount {
                keycloak_url: "https://127.0.0.1:1".into(),
                realm: "tenant-fixture".into(),
                client_id: "sealed-trustee-client".into(),
                client_secret: "fixture-client-secret".into(),
                keycloak_ca_file: None,
            },
            hsm: HsmSettings {
                url: "https://hsm.example:8443".into(),
                ca_file: missing.clone(),
                client_certificate_file: missing.clone(),
                client_key_file: missing,
            },
            max_hold: Duration::from_secs(3600),
        })
        .await
        .unwrap_err();

        assert_eq!(
            format!("{error:#}"),
            "cannot read the HSM service's CA file"
        );
    }
}
