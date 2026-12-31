// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The Windmill worker's start-up, for its binary and for builds that add
//! their own installation (such as an external electoral log signer) before
//! calling [`main`].
#![allow(non_upper_case_globals)]

use crate::services::audit_log_writer::{record_log_writer, LogWriterEvent};
use crate::services::celery_app::{self as celery_cfg, Queue};
use crate::services::database::get_hasura_pool;
use crate::services::monitoring::cadence;
use crate::services::probe::{setup_probe, AppName};
use crate::services::rayon_pools::WORKER_STACK_BYTES;
use crate::services::task_queues::set_up_task_queue_database;
use crate::services::tasks_semaphore::init_semaphore;
use anyhow::Context;
use anyhow::{anyhow, Result};
use celery::Celery;
use clap::Parser;
use dotenv::dotenv;
use sequent_core::util::init_log::init_log;
use std::collections::HashMap;
use std::str::FromStr;
use tokio::runtime::Builder;
use tracing::{event, Level};

/// How often, and how many times, the start of the log writer is tried.
const LOG_WRITER_START_RETRY: std::time::Duration = std::time::Duration::from_secs(15);
const LOG_WRITER_START_ATTEMPTS: usize = 40;

#[derive(Debug, Parser, Clone)]
#[command(name = "windmill", about = "Windmill task queue prosumer.")]
enum CeleryOpt {
    Consume {
        #[arg(short, long, num_args(1..), default_values_t = vec![Queue::Beat.queue_name().to_string()])]
        queues: Vec<String>,
        #[arg(short, long, default_value = "100")]
        prefetch_count: u16,
        #[arg(short, long, default_value_t = true)]
        acks_late: bool,
        #[arg(short, long, default_value = "4")]
        task_max_retries: u32,
        #[arg(short, long, default_value = "5")]
        broker_connection_max_retries: u32,
        #[arg(short = 'H', long, default_value = "10")]
        heartbeat: u16,
        #[arg(short, long)]
        worker_threads: Option<usize>,
    },
    Produce,
    /// Install PGMQ and create the queues in the task-queue database, as its owner.
    SetupQueueDatabase,
    /// Operator: give up an electoral-log entry that can't be signed and holds
    /// its log (an outbox entry not yet relayed, or a waiting entry). The entry
    /// is lost for the log; who and why are recorded.
    CancelElectoralLogEntry {
        #[arg(long)]
        delivery_id: String,
        #[arg(long)]
        by: String,
        #[arg(long)]
        reason: String,
    },
    /// Operator: put a dead-lettered electoral-log outbox entry (one the relay
    /// could never move as it was) back in its log, once its cause is fixed;
    /// who and why are recorded. It is stored after the entries relayed
    /// meanwhile.
    ReplayElectoralLogOutboxEntry {
        #[arg(long)]
        delivery_id: String,
        #[arg(long)]
        by: String,
        #[arg(long)]
        reason: String,
    },
}

/// Resolve the queues to consume. A queue may also be given with the `ENV_SLUG_` prefix that
/// queue names had when environments shared a broker.
fn normalize_consumed_queues(slug: &str, inputs: &[String]) -> Result<Vec<String>> {
    let legacy_prefix = format!("{slug}_");
    inputs
        .iter()
        .map(|input| {
            Queue::from_str(input)
                .or_else(|_| {
                    input
                        .strip_prefix(&legacy_prefix)
                        .ok_or(strum::ParseError::VariantNotFound)
                        .and_then(Queue::from_str)
                })
                .map(|queue| queue.queue_name().to_string())
                .map_err(|_| anyhow!("Unknown queue {input}"))
        })
        .collect()
}

fn find_duplicates(input: Vec<&str>) -> Vec<&str> {
    let mut occurrences = HashMap::new();
    let mut duplicates = Vec::new();
    for &item in &input {
        let count = occurrences.entry(item).or_insert(0);
        *count += 1;
    }
    for (&item, &count) in &occurrences {
        if count > 1 {
            duplicates.push(item);
        }
    }
    duplicates
}

/// Queues the log writer's start or stop in every tenant's log. A failure is
/// logged: the worker starts and stops whether or not it can be recorded.
/// Returns whether it was recorded.
async fn record_log_writer_event(event: LogWriterEvent) -> bool {
    let recorded = async {
        let mut client = get_hasura_pool().await.get().await?;
        record_log_writer(&mut client, event).await
    }
    .await;
    match recorded {
        Ok(tenants) => {
            event!(
                Level::INFO,
                "Log writer {event:?} recorded for {tenants} tenants"
            );
            true
        }
        Err(error) => {
            event!(Level::WARN, "Log writer {event:?} not recorded: {error:#}");
            false
        }
    }
}

