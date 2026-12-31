// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Running a long list of async tasks a few at a time.

use futures::StreamExt;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};

/// Runs `tasks`, at most `limit` at once, starting the next as soon as any of
/// them finishes, whatever its position. Returns their results in the order of
/// `tasks`. After an error no more tasks are started, the ones running are
/// awaited, and the first error in the order of `tasks` is returned. A task is
/// only taken from `tasks` when it can start.
pub async fn run_in_order_bounded<T, E, F, I>(tasks: I, limit: usize) -> Result<Vec<T>, E>
where
    I: IntoIterator<Item = F>,
    F: Future<Output = Result<T, E>>,
{
    let mut tasks = tasks.into_iter().enumerate();
    let failed = AtomicBool::new(false);
    // `take_while` would take, and so start, one more task before it stops.
    let until_failure = std::iter::from_fn(|| {
        if failed.load(Ordering::Relaxed) {
            return None;
        }
        tasks.next()
    });
    let mut results: Vec<(usize, Result<T, E>)> = futures::stream::iter(until_failure)
        .map(|(index, task)| async move { (index, task.await) })
        .buffer_unordered(limit.max(1))
        .inspect(|(_, result)| {
            if result.is_err() {
                failed.store(true, Ordering::Relaxed);
            }
        })
        .collect()
        .await;
    results.sort_unstable_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
mod tests {
    use super::run_in_order_bounded;
    use std::cell::Cell;
    use std::time::Duration;
    use tokio::time::Instant;

    struct Run {
        result: Result<Vec<usize>, String>,
        elapsed: Duration,
        started: usize,
        most_running: usize,
        still_running: usize,
    }

    /// Runs one task per entry of `millis`, each taking that long. The tasks in
    /// `failing` then return an error. The tests pause the clock, so the order
    /// in which tasks finish is always the same.
    async fn run(millis: &[u64], limit: usize, failing: &[usize]) -> Run {
        let started = Cell::new(0);
        let running = Cell::new(0);
        let most_running = Cell::new(0);
        let tasks = millis.iter().enumerate().map(|(index, millis)| {
            started.set(started.get() + 1);
            let (running, most_running) = (&running, &most_running);
            async move {
                running.set(running.get() + 1);
                most_running.set(most_running.get().max(running.get()));
                tokio::time::sleep(Duration::from_millis(*millis)).await;
                running.set(running.get() - 1);
                if failing.contains(&index) {
                    return Err(format!("task {index} failed"));
                }
                Ok(index)
            }
        });
        let clock = Instant::now();
        let result = run_in_order_bounded(tasks, limit).await;
        Run {
            result,
            elapsed: clock.elapsed(),
            started: started.get(),
            most_running: most_running.get(),
            still_running: running.get(),
        }
    }

    fn uneven_millis(count: u64) -> Vec<u64> {
        (0..count).map(|index| 1 + (count - index) % 4).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn results_keep_the_input_order() {
        let run = run(&uneven_millis(50), 4, &[]).await;
        assert_eq!(run.result, Ok((0..50).collect()));
    }

    #[tokio::test(start_paused = true)]
    async fn no_more_than_the_limit_run_at_once() {
        let run = run(&uneven_millis(50), 3, &[]).await;
        assert!(run.result.is_ok());
        assert_eq!(run.most_running, 3);
    }

    /// The short tasks run one after another beside the long one, instead of
    /// waiting for it.
    #[tokio::test(start_paused = true)]
    async fn a_long_task_does_not_hold_back_the_next_ones() {
        let run = run(&[1_000, 100, 100, 100, 100], 2, &[]).await;
        assert_eq!(run.result, Ok(vec![0, 1, 2, 3, 4]));
        assert!(
            run.elapsed < Duration::from_millis(1_050),
            "{:?}",
            run.elapsed
        );
    }

    #[tokio::test(start_paused = true)]
    async fn no_task_starts_after_an_error() {
        let run = run(&[100, 10, 100, 100, 1, 1, 1, 1], 4, &[1]).await;
        assert_eq!(run.result, Err("task 1 failed".to_string()));
        assert_eq!(run.started, 4);
    }

    /// Task 2 fails first, but the error is the one of task 0, and no task is
    /// left running.
    #[tokio::test(start_paused = true)]
    async fn the_error_is_the_first_in_input_order() {
        let run = run(&[50, 100, 10, 200, 1], 4, &[0, 2]).await;
        assert_eq!(run.result, Err("task 0 failed".to_string()));
        assert_eq!(run.still_running, 0);
    }

    #[tokio::test]
    async fn no_tasks_give_no_results() {
        let run = run(&[], 4, &[]).await;
        assert_eq!(run.result, Ok(vec![]));
        assert_eq!(run.started, 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_zero_limit_runs_one_at_a_time() {
        let run = run(&uneven_millis(5), 0, &[]).await;
        assert_eq!(run.result, Ok((0..5).collect()));
        assert_eq!(run.most_running, 1);
    }
}
