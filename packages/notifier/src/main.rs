// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use notifier::config::NotifierConfig;
use notifier::delivery::{http_client, Deliverer};
use notifier::keys::KeyRing;
use notifier::metrics::Metrics;
use notifier::plugin::NotifierPlugin;
use notifier::registry::Registry;
use notifier::store::Store;
use notifier::{consumer, metrics, reconcile, wasm};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Notify;
use uuid::Uuid;

#[derive(Parser)]
#[command(about = "Delivers notifications built by plugins from the voter events queue")]
struct Cli {
    /// The bindings of plugins to election events, as JSON.
    #[arg(long, env = "NOTIFIER_CONFIG")]
    config: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(clap::Args)]
struct Plugins {
    /// Directory of the plugins' `.wasm` components.
    #[arg(long, env = "NOTIFIER_PLUGINS_DIR")]
    plugins_dir: PathBuf,
    #[arg(long, env = "NOTIFIER_DATABASE_URL", hide_env_values = true)]
    database_url: String,
}

#[derive(Subcommand)]
enum Command {
    /// Consume the voter events queue and deliver notifications.
    Run {
        #[command(flatten)]
        plugins: Plugins,
        #[arg(long, env = "NOTIFIER_AMQP_URL", hide_env_values = true)]
        amqp_url: String,
        /// The voter events queue, `<slug>_voter_event_queue`.
        #[arg(long, env = "NOTIFIER_QUEUE")]
        queue: String,
        #[arg(long, env = "NOTIFIER_METRICS_ADDR", default_value = "0.0.0.0:9090")]
        metrics_addr: SocketAddr,
        /// Messages taken from the queue before the first is acknowledged.
        #[arg(long, env = "NOTIFIER_PREFETCH", default_value = "20")]
        prefetch: u16,
        /// Requests in flight at once.
        #[arg(long, env = "NOTIFIER_CONCURRENCY", default_value = "16")]
        concurrency: usize,
    },
    /// Print the public key of every configured signing key, as JSON.
    Keys,
    /// Write a plugin's reconciliation document for an election event.
    Reconcile {
        #[command(flatten)]
        plugins: Plugins,
        #[arg(long)]
        plugin: String,
        #[arg(long)]
        election_event_id: Uuid,
        #[arg(long)]
        output: PathBuf,
    },
}

fn load(config: &NotifierConfig, plugins: &Plugins) -> Result<(Arc<Registry>, Store)> {
    let engine = wasm::engine()?;
    let loaded = wasm::load_directory(&engine, &plugins.plugins_dir)?
        .into_iter()
        .map(|plugin| Arc::new(plugin) as Arc<dyn NotifierPlugin>)
        .collect();
    Ok((
        Arc::new(Registry::new(config, loaded)?),
        Store::connect(&plugins.database_url)?,
    ))
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().json().init();
    let cli = Cli::parse();
    let config = NotifierConfig::read(&cli.config)?;
    match cli.command {
        Command::Run {
            plugins,
            amqp_url,
            queue,
            metrics_addr,
            prefetch,
            concurrency,
        } => {
            let (registry, store) = load(&config, &plugins)?;
            let metrics = Arc::new(Metrics::default());
            let wake = Arc::new(Notify::new());
            let deliverer = Deliverer {
                store: store.clone(),
                registry: registry.clone(),
                metrics: metrics.clone(),
                http: http_client()?,
                batch: i64::try_from(concurrency).unwrap_or(i64::MAX),
                concurrency,
            };
            // Any of the three ending stops the process, for its supervisor
            // to start it again; what was in progress is retried.
            tokio::select! {
                result = consumer::run(&amqp_url, &queue, prefetch, registry, store.clone(),
                    metrics.clone(), wake.clone()) => result,
                result = deliverer.run(wake) => result,
                result = metrics::serve(metrics_addr, metrics, store) => result,
            }
        }
        Command::Keys => {
            let mut bindings = Vec::new();
            for binding in &config.bindings {
                bindings.push(serde_json::json!({
                    "plugin": binding.plugin,
                    "election_event_ids": binding.election_event_ids,
                    "keys": KeyRing::load(&binding.keys)?.public_keys(),
                }));
            }
            println!("{}", serde_json::to_string_pretty(&bindings)?);
            Ok(())
        }
        Command::Reconcile {
            plugins,
            plugin,
            election_event_id,
            output,
        } => {
            let (registry, store) = load(&config, &plugins)?;
            let document =
                reconcile::reconcile(&store, &registry, &plugin, &election_event_id).await?;
            std::fs::write(&output, document)
                .with_context(|| format!("Error writing {}", output.display()))
        }
    }
}