/// Records the writer's start in the background, trying again while the
/// database is not ready, as when the worker starts before the migrations ran.
fn record_log_writer_start() {
    tokio::spawn(async {
        for _ in 0..LOG_WRITER_START_ATTEMPTS {
            if record_log_writer_event(LogWriterEvent::Started).await {
                return;
            }
            tokio::time::sleep(LOG_WRITER_START_RETRY).await;
        }
    });
}

fn read_worker_threads(opt: &CeleryOpt) -> usize {
    match opt.clone() {
        CeleryOpt::Consume { worker_threads, .. } => worker_threads,
        CeleryOpt::Produce
        | CeleryOpt::SetupQueueDatabase
        | CeleryOpt::CancelElectoralLogEntry { .. }
        | CeleryOpt::ReplayElectoralLogOutboxEntry { .. } => None,
    }
    .unwrap_or(num_cpus::get())
}

/// Runs the worker: parses the command line and starts its runtime.
pub fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::var_os("OPERATIONAL_SIGNING_DEMO_WORKER").is_none() {
        dotenv().ok();
    }

    let opt = CeleryOpt::parse();

    let worker_threads = read_worker_threads(&opt);
    celery_cfg::set_worker_threads(worker_threads);

    // 1) Build a custom runtime
    let rt = Builder::new_multi_thread()
        .enable_all()
        .worker_threads(worker_threads)
        .thread_stack_size(WORKER_STACK_BYTES)
        .build()?;

    // 2) Run your async code on it
    rt.block_on(async_main(opt))?;

    Ok(())
}

