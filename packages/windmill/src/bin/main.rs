#![allow(non_upper_case_globals)]
#![recursion_limit = "256"]
// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::Context;
use anyhow::{anyhow, Result};
use celery::Celery;
use clap::Parser;
use dotenv::dotenv;
use sequent_core::util::init_log::init_log;
use std::collections::HashMap;
use std::sync::LazyLock;
use tokio::runtime::Builder;
use tracing::{event, Level};
use windmill::services::celery_app::{self as celery_cfg, Queue};
use windmill::services::electoral_log_outbox::{DeliverySettings, RelaySettings};
use windmill::services::electoral_log_queue::DispatcherSettings;
use windmill::services::probe::{setup_probe, AppName};
use windmill::services::rayon_pools::WORKER_STACK_BYTES;
use windmill::services::tasks_semaphore::init_semaphore;

// jemalloc returns freed memory to the operating system once its decay time
// (10 s by default) has passed and the worker allocates or frees memory again.
// With glibc malloc the worker's resident memory only grew after each large task
// (tally, imports): the memory had been freed, but it stayed in the many
// per-thread arenas created by the tokio and rayon threads. The defaults are kept
// on purpose; jemalloc can still be tuned at run time with `_RJEM_MALLOC_CONF`
// (the crate builds jemalloc with the `_rjem_` prefix). `background_thread:true`
// also returns the memory of an idle worker on time.
#[cfg(all(feature = "jemalloc", target_os = "linux", target_env = "gnu"))]
#[global_allocator]
static GLOBAL_ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

/// Name of the global allocator compiled into this binary, logged at start.
const ALLOCATOR_NAME: &str = if cfg!(all(
    feature = "jemalloc",
    target_os = "linux",
    target_env = "gnu"
)) {
    "jemalloc"
} else {
    "system"
};

fn get_queue_name(queue: Queue) -> String {
    let slug = std::env::var("ENV_SLUG")
        .with_context(|| "missing env var ENV_SLUG")
        .unwrap();
    queue.queue_name(&slug)
}

static BEAT_QUEUE_NAME: LazyLock<String> = LazyLock::new(|| get_queue_name(Queue::Beat));

#[derive(Debug, Parser, Clone)]
#[command(name = "windmill", about = "Windmill task queue prosumer.")]
enum CeleryOpt {
    Consume {
        #[arg(short, long, num_args(1..), default_values_t = vec![BEAT_QUEUE_NAME.clone()])]
        queues: Vec<String>,
        #[arg(short, long, default_value = "100")]
        prefetch_count: u16,
        #[arg(short, long)]
        acks_late: bool,
        #[arg(short, long, default_value = "4")]
        task_max_retries: u32,
        #[arg(short, long, default_value = "5")]
        broker_connection_max_retries: u32,
        /// AMQP heartbeat in seconds (the broker may negotiate it down).
        #[arg(short = 'H', long, default_value_t = celery_cfg::DEFAULT_HEARTBEAT_SECS)]
        heartbeat: u16,
        #[arg(short, long)]
        worker_threads: Option<usize>,
    },
    Produce,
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

fn read_worker_threads(opt: &CeleryOpt) -> usize {
    match opt.clone() {
        CeleryOpt::Consume { worker_threads, .. } => worker_threads,
        CeleryOpt::Produce => None,
    }
    .unwrap_or(num_cpus::get())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    dotenv().ok();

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
    event!(Level::INFO, "Memory allocator: {ALLOCATOR_NAME}");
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
            RelaySettings::from_env().context("Invalid electoral log relay settings")?;
            DeliverySettings::from_env().context("Invalid electoral log delivery settings")?;
            celery_cfg::set_config(celery_cfg::CeleryConfig {
                prefetch_count,
                acks_late,
                task_max_retries,
                broker_connection_max_retries,
                heartbeat_secs: heartbeat,
            });

            let celery_app = celery_cfg::get_celery_app().await;
            celery_app.display_pretty().await;
            DispatcherSettings::from_env().context("Invalid electoral log dispatcher settings")?;
            let queues: Vec<String> = queues_input
                .iter()
                .map(|queue_name| {
                    if queue_name.starts_with(&slug) {
                        queue_name.clone()
                    } else {
                        format!("{}_{}", slug, queue_name)
                    }
                })
                .collect();

            let vec_str: Vec<&str> = queues.iter().map(AsRef::as_ref).collect();
            let duplicates = find_duplicates(vec_str.clone());
            if !duplicates.is_empty() {
                return Err(anyhow!("Found duplicate queues: {:?}", duplicates));
            }
            let queues = celery_cfg::durable_electoral_log_consumer_queues(queues, &slug);
            let vec_str: Vec<&str> = queues.iter().map(AsRef::as_ref).collect();
            celery_cfg::set_queues(queues.clone());
            celery_cfg::set_is_app_active(true);
            celery_app.consume_from(&vec_str[..]).await?;
            celery_cfg::set_is_app_active(false);
            celery_app.close().await?;
        }
        CeleryOpt::Produce => {
            let celery_app = celery_cfg::get_celery_app().await;
            event!(Level::INFO, "No new tasks to produce");
            celery_app.close().await?;
        }
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocator_name_matches_the_compiled_allocator() {
        let expected = if cfg!(all(
            feature = "jemalloc",
            target_os = "linux",
            target_env = "gnu"
        )) {
            "jemalloc"
        } else {
            "system"
        };
        assert_eq!(ALLOCATOR_NAME, expected);
        // Allocate and free through the global allocator.
        let buffer = vec![7u8; 1 << 20];
        assert_eq!(buffer.iter().map(|b| *b as usize).sum::<usize>(), 7 << 20);
    }
}
