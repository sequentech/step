// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Background delivery, batched removal and settings of the electoral log
//! outbox, against a fake broker and a fake outbox.

use super::*;
use crate::tasks::electoral_log::{LogEventBody, LogMessageType};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::Mutex as StdMutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Broker {
    Confirm,
    Silent,
    Refuse,
    Reject,
    Panic,
}

struct FakePublisher {
    broker: StdMutex<Broker>,
    published: StdMutex<Vec<Uuid>>,
    attempts: AtomicUsize,
}

impl FakePublisher {
    fn new(broker: Broker) -> Arc<Self> {
        Arc::new(FakePublisher {
            broker: StdMutex::new(broker),
            published: StdMutex::new(Vec::new()),
            attempts: AtomicUsize::new(0),
        })
    }

    fn set(&self, broker: Broker) {
        *self.broker.lock().unwrap() = broker;
    }

    fn published(&self) -> usize {
        self.published.lock().unwrap().len()
    }

    fn attempts(&self) -> usize {
        self.attempts.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl LogEventPublisher for FakePublisher {
    async fn publish(&self, event: &PendingLogEvent) -> Result<Confirm> {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        let broker = *self.broker.lock().unwrap();
        match broker {
            Broker::Refuse => return Err(anyhow!("channel closed")),
            Broker::Panic => panic!("publisher panicked"),
            _ => {}
        }
        self.published.lock().unwrap().push(event.id);
        Ok(Box::pin(async move {
            match broker {
                Broker::Silent => futures::future::pending().await,
                Broker::Reject => Err(anyhow!("nack")),
                _ => Ok(()),
            }
        }))
    }
}

#[derive(Default)]
struct FakeOutbox {
    batches: StdMutex<Vec<Vec<Uuid>>>,
    failing: AtomicBool,
    delay: StdMutex<Duration>,
}

impl FakeOutbox {
    fn batches(&self) -> Vec<Vec<Uuid>> {
        self.batches.lock().unwrap().clone()
    }
}

struct SharedOutbox(Arc<FakeOutbox>);

#[async_trait]
impl OutboxRows for SharedOutbox {
    async fn remove(&self, ids: &[Uuid]) -> Result<u64> {
        let delay = *self.0.delay.lock().unwrap();
        tokio::time::sleep(delay).await;
        if self.0.failing.load(Ordering::SeqCst) {
            bail!("database unavailable");
        }
        self.0.batches.lock().unwrap().push(ids.to_vec());
        Ok(ids.len() as u64)
    }
}

fn event() -> PendingLogEvent {
    PendingLogEvent {
        id: Uuid::new_v4(),
        input: LogEventInput {
            election_event_id: Uuid::new_v4().to_string(),
            message_type: LogMessageType::Internal,
            user_id: None,
            username: None,
            tenant_id: Uuid::new_v4().to_string(),
            body: LogEventBody::Plain("null".to_string()),
            admin_signer: None,
        },
    }
}

fn settings() -> DeliverySettings {
    DeliverySettings {
        permits: 8,
        timeout: Duration::from_millis(200),
        delete_flush_interval: Duration::from_millis(50),
        delete_flush_max: 512,
        delete_queue: 4096,
    }
}

fn delivery(
    publisher: Arc<FakePublisher>,
    outbox: Arc<FakeOutbox>,
    settings: &DeliverySettings,
) -> OutboxDelivery<FakePublisher> {
    let stats = Arc::new(OutboxStats::default());
    let deleter = OutboxDeleter::start(SharedOutbox(outbox), settings, stats.clone());
    OutboxDelivery::new(publisher, deleter, settings, stats)
}

fn count(counter: &AtomicU64) -> u64 {
    counter.load(Ordering::SeqCst)
}

async fn settle(duration: Duration) {
    tokio::time::sleep(duration).await;
}

/// Waits until `done`, failing the test if that takes longer than a
/// watchdog far above any expected wait.
async fn until(mut done: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("watchdog expired");
}

#[tokio::test]
async fn dispatch_returns_at_once_when_rabbitmq_never_confirms() {
    let publisher = FakePublisher::new(Broker::Silent);
    let outbox = Arc::new(FakeOutbox::default());
    let settings = settings();
    let delivery = delivery(publisher.clone(), outbox.clone(), &settings);

    // On this single-threaded runtime the background task cannot run before
    // the test yields: an attempt seen here would mean dispatch published
    // inline.
    let dispatched = delivery.dispatch(event());
    let attempts_on_return = publisher.attempts();
    until(|| publisher.attempts() == 1).await;
    let in_flight = settings.permits - delivery.permits.available_permits();
    until(|| count(&delivery.stats().publish_failed) == 1).await;

    assert_eq!(dispatched, Dispatch::Started);
    assert_eq!(attempts_on_return, 0);
    assert_eq!(in_flight, 1);
    assert_eq!(delivery.permits.available_permits(), settings.permits);
    assert_eq!(count(&delivery.stats().publish_failed), 1);
    assert!(outbox.batches().is_empty());
}

#[tokio::test]
async fn confirmed_events_are_removed_in_one_batch() {
    let publisher = FakePublisher::new(Broker::Confirm);
    let outbox = Arc::new(FakeOutbox::default());
    let settings = DeliverySettings {
        permits: 16,
        ..settings()
    };
    let delivery = delivery(publisher, outbox.clone(), &settings);

    let events: Vec<_> = (0..10).map(|_| event()).collect();
    for event in &events {
        assert_eq!(delivery.dispatch(event.clone()), Dispatch::Started);
    }
    settle(Duration::from_millis(200)).await;

    let batches = outbox.batches();
    assert_eq!(batches.len(), 1);
    let mut removed = batches[0].clone();
    let mut expected: Vec<_> = events.iter().map(|event| event.id).collect();
    removed.sort();
    expected.sort();
    assert_eq!(removed, expected);
    assert_eq!(count(&delivery.stats().delivered), 10);
    assert_eq!(count(&delivery.stats().deleted), 10);
    assert_eq!(count(&delivery.stats().delete_flushes), 1);
}

#[tokio::test]
async fn events_beyond_the_permits_are_left_for_the_relay() {
    let publisher = FakePublisher::new(Broker::Silent);
    let outbox = Arc::new(FakeOutbox::default());
    let settings = DeliverySettings {
        permits: 2,
        ..settings()
    };
    let delivery = delivery(publisher.clone(), outbox, &settings);

    let dispatched: Vec<_> = (0..3).map(|_| delivery.dispatch(event())).collect();
    settle(Duration::from_millis(50)).await;

    assert_eq!(
        dispatched,
        vec![
            Dispatch::Started,
            Dispatch::Started,
            Dispatch::LeftForRelay(LeftForRelay::PermitsExhausted)
        ]
    );
    assert_eq!(publisher.published(), 2);
    assert_eq!(count(&delivery.stats().permits_exhausted), 1);
}

#[tokio::test]
async fn refused_or_rejected_events_are_not_removed() {
    let publisher = FakePublisher::new(Broker::Refuse);
    let outbox = Arc::new(FakeOutbox::default());
    let settings = settings();
    let delivery = delivery(publisher.clone(), outbox.clone(), &settings);

    let refused = delivery.dispatch(event());
    until(|| count(&delivery.stats().publish_failed) == 1).await;
    let published_while_refusing = publisher.published();
    publisher.set(Broker::Reject);
    let rejected = delivery.dispatch(event());
    until(|| count(&delivery.stats().publish_failed) == 2).await;
    settle(settings.delete_flush_interval * 2).await;

    assert_eq!(refused, Dispatch::Started);
    assert_eq!(rejected, Dispatch::Started);
    // The refused publish never reached the broker; the rejected one did.
    assert_eq!(published_while_refusing, 0);
    assert_eq!(publisher.attempts(), 2);
    assert_eq!(publisher.published(), 1);
    assert!(outbox.batches().is_empty());
    assert_eq!(count(&delivery.stats().delivered), 0);
    assert_eq!(delivery.permits.available_permits(), settings.permits);
}

#[tokio::test]
async fn a_panicking_delivery_returns_its_permit() {
    let publisher = FakePublisher::new(Broker::Panic);
    let outbox = Arc::new(FakeOutbox::default());
    let settings = settings();
    let delivery = delivery(publisher.clone(), outbox.clone(), &settings);

    assert_eq!(delivery.dispatch(event()), Dispatch::Started);
    settle(Duration::from_millis(50)).await;
    publisher.set(Broker::Confirm);
    assert_eq!(delivery.dispatch(event()), Dispatch::Started);
    settle(Duration::from_millis(150)).await;

    assert_eq!(delivery.permits.available_permits(), settings.permits);
    assert_eq!(count(&delivery.stats().deleted), 1);
}

#[tokio::test]
async fn the_deleter_flushes_full_batches_without_waiting() {
    let outbox = Arc::new(FakeOutbox::default());
    let stats = Arc::new(OutboxStats::default());
    let settings = DeliverySettings {
        delete_flush_interval: Duration::from_secs(10),
        delete_flush_max: 4,
        ..settings()
    };
    let deleter = OutboxDeleter::start(SharedOutbox(outbox.clone()), &settings, stats.clone());

    for _ in 0..8 {
        deleter.remove(Uuid::new_v4());
    }
    settle(Duration::from_millis(100)).await;

    let sizes: Vec<_> = outbox.batches().iter().map(Vec::len).collect();
    assert_eq!(sizes, vec![4, 4]);
    assert_eq!(count(&stats.deleted), 8);
}

#[tokio::test]
async fn a_full_delete_queue_drops_ids_without_blocking() {
    let outbox = Arc::new(FakeOutbox::default());
    *outbox.delay.lock().unwrap() = Duration::from_millis(300);
    let stats = Arc::new(OutboxStats::default());
    let settings = DeliverySettings {
        delete_flush_max: 1,
        delete_queue: 2,
        ..settings()
    };
    let deleter = OutboxDeleter::start(SharedOutbox(outbox.clone()), &settings, stats.clone());
    // The deleter takes the first ID and waits on the slow database.
    deleter.remove(Uuid::new_v4());
    settle(Duration::from_millis(20)).await;

    // Counted before the test yields: the removes neither waited for room
    // nor for the database.
    for _ in 0..10 {
        deleter.remove(Uuid::new_v4());
    }
    let dropped_on_return = count(&stats.delete_dropped);

    assert_eq!(dropped_on_return, 8);
}

#[tokio::test]
async fn the_deleter_keeps_running_after_a_database_error() {
    let outbox = Arc::new(FakeOutbox::default());
    outbox.failing.store(true, Ordering::SeqCst);
    let stats = Arc::new(OutboxStats::default());
    let deleter = OutboxDeleter::start(SharedOutbox(outbox.clone()), &settings(), stats.clone());

    for _ in 0..3 {
        deleter.remove(Uuid::new_v4());
    }
    settle(Duration::from_millis(100)).await;
    let dropped = count(&stats.delete_dropped);
    outbox.failing.store(false, Ordering::SeqCst);
    deleter.remove(Uuid::new_v4());
    settle(Duration::from_millis(100)).await;

    assert_eq!(dropped, 3);
    assert_eq!(count(&stats.deleted), 1);
    assert_eq!(outbox.batches().len(), 1);
}

#[tokio::test]
async fn concurrent_callers_wait_for_a_single_reopen() {
    let slot: Arc<Slot<u32>> = Arc::new(Slot::default());
    let opened = Arc::new(AtomicUsize::new(0));
    let open = |opened: Arc<AtomicUsize>| async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        Ok(opened.fetch_add(1, Ordering::SeqCst) as u32)
    };

    let callers: Vec<_> = (0..100)
        .map(|_| {
            let (slot, opened) = (slot.clone(), opened.clone());
            tokio::spawn(async move { slot.get(|_| true, || open(opened)).await.unwrap() })
        })
        .collect();
    let mut generations = HashMap::new();
    for caller in callers {
        let (generation, _) = caller.await.unwrap();
        *generations.entry(generation).or_insert(0) += 1;
    }
    assert_eq!(opened.load(Ordering::SeqCst), 1);
    assert_eq!(generations, HashMap::from([(1, 100)]));

    // A failure seen on the current value discards it once; the next caller
    // opens one replacement.
    assert_eq!(slot.discard(1).await, Some(0));
    assert_eq!(slot.discard(1).await, None);
    let (generation, value) = slot.get(|_| true, || open(opened.clone())).await.unwrap();
    assert_eq!((generation, value), (2, 1));
    // A late failure from the first value leaves its replacement alone.
    assert_eq!(slot.discard(1).await, None);
    let (generation, _) = slot.get(|_| true, || open(opened.clone())).await.unwrap();
    assert_eq!(generation, 2);

    // A value that is no longer usable is replaced too.
    let (generation, _) = slot.get(|_| false, || open(opened.clone())).await.unwrap();
    assert_eq!(generation, 3);
    assert_eq!(opened.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn a_failed_open_leaves_the_slot_empty() {
    let slot: Slot<u32> = Slot::default();
    let failed = slot
        .get(|_| true, || async { Err::<u32, _>(anyhow!("broker down")) })
        .await;
    let (generation, value) = slot.get(|_| true, || async { Ok(7) }).await.unwrap();

    assert!(failed.is_err());
    assert_eq!((generation, value), (1, 7));
}

fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let pairs: HashMap<String, String> = pairs
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    move |name| pairs.get(name).cloned()
}

#[test]
fn unset_settings_take_their_defaults() {
    assert_eq!(
        DeliverySettings::from_lookup(lookup(&[])).unwrap(),
        DeliverySettings::default()
    );
    assert_eq!(
        RelaySettings::from_lookup(lookup(&[])).unwrap(),
        RelaySettings::default()
    );
}

#[test]
fn settings_are_read_from_their_variables() {
    let delivery = DeliverySettings::from_lookup(lookup(&[
        (DELIVERY_PERMITS_ENV_VAR, "64"),
        (DELIVERY_TIMEOUT_ENV_VAR, "2000"),
        (DELETE_FLUSH_INTERVAL_ENV_VAR, "250"),
        (DELETE_FLUSH_MAX_ENV_VAR, "100"),
        (DELETE_QUEUE_ENV_VAR, "1000"),
    ]))
    .unwrap();
    let relay = RelaySettings::from_lookup(lookup(&[
        (RELAY_DELAY_ENV_VAR, "30"),
        (RELAY_BATCH_ENV_VAR, "200"),
        (RELAY_CONFIRM_WINDOW_ENV_VAR, "50"),
        (RELAY_BUDGET_ENV_VAR, "10"),
    ]))
    .unwrap();

    assert_eq!(
        delivery,
        DeliverySettings {
            permits: 64,
            timeout: Duration::from_secs(2),
            delete_flush_interval: Duration::from_millis(250),
            delete_flush_max: 100,
            delete_queue: 1000,
        }
    );
    assert_eq!(
        relay,
        RelaySettings {
            delay: Duration::from_secs(30),
            batch: 200,
            confirm_window: 50,
            budget: Duration::from_secs(10),
        }
    );
}

#[test]
fn invalid_settings_name_their_variable() {
    for value in ["0", "-1", "abc", ""] {
        let err = DeliverySettings::from_lookup(lookup(&[(DELIVERY_PERMITS_ENV_VAR, value)]))
            .unwrap_err()
            .to_string();
        assert!(err.contains(DELIVERY_PERMITS_ENV_VAR), "{value:?}: {err}");
        let err = RelaySettings::from_lookup(lookup(&[(RELAY_BATCH_ENV_VAR, value)]))
            .unwrap_err()
            .to_string();
        assert!(err.contains(RELAY_BATCH_ENV_VAR), "{value:?}: {err}");
    }
}

#[test]
fn a_delivery_longer_than_its_window_is_refused() {
    let err = DeliverySettings::from_lookup(lookup(&[
        (DELIVERY_TIMEOUT_ENV_VAR, "7500"),
        (DELETE_FLUSH_INTERVAL_ENV_VAR, "1"),
    ]))
    .unwrap_err()
    .to_string();
    assert!(err.contains(DELIVERY_TIMEOUT_ENV_VAR), "{err}");
    assert!(DeliverySettings::from_lookup(lookup(&[
        (DELIVERY_TIMEOUT_ENV_VAR, "7400"),
        (DELETE_FLUSH_INTERVAL_ENV_VAR, "100"),
    ]))
    .is_ok());
}

#[test]
fn a_flush_larger_than_the_delete_queue_is_refused() {
    let err = DeliverySettings::from_lookup(lookup(&[
        (DELETE_FLUSH_MAX_ENV_VAR, "100"),
        (DELETE_QUEUE_ENV_VAR, "50"),
    ]))
    .unwrap_err()
    .to_string();
    assert!(err.contains(DELETE_FLUSH_MAX_ENV_VAR), "{err}");
}

#[test]
fn a_relay_delay_shorter_than_two_deliveries_is_refused() {
    let err = RelaySettings::from_lookup(lookup(&[(RELAY_DELAY_ENV_VAR, "14")]))
        .unwrap_err()
        .to_string();
    assert!(err.contains(RELAY_DELAY_ENV_VAR), "{err}");
    assert!(RelaySettings::from_lookup(lookup(&[(RELAY_DELAY_ENV_VAR, "15")])).is_ok());
}

#[test]
fn capacities_beyond_their_limits_are_refused() {
    // Values that parse but that a semaphore or a channel cannot hold.
    for value in ["65537", "2305843009213693952", "18446744073709551615"] {
        let err = DeliverySettings::from_lookup(lookup(&[(DELIVERY_PERMITS_ENV_VAR, value)]))
            .unwrap_err()
            .to_string();
        assert!(err.contains(DELIVERY_PERMITS_ENV_VAR), "{value:?}: {err}");
        let err = RelaySettings::from_lookup(lookup(&[(RELAY_CONFIRM_WINDOW_ENV_VAR, value)]))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(RELAY_CONFIRM_WINDOW_ENV_VAR),
            "{value:?}: {err}"
        );
    }
    for value in ["1048577", "2305843009213693952"] {
        let err = DeliverySettings::from_lookup(lookup(&[(DELETE_QUEUE_ENV_VAR, value)]))
            .unwrap_err()
            .to_string();
        assert!(err.contains(DELETE_QUEUE_ENV_VAR), "{value:?}: {err}");
    }
    assert!(DeliverySettings::from_lookup(lookup(&[
        (DELIVERY_PERMITS_ENV_VAR, "65536"),
        (DELETE_QUEUE_ENV_VAR, "1048576"),
    ]))
    .is_ok());
}

#[test]
fn relay_durations_beyond_their_limits_are_refused() {
    for (name, value) in [
        (RELAY_BUDGET_ENV_VAR, "601"),
        (RELAY_BUDGET_ENV_VAR, "18446744073709551615"),
        (RELAY_DELAY_ENV_VAR, "3601"),
        (RELAY_DELAY_ENV_VAR, "18446744073709551615"),
    ] {
        let err = RelaySettings::from_lookup(lookup(&[(name, value)]))
            .unwrap_err()
            .to_string();
        assert!(err.contains(name), "{name}={value}: {err}");
    }
    assert!(RelaySettings::from_lookup(lookup(&[
        (RELAY_BUDGET_ENV_VAR, "600"),
        (RELAY_DELAY_ENV_VAR, "3600"),
    ]))
    .is_ok());
}
