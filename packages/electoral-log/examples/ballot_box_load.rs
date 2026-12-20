// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Load test for the ballot box.
//!
//! Accepts votes through `PostgresStore::accept_ballot`, the statement every vote of
//! a ballot-box event runs, from many clients at once, and times the reads that
//! voters, dashboards, the voter list, the console and the tally make of an event's
//! ballot box. Connection settings come from the `ELECTORAL_LOG_PG_*` variables, and
//! `--database` picks the database. Run it against a disposable database:
//!
//! ```text
//! cargo run --release --example ballot_box_load -- accept --seconds 300 --clients 32
//! cargo run --release --example ballot_box_load -- sequence --event <id>
//! cargo run --release --example ballot_box_load -- settle --event <id>
//! cargo run --release --example ballot_box_load -- reads --event <id>
//! cargo run --release --example ballot_box_load -- trellis-accept --clients 2000
//! ```
//!
//! `trellis-accept` is a prototype (meta#15967): a vote is accepted only once its
//! signed cast-vote record, whose artifact is the ballot itself, is appended to the
//! event's Trellis board. No ballot is stored anywhere else; `ballot_box_voter` keeps
//! only each voter's count for the revote and area rules. One appender per board
//! appends the votes that arrived meanwhile in one transaction.
//!
//! Voters are named `voter-<n>`, and each votes in one area, chosen from its number.

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand};
use electoral_log::adapters::ballot_box::{
    AcceptBallot, AcceptOutcome, BallotStatus, PendingBallot,
};
use electoral_log::adapters::ballot_box_reads::{
    tally_ballots_query, BallotIdMatch, BucketRange, IpBallotsFilter,
};
use electoral_log::adapters::console::{ConsoleFilters, ConsoleTable, PageOrder, PageRequest};
use electoral_log::adapters::postgres::{append_in, PostgresConnection, PostgresStore};
use electoral_log::messages::message::{Message, SigningData};
use electoral_log::messages::newtypes::{
    CastVoteHash, ElectionIdString, EventIdString, PseudonymHash, VoterCountryString,
    VoterIpString, VotingChannelString,
};
use electoral_log::messages::statement::{Statement, StatementBody, StatementHead};
use electoral_log::ports::ElectoralLogStore;
use electoral_log::proofs::{leaf_hash, LogIdentity};
use electoral_log::LogEntry;
use sha2::{Digest, Sha512};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use uuid::Uuid;
use voting_crypto::signing::SigningKey;
use voting_crypto::signing::VerificationKey;
use voting_crypto::RecordDeserialize;

/// Different contents each client cycles through.
const CONTENTS_PER_CLIENT: usize = 16;
/// Errors printed in full; later ones are only counted.
const PRINTED_ERRORS: u64 = 5;

#[derive(Parser)]
struct Cli {
    /// Database to use; the one of `ELECTORAL_LOG_PG_DATABASE` when absent.
    #[arg(long, global = true)]
    database: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Accept votes from concurrent clients and report throughput and latency.
    Accept(AcceptArgs),
    /// Append the records of an event's queued ballots to a board as Windmill's
    /// sequencer does, and report records per second.
    Sequence {
        #[arg(long)]
        event: String,
        /// Board to append to; one named after the event when absent.
        #[arg(long)]
        board: Option<String>,
        #[arg(long, default_value_t = 5_000)]
        batch: i64,
        /// Stop after this many seconds, or once the queue is empty.
        #[arg(long, default_value_t = 600)]
        seconds: u64,
        /// Wait this long for more ballots when the queue is empty, before stopping.
        #[arg(long, default_value_t = 0)]
        linger: u64,
    },
    /// Empty an event's sequencer queue, as if the sequencer had appended every ballot.
    Settle {
        #[arg(long)]
        event: String,
    },
    /// Time the reads of an event's ballot box.
    Reads(ReadsArgs),
    /// Prototype: accept votes by appending each one's signed record, with the
    /// ballot as its artifact, to the event's Trellis board, and nowhere else.
    TrellisAccept(TrellisArgs),
    /// Time the tally's read of an event's ballots: from its ballot table, or with
    /// `--trellis` from the boards `trellis-accept` filled.
    TallyReads(TallyArgs),
}

#[derive(Args)]
struct TallyArgs {
    #[arg(long)]
    event: String,
    /// Read the cast-vote records of the event's Trellis boards instead of its
    /// ballot table.
    #[arg(long)]
    trellis: bool,
    /// The system key `trellis-accept` printed: check both signatures of each record
    /// read. Unchecked when absent.
    #[arg(long)]
    system_pk: Option<String>,
    /// Check each record read against its Trellis leaf.
    #[arg(long)]
    check_leaves: bool,
    /// Index the records by election, area and voter before reading.
    #[arg(long)]
    area_index: bool,
    /// Areas read at once.
    #[arg(long, default_value_t = 4)]
    parallel: usize,
    /// Elections tallied, each with all its areas; 0 means all.
    #[arg(long, default_value_t = 1)]
    elections: usize,
}

#[derive(Args)]
struct TrellisArgs {
    #[command(flatten)]
    accept: AcceptArgs,
    /// Most votes one append takes.
    #[arg(long, default_value_t = 2_000)]
    batch: usize,
    /// How long an appender waits for more votes once it has one, in milliseconds.
    #[arg(long, default_value_t = 5)]
    wait_ms: u64,
    /// Appenders taking batches at once from each board's votes; their appends to
    /// one board take turns.
    #[arg(long, default_value_t = 1)]
    appenders: usize,
    /// Boards the event's votes are spread over, each voter's always to the same one.
    #[arg(long, default_value_t = 1)]
    boards: usize,
}

#[derive(Args)]
struct AcceptArgs {
    /// Election event; a new one, with a new ballot box, when absent.
    #[arg(long)]
    event: Option<String>,
    /// Elections of the event; generated ones when absent.
    #[arg(long, value_delimiter = ',')]
    elections: Vec<String>,
    /// Areas of the event; generated ones when absent.
    #[arg(long, value_delimiter = ',')]
    areas: Vec<String>,
    #[arg(long, default_value_t = 5)]
    election_count: u64,
    #[arg(long, default_value_t = 1000)]
    area_count: u64,
    #[arg(long, default_value_t = 60)]
    seconds: u64,
    #[arg(long, default_value_t = 32)]
    clients: usize,
    /// Size of each ballot's content.
    #[arg(long, default_value_t = 2048)]
    bytes: usize,
    #[arg(long, default_value_t = 1_000_000)]
    voters: u64,
    /// Votes a voter may cast in an election; 0 means unlimited.
    #[arg(long, default_value_t = 3)]
    allowed_votes: i32,
    /// Votes per second to aim at, over all clients; as many as possible when absent.
    #[arg(long)]
    rate: Option<f64>,
    #[arg(long, default_value_t = 10)]
    report_every: u64,
    /// Create and drop the ballot box of another event every this many seconds.
    #[arg(long)]
    churn_every: Option<u64>,
}

