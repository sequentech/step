// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Running CPU-bound work from async tasks without stalling the runtime.
//!
//! A tokio worker that runs synchronous code for a long time does more than
//! delay its own task. Timers and sockets are only driven by a worker that has
//! run out of tasks and parks on the I/O driver; the other idle workers sleep
//! until something wakes them. When the worker that last drove I/O picks up a
//! task that then computes for a minute, nothing drives I/O or timers in the
//! meantime: lock renewals, AMQP heartbeats and every other task waiting on the
//! network stop together, the broker drops the connection and the process
//! exits. Sections whose cost grows with the size of an election (the bulletin
//! board, the area contests) have to run on blocking threads instead.

use crate::services::celery_app::get_worker_threads;
use crate::services::rayon_pools::build_pool;
use anyhow::{anyhow, Result};
use rayon::ThreadPool;
use std::sync::OnceLock;
use tokio::runtime::{Handle, RuntimeFlavor};

const BOARD_VERIFICATION_THREAD_PREFIX: &str = "board-verification";

/// Threads that check bulletin board signatures. Separate from rayon's global
/// pool, so that a large board neither waits behind nor holds up the other
/// parallel work of the process.
static BOARD_VERIFICATION_POOL: OnceLock<std::result::Result<ThreadPool, String>> = OnceLock::new();

/// The thread pool bulletin board signatures are checked on.
pub fn board_verification_pool() -> Result<&'static ThreadPool> {
    BOARD_VERIFICATION_POOL
        .get_or_init(|| {
            build_pool(BOARD_VERIFICATION_THREAD_PREFIX, get_worker_threads())
                .map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(|error| anyhow!("Failed to build the board verification thread pool: {error}"))
}

/// Runs `work` on tokio's blocking thread pool and waits for it without
/// holding an async worker. `work` owns its data; hand back whatever the
/// caller still needs as part of the result. Logs keep the caller's span.
pub async fn spawn_cpu_bound<F, R>(work: F) -> Result<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let span = tracing::Span::current();
    tokio::task::spawn_blocking(move || span.in_scope(work))
        .await
        .map_err(|error| anyhow!("CPU-bound section did not complete: {error}"))
}

/// Runs `work` in place, for sections that borrow from the calling task and so
/// can't move to another thread. On a multi-thread runtime the current worker
/// hands its queued tasks and the I/O driver to another thread first
/// (`block_in_place`); elsewhere (a current-thread runtime, as in most tests,
/// or no runtime) it just runs `work`.
pub fn run_in_place_cpu_bound<F, R>(work: F) -> R
where
    F: FnOnce() -> R,
{
    match Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(work)
        }
        _ => work(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    const WORK: Duration = Duration::from_millis(1500);
    const TICK: Duration = Duration::from_millis(50);

    /// How a test runs the synchronous section.
    #[derive(Clone, Copy)]
    enum Placement {
        SpawnCpuBound,
        InPlace,
    }

    /// Ticks a timer while a task, resumed by the timer driver the way a
    /// task is resumed by a database reply, runs a synchronous section.
    /// Returns how many ticks happened during the section.
    async fn ticks_during_section(placement: Placement) -> usize {
        let ticks = Arc::new(AtomicUsize::new(0));
        let ticker_ticks = ticks.clone();
        let ticker = tokio::spawn(async move {
            let mut interval = tokio::time::interval(TICK);
            loop {
                interval.tick().await;
                ticker_ticks.fetch_add(1, Ordering::SeqCst);
            }
        });
        tokio::time::sleep(4 * TICK).await;

        let section_ticks = ticks.clone();
        let section = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            let before = section_ticks.load(Ordering::SeqCst);
            let work = || std::thread::sleep(WORK);
            match placement {
                Placement::SpawnCpuBound => spawn_cpu_bound(work).await.unwrap(),
                Placement::InPlace => run_in_place_cpu_bound(work),
            }
            section_ticks.load(Ordering::SeqCst) - before
        });
        let during = section.await.unwrap();
        ticker.abort();
        during
    }

    /// A timer that ticks every 50 ms through a 1.5 s section should tick
    /// about 30 times; allow for a loaded test machine. Run inline, the same
    /// section stops the timer completely (0 ticks with four workers on tokio
    /// 1.48), because no idle worker drives timers while it runs.
    const MIN_TICKS: usize = 10;

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn spawn_cpu_bound_keeps_the_runtime_responsive() {
        let during = ticks_during_section(Placement::SpawnCpuBound).await;
        assert!(
            during >= MIN_TICKS,
            "only {during} ticks during the section"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn run_in_place_cpu_bound_keeps_the_runtime_responsive() {
        let during = ticks_during_section(Placement::InPlace).await;
        assert!(
            during >= MIN_TICKS,
            "only {during} ticks during the section"
        );
    }

    #[tokio::test]
    async fn run_in_place_cpu_bound_runs_inline_on_a_current_thread_runtime() {
        assert_eq!(run_in_place_cpu_bound(|| 7), 7);
    }

    #[test]
    fn run_in_place_cpu_bound_runs_without_a_runtime() {
        assert_eq!(run_in_place_cpu_bound(|| 7), 7);
    }

    #[test]
    fn board_verification_pool_is_not_the_global_pool() {
        let in_pool = board_verification_pool()
            .unwrap()
            .install(|| std::thread::current().name().map(str::to_string));
        assert!(in_pool.unwrap().starts_with("board-verification-"));
    }
}