async fn async_main(opt: CeleryOpt) -> Result<()> {
    init_log(true);
    if matches!(&opt, CeleryOpt::Consume { .. }) {
        crate::services::messaging::dispatch::Dispatcher::global().await?;
    }
    let demo = std::env::var_os("OPERATIONAL_SIGNING_DEMO_WORKER").is_some();
    if demo {
        #[cfg(not(feature = "operational-signing-demo-fixture"))]
        return Err(anyhow!(
            "this binary does not support the isolated signing worker"
        ));
        #[cfg(feature = "operational-signing-demo-fixture")]
        demo_worker::configuration(&opt)?;
    }
    if let CeleryOpt::SetupQueueDatabase = opt {
        let installation = set_up_task_queue_database().await?;
        event!(
            Level::INFO,
            "Task-queue database set up with {} queues (PGMQ: {:?})",
            Queue::all_names().len(),
            installation
        );
        return Ok(());
    }
    if let CeleryOpt::CancelElectoralLogEntry {
        delivery_id,
        by,
        reason,
    } = &opt
    {
        let cancelled = crate::services::electoral_log_outbox::cancel_electoral_log_entry(
            delivery_id,
            by,
            reason,
        )
        .await?;
        event!(
            Level::INFO,
            "Electoral-log entry {delivery_id}: {}",
            if cancelled {
                "cancelled"
            } else {
                "nothing to cancel"
            }
        );
        return Ok(());
    }
    if let CeleryOpt::ReplayElectoralLogOutboxEntry {
        delivery_id,
        by,
        reason,
    } = &opt
    {
        let replayed = crate::services::electoral_log_outbox::replay_electoral_log_outbox_entry(
            delivery_id,
            by,
            reason,
        )
        .await?;
        event!(
            Level::INFO,
            "Electoral-log outbox entry {delivery_id}: {}",
            if replayed {
                "replayed"
            } else {
                "not dead-lettered: nothing to replay"
            }
        );
        return Ok(());
    }
    if matches!(&opt, CeleryOpt::Consume { .. }) {
        let client = get_hasura_pool().await.get().await?;
        let database: String = client
            .query_one("SELECT current_database()", &[])
            .await?
            .try_get(0)?;
        if (database == "operational_demo_14990") != demo {
            return Err(anyhow!(
                "the isolated signing database requires its dedicated worker launcher"
            ));
        }
        #[cfg(feature = "operational-signing-demo-fixture")]
        let client = if demo {
            demo_worker::ready(client).await?
        } else {
            client
        };
        crate::services::signing::operational_policy::assert_startup_policy(&client)
            .await
            .context("Verify the shared operational signing policy before consuming tasks")?;
    }
    setup_probe(AppName::WINDMILL).await;

    let cpus = celery_cfg::get_worker_threads();
    init_semaphore(cpus).with_context(|| "failed to init semaphore")?;
    let slug = std::env::var("ENV_SLUG").with_context(|| "missing env var ENV_SLUG")?;

    match opt.clone() {
        CeleryOpt::Consume {
            queues: queues_input,
            prefetch_count,
            acks_late,
            task_max_retries,
            broker_connection_max_retries,
            heartbeat,
            ..
        } => {
            celery_cfg::set_config(celery_cfg::CeleryConfig {
                prefetch_count,
                acks_late,
                task_max_retries,
                broker_connection_max_retries,
                heartbeat_secs: heartbeat,
            });

            // Before anything is consumed: the task-queue database must have this
            // worker's schema (else every electoral-log batch would fail, then be
            // dead-lettered): the worker does not start, visibly.
            crate::services::electoral_log_deferral::ensure_waiting_table_schema().await?;
            let celery_app = celery_cfg::get_celery_app().await;
            celery_app.display_pretty().await;
            let queues = normalize_consumed_queues(&slug, &queues_input)?;

            for (queue, purpose) in [
                (
                    Queue::ElectoralLogEvent,
                    "is read only by the electoral-log dispatcher",
                ),
                (
                    Queue::ElectoralLogDeadLetter,
                    "holds electoral-log events for inspection and replay",
                ),
            ] {
                let name = queue.queue_name();
                if queues.iter().any(|consumed| consumed == name) {
                    return Err(anyhow!(
                        "{name} {purpose}; a worker consuming it would discard its events"
                    ));
                }
            }
            let copies =
                crate::services::electoral_log_checkpoint_copies::CheckpointCopyConfig::from_env()?;
            event!(
                Level::INFO,
                "Electoral-log checkpoint copies: {}, bucket {}, {} lock for {} days",
                copies.policy,
                copies.bucket,
                copies.lock_mode,
                copies.retention_days
            );
            if queues
                .iter()
                .any(|consumed| consumed == Queue::Beat.queue_name())
            {
                let retention = crate::tasks::purge_queue_archives::retention()?;
                event!(
                    Level::INFO,
                    "Task-queue archives are kept for {} hours",
                    retention.as_secs() / 3600
                );
            }
            if queues
                .iter()
                .any(|consumed| consumed == Queue::ElectoralLogBeat.queue_name())
            {
                let limits = crate::tasks::electoral_log::BatchLimits::from_env()?;
                event!(
                    Level::INFO,
                    "Electoral-log dispatcher batch limits: {} events, {} bytes",
                    limits.max_events,
                    limits.max_bytes
                );
            }

            let vec_str: Vec<&str> = queues.iter().map(AsRef::as_ref).collect();
            let duplicates = find_duplicates(vec_str.clone());
            if !duplicates.is_empty() {
                return Err(anyhow!("Found duplicate queues: {:?}", duplicates));
            }
            celery_cfg::set_queues(queues.clone());
            // Read now rather than at the first pass, so the cadence and any
            // value it had to replace are logged when the worker starts.
            cadence::configured();
            // The worker of this queue posts the audit log outbox: its start
            // and its stop are entries of every tenant's log.
            let writes_logs = queues
                .iter()
                .any(|consumed| consumed == Queue::ElectoralLogBeat.queue_name());
            if writes_logs {
                record_log_writer_start();
            }
            celery_cfg::set_is_app_active(true);
            celery_app.consume_from(&vec_str[..]).await?;
            celery_cfg::set_is_app_active(false);
            if writes_logs {
                record_log_writer_event(LogWriterEvent::Stopped).await;
            }
            celery_app.close().await?;
        }
        CeleryOpt::Produce => {
            let celery_app = celery_cfg::get_celery_app().await;
            event!(Level::INFO, "No new tasks to produce");
            celery_app.close().await?;
        }
        CeleryOpt::SetupQueueDatabase
        | CeleryOpt::CancelElectoralLogEntry { .. }
        | CeleryOpt::ReplayElectoralLogOutboxEntry { .. } => {}
    };
    Ok(())
}

#[cfg(feature = "operational-signing-demo-fixture")]
#[path = "operational_demo_worker.rs"]
mod demo_worker;

#[cfg(feature = "operational-signing-demo-fixture")]
pub async fn check_isolated_signing_producer() -> anyhow::Result<()> {
    demo_worker::producer_ready().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consumed_queues_accept_plain_and_legacy_prefixed_names() {
        let inputs = ["short_queue", "dev_beat", "dev_tally_queue"].map(String::from);
        assert_eq!(
            normalize_consumed_queues("dev", &inputs).unwrap(),
            ["short_queue", "beat", "tally_queue"]
        );
        for unknown in ["prod_short_queue", "dev_", "unknown_queue", ""] {
            assert!(
                normalize_consumed_queues("dev", &[unknown.to_string()]).is_err(),
                "{unknown}"
            );
        }
    }
}
