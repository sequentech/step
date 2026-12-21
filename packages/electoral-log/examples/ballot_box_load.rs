// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Load test for the ballot box, whose cast votes are only records on each event's
//! Trellis ballot boards (meta#15967).
//!
//! Accepts votes through `PostgresStore::accept_ballot`, the call every vote makes,
//! from many clients at once; finds the most votes per second the database takes
//! within a latency bound; and times the reads that voters, dashboards, the voter
//! list, the console and the tally make of an event's ballot box. Connection
//! settings come from the `ELECTORAL_LOG_PG_*` variables, and `--database` picks the
//! database. Run it against a disposable database:
//!
//! ```text
//! cargo run --release --example ballot_box_load -- accept --seconds 300 --clients 512
//! cargo run --release --example ballot_box_load -- limit --steps 64,256,1024,2048
//! cargo run --release --example ballot_box_load -- reads --event <id>
//! cargo run --release --example ballot_box_load -- tally-reads --event <id> --verify <key>
//! ```
//!
//! Voters are named `voter-<n>`, and each votes in one area, chosen from its number.

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand};
use electoral_log::adapters::ballot_box::{AcceptBallot, AcceptOutcome, BallotStatus};
use electoral_log::adapters::ballot_box_reads::{
    tally_ballots_query, BallotIdMatch, BucketRange, IpBallotsFilter,
};
use electoral_log::adapters::console::{ConsoleFilters, ConsoleTable, PageOrder, PageRequest};
use electoral_log::adapters::postgres::{PostgresConnection, PostgresStore};
use electoral_log::domain::{BallotColumns, ElectoralLogMessage};
use electoral_log::messages::message::Message;
use electoral_log::messages::statement::StatementBody;
use electoral_log::proofs::{leaf_hash, LogIdentity};
use electoral_log::signer::SharedSigner;
use electoral_log::LogEntry;
use sha2::{Digest, Sha512};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::task::JoinSet;
use uuid::Uuid;
use voting_crypto::signing::{SigningKey, VerificationKey};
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
    /// Accept votes at more and more concurrent clients, step after step, and report
    /// the most votes per second taken with a p99 latency within the bound.
    Limit(LimitArgs),
    /// Time the reads of an event's ballot box.
    Reads(ReadsArgs),
    /// Time the tally's read of an event's ballots, optionally verifying each record.
    TallyReads(TallyArgs),
}

#[derive(Args, Clone)]
struct AcceptArgs {
    /// Election event; a new one, with a new ballot box, when absent.
    #[arg(long)]
    event: Option<String>,
    #[arg(long, default_value_t = 5)]
    election_count: u64,
    #[arg(long, default_value_t = 1000)]
    area_count: u64,
    #[arg(long, default_value_t = 60)]
    seconds: u64,
    #[arg(long, default_value_t = 256)]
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
    /// The ballot box's signing key, base64; a new one when absent.
    #[arg(long)]
    key: Option<String>,
}