#[derive(Args)]
struct ReadsArgs {
    #[arg(long)]
    event: String,
    /// Voters the accept runs used, to pick existing ones.
    #[arg(long, default_value_t = 1_000_000)]
    voters: u64,
    /// Times each read runs.
    #[arg(long, default_value_t = 20)]
    repeat: usize,
    /// Areas whose tally input is read.
    #[arg(long, default_value_t = 3)]
    tally_areas: usize,
}

/// A small, fast generator; the load test needs spread, not unpredictability.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed ^ 0x9e37_79b9_7f4a_7c15)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound.max(1)
    }
}

/// A version-4 UUID derived from a seed and a number, so that runs agree on IDs.
fn derived_uuid(seed: &str, n: u64) -> String {
    let digest = Sha512::digest(format!("{seed}:{n}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes).to_string()
}

fn voter_id(n: u64) -> String {
    format!("voter-{n:08}")
}

fn percentile(sorted: &[u32], fraction: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = ((sorted.len() - 1) as f64 * fraction).round() as usize;
    sorted[index] as f64 / 1000.0
}

#[derive(Default)]
struct Counters {
    accepted: AtomicU64,
    refused: AtomicU64,
    errors: AtomicU64,
}

/// What one client did.
#[derive(Default)]
struct ClientReport {
    /// Microseconds per accepted vote.
    latencies: Vec<u32>,
    too_many: u64,
    other_area: u64,
    duplicates: u64,
}

struct Plan {
    event: String,
    elections: Vec<String>,
    areas: Vec<String>,
    voters: u64,
    allowed_votes: i32,
    bytes: usize,
    deadline: Instant,
    /// Time between two votes of one client, when the rate is limited.
    interval: Option<Duration>,
}

async fn client_loop(
    store: PostgresStore,
    plan: Arc<Plan>,
    counters: Arc<Counters>,
    number: u64,
) -> ClientReport {
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_nanos() as u64)
        .unwrap_or_default();
    let mut rng = Rng::new(number.wrapping_mul(7919) ^ seed);
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let contents: Vec<String> = (0..CONTENTS_PER_CLIENT)
        .map(|_| {
            (0..plan.bytes)
                .map(|_| alphabet[rng.below(alphabet.len() as u64) as usize] as char)
                .collect()
        })
        .collect();
    let mut report = ClientReport::default();
    let mut next = Instant::now();
    while Instant::now() < plan.deadline {
        if let Some(interval) = plan.interval {
            let now = Instant::now();
            if next > now {
                tokio::time::sleep(next - now).await;
            }
            next += interval;
        }
        let n = rng.below(plan.voters);
        let voter = voter_id(n);
        let election = &plan.elections[rng.below(plan.elections.len() as u64) as usize];
        let area = &plan.areas[(n % plan.areas.len() as u64) as usize];
        let ballot_id = Uuid::new_v4().simple().to_string();
        let content = &contents[rng.below(CONTENTS_PER_CLIENT as u64) as usize];
        let pseudonym_hash = Sha512::digest(voter.as_bytes());
        let ballot_hash = Sha512::digest(ballot_id.as_bytes());
        let ip = format!("192.0.2.{}", n % 250);
        let ballot = AcceptBallot {
            election_event_id: &plan.event,
            election_id: election,
            area_id: area,
            voter_id: &voter,
            ballot_id: &ballot_id,
            format: "load-test",
            content,
            voter_signature: None,
            pseudonym_hash: &pseudonym_hash,
            ballot_hash: &ballot_hash,
            voting_channel: "ONLINE",
            status: BallotStatus::Valid,
            voter_ip: Some(ip.as_str()),
            voter_country: Some("ES"),
            username: Some(voter.as_str()),
            allowed_votes: plan.allowed_votes,
        };
        let started = Instant::now();
        match store.accept_ballot(&ballot).await {
            Ok(AcceptOutcome::Accepted { .. }) => {
                report
                    .latencies
                    .push(started.elapsed().as_micros().min(u32::MAX as u128) as u32);
                counters.accepted.fetch_add(1, Ordering::Relaxed);
            }
            Ok(outcome) => {
                match outcome {
                    AcceptOutcome::TooManyVotes => report.too_many += 1,
                    AcceptOutcome::VotedInOtherArea => report.other_area += 1,
                    _ => report.duplicates += 1,
                }
                counters.refused.fetch_add(1, Ordering::Relaxed);
            }
            Err(error) => {
                if counters.errors.fetch_add(1, Ordering::Relaxed) < PRINTED_ERRORS {
                    eprintln!("accept failed: {error:#}");
                }
            }
        }
    }
    report
}

async fn pending(store: &PostgresStore, event: &str) -> Result<i64> {
    store.pending_count(event).await
}

async fn accept(store: PostgresStore, args: AcceptArgs) -> Result<()> {
    let event = match args.event {
        Some(event) => event,
        None => {
            let event = Uuid::new_v4().to_string();
            store.create_ballot_box(&event).await?;
            event
        }
    };
    let elections = if args.elections.is_empty() {
        (0..args.election_count)
            .map(|n| derived_uuid(&format!("{event}:election"), n))
            .collect()
    } else {
        args.elections
    };
    let areas = if args.areas.is_empty() {
        (0..args.area_count)
            .map(|n| derived_uuid(&format!("{event}:area"), n))
            .collect()
    } else {
        args.areas
    };
    println!(
        "event {event}: {} elections, {} areas, {} voters, {} clients, {} bytes, {} s",
        elections.len(),
        areas.len(),
        args.voters,
        args.clients,
        args.bytes,
        args.seconds
    );
    let started = Instant::now();
    let plan = Arc::new(Plan {
        event: event.clone(),
        elections,
        areas,
        voters: args.voters,
        allowed_votes: args.allowed_votes,
        bytes: args.bytes,
        deadline: started + Duration::from_secs(args.seconds),
        interval: args
            .rate
            .map(|rate| Duration::from_secs_f64(args.clients as f64 / rate)),
    });
    let counters = Arc::new(Counters::default());
    let mut clients = JoinSet::new();
    for number in 0..args.clients {
        clients.spawn(client_loop(
            store.clone(),
            plan.clone(),
            counters.clone(),
            number as u64,
        ));
    }

    let churn = args.churn_every.map(|every| {
        let store = store.clone();
        let deadline = plan.deadline;
        tokio::spawn(async move {
            let mut timings = Vec::new();
            while Instant::now() + Duration::from_secs(every) < deadline {
                tokio::time::sleep(Duration::from_secs(every)).await;
                let other = Uuid::new_v4().to_string();
                let created = Instant::now();
                store.create_ballot_box(&other).await?;
                let create = created.elapsed();
                let dropped = Instant::now();
                store.drop_ballot_box(&other).await?;
                let drop = dropped.elapsed();
                println!(
                    "churn: created a ballot box in {} ms, dropped it in {} ms",
                    create.as_millis(),
                    drop.as_millis()
                );
                timings.push((create, drop));
            }
            anyhow::Ok(timings)
        })
    });

    let mut last = (started, 0u64);
    while Instant::now() < plan.deadline {
        let wake = (last.0 + Duration::from_secs(args.report_every)).min(plan.deadline);
        tokio::time::sleep_until(wake.into()).await;
        let accepted = counters.accepted.load(Ordering::Relaxed);
        let now = Instant::now();
        let rate = (accepted - last.1) as f64 / (now - last.0).as_secs_f64();
        let queued = pending(&store, &event).await.unwrap_or(-1);
        println!(
            "{:>5.0} s: {:>8.0} votes/s, {:>9} accepted, {:>7} refused, {:>4} errors, {:>9} queued",
            (now - started).as_secs_f64(),
            rate,
            accepted,
            counters.refused.load(Ordering::Relaxed),
            counters.errors.load(Ordering::Relaxed),
            queued
        );
        last = (now, accepted);
    }

    let mut latencies = Vec::new();
    let (mut too_many, mut other_area, mut duplicates) = (0, 0, 0);
    while let Some(report) = clients.join_next().await {
        let report = report?;
        latencies.extend(report.latencies);
        too_many += report.too_many;
        other_area += report.other_area;
        duplicates += report.duplicates;
    }
    let elapsed = started.elapsed().as_secs_f64();
    latencies.sort_unstable();
    println!(
        "summary: {} accepted in {:.1} s = {:.0} votes/s; latency ms p50 {:.2} p95 {:.2} p99 {:.2} max {:.2}; \
         refused: {} over the limit, {} other area, {} duplicate; {} errors; {} queued",
        latencies.len(),
        elapsed,
        latencies.len() as f64 / elapsed,
        percentile(&latencies, 0.50),
        percentile(&latencies, 0.95),
        percentile(&latencies, 0.99),
        percentile(&latencies, 1.0),
        too_many,
        other_area,
        duplicates,
        counters.errors.load(Ordering::Relaxed),
        pending(&store, &event).await?
    );
    if let Some(churn) = churn {
        let timings = churn.await??;
        let worst = |pick: fn(&(Duration, Duration)) -> Duration| {
            timings
                .iter()
                .map(pick)
                .max()
                .unwrap_or_default()
                .as_millis()
        };
        println!(
            "churn: {} ballot boxes created and dropped; slowest create {} ms, slowest drop {} ms",
            timings.len(),
            worst(|timing| timing.0),
            worst(|timing| timing.1)
        );
    }
    Ok(())
}

/// The cast-vote record of an accepted ballot, built as Windmill's sequencer builds
/// it (`windmill::services::ballot_box::ballot_record`), signed by the sender and the
/// system.
fn ballot_record(
    event: &str,
    ballot: &PendingBallot,
    signing_key: &SigningKey,
) -> Result<LogEntry> {
    let signing_data = SigningData::new(signing_key.clone(), &ballot.voter_id, signing_key.clone());
    let pseudonym: [u8; 64] = ballot.pseudonym_hash.as_slice().try_into()?;
    let hash: [u8; 64] = ballot.ballot_hash.as_slice().try_into()?;
    let message = Message::cast_vote_with_channel_message(
        EventIdString(event.to_string()),
        ElectionIdString(Some(ballot.election_id.clone())),
        PseudonymHash::new(pseudonym),
        CastVoteHash::new(hash),
        &signing_data,
        VoterIpString(format!("ip: {}", ballot.voter_ip.as_deref().unwrap_or(""))),
        VoterCountryString(format!(
            "country: {}",
            ballot.voter_country.as_deref().unwrap_or("")
        )),
        VotingChannelString(ballot.voting_channel.clone()),
        Some(ballot.voter_id.clone()),
        ballot.username.clone(),
        ballot.area_id.clone(),
    )?;
    Ok(LogEntry {
        delivery_id: format!("ballot-box:{event}:{}", ballot.seq),
        message: (&message).try_into()?,
    })
}

async fn sequence(
    store: PostgresStore,
    event: String,
    board: Option<String>,
    batch: i64,
    seconds: u64,
    linger: u64,
) -> Result<()> {
    let board = board.unwrap_or_else(|| format!("loadtest{}", event.replace('-', "")));
    store.create_board(&board).await?;
    let signing_key = SigningKey::generate()?;
    let started = Instant::now();
    let deadline = started + Duration::from_secs(seconds);
    let mut idle_since: Option<Instant> = None;
    let (mut records, mut batches) = (0usize, 0usize);
    let (mut read, mut build, mut append, mut remove) = (
        Duration::ZERO,
        Duration::ZERO,
        Duration::ZERO,
        Duration::ZERO,
    );
    let mut last_report = (Instant::now(), 0usize);
    while Instant::now() < deadline {
        let phase = Instant::now();
        let pending = store.pending_ballots(&event, batch).await?;
        read += phase.elapsed();
        if pending.is_empty() {
            let since = *idle_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_secs(linger) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        }
        idle_since = None;
        let phase = Instant::now();
        let entries = pending
            .iter()
            .map(|ballot| ballot_record(&event, ballot, &signing_key))
            .collect::<Result<Vec<_>>>()?;
        build += phase.elapsed();
        let phase = Instant::now();
        store
            .append(&board, &mut entries.into_iter().map(anyhow::Ok))
            .await?;
        append += phase.elapsed();
        let seqs: Vec<i64> = pending.iter().map(|ballot| ballot.seq).collect();
        let phase = Instant::now();
        store.remove_pending(&event, &seqs).await?;
        remove += phase.elapsed();
        records += seqs.len();
        batches += 1;
        if last_report.0.elapsed() >= Duration::from_secs(10) {
            println!(
                "{:>5.0} s: {:>7.0} records/s, {:>9} appended, {:>9} queued",
                started.elapsed().as_secs_f64(),
                (records - last_report.1) as f64 / last_report.0.elapsed().as_secs_f64(),
                records,
                store.pending_count(&event).await?
            );
            last_report = (Instant::now(), records);
        }
    }
    let busy = read + build + append + remove;
    println!(
        "sequenced {records} records in {batches} batches, {:.1} s busy = {:.0} records/s; \
         read {:.0} %, build and sign {:.0} %, append {:.0} %, remove {:.0} %",
        busy.as_secs_f64(),
        records as f64 / busy.as_secs_f64().max(1e-9),
        100.0 * read.as_secs_f64() / busy.as_secs_f64().max(1e-9),
        100.0 * build.as_secs_f64() / busy.as_secs_f64().max(1e-9),
        100.0 * append.as_secs_f64() / busy.as_secs_f64().max(1e-9),
        100.0 * remove.as_secs_f64() / busy.as_secs_f64().max(1e-9),
    );
    Ok(())
}

/// Run a read `repeat` times and print its median and slowest time.
async fn timed<T, F, Fut>(name: &str, repeat: usize, mut read: F) -> Result<T>
where
    F: FnMut(usize) -> Fut,
    Fut: Future<Output = Result<T>>,
{
    let mut times = Vec::new();
    let mut last = None;
    for attempt in 0..repeat.max(1) {
        let started = Instant::now();
        last = Some(
            read(attempt)
                .await
                .with_context(|| format!("{name} failed"))?,
        );
        times.push(started.elapsed().as_micros() as u32);
    }
    times.sort_unstable();
    println!(
        "{name:<44} median {:>9.2} ms  max {:>9.2} ms  ({} runs)",
        percentile(&times, 0.5),
        percentile(&times, 1.0),
        times.len()
    );
    Ok(last.expect("at least one run"))
}

async fn reads(store: PostgresStore, args: ReadsArgs) -> Result<()> {
    let event = args.event.as_str();
    let client = store.client().await?;
    let suffix = event.replace('-', "");
    let row = client
        .query_one(
            &format!(
                "SELECT pg_total_relation_size('ballot_box_ballot_{suffix}'), \
                        pg_total_relation_size('ballot_box_voter_{suffix}'), \
                        (SELECT count(*) FROM ballot_box_pending WHERE election_event_id = $1::text::uuid)"
            ),
            &[&event],
        )
        .await?;
    let (ballot_bytes, voter_bytes, queued): (i64, i64, i64) = (row.get(0), row.get(1), row.get(2));
    let counted = Instant::now();
    let ballots: i64 = client
        .query_one(
            "SELECT count(*) FROM ballot_box_ballot WHERE election_event_id = $1::text::uuid",
            &[&event],
        )
        .await?
        .get(0);
    println!(
        "event {event}: {ballots} ballots ({} MB with indexes, counted in {} ms), voter rows {} MB, {queued} queued",
        ballot_bytes / 1_000_000,
        counted.elapsed().as_millis(),
        voter_bytes / 1_000_000
    );
    let elections: Vec<String> = client
        .query(
            "SELECT DISTINCT election_id::text FROM ballot_box_voter \
             WHERE election_event_id = $1::text::uuid ORDER BY 1",
            &[&event],
        )
        .await?
        .iter()
        .map(|row| row.get(0))
        .collect();
    let election = elections.first().context("The event has no votes")?.clone();
    let areas: Vec<String> = client
        .query(
            "SELECT DISTINCT area_id::text FROM (SELECT area_id FROM ballot_box_voter \
             WHERE election_event_id = $1::text::uuid AND election_id = $2::text::uuid LIMIT 10000) a \
             ORDER BY 1 LIMIT $3",
            &[&event, &election, &(args.tally_areas as i64)],
        )
        .await?
        .iter()
        .map(|row| row.get(0))
        .collect();
    drop(client);

    let mut rng = Rng::new(42);
    let picks: Vec<String> = (0..args.repeat.max(50))
        .map(|_| voter_id(rng.below(args.voters)))
        .collect();
    let found = timed("voter status (voter_ballots)", args.repeat, |n| {
        let store = store.clone();
        let voter = picks[n].clone();
        async move { store.voter_ballots(event, &voter).await }
    })
    .await?;
    if let Some(ballot) = found.first() {
        timed(
            "ballot locator (voter_ballot_contents)",
            args.repeat,
            |_| {
                store.voter_ballot_contents(
                    event,
                    &ballot.voter_id,
                    &ballot.election_id,
                    BallotIdMatch::Exact(&ballot.ballot_id),
                )
            },
        )
        .await?;
    }
    let page_of_voters: Vec<String> = picks.iter().take(50).cloned().collect();
    timed(
        "voter list page, 50 voters (votes_of_voters)",
        args.repeat,
        |_| store.votes_of_voters(event, &page_of_voters, None),
    )
    .await?;
    let repeat_scans = args.repeat.min(5);
    timed("participation of the event", repeat_scans, |_| {
        store.participation(event, None, None)
    })
    .await?;
    timed("participation of an election", repeat_scans, |_| {
        store.participation(event, Some(&election), None)
    })
    .await?;
    timed("voters by channel", repeat_scans, |_| {
        store.voters_by_channel(event, None)
    })
    .await?;
    let range = BucketRange {
        resolution: "hour",
        time_zone: "UTC",
        start: "",
        end: "",
        last_buckets: Some(24),
    };
    timed("ballots per hour, last 24", repeat_scans, |_| {
        store.ballots_per_bucket(event, None, &range, "ONLINE")
    })
    .await?;
    let first_50 = IpBallotsFilter {
        limit: 50,
        ..Default::default()
    };
    timed("ballots by IP address, first 50", repeat_scans, |_| {
        store.ballots_by_ip(event, &first_50)
    })
    .await?;

    let store = &store;
    let filters = ConsoleFilters::default();
    let request = |table, after| PageRequest {
        table,
        board: "",
        election_event_id: event,
        filters: &filters,
        order: PageOrder::NewestFirst,
        after,
        limit: 25,
    };
    let first = timed("console: first page of ballots", args.repeat, |_| {
        let page = request(ConsoleTable::Ballots, None);
        async move { store.console_page(&page).await }
    })
    .await?;
    if let Some(next) = first.next.as_deref() {
        timed("console: next page of ballots", args.repeat, |_| {
            let page = request(ConsoleTable::Ballots, Some(next));
            async move { store.console_page(&page).await }
        })
        .await?;
    }
    timed("console: first page of voters", args.repeat, |_| {
        let page = request(ConsoleTable::Voters, None);
        async move { store.console_page(&page).await }
    })
    .await?;
    let status = ConsoleFilters {
        status: Some("rejected".into()),
        ..Default::default()
    };
    timed(
        "console: rejected ballots (none match)",
        repeat_scans,
        |_| {
            let page = PageRequest {
                filters: &status,
                ..request(ConsoleTable::Ballots, None)
            };
            async move { store.console_page(&page).await }
        },
    )
    .await?;

    for area in &areas {
        let query = tally_ballots_query(event, &election, area)?;
        let rows = timed(
            &format!("tally input of area {}", &area[..8]),
            repeat_scans,
            |_| {
                let store = store.clone();
                let query = query.clone();
                async move {
                    let rows = store.client().await?.query(query.as_str(), &[]).await?;
                    anyhow::Ok(rows.len())
                }
            },
        )
        .await?;
        println!("  {rows} voters in the area's tally input");
        timed(
            &format!("unsequenced ballots of area {}", &area[..8]),
            repeat_scans,
            |_| store.unsequenced_count(event, &election, area),
        )
        .await?;
    }
    if let Some(area) = areas.first() {
        let query = tally_ballots_query(event, &election, area)?;
        let plan = store
            .client()
            .await?
            .query(format!("EXPLAIN {query}").as_str(), &[])
            .await?;
        println!("tally input plan:");
        for row in plan {
            println!("  {}", row.get::<_, String>(0));
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let connection = PostgresConnection::from_env()?;
    let database = cli
        .database
        .clone()
        .unwrap_or_else(|| connection.database().to_string());
    let pool = match &cli.command {
        Command::Accept(args) => args.clients + 4,
        Command::TrellisAccept(args) => args.appenders * args.boards.max(1) + 4,
        Command::TallyReads(args) => args.parallel + 4,
        _ => 8,
    };
    let store = connection.store_of(&database, pool)?;
    store.initialize().await?;
    match cli.command {
        Command::Accept(args) => accept(store, args).await,
        Command::TrellisAccept(args) => trellis_accept(store, args).await,
        Command::TallyReads(args) => tally_reads(store, args).await,
        Command::Sequence {
            event,
            board,
            batch,
            seconds,
            linger,
        } => sequence(store, event, board, batch, seconds, linger).await,
        Command::Settle { event } => {
            let removed = store
                .client()
                .await?
                .execute(
                    "DELETE FROM ballot_box_pending WHERE election_event_id = $1::text::uuid",
                    &[&event],
                )
                .await?;
            println!("{removed} queued ballots marked as appended");
            Ok(())
        }
        Command::Reads(args) => reads(store, args).await,
    }
}

/// A vote on its way to the board: its signed record and the client waiting for it.
struct TrellisVote {
    election: String,
    voter: String,
    area: String,
    ballot_id: String,
    entry: LogEntry,
    accepted: oneshot::Sender<bool>,
}

/// Where an appender's time went, in total over its batches.
#[derive(Default)]
struct AppendTimes {
    batches: u64,
    votes: u64,
    voters: Duration,
    append: Duration,
    commit: Duration,
}

/// The voters' counts for a batch's votes, under the rules of `ACCEPT`: the votes
/// that may be cast come back by Ballot ID. One statement may update a voter once,
/// so a batch holds at most one vote per voter and election.
const TRELLIS_VOTERS: &str = r#"
INSERT INTO ballot_box_voter AS v
    (election_event_id, election_id, voter_id, area_id, votes, last_ballot_id, updated_at)
SELECT $1::text::uuid, e::uuid, voter, a::uuid, 1, b, now()
FROM UNNEST($2::text[], $3::text[], $4::text[], $5::text[]) AS u(e, voter, a, b)
ON CONFLICT (election_event_id, election_id, voter_id) DO UPDATE
    SET votes = v.votes + 1,
        area_id = EXCLUDED.area_id,
        last_ballot_id = EXCLUDED.last_ballot_id,
        updated_at = EXCLUDED.updated_at
    WHERE (v.votes = 0 OR v.area_id = EXCLUDED.area_id)
      AND ($6::integer = 0 OR v.votes < $6::integer)
RETURNING last_ballot_id
"#;

/// The signed cast-vote record of a ballot, carrying the ballot as its artifact:
/// the statement commits to the ballot's hash, and the record's leaf to its bytes.
#[allow(clippy::too_many_arguments)]
fn trellis_record(
    event: &str,
    election: &str,
    area: &str,
    voter: &str,
    content: &str,
    ip: &str,
    sender: &SigningKey,
    system: &SigningKey,
) -> Result<(String, LogEntry)> {
    let hash: [u8; 64] = Sha512::digest(content.as_bytes()).into();
    let pseudonym: [u8; 64] = Sha512::digest(voter.as_bytes()).into();
    let ballot_id = hex::encode(&hash[..32]);
    let body = StatementBody::CastVoteWithChannel(
        ElectionIdString(Some(election.to_string())),
        PseudonymHash::new(pseudonym),
        CastVoteHash::new(hash),
        VoterIpString(format!("ip: {ip}")),
        VoterCountryString("country: ES".to_string()),
        VotingChannelString("ONLINE".to_string()),
    );
    let head = StatementHead::from_body(EventIdString(event.to_string()), &body);
    let message = Message::sign(
        Statement::new(head, body),
        Some(content.as_bytes().to_vec()),
        sender,
        voter,
        system,
        Some(voter.to_string()),
        Some(voter.to_string()),
        Some(election.to_string()),
        Some(area.to_string()),
        Some(ballot_id.clone()),
    )?;
    let entry = LogEntry {
        delivery_id: format!("ballot:{event}:{ballot_id}"),
        message: (&message).try_into()?,
    };
    Ok((ballot_id, entry))
}

async fn trellis_client(
    plan: Arc<Plan>,
    counters: Arc<Counters>,
    keys: Arc<(SigningKey, SigningKey)>,
    boards: Vec<mpsc::Sender<TrellisVote>>,
    number: u64,
) -> ClientReport {
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_nanos() as u64)
        .unwrap_or_default();
    let mut rng = Rng::new(number.wrapping_mul(7919) ^ seed);
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut content: Vec<u8> = (0..plan.bytes)
        .map(|_| alphabet[rng.below(alphabet.len() as u64) as usize])
        .collect();
    let mut report = ClientReport::default();
    let mut next = Instant::now();
    while Instant::now() < plan.deadline {
        if let Some(interval) = plan.interval {
            let now = Instant::now();
            if next > now {
                tokio::time::sleep(next - now).await;
            }
            next += interval;
        }
        let n = rng.below(plan.voters);
        let voter = voter_id(n);
        let election = plan.elections[rng.below(plan.elections.len() as u64) as usize].clone();
        let area = plan.areas[(n % plan.areas.len() as u64) as usize].clone();
        // Each ballot differs, as encrypted ballots do, so each has its own hash.
        for byte in content.iter_mut().take(16) {
            *byte = alphabet[rng.below(alphabet.len() as u64) as usize];
        }
        let text = std::str::from_utf8(&content).unwrap_or_default();
        let ip = format!("192.0.2.{}", n % 250);
        let started = Instant::now();
        let record = trellis_record(
            &plan.event,
            &election,
            &area,
            &voter,
            text,
            &ip,
            &keys.0,
            &keys.1,
        );
        let (ballot_id, entry) = match record {
            Ok(record) => record,
            Err(error) => {
                if counters.errors.fetch_add(1, Ordering::Relaxed) < PRINTED_ERRORS {
                    eprintln!("signing failed: {error:#}");
                }
                continue;
            }
        };
        let (accepted, outcome) = oneshot::channel();
        let vote = TrellisVote {
            election,
            voter,
            area,
            ballot_id,
            entry,
            accepted,
        };
        if boards[(n % boards.len() as u64) as usize]
            .send(vote)
            .await
            .is_err()
        {
            break;
        }
        match outcome.await {
            Ok(true) => {
                report
                    .latencies
                    .push(started.elapsed().as_micros().min(u32::MAX as u128) as u32);
                counters.accepted.fetch_add(1, Ordering::Relaxed);
            }
            Ok(false) => {
                report.too_many += 1;
                counters.refused.fetch_add(1, Ordering::Relaxed);
            }
            Err(_) => {
                counters.errors.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    report
}

/// Take the votes that arrived, at most `batch`, waiting up to `wait` for more once
/// one is there. A vote of a voter already in the batch waits for the next one.
async fn next_batch(
    votes: &tokio::sync::Mutex<mpsc::Receiver<TrellisVote>>,
    held: &mut Vec<TrellisVote>,
    batch: usize,
    wait: Duration,
) -> Option<Vec<TrellisVote>> {
    let mut taken: Vec<TrellisVote> = Vec::with_capacity(batch);
    let mut keys = std::collections::HashSet::new();
    let mut later = Vec::new();
    for vote in held.drain(..) {
        if taken.len() < batch && keys.insert((vote.election.clone(), vote.voter.clone())) {
            taken.push(vote);
        } else {
            later.push(vote);
        }
    }
    *held = later;
    let mut receiver = votes.lock().await;
    if taken.is_empty() {
        taken.push(receiver.recv().await?);
        keys.insert((taken[0].election.clone(), taken[0].voter.clone()));
    }
    let deadline = tokio::time::Instant::now() + wait;
    while taken.len() < batch {
        let vote = match receiver.try_recv() {
            Ok(vote) => vote,
            Err(_) => match tokio::time::timeout_at(deadline, receiver.recv()).await {
                Ok(Some(vote)) => vote,
                _ => break,
            },
        };
        if keys.insert((vote.election.clone(), vote.voter.clone())) {
            taken.push(vote);
        } else {
            held.push(vote);
        }
    }
    Some(taken)
}

async fn trellis_appender(
    store: PostgresStore,
    board: String,
    event: String,
    allowed_votes: i32,
    votes: Arc<tokio::sync::Mutex<mpsc::Receiver<TrellisVote>>>,
    batch: usize,
    wait: Duration,
) -> Result<AppendTimes> {
    let mut times = AppendTimes::default();
    let mut held = Vec::new();
    let mut client = store.client().await?;
    let voters_statement = client.prepare(TRELLIS_VOTERS).await?;
    while let Some(taken) = next_batch(&votes, &mut held, batch, wait).await {
        let tx = client.transaction().await?;
        let phase = Instant::now();
        let column = |field: fn(&TrellisVote) -> &String| -> Vec<&str> {
            taken.iter().map(|vote| field(vote).as_str()).collect()
        };
        let rows = tx
            .query(
                &voters_statement,
                &[
                    &event,
                    &column(|vote| &vote.election),
                    &column(|vote| &vote.voter),
                    &column(|vote| &vote.area),
                    &column(|vote| &vote.ballot_id),
                    &allowed_votes,
                ],
            )
            .await?;
        let allowed: std::collections::HashSet<String> = rows
            .iter()
            .map(|row| row.try_get::<_, String>(0))
            .collect::<Result<_, _>>()?;
        times.voters += phase.elapsed();
        let (cast, refused): (Vec<_>, Vec<_>) = taken
            .into_iter()
            .partition(|vote| allowed.contains(&vote.ballot_id));
        let entries: Vec<LogEntry> = cast.iter().map(|vote| vote.entry.clone()).collect();
        let phase = Instant::now();
        append_in(&tx, &board, &entries).await?;
        times.append += phase.elapsed();
        let phase = Instant::now();
        tx.commit().await?;
        times.commit += phase.elapsed();
        times.batches += 1;
        times.votes += cast.len() as u64;
        for vote in cast {
            let _ = vote.accepted.send(true);
        }
        for vote in refused {
            let _ = vote.accepted.send(false);
        }
    }
    Ok(times)
}

async fn trellis_accept(store: PostgresStore, args: TrellisArgs) -> Result<()> {
    let accept = args.accept;
    let event = Uuid::new_v4().to_string();
    store.create_ballot_box(&event).await?;
    let boards: Vec<String> = (0..args.boards.max(1))
        .map(|n| format!("loadtest{}b{n}", event.replace('-', "")))
        .collect();
    for board in &boards {
        store.create_board(board).await?;
    }
    let board = boards.join(",");
    let elections: Vec<String> = (0..accept.election_count)
        .map(|n| derived_uuid(&format!("{event}:election"), n))
        .collect();
    let areas: Vec<String> = (0..accept.area_count)
        .map(|n| derived_uuid(&format!("{event}:area"), n))
        .collect();
    println!(
        "trellis-accept, event {event}, board {board}: {} elections, {} areas, {} voters, \
         {} clients, {} bytes, {} s, batches of up to {} waiting {} ms, {} appenders",
        elections.len(),
        areas.len(),
        accept.voters,
        accept.clients,
        accept.bytes,
        accept.seconds,
        args.batch,
        args.wait_ms,
        args.appenders
    );
    let size_query = "SELECT pg_total_relation_size('electoral_log_messages') \
         + pg_total_relation_size('trellis_leaves') + pg_total_relation_size('trellis_nodes')";
    let size_before: i64 = store
        .client()
        .await?
        .query_one(size_query, &[])
        .await?
        .try_get(0)?;
    let started = Instant::now();
    let plan = Arc::new(Plan {
        event: event.clone(),
        elections,
        areas,
        voters: accept.voters,
        allowed_votes: accept.allowed_votes,
        bytes: accept.bytes,
        deadline: started + Duration::from_secs(accept.seconds),
        interval: accept
            .rate
            .map(|rate| Duration::from_secs_f64(accept.clients as f64 / rate)),
    });
    let counters = Arc::new(Counters::default());
    let keys = Arc::new((SigningKey::generate()?, SigningKey::generate()?));
    println!(
        "system key {}",
        VerificationKey::from_sk(&keys.1)?.to_b64_string()?
    );
    let mut senders = Vec::new();
    let mut appenders = JoinSet::new();
    for name in &boards {
        let (sender, receiver) = mpsc::channel(accept.clients.max(args.batch) * 2);
        senders.push(sender);
        let receiver = Arc::new(tokio::sync::Mutex::new(receiver));
        for _ in 0..args.appenders {
            appenders.spawn(trellis_appender(
                store.clone(),
                name.clone(),
                event.clone(),
                accept.allowed_votes,
                receiver.clone(),
                args.batch,
                Duration::from_millis(args.wait_ms),
            ));
        }
    }
    let mut clients = JoinSet::new();
    for number in 0..accept.clients {
        clients.spawn(trellis_client(
            plan.clone(),
            counters.clone(),
            keys.clone(),
            senders.clone(),
            number as u64,
        ));
    }
    drop(senders);

    let mut last = (started, 0u64);
    while Instant::now() < plan.deadline {
        let wake = (last.0 + Duration::from_secs(accept.report_every)).min(plan.deadline);
        tokio::time::sleep_until(wake.into()).await;
        let accepted = counters.accepted.load(Ordering::Relaxed);
        let now = Instant::now();
        println!(
            "{:>5.0} s: {:>8.0} votes/s, {:>9} accepted, {:>7} refused, {:>4} errors",
            (now - started).as_secs_f64(),
            (accepted - last.1) as f64 / (now - last.0).as_secs_f64(),
            accepted,
            counters.refused.load(Ordering::Relaxed),
            counters.errors.load(Ordering::Relaxed),
        );
        last = (now, accepted);
    }
    let mut latencies = Vec::new();
    let mut refused = 0;
    while let Some(report) = clients.join_next().await {
        let report = report?;
        latencies.extend(report.latencies);
        refused += report.too_many;
    }
    let elapsed = started.elapsed().as_secs_f64();
    let mut times = AppendTimes::default();
    while let Some(result) = appenders.join_next().await {
        let part = result??;
        times.batches += part.batches;
        times.votes += part.votes;
        times.voters += part.voters;
        times.append += part.append;
        times.commit += part.commit;
    }
    latencies.sort_unstable();
    let busy = (times.voters + times.append + times.commit)
        .as_secs_f64()
        .max(1e-9);
    let size_after: i64 = store
        .client()
        .await?
        .query_one(size_query, &[])
        .await?
        .try_get(0)?;
    let board_size: i64 = store
        .client()
        .await?
        .query_one(
            "SELECT COALESCE(sum(size), 0)::bigint FROM trellis_logs WHERE name = ANY($1)",
            &[&boards],
        )
        .await?
        .try_get(0)?;
    println!(
        "summary: {} accepted in {:.1} s = {:.0} votes/s; latency ms p50 {:.2} p95 {:.2} p99 {:.2} max {:.2}; \
         {} refused; {} errors; {} batches of {:.0} votes on average; appender time: voters {:.0} %, \
         append {:.0} %, commit {:.0} %; board holds {} records; log tables grew {:.0} bytes per vote",
        latencies.len(),
        elapsed,
        latencies.len() as f64 / elapsed,
        percentile(&latencies, 0.50),
        percentile(&latencies, 0.95),
        percentile(&latencies, 0.99),
        percentile(&latencies, 1.0),
        refused,
        counters.errors.load(Ordering::Relaxed),
        times.batches,
        times.votes as f64 / times.batches.max(1) as f64,
        100.0 * times.voters.as_secs_f64() / busy,
        100.0 * times.append.as_secs_f64() / busy,
        100.0 * times.commit.as_secs_f64() / busy,
        board_size,
        (size_after - size_before) as f64 / (times.votes.max(1)) as f64,
    );
    Ok(())
}

/// The latest cast-vote record of each voter of an election's area, over the given
/// boards, with what its leaf hash needs and the leaf's stored hash.
const TRELLIS_TALLY: &str =
    "SELECT DISTINCT ON (m.user_id) m.board_name, m.delivery_id, m.created, \
        m.sender_pk, m.statement_timestamp, m.statement_kind, m.message, m.version, m.user_id, \
        m.username, m.election_id, m.area_id, m.ballot_id, l.hash \
     FROM electoral_log_messages m \
     JOIN trellis_logs t ON t.name = m.board_name \
     JOIN trellis_leaves l ON l.log_id = t.id AND l.source_id = m.id \
     WHERE m.board_name = ANY($1) AND m.statement_kind = 'CastVote' \
       AND m.election_id = $2 AND m.area_id = $3 \
     ORDER BY m.user_id, m.id DESC";

/// The same without the leaves, when they are not checked.
const TRELLIS_TALLY_NO_LEAVES: &str =
    "SELECT DISTINCT ON (m.user_id) m.board_name, m.delivery_id, \
        m.created, m.sender_pk, m.statement_timestamp, m.statement_kind, m.message, m.version, \
        m.user_id, m.username, m.election_id, m.area_id, m.ballot_id, NULL::bytea \
     FROM electoral_log_messages m \
     WHERE m.board_name = ANY($1) AND m.statement_kind = 'CastVote' \
       AND m.election_id = $2 AND m.area_id = $3 \
     ORDER BY m.user_id, m.id DESC";

/// What one area's read gave and cost.
#[derive(Default)]
struct AreaRead {
    ballots: u64,
    bytes: u64,
    query: Duration,
    check: Duration,
}

/// Decode a record read for the tally and check it: its ballot matches the hash
/// its statement signs, its signatures when a system key is given, and its leaf
/// when one is.
fn check_record(
    row: &tokio_postgres::Row,
    logs: &std::collections::HashMap<String, Uuid>,
    system_pk: Option<&VerificationKey>,
) -> Result<usize> {
    let record = electoral_log::domain::ElectoralLogMessage {
        id: 0,
        created: row.try_get(2)?,
        sender_pk: row.try_get(3)?,
        statement_timestamp: row.try_get(4)?,
        statement_kind: row.try_get(5)?,
        message: row.try_get(6)?,
        version: row.try_get(7)?,
        user_id: row.try_get(8)?,
        username: row.try_get(9)?,
        election_id: row.try_get(10)?,
        area_id: row.try_get(11)?,
        ballot_id: row.try_get(12)?,
    };
    let message = Message::record_deserialize(&record.message)?;
    let ballot = message
        .artifact
        .as_deref()
        .context("a cast vote without its ballot")?;
    let StatementBody::CastVoteWithChannel(_, _, hash, ..) = &message.statement.body else {
        anyhow::bail!("not a cast vote");
    };
    let digest: [u8; 64] = Sha512::digest(ballot).into();
    anyhow::ensure!(
        digest == hash.0.to_inner(),
        "a ballot that is not the one signed"
    );
    anyhow::ensure!(
        message.user_id == record.user_id && message.area_id == record.area_id,
        "a record filed under another voter or area"
    );
    if let Some(system_pk) = system_pk {
        message.verify(system_pk)?;
    }
    if let Some(stored) = row.try_get::<_, Option<Vec<u8>>>(13)? {
        let board: String = row.try_get(0)?;
        let log = LogIdentity {
            name: board.clone(),
            uid: *logs.get(&board).context("an unknown board")?,
        };
        let entry = LogEntry {
            delivery_id: row.try_get(1)?,
            message: record,
        };
        anyhow::ensure!(
            leaf_hash(&log, &entry)? == stored,
            "a record unlike its leaf"
        );
    }
    Ok(ballot.len())
}

async fn tally_reads(store: PostgresStore, args: TallyArgs) -> Result<()> {
    let event = args.event.as_str();
    let client = store.client().await?;
    let rows = client
        .query(
            "SELECT DISTINCT election_id::text, area_id::text FROM ballot_box_voter \
             WHERE election_event_id = $1::text::uuid ORDER BY 1, 2",
            &[&event],
        )
        .await?;
    let mut elections: Vec<String> = rows.iter().map(|row| row.get::<_, String>(0)).collect();
    elections.dedup();
    if args.elections > 0 {
        elections.truncate(args.elections);
    }
    let jobs: Vec<(String, String)> = rows
        .iter()
        .map(|row| (row.get::<_, String>(0), row.get::<_, String>(1)))
        .filter(|(election, _)| elections.contains(election))
        .collect();
    let pattern = format!("loadtest{}b%", event.replace('-', ""));
    let logs: std::collections::HashMap<String, Uuid> = client
        .query(
            "SELECT name, uid FROM trellis_logs WHERE name LIKE $1",
            &[&pattern],
        )
        .await?
        .iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    let boards: Vec<String> = logs.keys().cloned().collect();
    if args.trellis {
        anyhow::ensure!(!boards.is_empty(), "the event has no Trellis boards");
        if args.area_index {
            let started = Instant::now();
            client
                .execute(
                    "CREATE INDEX IF NOT EXISTS electoral_log_tally ON electoral_log_messages \
                     (board_name, statement_kind, election_id, area_id, user_id, id)",
                    &[],
                )
                .await?;
            client
                .execute("ANALYZE electoral_log_messages", &[])
                .await?;
            println!(
                "tally index built in {:.1} s",
                started.elapsed().as_secs_f64()
            );
        }
    }
    let system_pk = args
        .system_pk
        .as_deref()
        .map(VerificationKey::from_b64_string)
        .transpose()?;
    drop(client);
    println!(
        "tally of {} elections, {} areas, from {}, {} at once{}{}",
        elections.len(),
        jobs.len(),
        if args.trellis {
            format!("{} Trellis boards", boards.len())
        } else {
            "the ballot table".to_string()
        },
        args.parallel,
        if system_pk.is_some() {
            ", signatures checked"
        } else {
            ""
        },
        if args.check_leaves {
            ", leaves checked"
        } else {
            ""
        },
    );

    let jobs = Arc::new(jobs);
    let next = Arc::new(AtomicU64::new(0));
    let shared = Arc::new((boards, logs, system_pk));
    let started = Instant::now();
    let mut readers = JoinSet::new();
    for _ in 0..args.parallel.max(1) {
        let (store, jobs, next, shared) =
            (store.clone(), jobs.clone(), next.clone(), shared.clone());
        let (trellis, check_leaves) = (args.trellis, args.check_leaves);
        let event = event.to_string();
        readers.spawn(async move {
            let client = store.client().await?;
            let statement = if check_leaves {
                TRELLIS_TALLY
            } else {
                TRELLIS_TALLY_NO_LEAVES
            };
            let statement = client.prepare(statement).await?;
            let mut reads = Vec::new();
            loop {
                let index = next.fetch_add(1, Ordering::Relaxed) as usize;
                let Some((election, area)) = jobs.get(index) else {
                    break;
                };
                let mut read = AreaRead::default();
                let phase = Instant::now();
                if trellis {
                    let rows = client
                        .query(&statement, &[&shared.0, election, area])
                        .await?;
                    read.query = phase.elapsed();
                    let phase = Instant::now();
                    for row in &rows {
                        read.bytes += check_record(row, &shared.1, shared.2.as_ref())? as u64;
                        read.ballots += 1;
                    }
                    read.check = phase.elapsed();
                } else {
                    let query = tally_ballots_query(&event, election, area)?;
                    let rows = client.query(query.as_str(), &[]).await?;
                    for row in &rows {
                        read.bytes += row.try_get::<_, &str>(1)?.len() as u64;
                        read.ballots += 1;
                    }
                    read.query = phase.elapsed();
                }
                reads.push(read);
            }
            anyhow::Ok(reads)
        });
    }
    let mut reads = Vec::new();
    while let Some(part) = readers.join_next().await {
        reads.extend(part??);
    }
    let elapsed = started.elapsed().as_secs_f64();
    let ballots: u64 = reads.iter().map(|read| read.ballots).sum();
    let bytes: u64 = reads.iter().map(|read| read.bytes).sum();
    let query: f64 = reads.iter().map(|read| read.query.as_secs_f64()).sum();
    let check: f64 = reads.iter().map(|read| read.check.as_secs_f64()).sum();
    let mut per_area: Vec<u32> = reads
        .iter()
        .map(|read| (read.query + read.check).as_micros().min(u32::MAX as u128) as u32)
        .collect();
    per_area.sort_unstable();
    println!(
        "summary: {ballots} ballots ({:.0} MB) of {} areas in {elapsed:.2} s = {:.0} ballots/s; \
         per area ms p50 {:.2} p95 {:.2} max {:.2}; reader time: query {:.0} %, decode and check {:.0} %",
        bytes as f64 / 1e6,
        reads.len(),
        ballots as f64 / elapsed,
        percentile(&per_area, 0.50),
        percentile(&per_area, 0.95),
        percentile(&per_area, 1.0),
        100.0 * query / (query + check).max(1e-9),
        100.0 * check / (query + check).max(1e-9),
    );
    Ok(())
}
