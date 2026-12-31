// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Dedicated rayon pools for long-running parallel work.
//!
//! Rayon's global pool is shared by every caller in the process, including
//! short, latency-sensitive work such as strand's parallel serialization of
//! the ballots posted to the bulletin board. A caller outside rayon that
//! hands work to the global pool blocks until a pool thread is free. If the
//! pool's threads are all busy with long jobs (each rendering a PDF with a
//! browser, or running a whole tally pipe), that caller waits for as long as
//! those jobs last, and a stream of such jobs can starve it for good.
//!
//! Long-running work therefore runs on one of the bounded pools below and
//! leaves the global pool to short CPU-bound work. Each pool's size comes from
//! its environment variable, or the number of CPUs when unset or invalid.
use anyhow::{anyhow, Result};
use rayon::{ThreadPool, ThreadPoolBuilder};
use std::sync::OnceLock;
use tracing::{info, warn};

/// Stack of the worker's threads, and of those of the pools below. A pool
/// thread runs a whole tally pipe, and takes other jobs on top of it while it
/// waits, so it gets the worker's stack instead of the default of 2 MiB.
pub const WORKER_STACK_BYTES: usize = 8 * 1024 * 1024;

/// Thread name prefix of the pool that renders documents (HTML to PDF).
pub const PDF_RENDER_THREAD_PREFIX: &str = "windmill-pdf-render";
/// Environment variable with the number of PDF rendering threads.
pub const PDF_RENDER_THREADS_ENV: &str = "WINDMILL_PDF_RENDER_THREADS";

/// Thread name prefix of the pool that runs the tally pipes (velvet).
pub const TALLY_PIPE_THREAD_PREFIX: &str = "windmill-tally-pipe";
/// Environment variable with the number of tally pipe threads.
pub const TALLY_PIPE_THREADS_ENV: &str = "WINDMILL_TALLY_PIPE_THREADS";

static PDF_RENDER_POOL: OnceLock<std::result::Result<ThreadPool, String>> = OnceLock::new();
static TALLY_PIPE_POOL: OnceLock<std::result::Result<ThreadPool, String>> = OnceLock::new();

/// Pool for rendering documents to PDF. Each job may run a browser for a
/// long time, so it never shares threads with the global pool.
pub fn pdf_render_pool() -> Result<&'static ThreadPool> {
    get_or_build(
        &PDF_RENDER_POOL,
        PDF_RENDER_THREAD_PREFIX,
        PDF_RENDER_THREADS_ENV,
    )
}

/// Pool for running the tally pipes, whose parallel loops decode, count and
/// write reports (and may render PDFs) for every area and contest.
pub fn tally_pipe_pool() -> Result<&'static ThreadPool> {
    get_or_build(
        &TALLY_PIPE_POOL,
        TALLY_PIPE_THREAD_PREFIX,
        TALLY_PIPE_THREADS_ENV,
    )
}

fn get_or_build(
    cell: &'static OnceLock<std::result::Result<ThreadPool, String>>,
    prefix: &'static str,
    env_var: &str,
) -> Result<&'static ThreadPool> {
    cell.get_or_init(|| {
        let threads = num_threads_from_env(env_var);
        info!("Building rayon pool {prefix} with {threads} threads");
        build_pool(prefix, threads).map_err(|err| err.to_string())
    })
    .as_ref()
    .map_err(|err| anyhow!("Failed to build rayon pool {prefix}: {err}"))
}

/// Builds a bounded rayon pool whose threads are named `<prefix>-<index>`.
pub fn build_pool(prefix: &'static str, threads: usize) -> Result<ThreadPool> {
    ThreadPoolBuilder::new()
        .num_threads(threads.max(1))
        .stack_size(WORKER_STACK_BYTES)
        .thread_name(move |index| format!("{prefix}-{index}"))
        .build()
        .map_err(|err| anyhow!("{err}"))
}

