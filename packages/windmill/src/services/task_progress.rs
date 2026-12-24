// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Live progress for any long task.
//!
//! ```ignore
//! let progress = TaskProgressReporter::new(&task_execution);
//! progress.phase(
//!     ProgressMessage {
//!         key: "ballotPublication.uploading",
//!         text: "Uploading ballot files",
//!         unit: "files",
//!         log: "Uploading 154,000 ballot files".into(),
//!     },
//!     30..=100,
//!     Some(154_000),
//! );
//! // For each file, from any clone of the reporter:
//! progress.advance(1);
//! // Before writing the final status of the task:
//! progress.finish().await;
//! ```
//!
//! The work never waits for the database: a background job stores the latest
//! progress at most once a second, on its own connection, and only if it
//! changed. A write that fails is logged and left for the next one.

use crate::postgres::tasks_execution::update_task_progress;
use crate::services::database::get_hasura_pool;
use anyhow::{Context, Result};
use async_trait::async_trait;
use chrono::Utc;
use sequent_core::services::date::ISO8601;
use sequent_core::types::ceremonies::Log;
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::hasura::extra::{TaskProgress, TaskProgressMessage};
use std::ops::RangeInclusive;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{interval, timeout, MissedTickBehavior};
use tracing::{debug, warn};

const WRITE_INTERVAL: Duration = Duration::from_secs(1);
/// Longest that a write may take, including getting a connection.
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

/// What a phase of a task does.
#[derive(Debug, Clone)]
pub struct ProgressMessage {
    /// Translation key in the Admin Portal, under `tasksScreen.progress`.
    pub key: &'static str,
    /// The same text in English, for portals that don't know the key.
    pub text: &'static str,
    /// What is counted, a key under `tasksScreen.progress.units`.
    pub unit: &'static str,
    /// Line added to the logs of the task when the phase starts.
    pub log: String,
}