#[derive(Args)]
struct LimitArgs {
    #[command(flatten)]
    accept: AcceptArgs,
    /// Concurrent clients of each step.
    #[arg(long, value_delimiter = ',', default_value = "16,64,256,1024,2048")]
    steps: Vec<usize>,
    /// The p99 latency, in milliseconds, a step must keep within to count.
    #[arg(long, default_value_t = 2000.0)]
    p99_ms: f64,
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

#[derive(Args)]
struct TallyArgs {
    #[arg(long)]
    event: String,
    /// The ballot box's public key, base64, as `accept` printed it: check each
    /// record's signatures, its ballot against the hash it signs, and its leaf.
    #[arg(long)]
    verify: Option<String>,
    /// Areas read at once.
    #[arg(long, default_value_t = 4)]
    parallel: usize,
    /// Elections tallied, each with all its areas; 0 means all.
    #[arg(long, default_value_t = 1)]
    elections: usize,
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
    signer: SharedSigner,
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
        let content = &contents[rng.below(CONTENTS_PER_CLIENT as u64) as usize];
        // As a real ballot's: its hash, and as its ID the first half of the hash.
        let ballot_hash = Sha512::digest(format!("{content}:{}", rng.next()).as_bytes());
        let ballot_id = hex::encode(&ballot_hash[..32]);
        let pseudonym_hash = Sha512::digest(voter.as_bytes());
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
            voter_ip: None,
            voter_country: None,
            username: Some(voter.as_str()),
            allowed_votes: plan.allowed_votes,
        };
        let started = Instant::now();
        match store.accept_ballot(&ballot, &plan.signer).await {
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

/// What a run of `accept` measured.
struct Summary {
    clients: usize,
    accepted: usize,
    seconds: f64,
    p50: f64,
    p95: f64,
    p99: f64,
    max: f64,
    errors: u64,
}

impl Summary {
    fn rate(&self) -> f64 {
        self.accepted as f64 / self.seconds
    }
}

/// The signer of the run's records, and its public key, base64, for checking them.
fn signer(key: Option<&str>) -> Result<(SharedSigner, String)> {
    let key = match key {
        Some(key) => SigningKey::from_b64_string(key)?,
        None => SigningKey::generate()?,
    };
    let signer = electoral_log::signer::software(key);
    let public = signer.public_key()?.to_b64_string()?;
    Ok((signer, public))
}

async fn accept(store: PostgresStore, args: AcceptArgs) -> Result<Summary> {
    let event = match args.event.clone() {
        Some(event) => event,
        None => {
            let event = Uuid::new_v4().to_string();
            store.create_ballot_box(&event).await?;
            event
        }
    };
    let (signer, public) = signer(args.key.as_deref())?;
    let elections = (0..args.election_count)
        .map(|n| derived_uuid(&format!("{event}:election"), n))
        .collect();
    let areas = (0..args.area_count)
        .map(|n| derived_uuid(&format!("{event}:area"), n))
        .collect();
    println!(
        "event {event}: {} elections, {} areas, {} voters, {} clients, {} bytes, {} s",
        args.election_count, args.area_count, args.voters, args.clients, args.bytes, args.seconds
    );
    println!("system key {public}");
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
        signer,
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
    let mut last = (started, 0u64);
    while Instant::now() < plan.deadline {
        let wake = (last.0 + Duration::from_secs(args.report_every)).min(plan.deadline);
        tokio::time::sleep_until(wake.into()).await;
        let accepted = counters.accepted.load(Ordering::Relaxed);
        let now = Instant::now();
        let rate = (accepted - last.1) as f64 / (now - last.0).as_secs_f64();
        println!(
            "{:>5.0} s: {:>8.0} votes/s, {:>9} accepted, {:>7} refused, {:>4} errors",
            (now - started).as_secs_f64(),
            rate,
            accepted,
            counters.refused.load(Ordering::Relaxed),
            counters.errors.load(Ordering::Relaxed),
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
    let seconds = started.elapsed().as_secs_f64();
    latencies.sort_unstable();
    let summary = Summary {
        clients: args.clients,
        accepted: latencies.len(),
        seconds,
        p50: percentile(&latencies, 0.50),
        p95: percentile(&latencies, 0.95),
        p99: percentile(&latencies, 0.99),
        max: percentile(&latencies, 1.0),
        errors: counters.errors.load(Ordering::Relaxed),
    };
    println!(
        "summary: {} accepted in {:.1} s = {:.0} votes/s; latency ms p50 {:.2} p95 {:.2} p99 {:.2} max {:.2}; \
         refused: {} over the limit, {} other area, {} duplicate; {} errors",
        summary.accepted,
        seconds,
        summary.rate(),
        summary.p50,
        summary.p95,
        summary.p99,
        summary.max,
        too_many,
        other_area,
        duplicates,
        summary.errors,
    );
    Ok(summary)
}

async fn limit(store: PostgresStore, args: LimitArgs) -> Result<()> {
    let event = match args.accept.event.clone() {
        Some(event) => event,
        None => {
            let event = Uuid::new_v4().to_string();
            store.create_ballot_box(&event).await?;
            event
        }
    };
    let key = match args.accept.key.clone() {
        Some(key) => key,
        None => SigningKey::generate()?.to_b64_string()?,
    };
    let mut steps = Vec::new();
    for clients in &args.steps {
        let summary = accept(
            store.clone(),
            AcceptArgs {
                event: Some(event.clone()),
                clients: *clients,
                key: Some(key.clone()),
                ..args.accept.clone()
            },
        )
        .await?;
        steps.push(summary);
    }
    println!("\n| clients | votes/s | p50 ms | p95 ms | p99 ms | max ms | errors |");
    println!("|---:|---:|---:|---:|---:|---:|---:|");
    for step in &steps {
        println!(
            "| {} | {:.0} | {:.1} | {:.1} | {:.1} | {:.1} | {} |",
            step.clients,
            step.rate(),
            step.p50,
            step.p95,
            step.p99,
            step.max,
            step.errors
        );
    }
    let best = steps
        .iter()
        .filter(|step| step.p99 <= args.p99_ms && step.errors == 0)
        .max_by(|a, b| a.rate().total_cmp(&b.rate()));
    match best {
        Some(step) => println!(
            "limit: {:.0} votes/s, at {} clients, p99 {:.1} ms (bound {:.0} ms)",
            step.rate(),
            step.clients,
            step.p99,
            args.p99_ms
        ),
        None => println!("limit: no step kept p99 within {:.0} ms", args.p99_ms),
    }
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
    let counted = Instant::now();
    let ballots: i64 = client
        .query_one(
            "SELECT count(*) FROM cast_vote_records WHERE election_event_id = $1::text::uuid",
            &[&event],
        )
        .await?
        .get(0);
    let boards = store.ballot_boards(event).await?;
    let board_bytes: i64 = client
        .query_one(
            "SELECT COALESCE(sum(size), 0)::bigint FROM trellis_logs WHERE name = ANY($1)",
            &[&boards],
        )
        .await?
        .get(0);
    println!(
        "event {event}: {ballots} ballots (counted in {} ms) on {} ballot boards of {board_bytes} records",
        counted.elapsed().as_millis(),
        boards.len(),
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

/// The latest valid cast vote of each voter of an election's area, over an event's
/// ballot boards, with what its leaf hash needs and the leaf's stored hash: the
/// tally's input, as a verifier reads it.
const VERIFIED_TALLY: &str = "SELECT DISTINCT ON (c.voter_id) m.board_name, m.delivery_id, \
        m.created, m.sender_pk, m.statement_timestamp, m.statement_kind, m.message, m.version, \
        m.user_id, m.username, m.election_id, m.area_id, m.ballot_id, m.ballot_format, \
        m.ballot_content, m.voter_signature, m.voting_channel, m.ballot_status, l.hash, t.uid \
     FROM cast_vote_records c \
     JOIN electoral_log_messages m ON m.id = c.seq \
     JOIN trellis_logs t ON t.name = m.board_name \
     JOIN trellis_leaves l ON l.log_id = t.id AND l.source_id = m.id \
     WHERE c.election_event_id = $1::text::uuid AND c.election_id = $2::text::uuid \
       AND c.area_id = $3::text::uuid AND c.status = 'valid' \
     ORDER BY c.voter_id, c.seq DESC";

/// Check a record read for the tally: its signatures, its ballot against the hash
/// its statement signs, and its leaf. Returns the ballot's size.
fn verify_record(row: &tokio_postgres::Row, system_pk: &VerificationKey) -> Result<usize> {
    let ballot = BallotColumns {
        format: row.try_get(13)?,
        content: row.try_get(14)?,
        voter_signature: row.try_get(15)?,
        voting_channel: row.try_get(16)?,
        status: row.try_get(17)?,
    };
    let content = ballot
        .content
        .clone()
        .context("a cast vote without its ballot")?;
    let record = ElectoralLogMessage {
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
        ballot: Some(ballot),
    };
    let message = Message::record_deserialize(&record.message)?;
    message.verify(system_pk)?;
    let StatementBody::CastVoteWithChannel(_, _, hash, ..) = &message.statement.body else {
        anyhow::bail!("not a cast vote");
    };
    let signed = hash.0.clone().to_inner();
    anyhow::ensure!(
        record.ballot_id.as_deref() == Some(hex::encode(&signed[..32]).as_str()),
        "a ballot filed under another Ballot ID than the one signed"
    );
    anyhow::ensure!(
        message.user_id == record.user_id,
        "a record filed under another voter"
    );
    let log = LogIdentity {
        name: row.try_get(0)?,
        uid: row.try_get(19)?,
    };
    let stored: Vec<u8> = row.try_get(18)?;
    let entry = LogEntry {
        delivery_id: row.try_get(1)?,
        message: record,
    };
    anyhow::ensure!(
        leaf_hash(&log, &entry)? == stored,
        "a record unlike its leaf"
    );
    Ok(content.len())
}

/// What one area's read gave and cost.
#[derive(Default)]
struct AreaRead {
    ballots: u64,
    bytes: u64,
    took: Duration,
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
    drop(client);
    let system_pk = args
        .verify
        .as_deref()
        .map(VerificationKey::from_b64_string)
        .transpose()?;
    println!(
        "tally of {} elections, {} areas, {} at once{}",
        elections.len(),
        jobs.len(),
        args.parallel,
        if system_pk.is_some() {
            ", each record's signatures, ballot hash and leaf checked"
        } else {
            ""
        },
    );
    let jobs = Arc::new(jobs);
    let next = Arc::new(AtomicU64::new(0));
    let system_pk = Arc::new(system_pk);
    let started = Instant::now();
    let mut readers = JoinSet::new();
    for _ in 0..args.parallel.max(1) {
        let (store, jobs, next, system_pk) =
            (store.clone(), jobs.clone(), next.clone(), system_pk.clone());
        let event = event.to_string();
        readers.spawn(async move {
            let client = store.client().await?;
            let verified = client.prepare(VERIFIED_TALLY).await?;
            let mut reads = Vec::new();
            loop {
                let index = next.fetch_add(1, Ordering::Relaxed) as usize;
                let Some((election, area)) = jobs.get(index) else {
                    break;
                };
                let mut read = AreaRead::default();
                let phase = Instant::now();
                match system_pk.as_ref() {
                    Some(system_pk) => {
                        for row in &client.query(&verified, &[&event, election, area]).await? {
                            read.bytes += verify_record(row, system_pk)? as u64;
                            read.ballots += 1;
                        }
                    }
                    None => {
                        let query = tally_ballots_query(&event, election, area)?;
                        for row in &client.query(query.as_str(), &[]).await? {
                            read.bytes += row.try_get::<_, &str>(1)?.len() as u64;
                            read.ballots += 1;
                        }
                    }
                }
                read.took = phase.elapsed();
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
    let mut per_area: Vec<u32> = reads
        .iter()
        .map(|read| read.took.as_micros().min(u32::MAX as u128) as u32)
        .collect();
    per_area.sort_unstable();
    println!(
        "summary: {ballots} ballots ({:.0} MB) of {} areas in {elapsed:.2} s = {:.0} ballots/s; \
         per area ms p50 {:.2} p95 {:.2} max {:.2}",
        bytes as f64 / 1e6,
        reads.len(),
        ballots as f64 / elapsed,
        percentile(&per_area, 0.50),
        percentile(&per_area, 0.95),
        percentile(&per_area, 1.0),
    );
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
    // A vote holds a connection only for its privacy check; the appenders hold one
    // each while they append.
    let pool = match &cli.command {
        Command::Accept(args) => (args.clients / 4).clamp(16, 128),
        Command::Limit(args) => (args.steps.iter().max().copied().unwrap_or(16) / 4).clamp(16, 128),
        Command::TallyReads(args) => args.parallel + 4,
        Command::Reads(_) => 8,
    };
    let store = connection.store_of(&database, pool)?;
    store.initialize().await?;
    match cli.command {
        Command::Accept(args) => accept(store, args).await.map(|_| ()),
        Command::Limit(args) => limit(store, args).await,
        Command::TallyReads(args) => tally_reads(store, args).await,
        Command::Reads(args) => reads(store, args).await,
    }
}