/// Reads a positive thread count from `env_var`, defaulting to the number of
/// CPUs.
fn num_threads_from_env(env_var: &str) -> usize {
    let default = std::thread::available_parallelism()
        .map(|threads| threads.get())
        .unwrap_or(1);
    match std::env::var(env_var) {
        Ok(value) if value.trim().is_empty() => default,
        Ok(value) => match value.trim().parse::<usize>() {
            Ok(threads) if threads > 0 => threads,
            _ => {
                warn!("Ignoring invalid {env_var}={value:?}; using {default} threads");
                default
            }
        },
        Err(_) => default,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::sync::{Arc, Barrier, Condvar, Mutex, MutexGuard};
    use std::time::Duration;

    pub(crate) const TIMEOUT: Duration = Duration::from_secs(20);

    /// Keeps every thread of the global rayon pool busy until dropped, the
    /// way long PDF renders did when they ran there.
    pub(crate) struct GlobalPoolBlocker {
        released: Arc<(Mutex<bool>, Condvar)>,
        _one_at_a_time: MutexGuard<'static, ()>,
    }

    /// Each blocker occupies the whole global pool, so tests take turns.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    impl GlobalPoolBlocker {
        pub(crate) fn occupy() -> Self {
            let one_at_a_time = ONE_AT_A_TIME.lock().unwrap_or_else(|err| err.into_inner());
            let threads = rayon::current_num_threads();
            let started = Arc::new(Barrier::new(threads + 1));
            let released = Arc::new((Mutex::new(false), Condvar::new()));
            for _ in 0..threads {
                let started = Arc::clone(&started);
                let released = Arc::clone(&released);
                rayon::spawn(move || {
                    started.wait();
                    let (lock, condvar) = &*released;
                    let mut done = lock.lock().unwrap();
                    while !*done {
                        done = condvar.wait(done).unwrap();
                    }
                });
            }
            // Returns once every pool thread runs one of the jobs above.
            started.wait();
            GlobalPoolBlocker {
                released,
                _one_at_a_time: one_at_a_time,
            }
        }
    }

    impl Drop for GlobalPoolBlocker {
        fn drop(&mut self) {
            let (lock, condvar) = &*self.released;
            *lock.lock().unwrap() = true;
            condvar.notify_all();
        }
    }

    /// Runs `f` on a new, non-rayon thread (like a tokio blocking thread)
    /// and waits at most `TIMEOUT` for it.
    pub(crate) fn run_with_timeout<T: Send + 'static>(
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(f());
        });
        receiver.recv_timeout(TIMEOUT).ok()
    }

    #[test]
    fn pools_name_their_threads() {
        let pool = build_pool("test-pool", 2).unwrap();
        let name = pool.install(|| std::thread::current().name().map(str::to_string));
        assert!(name.unwrap().starts_with("test-pool-"));
        assert_eq!(pool.current_num_threads(), 2);
    }

    /// Overflowing the stack would abort the test program.
    #[test]
    fn a_job_can_use_the_stack_of_a_worker_thread() {
        const USED_BYTES: usize = WORKER_STACK_BYTES / 2;
        let pool = build_pool("test-pool-stack", 1).unwrap();
        let used = pool.install(|| {
            let used = [1u8; USED_BYTES];
            std::hint::black_box(&used).len()
        });
        assert_eq!(used, USED_BYTES);
    }

    #[test]
    fn zero_threads_builds_one() {
        let pool = build_pool("test-pool-min", 0).unwrap();
        assert_eq!(pool.current_num_threads(), 1);
    }

    #[test]
    fn invalid_env_values_use_the_default() {
        let default = std::thread::available_parallelism()
            .map(|threads| threads.get())
            .unwrap_or(1);
        assert_eq!(
            num_threads_from_env("WINDMILL_TEST_UNSET_POOL_THREADS"),
            default
        );
    }

    /// The board posting path: a ballots batch serialized from a non-rayon
    /// thread completes while the global pool is fully busy.
    #[test]
    fn ballots_serialize_while_global_pool_is_busy() {
        use b3::messages::artifact::Ballots;
        use strand::backend::ristretto::RistrettoCtx;
        use strand::context::Ctx;
        use strand::elgamal::PrivateKey;
        use strand::serialization::StrandSerialize;

        let ctx = RistrettoCtx;
        let pk = PrivateKey::gen(&ctx).get_pk();
        let mut rng = ctx.get_rng();
        let ciphertexts: Vec<_> = (0..2)
            .map(|_| {
                let plaintext = ctx.rnd_plaintext(&mut rng);
                pk.encrypt(&ctx.encode(&plaintext).unwrap())
            })
            .collect();

        let blocker = GlobalPoolBlocker::occupy();
        let bytes =
            run_with_timeout(move || Ballots::<RistrettoCtx>::new(ciphertexts).strand_serialize());
        drop(blocker);

        let bytes =
            bytes.expect("serializing a 2-ballot batch blocked on the busy global rayon pool");
        assert!(bytes.is_ok());
    }
}