/// `count` with its digits grouped in thousands, as in "77,000".
fn format_count(count: u64) -> String {
    let digits = count.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// An amount of something as it is written in the logs of a task:
/// "1 voter", "77,000 voters".
pub fn format_amount(count: u64, singular: &str, plural: &str) -> String {
    let noun = if count == 1 { singular } else { plural };
    format!("{} {noun}", format_count(count))
}

/// Reports the progress of one task. Clones report for the same task.
#[derive(Clone, Default)]
pub struct TaskProgressReporter {
    /// `None` reports nothing.
    active: Option<Arc<Active>>,
}

struct Active {
    state: Arc<Mutex<State>>,
    /// Asks the background job for its last write. The job also makes it, and
    /// ends, when the last reporter is dropped and this closes.
    finish: mpsc::UnboundedSender<oneshot::Sender<()>>,
}

#[derive(Default)]
struct State {
    phase: Option<Phase>,
    /// Highest percentage reported so far: it never goes back. `None` until a
    /// phase with a known total starts.
    percentage: Option<u8>,
    /// Lines that are not known to be in the logs of the task yet.
    logs: Vec<Log>,
    /// Whether there is something to store.
    changed: bool,
    finished: bool,
}

struct Phase {
    message: ProgressMessage,
    percentages: RangeInclusive<u8>,
    done: u64,
    total: Option<u64>,
}

impl Phase {
    /// `None` if the total is unknown.
    fn percentage(&self) -> Option<u8> {
        let total = u128::from(self.total?);
        let start = u128::from(*self.percentages.start().min(&100));
        let end = u128::from(*self.percentages.end().min(&100));
        let done = u128::from(self.done).min(total);
        let advanced = match total {
            0 => end.saturating_sub(start),
            total => end.saturating_sub(start) * done / total,
        };
        u8::try_from(start + advanced).ok()
    }
}

impl State {
    fn update_percentage(&mut self) {
        if let Some(percentage) = self.phase.as_ref().and_then(Phase::percentage) {
            self.percentage = self.percentage.max(Some(percentage));
        }
    }

    fn log(&mut self, log_text: String) {
        self.logs.push(Log {
            created_date: ISO8601::to_string(&ISO8601::now()),
            log_text,
        });
        self.changed = true;
    }

    fn progress(&self) -> Option<TaskProgress> {
        let phase = self.phase.as_ref()?;
        let done = phase.done.min(phase.total.unwrap_or(phase.done));
        Some(TaskProgress {
            percentage: self.percentage,
            message: Some(TaskProgressMessage {
                key: phase.message.key.to_owned(),
                text: phase.message.text.to_owned(),
            }),
            unit: Some(phase.message.unit.to_owned()),
            // A phase that counts nothing has only its message.
            done: (phase.total.is_some() || done > 0).then_some(done),
            total: phase.total,
            updated_at: Some(Utc::now()),
        })
    }
}

/// A panic elsewhere must not stop the work because of its progress.
fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl TaskProgressReporter {
    /// Reports for a task that is running in this worker. Call it from the
    /// async runtime.
    pub fn new(task: &TasksExecution) -> Self {
        Self::with_writer(TaskRow {
            tenant_id: task.tenant_id.clone(),
            task_id: task.id.clone(),
        })
    }

    /// Reports nothing: for work that doesn't belong to a task.
    pub fn disabled() -> Self {
        Self::default()
    }

    /// An active reporter that stores nothing, and what it would store.
    #[cfg(test)]
    pub(crate) fn in_memory() -> (Self, impl Fn() -> (Option<TaskProgress>, Vec<String>)) {
        let state = Arc::new(Mutex::new(State::default()));
        let (finish, _) = mpsc::unbounded_channel();
        let reporter = Self {
            active: Some(Arc::new(Active {
                state: state.clone(),
                finish,
            })),
        };
        let current = move || {
            let state = lock(&state);
            let logs = state.logs.iter().map(|log| log.log_text.clone());
            (state.progress(), logs.collect())
        };
        (reporter, current)
    }

    fn with_writer(writer: impl ProgressWriter + 'static) -> Self {
        let state = Arc::new(Mutex::new(State::default()));
        let (finish, finish_requests) = mpsc::unbounded_channel();
        tokio::spawn(write_changes(writer, state.clone(), finish_requests));
        Self {
            active: Some(Arc::new(Active { state, finish })),
        }
    }

    fn update(&self, update: impl FnOnce(&mut State)) {
        if let Some(active) = &self.active {
            let mut state = lock(&active.state);
            if !state.finished {
                update(&mut state);
            }
        }
    }

    /// Start a phase, which takes the task from the first to the last of
    /// `percentages` as it advances to `total`. If the total is unknown, the
    /// percentage stays where it was, if there was one, and only the amount done
    /// advances.
    pub fn phase(
        &self,
        message: ProgressMessage,
        percentages: RangeInclusive<u8>,
        total: Option<u64>,
    ) {
        self.update(|state| {
            state.log(message.log.clone());
            state.phase = Some(Phase {
                message,
                percentages,
                done: 0,
                total,
            });
            state.update_percentage();
        });
    }

    /// Count `amount` more as done in this phase. It is cheap and never waits,
    /// so call it for each item.
    pub fn advance(&self, amount: u64) {
        self.update(|state| {
            if let Some(phase) = state.phase.as_mut().filter(|_| amount > 0) {
                phase.done = phase.done.saturating_add(amount);
                state.changed = true;
                state.update_percentage();
            }
        });
    }

    /// Add a line to the logs of the task, once its first phase started.
    pub fn log(&self, log_text: impl Into<String>) {
        self.update(|state| state.log(log_text.into()));
    }

    /// Store the last progress and stop reporting, in all clones. Call it
    /// before writing the final status of the task, whether it succeeded or
    /// not. It waits for a limited time, and never fails.
    pub async fn finish(&self) {
        let Some(active) = &self.active else {
            return;
        };
        lock(&active.state).finished = true;
        let (done, wait) = oneshot::channel();
        if active.finish.send(done).is_ok() {
            timeout(WRITE_TIMEOUT, wait).await.ok();
        }
    }
}

/// Where the progress is stored. Returns whether it was stored.
#[async_trait]
trait ProgressWriter: Send + Sync {
    async fn write(&self, progress: &TaskProgress, new_logs: &[Log]) -> Result<bool>;
}

struct TaskRow {
    tenant_id: String,
    task_id: String,
}

#[async_trait]
impl ProgressWriter for TaskRow {
    async fn write(&self, progress: &TaskProgress, new_logs: &[Log]) -> Result<bool> {
        // Only for this write: the task may need every other connection.
        let db_client = get_hasura_pool()
            .await
            .get()
            .await
            .context("Failed to get database client from pool")?;
        update_task_progress(
            &db_client,
            &self.tenant_id,
            &self.task_id,
            progress,
            new_logs,
        )
        .await
    }
}

async fn write_changes(
    writer: impl ProgressWriter,
    state: Arc<Mutex<State>>,
    mut finish_requests: mpsc::UnboundedReceiver<oneshot::Sender<()>>,
) {
    let mut ticks = interval(WRITE_INTERVAL);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            request = finish_requests.recv() => {
                write_change(&writer, &state).await;
                if let Some(done) = request {
                    done.send(()).ok();
                }
                return;
            }
            _ = ticks.tick() => write_change(&writer, &state).await,
        }
    }
}

/// Store what changed since the last successful write, if anything.
async fn write_change(writer: &impl ProgressWriter, state: &Mutex<State>) {
    let (progress, logs) = {
        let mut state = lock(state);
        if !state.changed {
            return;
        }
        let Some(progress) = state.progress() else {
            return;
        };
        state.changed = false;
        (progress, state.logs.clone())
    };
    let stored = match timeout(WRITE_TIMEOUT, writer.write(&progress, &logs)).await {
        Ok(Ok(stored)) => stored,
        Ok(Err(error)) => {
            warn!("Could not store the progress of a task: {error:#}");
            false
        }
        Err(_) => {
            warn!("Storing the progress of a task took too long");
            false
        }
    };
    let mut state = lock(state);
    if stored {
        state.logs.drain(..logs.len());
    } else {
        debug!("The progress of a task is stored later");
        state.changed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;
    use tokio::time::{advance, sleep, Instant};

    #[derive(Clone, Copy, Default, PartialEq)]
    enum Database {
        #[default]
        Stores,
        Skips,
        Fails,
        Hangs,
    }

    #[derive(Clone, Default)]
    struct FakeWriter {
        database: Arc<Mutex<Database>>,
        attempts: Arc<Mutex<Vec<Instant>>>,
        stored: Arc<Mutex<Vec<(TaskProgress, Vec<String>)>>>,
    }

    impl FakeWriter {
        fn set(&self, database: Database) {
            *self.database.lock().unwrap() = database;
        }

        fn attempts(&self) -> usize {
            self.attempts.lock().unwrap().len()
        }

        fn percentages(&self) -> Vec<Option<u8>> {
            let stored = self.stored.lock().unwrap();
            stored.iter().map(|(p, _)| p.percentage).collect()
        }

        fn logs(&self) -> Vec<String> {
            let stored = self.stored.lock().unwrap();
            stored.iter().flat_map(|(_, logs)| logs.clone()).collect()
        }

        fn last(&self) -> TaskProgress {
            self.stored.lock().unwrap().last().unwrap().0.clone()
        }
    }

    #[async_trait]
    impl ProgressWriter for FakeWriter {
        async fn write(&self, progress: &TaskProgress, new_logs: &[Log]) -> Result<bool> {
            self.attempts.lock().unwrap().push(Instant::now());
            let database = *self.database.lock().unwrap();
            match database {
                Database::Skips => return Ok(false),
                Database::Fails => return Err(anyhow!("no database")),
                Database::Hangs => std::future::pending().await,
                Database::Stores => {}
            }
            let logs = new_logs.iter().map(|log| log.log_text.clone()).collect();
            self.stored.lock().unwrap().push((progress.clone(), logs));
            Ok(true)
        }
    }

    fn message(log: &str) -> ProgressMessage {
        ProgressMessage {
            key: "test.counting",
            text: "Counting",
            unit: "items",
            log: log.to_owned(),
        }
    }

    fn reporter() -> (TaskProgressReporter, FakeWriter) {
        let writer = FakeWriter::default();
        (TaskProgressReporter::with_writer(writer.clone()), writer)
    }

    const TICK: Duration = Duration::from_millis(1001);

    #[tokio::test(start_paused = true)]
    async fn writes_at_most_once_a_second_and_only_changes() {
        let (progress, writer) = reporter();
        sleep(TICK * 5).await;
        assert_eq!(writer.attempts(), 0, "nothing started yet");

        progress.phase(message("Counting 1,000 items"), 0..=100, Some(1000));
        for _ in 0..1000 {
            progress.advance(1);
            sleep(Duration::from_millis(10)).await;
        }
        let attempts = writer.attempts.lock().unwrap().clone();
        assert!((10..=11).contains(&attempts.len()), "{}", attempts.len());
        assert!(attempts
            .windows(2)
            .all(|pair| pair[1] - pair[0] >= WRITE_INTERVAL));

        sleep(TICK).await;
        let attempts = writer.attempts();
        sleep(TICK * 100).await;
        assert_eq!(writer.attempts(), attempts, "nothing changed");
        let last = writer.last();
        assert_eq!(
            (last.percentage, last.done, last.total),
            (Some(100), Some(1000), Some(1000))
        );
        assert_eq!(last.unit.as_deref(), Some("items"));
        assert_eq!(last.message.unwrap().key, "test.counting");
        assert_eq!(writer.logs(), ["Counting 1,000 items"]);
    }

    #[tokio::test(start_paused = true)]
    async fn phases_share_the_percentage_and_never_go_back() {
        let (progress, writer) = reporter();
        progress.phase(message("one"), 0..=30, Some(10));
        progress.advance(5);
        sleep(TICK).await;
        progress.advance(500);
        progress.log("one done");
        sleep(TICK).await;
        assert_eq!(writer.last().done, Some(10), "never more than the total");
        progress.phase(message("two"), 30..=100, Some(3));
        sleep(TICK).await;
        progress.advance(2);
        sleep(TICK).await;
        // A wrong range doesn't take it back either.
        progress.phase(message("three"), 10..=20, Some(1));
        progress.advance(1);
        sleep(TICK).await;
        assert_eq!(
            writer.percentages(),
            [Some(15), Some(30), Some(30), Some(76), Some(76)]
        );
        progress.phase(message("nothing to do"), 90..=95, Some(0));
        sleep(TICK).await;
        assert_eq!(writer.last().percentage, Some(95));
        assert_eq!(
            writer.logs(),
            ["one", "one done", "two", "three", "nothing to do"]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_unknown_total_has_no_percentage() {
        let (progress, writer) = reporter();
        progress.phase(message("unknown"), 0..=50, None);
        sleep(TICK).await;
        assert_eq!((writer.last().percentage, writer.last().done), (None, None));
        progress.advance(41_200);
        sleep(TICK).await;
        let last = writer.last();
        assert_eq!(
            (last.percentage, last.done, last.total),
            (None, Some(41_200), None)
        );
        progress.phase(message("known"), 50..=100, Some(10));
        sleep(TICK).await;
        assert_eq!(writer.last().percentage, Some(50));
    }

    #[tokio::test(start_paused = true)]
    async fn a_phase_with_an_unknown_total_keeps_the_known_percentage() {
        let (progress, writer) = reporter();
        progress.phase(message("creating"), 0..=95, Some(100));
        progress.advance(100);
        sleep(TICK).await;
        progress.phase(message("optimizing"), 95..=100, None);
        sleep(TICK).await;
        let last = writer.last();
        assert_eq!(
            (last.percentage, last.done, last.total),
            (Some(95), None, None)
        );
        progress.advance(3);
        progress.finish().await;
        let last = writer.last();
        assert_eq!(
            (last.percentage, last.done, last.total),
            (Some(95), Some(3), None)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn failed_and_skipped_writes_never_stop_the_work_or_lose_lines() {
        let (progress, writer) = reporter();
        for database in [Database::Fails, Database::Skips, Database::Hangs] {
            writer.set(database);
            let start = Instant::now();
            progress.phase(message("phase"), 0..=100, Some(100));
            progress.advance(1);
            assert_eq!(start.elapsed(), Duration::ZERO, "the work doesn't wait");
            sleep(TICK * 10).await;
            assert!(writer.stored.lock().unwrap().is_empty());
        }
        writer.set(Database::Stores);
        sleep(WRITE_TIMEOUT + TICK).await;
        assert_eq!(writer.logs(), ["phase", "phase", "phase"]);
        progress.advance(1);
        sleep(TICK).await;
        assert_eq!(writer.logs().len(), 3, "each line once");
        assert_eq!(writer.last().done, Some(2));
    }

    #[tokio::test(start_paused = true)]
    async fn finishing_stores_the_last_progress_and_nothing_after() {
        let (progress, writer) = reporter();
        let clone = progress.clone();
        progress.phase(message("phase"), 0..=100, Some(4));
        sleep(TICK).await;
        clone.advance(3);
        progress.finish().await;
        assert_eq!(writer.last().percentage, Some(75));
        let attempts = writer.attempts();
        clone.advance(1);
        clone.phase(message("late"), 0..=100, None);
        clone.finish().await;
        drop((progress, clone));
        sleep(TICK * 10).await;
        assert_eq!(writer.attempts(), attempts);

        // A database that doesn't answer doesn't hold the task for long.
        let (progress, writer) = reporter();
        writer.set(Database::Hangs);
        progress.phase(message("phase"), 0..=100, None);
        let start = Instant::now();
        progress.finish().await;
        assert!(start.elapsed() <= WRITE_TIMEOUT + TICK);
    }

    #[tokio::test(start_paused = true)]
    async fn dropping_the_reporter_stores_the_last_progress_and_stops() {
        let (progress, writer) = reporter();
        progress.phase(message("phase"), 0..=100, Some(4));
        sleep(TICK).await;
        progress.advance(1);
        let clone = progress.clone();
        drop(progress);
        clone.advance(1);
        drop(clone);
        advance(Duration::from_millis(1)).await;
        tokio::task::yield_now().await;
        assert_eq!(writer.last().done, Some(2));
        let state = Arc::strong_count(&writer.attempts);
        sleep(TICK * 10).await;
        assert_eq!((state, writer.attempts()), (1, 2), "the job ended");
    }

    #[tokio::test]
    async fn a_disabled_reporter_does_nothing() {
        let progress = TaskProgressReporter::disabled();
        progress.phase(message("phase"), 0..=100, Some(4));
        progress.advance(1);
        progress.log("line");
        progress.finish().await;
    }

    #[test]
    fn counts_are_grouped() {
        assert_eq!(format_count(154_000), "154,000");
        assert_eq!(format_amount(77_000, "area", "areas"), "77,000 areas");
        assert_eq!(format_amount(1, "area", "areas"), "1 area");
    }
}
