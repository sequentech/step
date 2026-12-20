// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `PluralityElection`: a council election in the isolated backend stack.
//! Ported from `scripts/e2e/robot/PluralityElection.py`.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value as Json};

use super::benchmark::{Metric, Unit};
use super::benchmark_case::{
    self, metrics, Case, Profile, IMPORT_POLL_SECONDS, POLL_SECONDS, TICK_SECONDS,
};
use super::benchmark_storage::{self, Store};
use super::cast_load::{self, Plan};
use super::fixtures;
use super::journeys::client::{self, event_realm, wait_until, Hasura, Keycloak, StepCli};
use super::journeys::voting::{self, Portal};
use super::py::{self, assertion};
use super::settings::is_falsy;
use crate::exec::Ctx;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

/// The trustees the stack bootstraps (`step-robot bootstrap`, `tools::bootstrap::TRUSTEES`).
const TRUSTEES: [&str; 2] = ["trustee1", "trustee2"];

#[derive(Default)]
struct PluralityElection {
    cli: Option<StepCli>,
    event: Option<String>,
    portal: Option<Portal>,
    election: Option<String>,
    contest: Option<String>,
    names: BTreeMap<String, Json>,
    electorate: i64,
    voters: Vec<String>,
    results: Option<Json>,
    /// The imported document, for the import checks.
    document: Json,
    /// Each cast ballot with its receipt, for the receipt checks.
    receipts: Vec<(Json, Json)>,
    /// The census tag of the event's voters.
    tag: String,
    /// Each area's key with its voters, in byte order.
    areas: Vec<(String, Vec<String>)>,
    /// How many ballots reached the ballot box.
    ballots: i64,
    /// The benchmark this case measures, if it is one.
    bench: Option<Case>,
    /// When the tally's success was seen, for the results documents' time.
    tally_succeeded: Option<Instant>,
    /// The tally's results.
    results_event: Option<String>,
    /// The load the case cast, for its benchmark's shape.
    load: Option<Plan>,
}

/// The keys of the benchmark's areas, in order.
const AREA_KEYS: [&str; 26] = [
    "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R", "S",
    "T", "U", "V", "W", "X", "Y", "Z",
];

/// Parses `CHOICES=COUNT`: the candidates a ballot marks and how many voters of
/// each area cast it.
/// The five minutes step-cli waits by default, or a second per 25 voters when that is longer.
fn import_wait_seconds(size: i64) -> u64 {
    300.max(u64::try_from(size / 25).unwrap_or(0))
}

fn ballot_mix(entries: &[String]) -> Result<Vec<(String, i64)>, Failure> {
    entries
        .iter()
        .map(|entry| {
            let (choices, count) = entry.rsplit_once('=').ok_or_else(|| {
                Failure::fail(format!(
                    "Expected CHOICES=COUNT, got {}",
                    py::repr_str(entry)
                ))
            })?;
            let count: i64 = count.trim().parse().map_err(|_| {
                Failure::fail(format!(
                    "The count of {} is not a number",
                    py::repr_str(entry)
                ))
            })?;
            if count < 1 {
                return Err(Failure::fail(format!(
                    "The count of {} must be at least 1",
                    py::repr_str(entry)
                )));
            }
            Ok((choices.trim().to_string(), count))
        })
        .collect()
}

/// The `duplicate-votes` slices of one area: for each ballot of the mix, the
/// voter offset (in byte order) of its first copy and how many copies follow
/// the voter who cast it. The first `mix.len()` voters cast the originals.
fn copy_slices(mix: &[(String, i64)]) -> Vec<(i64, i64)> {
    let mut offset = mix.len() as i64;
    mix.iter()
        .map(|(_, count)| {
            let slice = (offset, count - 1);
            offset += count - 1;
            slice
        })
        .collect()
}

/// The scheme and authority of a URL, as Python's `urlsplit` gives them.
fn origin(url: &str) -> (String, String) {
    match url::Url::parse(url) {
        Ok(parsed) => (
            parsed.scheme().to_string(),
            format!(
                "{}{}",
                parsed.host_str().unwrap_or_default(),
                parsed.port().map(|p| format!(":{p}")).unwrap_or_default()
            ),
        ),
        Err(_) => (String::new(), String::new()),
    }
}

/// The receipt's signature bytes: the action serializes `Vec<u8>` as a list.
fn signature_bytes(value: Option<&Json>) -> Option<Vec<u64>> {
    use base64::Engine;
    match value? {
        Json::String(text) => base64::engine::general_purpose::STANDARD
            .decode(text)
            .ok()
            .map(|bytes| bytes.into_iter().map(u64::from).collect()),
        Json::Array(items) => items.iter().map(Json::as_u64).collect(),
        _ => None,
    }
}

impl Library for PluralityElection {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn end_test(&mut self, ctx: &mut Ctx<'_>) {
        // The case leaves its event's evidence when the lane asks for it (super::evidence).
        super::evidence::capture_test(ctx, self.event.as_deref());
    }

    fn close(&mut self) {
        if let Some(cli) = self.cli.take() {
            cli.close();
        }
    }
}

fn equal(actual: &Json, expected: &Json, description: &str) -> Result<(), Failure> {
    if py::eq(actual, expected) {
        Ok(())
    } else {
        Err(assertion(format!(
            "{description}: expected {}, got {}",
            repr(expected),
            repr(actual)
        )))
    }
}

/// `repr`, where a list of lists stands for a list of tuples and a list
/// marked as a tuple (an object `{"tuple": [...]}`) for one tuple.
fn repr(value: &Json) -> String {
    let tuple = |items: &Vec<Json>| {
        let parts: Vec<String> = items.iter().map(py::repr).collect();
        if parts.len() == 1 {
            format!("({},)", parts[0])
        } else {
            format!("({})", parts.join(", "))
        }
    };
    match value {
        Json::Object(map) if map.len() == 1 && map.contains_key("tuple") => {
            tuple(map["tuple"].as_array().expect("a tuple"))
        }
        Json::Array(items) if items.iter().all(Json::is_array) && !items.is_empty() => {
            let parts: Vec<String> = items
                .iter()
                .map(|item| tuple(item.as_array().expect("a tuple")))
                .collect();
            format!("[{}]", parts.join(", "))
        }
        other => py::repr(other),
    }
}

/// `f"{n:,}"`.
fn grouped(number: &Json) -> String {
    let Some(value) = number.as_i64() else {
        return py::str(number);
    };
    let digits = value.unsigned_abs().to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    if value < 0 {
        format!("-{out}")
    } else {
        out
    }
}

/// How long the results documents may take after the tally.
const RESULTS_DOCUMENTS_TIMEOUT: u64 = 900;
/// Seconds between two checks for the results documents.
const RESULTS_DOCUMENTS_POLL: f64 = 0.5;

fn seconds_or_unseen(seconds: Option<f64>) -> String {
    seconds.map_or_else(
        || "an unseen time".to_string(),
        |seconds| format!("{seconds:.1} s"),
    )
}

/// Encrypts `count` ballots of `choices` with `step-cli load encrypt`, split
/// over the driver's cores.
fn encrypt_ballots(
    cli: &StepCli,
    style: &Json,
    choices: &Json,
    count: usize,
) -> Result<Vec<Json>, Failure> {
    let style_path = cli.directory.join("load-style.json");
    let choices_path = cli.directory.join("load-choices.json");
    std::fs::write(&style_path, py::dumps(style))
        .and_then(|()| std::fs::write(&choices_path, py::dumps(choices)))
        .map_err(|error| client::named("OSError", error))?;
    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .clamp(1, 8);
    let share = count.div_ceil(workers);
    let outputs: Vec<Result<String, Failure>> = std::thread::scope(|scope| {
        let running: Vec<_> = (0..workers)
            .map(|worker| share.min(count.saturating_sub(worker * share)))
            .filter(|ballots| *ballots > 0)
            .map(|ballots| {
                let (binary, home) = (&cli.binary, &cli.directory);
                let (style_path, choices_path) = (&style_path, &choices_path);
                scope.spawn(move || {
                    let output = std::process::Command::new(binary)
                        .args(["load", "encrypt"])
                        .arg(style_path)
                        .arg(choices_path)
                        .arg(ballots.to_string())
                        .env("HOME", home)
                        .output()
                        .map_err(|error| client::named("OSError", error))?;
                    if !output.status.success() {
                        return Err(Failure::fail(format!(
                            "step-cli load encrypt failed: {}",
                            String::from_utf8_lossy(&output.stderr)
                        )));
                    }
                    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
                })
            })
            .collect();
        running
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|_| Err(Failure::fail("An encryption worker panicked")))
            })
            .collect()
    });
    let mut ballots = Vec::with_capacity(count);
    for output in outputs {
        for line in output?.lines().filter(|line| !line.trim().is_empty()) {
            ballots.push(py::json_loads(line)?);
        }
    }
    if ballots.len() != count {
        return Err(Failure::fail(format!(
            "step-cli load encrypt gave {} ballots, not {count}",
            ballots.len()
        )));
    }
    Ok(ballots)
}

impl PluralityElection {
    fn cli(&self) -> Result<&StepCli, Failure> {
        self.cli.as_ref().ok_or_else(|| {
            Failure::fail("AttributeError: 'PluralityElection' object has no attribute 'cli'")
        })
    }

    fn event(&self) -> Result<String, Failure> {
        self.event.clone().ok_or_else(|| {
            Failure::fail("AttributeError: 'PluralityElection' object has no attribute 'event'")
        })
    }

    fn portal(&self) -> Result<&Portal, Failure> {
        self.portal.as_ref().ok_or_else(|| {
            Failure::fail("AttributeError: 'PluralityElection' object has no attribute 'portal'")
        })
    }

    /// The persisted ballot totals, which must be the expected counts; blank
    /// ballots are among the valid ones.
    fn check_turnout(&self, valid: i64, blank: i64, invalid: i64) -> Result<Json, Failure> {
        let totals = py::single(
            py::at(self.results()?, "contests")?
                .as_array()
                .cloned()
                .unwrap_or_default(),
        )?;
        let expected = json!({
            "eligible": self.electorate, "total_votes": valid + invalid, "total_valid_votes": valid,
            "total_blank_votes": blank, "total_invalid_votes": invalid,
        });
        equal(&totals, &expected, "Persisted ballot totals")?;
        Ok(totals)
    }

    fn results(&self) -> Result<&Json, Failure> {
        self.results.as_ref().ok_or_else(|| {
            Failure::fail("AttributeError: 'PluralityElection' object has no attribute 'results'")
        })
    }

    fn name_of(&self, candidate: &Json) -> Result<Json, Failure> {
        let id = py::str(candidate);
        self.names
            .get(&id)
            .cloned()
            .ok_or_else(|| py::key_error(&id))
    }

    /// `step-cli step ARGS` as the administrator; its output.
    fn step(&self, ctx: &mut Ctx<'_>, args: &[&str]) -> Result<String, Failure> {
        let cli = self.cli()?;
        voting::configure_step_cli(ctx, cli)?;
        let mut all = vec!["step".to_string()];
        all.extend(args.iter().map(|arg| (*arg).to_string()));
        Ok(cli.run(ctx, &all, true)?.1)
    }

    fn create_election(
        &mut self,
        ctx: &mut Ctx<'_>,
        size: i64,
        areas: usize,
    ) -> Result<(), Failure> {
        if size < 5 {
            return Err(client::named(
                "ValueError",
                "The five different voters need at least five census entries",
            ));
        }
        if areas == 0 || areas > AREA_KEYS.len() || size % areas as i64 != 0 {
            return Err(client::named(
                "ValueError",
                format!("{size} voters cannot be split evenly into {areas} areas"),
            ));
        }
        let admin = Hasura::admin()?;
        self.cli = Some(StepCli::new()?);
        let tag = py::uuid_hex(12);
        let area = fixtures::area("A").expect("area A");
        let mut document =
            fixtures::election_event(&client::env("VOTING_PORTAL_URL")?, &tag, &[area])
                .map_err(|error| Failure::fail(error.to_string()))?;
        // Further areas share area A's contest.
        let first = document["areas"][0].clone();
        let contest_id = document["contests"][0]["id"].clone();
        for key in &AREA_KEYS[1..areas] {
            let mut extra = first.clone();
            extra["id"] = json!(py::uuid4());
            extra["name"] = json!(format!("E2E area {key}"));
            let link = json!({"id": py::uuid4(), "area_id": extra["id"], "contest_id": contest_id});
            document["areas"].as_array_mut().expect("areas").push(extra);
            document["area_contests"]
                .as_array_mut()
                .expect("area links")
                .push(link);
        }
        let channels =
            json!({"online": true, "kiosk": false, "telephone": false, "early_voting": false});
        let election = py::single(
            document["elections"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
        )?;
        document["election_event"]["voting_channels"] = channels.clone();
        document["elections"][0]["voting_channels"] = channels.clone();
        document["elections"][0]["num_allowed_revotes"] = json!(1);
        py::single(document["contests"].as_array().cloned().unwrap_or_default())?;
        let contest = &mut document["contests"][0];
        contest["counting_algorithm"] = json!("plurality-at-large");
        contest["max_votes"] = json!(2);
        contest["winning_candidates_num"] = json!(2);
        self.document = document.clone();
        let path = self.cli()?.directory.join("event.json");
        std::fs::write(&path, py::dumps(&document))
            .map_err(|error| client::named("OSError", error))?;
        let path = path.to_string_lossy().into_owned();
        let event = StepCli::last_id(&self.step(
            ctx,
            &["import-election", "--file-path", &path, "--is-local"],
        )?)?;
        self.portal = Some(Portal::new(&event)?);
        self.event = Some(event.clone());

        let entities = admin.query(
            "query ($event: uuid!) {
              elections: sequent_backend_election(where: {election_event_id: {_eq: $event}}) { id voting_channels }
              contests: sequent_backend_contest(where: {election_event_id: {_eq: $event}}) {
                id counting_algorithm min_votes max_votes winning_candidates_num
              }
              candidates: sequent_backend_candidate(where: {election_event_id: {_eq: $event}}) { id presentation }
            }",
            json!({"event": event}),
        )?;
        let imported = py::single(
            entities["elections"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
        )?;
        self.election = Some(py::str(py::at(&imported, "id")?));
        equal(
            py::at(&imported, "voting_channels")?,
            &channels,
            "Voting channels",
        )?;
        let mut actual = py::single(entities["contests"].as_array().cloned().unwrap_or_default())?;
        let id = actual
            .as_object_mut()
            .and_then(|row| row.shift_remove("id"))
            .ok_or_else(|| py::key_error("id"))?;
        self.contest = Some(py::str(&id));
        let expected = json!({"counting_algorithm": "plurality-at-large", "min_votes": 1, "max_votes": 2, "winning_candidates_num": 2});
        equal(&actual, &expected, "Imported contest rules")?;
        self.names = entities["candidates"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| {
                Ok((
                    py::str(py::at(row, "id")?),
                    fixtures::display_name(row).map_or(Json::Null, |n| json!(n)),
                ))
            })
            .collect::<Result<_, Failure>>()?;
        let mut roster: Vec<String> = self.names.values().map(py::str).collect();
        roster.sort();
        equal(
            &json!(roster),
            &json!(["Alice", "Bob", "Carol"]),
            "Candidate roster",
        )?;

        let per_area = (size / areas as i64) as usize;
        let counts: Vec<(&str, usize)> = AREA_KEYS[..areas]
            .iter()
            .map(|key| (*key, per_area))
            .collect();
        let voters = fixtures::census(&tag, &counts);
        let census = self.cli()?.directory.join("census.csv");
        if areas == 1 {
            fixtures::write_census(
                &census,
                &voters,
                &[("A", py::str(&election["external_id"]))],
            )
        } else {
            let authorized = py::str(&election["external_id"]);
            let rows: Vec<(String, String, String)> = voters
                .iter()
                .map(|(username, key)| {
                    (
                        username.clone(),
                        format!("E2E area {key}"),
                        authorized.clone(),
                    )
                })
                .collect();
            fixtures::write_prehashed_rows(&census, &rows)
        }
        .map_err(|error| Failure::fail(error.to_string()))?;
        let census = census.to_string_lossy().into_owned();
        let wait = import_wait_seconds(size);
        let cli = self.cli()?;
        voting::configure_step_cli(ctx, cli)?;
        let args = [
            "step",
            "import-voters",
            "--election-event-id",
            &event,
            "--file-path",
            &census,
            "--is-local",
            "--timeout-seconds",
            &wait.to_string(),
        ]
        .map(String::from);
        // A minute beyond step-cli's own wait, so its error is the one reported.
        let importing = Instant::now();
        cli.run_within(ctx, &args, true, Duration::from_secs(wait + 60))?;
        let imported = importing.elapsed().as_secs_f64();
        let realm = event_realm(&event)?;
        let count = Keycloak::new().admin(
            "GET",
            &format!("{realm}/users/count?search=e2e-{tag}-"),
            None,
            &[200],
        )?;
        equal(&count, &json!(size), "Imported synthetic voters")?;
        self.electorate = size;
        self.tag = tag.clone();
        self.areas = AREA_KEYS[..areas]
            .iter()
            .map(|key| {
                let mut names: Vec<String> = voters
                    .iter()
                    .filter(|(_, area)| area == key)
                    .map(|(username, _)| username.clone())
                    .collect();
                names.sort();
                ((*key).to_string(), names)
            })
            .collect();
        self.voters = voters
            .into_iter()
            .take(5)
            .map(|(username, _)| username)
            .collect();
        ctx.info(format!(
            "Imported one election, one contest, two seats and {} synthetic voters ({imported:.1} seconds).",
            grouped(&count)
        ));
        self.measured(
            Metric::spread_time(metrics::VOTER_IMPORT, Unit::Seconds)
                .quantised(IMPORT_POLL_SECONDS),
            imported,
        );
        Ok(())
    }

    fn check_import(&mut self, ctx: &mut Ctx<'_>, limit: i64) -> Result<(), Failure> {
        let rows = Hasura::admin()?.query(
            "query ($event: uuid!) {
              areas: sequent_backend_area(where: {election_event_id: {_eq: $event}}) { id name }
              links: sequent_backend_area_contest(where: {election_event_id: {_eq: $event}}) { area_id contest_id }
              contests: sequent_backend_contest(where: {election_event_id: {_eq: $event}}) { id presentation }
              elections: sequent_backend_election(where: {election_event_id: {_eq: $event}}) { num_allowed_revotes presentation }
            }",
            json!({"event": self.event()?}),
        )?;
        let list = |value: &Json| value.as_array().cloned().unwrap_or_default();
        let name = |row: &Json| fixtures::display_name(row).map_or(Json::Null, |n| json!(n));
        let area = py::single(list(&self.document["areas"]))?;
        let areas = list(&rows["areas"]);
        let names: Vec<Json> = areas.iter().map(|row| row["name"].clone()).collect();
        equal(&json!(names), &json!([area["name"]]), "Imported areas")?;
        let links: Vec<Json> = list(&rows["links"])
            .iter()
            .map(|link| json!([link["area_id"], link["contest_id"]]))
            .collect();
        let area_id = areas.first().map_or(Json::Null, |row| row["id"].clone());
        equal(
            &json!(links),
            &json!([[area_id, self.contest.clone().unwrap_or_default()]]),
            "The area's contest",
        )?;
        let contest = py::single(list(&self.document["contests"]))?;
        let election = py::single(list(&self.document["elections"]))?;
        let titles: Vec<Json> = list(&rows["contests"]).iter().map(name).collect();
        equal(&json!(titles), &json!([name(&contest)]), "Contest title")?;
        let elections: Vec<Json> = list(&rows["elections"])
            .iter()
            .map(|row| json!([row["num_allowed_revotes"], name(row)]))
            .collect();
        equal(
            &json!(elections),
            &json!([[limit, name(&election)]]),
            "Election revote limit and title",
        )?;
        ctx.info(format!(
            "The import kept area {}, its contest and a revote limit of {limit}.",
            py::repr_str(&py::str(&area["name"]))
        ));
        Ok(())
    }

    fn check_receipts(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        equal(
            &json!(self.receipts.len()),
            &json!(self.voters.len()),
            "Receipts",
        )?;
        let event = self.event()?;
        for (index, (ballot, receipt)) in self.receipts.iter().enumerate() {
            let number = index + 1;
            equal(
                py::at(receipt, "election_event_id")?,
                &json!(event),
                &format!("Receipt {number} event"),
            )?;
            if receipt.get("content") != Some(py::at(ballot, "content")?) {
                return Err(assertion(format!(
                    "Receipt {number} does not hold the submitted ciphertext"
                )));
            }
            match signature_bytes(receipt.get("cast_ballot_signature")) {
                Some(bytes) if bytes.len() == 64 => {
                    if bytes.iter().all(|byte| *byte == 0) {
                        return Err(assertion(format!("Receipt {number} signature is all zero")));
                    }
                }
                _ => {
                    return Err(assertion(format!(
                        "Receipt {number} signature is not 64 bytes"
                    )))
                }
            }
        }
        ctx.info(format!(
            "{} receipts name the event, hold their ciphertext and a 64-byte signature.",
            self.receipts.len()
        ));
        Ok(())
    }

    fn completed(
        &self,
        ctx: &mut Ctx<'_>,
        table: &str,
        identifier: &str,
        description: &str,
        timeout: u64,
    ) -> Result<(), Failure> {
        // A benchmark sees the end of the work sooner.
        let interval = if self.bench.is_some() {
            POLL_SECONDS
        } else {
            3.0
        };
        let query = format!("query ($id: uuid!) {{ rows: {table}(where: {{id: {{_eq: $id}}}}) {{ execution_status }} }}");
        let admin = Hasura::admin()?;
        let mut last: Json = Json::Null;
        let waited = wait_until(
            ctx,
            description,
            |ctx| {
                let row = py::single(admin.rows(&query, json!({"id": identifier}))?)?;
                let status = row.get("execution_status").cloned().unwrap_or(Json::Null);
                if last != status {
                    ctx.info(format!("{description} reached {}.", py::str(&status)));
                    last = status.clone();
                }
                if status == json!("FAILED") || status == json!("CANCELLED") {
                    return Err(
                        assertion(format!("{description} ended in {}", py::str(&status))).into(),
                    );
                }
                Ok((status == json!("SUCCESS")).then_some(()))
            },
            timeout,
            interval,
        );
        match waited {
            Err(error) => match error.message.strip_prefix("TimeoutError: ") {
                Some(text) => Err(assertion(format!(
                    "{text}. Last observed status was {}.",
                    py::repr(&last)
                ))),
                None => Err(error),
            },
            ok => ok,
        }
    }

    fn generate_keys(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        let event = self.event()?;
        let started = Instant::now();
        let output = self.step(
            ctx,
            &[
                "start-key-ceremony",
                "--election-event-id",
                &event,
                "--threshold",
                "2",
                "--automatic",
            ],
        )?;
        let ceremony = StepCli::last_id(&output)?;
        self.completed(
            ctx,
            "sequent_backend_keys_ceremony",
            &ceremony,
            "Automatic key ceremony",
            600,
        )?;
        self.measured(
            Metric::capped_time(
                metrics::KEY_CEREMONY,
                Unit::Seconds,
                TICK_SECONDS + POLL_SECONDS,
            ),
            started.elapsed().as_secs_f64(),
        );
        let row = py::single(
            Hasura::admin()?
                .query(
                    "query ($id: uuid!) {
              keys: sequent_backend_keys_ceremony(where: {id: {_eq: $id}}) { threshold trustee_ids settings status }
            }",
                    json!({"id": ceremony}),
                )?["keys"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
        )?;
        let trustees: BTreeSet<String> = row["trustee_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .map(py::str)
            .collect();
        equal(
            &json!({"tuple": [row["threshold"], trustees.len(), py::at(py::at(&row, "settings")?, "policy")?]}),
            &json!({"tuple": [2, 2, "automated-ceremonies"]}),
            "Trustee quorum and policy",
        )?;
        if row["status"].get("public_key").is_none_or(is_falsy) {
            return Err(assertion("The completed ceremony supplied no public key"));
        }
        let mut reached: Vec<Json> = Vec::new();
        for trustee in py::at(py::at(&row, "status")?, "trustees")?
            .as_array()
            .into_iter()
            .flatten()
        {
            reached.push(json!([
                py::at(trustee, "name")?,
                py::at(trustee, "status")?
            ]));
        }
        reached.sort_by_key(|pair| (py::str(&pair[0]), py::str(&pair[1])));
        let expected: Vec<Json> = TRUSTEES
            .iter()
            .map(|name| json!([name, "KEY_GENERATED"]))
            .collect();
        equal(
            &Json::Array(reached),
            &Json::Array(expected),
            "Trustee confirmations",
        )
    }

    fn set_voting(&self, ctx: &mut Ctx<'_>, status: &str) -> Result<(), Failure> {
        let event = self.event()?;
        self.step(
            ctx,
            &[
                "update-event-voting-status",
                "--election-event-id",
                &event,
                "--voting-status",
                status,
                "--voting-channel",
                "ONLINE",
            ],
        )?;
        let rows = Hasura::admin()?.query(
            "query ($event: uuid!) {
              events: sequent_backend_election_event(where: {id: {_eq: $event}}) { status }
              elections: sequent_backend_election(where: {election_event_id: {_eq: $event}}) { status }
            }",
            json!({"event": event}),
        )?;
        for scope in ["events", "elections"] {
            let mut statuses = Vec::new();
            for row in rows[scope].as_array().into_iter().flatten() {
                statuses.push(py::at(py::at(row, "status")?, "voting_status")?.clone());
            }
            equal(
                &Json::Array(statuses),
                &json!([status]),
                &format!("Online voting status on {scope}"),
            )?;
        }
        Ok(())
    }

    fn cast_ballots(&mut self, ctx: &mut Ctx<'_>, ballots: &[String]) -> Result<(), Failure> {
        equal(
            &json!(ballots.len()),
            &json!(self.voters.len()),
            "Number of ballots specified",
        )?;
        let (portal, cli) = (self.portal()?, self.cli()?);
        let (event, election, contest) = (
            self.event()?,
            self.election.clone().unwrap_or_default(),
            self.contest.clone().unwrap_or_default(),
        );
        let mut receipts: BTreeSet<String> = BTreeSet::new();
        let mut cast = Vec::new();
        let storage = origin(&client::s3_url()?);
        for (voter, choices) in self.voters.iter().zip(ballots) {
            let (ballot, receipt) = Self::cast_one(
                ctx,
                (portal, cli, &storage),
                (&event, &election, &contest),
                voter,
                choices,
                receipts.len() + 1,
            )?;
            receipts.insert(py::str(py::at(&receipt, "ballot_id")?));
            cast.push((ballot, receipt));
        }
        self.receipts = cast;
        equal(
            &json!(receipts.len()),
            &json!(ballots.len()),
            "Distinct accepted receipts",
        )?;
        ctx.info(format!(
            "{} different voters received distinct ballot receipts.",
            receipts.len()
        ));
        Ok(())
    }

    /// One voter signs in, encrypts `choices` with the published style and
    /// casts it; the ballot and its receipt, checked against the voter's own
    /// stored ballot.
    fn cast_one(
        ctx: &mut Ctx<'_>,
        (portal, cli, storage): (&Portal, &StepCli, &(String, String)),
        (event, election, contest): (&str, &str, &str),
        voter: &str,
        choices: &str,
        number: usize,
    ) -> Result<(Json, Json), Failure> {
        let token = portal.login(ctx, voter)?;
        let files = py::at(
            py::at(&portal.status(&token)?, "get_ballot_files_urls")?,
            "files",
        )?
        .as_array()
        .cloned()
        .unwrap_or_default();
        equal(
            &json!(files.len()),
            &json!(1),
            &format!("Published ballot styles for voter {number}"),
        )?;
        for name in ["event_url", "style_url"] {
            let url = py::str(py::at(py::at(&files[0], "urls")?, name)?);
            if origin(&url) != *storage {
                return Err(assertion(format!(
                    "Ballot file {name} is not served by the event's object storage"
                )));
            }
        }
        let (style, _) = Portal::ballot_style(&files[0])?;
        let marks = choices.split(',').map(str::to_string).collect();
        let ballot = Portal::encrypt(ctx, cli, &style, &[(contest.to_string(), marks)])?;
        equal(
            py::at(&ballot, "electionId")?,
            &json!(election),
            "Encrypted ballot election",
        )?;
        let (receipt, errors) = Portal::cast(&token, &ballot)?;
        let refused = errors.as_ref().is_some_and(|e| !is_falsy(e));
        let Some(receipt) = receipt.filter(|r| !refused && !is_falsy(r)) else {
            return Err(assertion(format!(
                "Ballot {number} was refused: {}",
                errors.as_ref().map_or_else(|| "None".into(), py::str)
            )));
        };
        equal(
            py::at(&receipt, "election_id")?,
            &json!(election),
            "Receipt election",
        )?;
        equal(
            py::at(&receipt, "ballot_id")?,
            py::at(&ballot, "ballotId")?,
            "Receipt ballot",
        )?;
        let mut own = Vec::new();
        for vote in py::at(&portal.status(&token)?, "cast_votes")?
            .as_array()
            .into_iter()
            .flatten()
        {
            own.push(json!([
                py::at(vote, "id")?,
                py::at(vote, "election_event_id")?,
                py::at(vote, "election_id")?,
                py::at(vote, "status")?
            ]));
        }
        let expected = json!([[py::at(&receipt, "id")?, event, election, "valid"]]);
        equal(&Json::Array(own), &expected, "Voter's stored ballot")?;
        Ok((ballot, receipt))
    }

    /// In every area, the first voters (in byte order) cast one ballot of each
    /// kind of `mix`, and step-cli copies each into the ballot box for the
    /// next voters until the area has `count` of that kind.
    fn cast_mix(&mut self, ctx: &mut Ctx<'_>, mix: &[(String, i64)]) -> Result<(), Failure> {
        let per_area: i64 = mix.iter().map(|(_, count)| count).sum();
        let (event, election, contest) = (
            self.event()?,
            self.election.clone().unwrap_or_default(),
            self.contest.clone().unwrap_or_default(),
        );
        let storage = origin(&client::s3_url()?);
        let realm = event_realm(&event)?;
        let directory = self.cli()?.directory.join("duplicates");
        self.write_duplicate_config(&directory, &realm, &event)?;
        let inserted_pattern =
            regex::Regex::new(r"Inserted (\d+) duplicate votes").expect("a valid pattern");
        let stored = self.storage(&[Store::BallotBox])?;
        let started = Instant::now();
        let mut ballots = 0;
        for (key, voters) in &self.areas {
            if per_area > voters.len() as i64 {
                return Err(Failure::fail(format!(
                    "Area {key} has {} voters, fewer than the {per_area} ballots of the mix",
                    voters.len()
                )));
            }
            let slices = copy_slices(mix);
            for (index, ((choices, _), (offset, copies))) in mix.iter().zip(slices).enumerate() {
                let (_, receipt) = Self::cast_one(
                    ctx,
                    (self.portal()?, self.cli()?, &storage),
                    (&event, &election, &contest),
                    &voters[index],
                    choices,
                    index + 1,
                )?;
                ballots += 1;
                if copies == 0 {
                    continue;
                }
                let source = py::str(py::at(&receipt, "id")?);
                let output = self.cli()?.run(
                    ctx,
                    &[
                        "step".into(),
                        "duplicate-votes".into(),
                        "--working-directory".into(),
                        directory.to_string_lossy().into_owned(),
                        "--num-votes".into(),
                        copies.to_string(),
                        "--ballot-id".into(),
                        source,
                        "--username-prefix".into(),
                        format!("e2e-{}-{}", self.tag, key.to_lowercase()),
                        "--offset".into(),
                        offset.to_string(),
                    ],
                    true,
                )?;
                let inserted = inserted_pattern
                    .captures(&output.1)
                    .and_then(|found| found[1].parse::<i64>().ok());
                equal(
                    &json!(inserted),
                    &json!(copies),
                    &format!("Copies of {choices} in area {key}"),
                )?;
                ballots += copies;
            }
        }
        self.ballots = ballots;
        let filled = started.elapsed().as_secs_f64();
        ctx.info(format!(
            "{} ballots reached the ballot box of {} areas in {filled:.0} seconds.",
            grouped(&json!(ballots)),
            self.areas.len(),
        ));
        self.measured(
            Metric::spread_time(metrics::BALLOT_BOX_FILL, Unit::Seconds),
            filled,
        );
        self.stored(&stored, &[Store::BallotBox], ballots)?;
        Ok(())
    }

    /// The `external_config.json` step-cli's `duplicate-votes` reads.
    fn write_duplicate_config(
        &self,
        directory: &std::path::Path,
        realm: &str,
        event: &str,
    ) -> Result<(), Failure> {
        let config = json!({
            "election_event_json_file": "",
            "realm_name": realm,
            "tenant_id": client::tenant_id()?,
            "election_event_id": event,
            "area_id": "",
            "election_id": self.election.clone().unwrap_or_default(),
            "generate_voters": {
                "csv_file_name": "", "fields": [], "excluded_columns": [], "email_prefix": "",
                "domain": "", "sequence_email_number": false, "sequence_start_number": 0,
                "voter_password": "", "password_salt": "", "hashed_password": "",
                "overseas_reference": "", "min_age": 0, "max_age": 0,
                "authorized_elections_count": 0, "email_verified": false,
            },
            "duplicate_votes": {"row_id_to_clone": ""},
            "generate_applications": {"applicant_data": {}, "annotations": {}},
        });
        std::fs::create_dir_all(directory)
            .and_then(|()| {
                std::fs::write(directory.join("external_config.json"), py::dumps(&config))
            })
            .map_err(|error| client::named("OSError", error))
    }

    fn tally(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        self.set_voting(ctx, "CLOSED")?;
        let event = self.event()?;
        let stored = self.storage(&[Store::BulletinBoard])?;
        let started = Instant::now();
        let session = StepCli::last_id(&self.step(
            ctx,
            &[
                "start-tally",
                "--election-event-id",
                &event,
                "--tally-type",
                "ELECTORAL_RESULTS",
            ],
        )?)?;
        self.completed(
            ctx,
            "sequent_backend_tally_session",
            &session,
            "Electoral results tally",
            900.max(u64::try_from(self.electorate / 40).unwrap_or(0)),
        )?;
        let seconds = started.elapsed().as_secs_f64();
        self.tally_succeeded = Some(Instant::now());
        ctx.info(format!("The tally took {seconds:.1} seconds."));
        self.measured(
            Metric::capped_time(metrics::TALLY, Unit::Seconds, TICK_SECONDS + POLL_SECONDS),
            seconds,
        );
        let ballots = self.ballots;
        if let Some(case) = self.bench.as_mut() {
            case.tallied(seconds, ballots);
        }
        if self.ballots > 0 {
            let per_ballot = 1000.0 / self.ballots as f64;
            self.measured(
                Metric::capped_time(
                    metrics::TALLY_PER_BALLOT,
                    Unit::Milliseconds,
                    (TICK_SECONDS + POLL_SECONDS) * per_ballot,
                ),
                seconds * per_ballot,
            );
        }
        let ballots = self.ballots;
        self.stored(&stored, &[Store::BulletinBoard], ballots)?;
        if self.bench.is_some() {
            self.tally_phases(ctx, &session)?;
        }
        let admin = Hasura::admin()?;
        let execution = py::single(
            admin.query(
                "query ($session: uuid!) {
              executions: sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $session},
                results_event_id: {_is_null: false}}, order_by: {current_message_id: desc}, limit: 1) { results_event_id }
            }",
                json!({"session": session}),
            )?["executions"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
        )?;
        self.results = Some(admin.query(
            "query ($result: uuid!, $contest: uuid!) {
              contests: sequent_backend_results_contest(where: {results_event_id: {_eq: $result}, contest_id: {_eq: $contest}}) {
                eligible: elegible_census total_votes total_valid_votes total_blank_votes total_invalid_votes
              }
              candidates: sequent_backend_results_contest_candidate(where: {results_event_id: {_eq: $result}, contest_id: {_eq: $contest}}) {
                candidate_id cast_votes winning_position
              }
            }",
            json!({"result": py::at(&execution, "results_event_id")?, "contest": self.contest}),
        )?);
        self.results_event = Some(py::str(py::at(&execution, "results_event_id")?));
        Ok(())
    }

    /// Records `value` of `metric` when the case is a benchmark that measures it.
    fn measured(&mut self, metric: Metric, value: f64) {
        if let Some(case) = self.bench.as_mut() {
            case.record(metric, value);
        }
    }

    /// The sizes of `stores` the benchmark measures; nothing outside a benchmark.
    fn storage(&self, stores: &[Store]) -> Result<BTreeMap<&'static str, u64>, Failure> {
        let mut sizes = BTreeMap::new();
        let Some(case) = self.bench.as_ref() else {
            return Ok(sizes);
        };
        for store in stores {
            if !case.profile.measures(store.metric()) {
                continue;
            }
            let size = benchmark_storage::size(*store, &self.event()?).map_err(|error| {
                Failure::fail(format!("Could not size the {}: {error:#}", store.metric()))
            })?;
            if let Some(size) = size {
                sizes.insert(store.metric(), size);
            }
        }
        Ok(sizes)
    }

    /// Records the bytes per ballot `stores` grew by since `before`.
    fn stored(
        &mut self,
        before: &BTreeMap<&'static str, u64>,
        stores: &[Store],
        ballots: i64,
    ) -> Result<(), Failure> {
        if before.is_empty() {
            return Ok(());
        }
        let after = self.storage(stores)?;
        for (metric, value) in benchmark_case::storage_metrics(before, &after, ballots) {
            self.measured(metric, value);
        }
        Ok(())
    }

    /// Records the tally's mixing, decryption and results per ballot, from the
    /// executions the tally session appended.
    fn tally_phases(&mut self, ctx: &mut Ctx<'_>, session: &str) -> Result<(), Failure> {
        let executions = Hasura::admin()?.rows(
            "query ($session: uuid!) {
              rows: sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $session}},
                order_by: {created_at: asc}) { created_at status results_event_id }
            }",
            json!({"session": session}),
        )?;
        let phases = benchmark_case::phases(&executions);
        ctx.info(format!(
            "The tally session appended {} executions: mixing took {}, decryption {} and the results {}.",
            executions.len(),
            seconds_or_unseen(phases.mixing),
            seconds_or_unseen(phases.decryption),
            seconds_or_unseen(phases.results)
        ));
        for (metric, value) in benchmark_case::phase_metrics(&phases, self.ballots) {
            self.measured(metric, value);
        }
        Ok(())
    }

    /// Waits for the tally's results documents (the PDFs' archive) and records
    /// how long after the tally's success the driver first saw them. Their
    /// document's `created_at` is not used: the post-tally task stores it in a
    /// transaction opened before it renders the PDFs.
    fn results_documents(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        let (Some(result), Some(succeeded)) = (self.results_event.clone(), self.tally_succeeded)
        else {
            return Err(Failure::fail("No tally has succeeded"));
        };
        let admin = Hasura::admin()?;
        let stored = || -> Result<bool, Failure> {
            let row = py::single(admin.rows(
                "query ($id: uuid!) { rows: sequent_backend_results_event(where: {id: {_eq: $id}}) { documents } }",
                json!({"id": result}),
            )?)?;
            Ok(row["documents"]["tar_gz_pdfs"].is_string())
        };
        if stored()? {
            let reason = format!(
                "the results documents were already stored when first checked, {:.1} seconds \
                 after the tally's success was seen, so their time is part of the tally's",
                succeeded.elapsed().as_secs_f64()
            );
            ctx.info(format!("Not recorded: {reason}."));
            if let Some(case) = self.bench.as_mut() {
                case.excuse(metrics::RESULTS_DOCUMENTS, reason);
            }
            return Ok(());
        }
        wait_until(
            ctx,
            "The results documents",
            |_| Ok(stored()?.then_some(())),
            RESULTS_DOCUMENTS_TIMEOUT,
            RESULTS_DOCUMENTS_POLL,
        )?;
        let seconds = succeeded.elapsed().as_secs_f64();
        ctx.info(format!(
            "The results documents were stored {seconds:.1} seconds after the tally succeeded."
        ));
        self.measured(
            Metric::capped_time(
                metrics::RESULTS_DOCUMENTS,
                Unit::Seconds,
                TICK_SECONDS + RESULTS_DOCUMENTS_POLL,
            ),
            seconds,
        );
        Ok(())
    }

    /// Casts under load (see [`cast_load`]) with every voter of the election.
    fn cast_load(&mut self, ctx: &mut Ctx<'_>, plan: Plan) -> Result<(), Failure> {
        let contest = self.contest.clone().unwrap_or_default();
        let encrypting = Instant::now();
        let mut voters = Vec::new();
        let mut ballots = Vec::new();
        // Each area has its own ballot style, so its voters' ballots are encrypted with it.
        for (_, members) in &self.areas {
            let first = members
                .first()
                .ok_or_else(|| Failure::fail("An area has no voters"))?;
            let portal = self.portal()?;
            let token = portal.login(ctx, first)?;
            let files = py::at(
                py::at(&portal.status(&token)?, "get_ballot_files_urls")?,
                "files",
            )?
            .as_array()
            .cloned()
            .unwrap_or_default();
            let file = files
                .first()
                .ok_or_else(|| assertion("The voter has no published ballot style"))?;
            let (style, _) = Portal::ballot_style(file)?;
            let choices = Portal::choices(
                &style,
                &[(contest.clone(), vec!["Alice".into(), "Bob".into()])],
            )?;
            ballots.extend(encrypt_ballots(
                self.cli()?,
                &style,
                &choices,
                members.len(),
            )?);
            voters.extend(members.iter().cloned());
        }
        if voters.is_empty() {
            return Err(Failure::fail("The election has no voters"));
        }
        ctx.info(format!(
            "Encrypted {} ballots in {:.0} seconds.",
            ballots.len(),
            encrypting.elapsed().as_secs_f64()
        ));
        let stored = self.storage(&[Store::BallotBox, Store::ElectoralLog])?;
        let outcome = cast_load::run(self.portal()?, &voters, &ballots, &plan);
        let ms =
            |value: Option<f64>| value.map_or_else(|| "none".to_string(), |v| format!("{v:.0} ms"));
        ctx.info(format!(
            "{} voters at a time cast {} accepted ballots, {} of them in the {} measured seconds: \
             {:.1} per second, cast latency p50 {} and p99 {}, login p50 {}.",
            plan.concurrency,
            outcome.accepted,
            outcome.counted,
            plan.measured.as_secs(),
            outcome.casts_per_second,
            ms(outcome.cast_p50_ms),
            ms(outcome.cast_p99_ms),
            ms(outcome.login_p50_ms)
        ));
        for (metric, value) in benchmark_case::load_metrics(&outcome) {
            self.measured(metric, value);
        }
        let accepted = i64::try_from(outcome.accepted).unwrap_or(0);
        self.stored(&stored, &[Store::BallotBox, Store::ElectoralLog], accepted)?;
        self.load = Some(plan);
        // Every accepted cast is in the ballot box, and nothing else is: the
        // election is new, so its box held nothing before the load.
        let boxed = self.ballot_box_count()?;
        let case = self
            .bench
            .as_mut()
            .ok_or_else(|| Failure::fail("Casting under load is a benchmark: start one first"))?;
        if outcome.counted == 0 {
            case.fail_with(format!(
                "No accepted cast completed in the {} measured seconds: the load measured nothing",
                plan.measured.as_secs()
            ));
        }
        if boxed != accepted {
            case.fail_with(format!(
                "The ballot box holds {boxed} ballots of the election after the load, but {accepted} casts were accepted"
            ));
        }
        if !outcome.failures.is_empty() {
            let shown: Vec<&str> = outcome
                .failures
                .iter()
                .take(5)
                .map(String::as_str)
                .collect();
            case.fail_with(format!(
                "{} casts failed under load, e.g.:\n{}",
                outcome.failures.len(),
                shown.join("\n")
            ));
        }
        if outcome.exhausted {
            case.fail_with(format!(
                "The {} voters ran out before the measured window closed: raise the electorate",
                voters.len()
            ));
        }
        Ok(())
    }

    /// The ballots of the election in the ballot box. OVCS: the
    /// administrator's election statistics, voters by channel (one ballot
    /// each in a load); release 10.1: the election's valid
    /// `sequent_backend_cast_vote` rows.
    fn ballot_box_count(&self) -> Result<i64, Failure> {
        let election = self
            .election
            .clone()
            .ok_or_else(|| Failure::fail("No election was created"))?;
        let event = self.event()?;
        if super::product::is_ovcs()? {
            let today = chrono::Local::now().date_naive();
            let token = super::journeys::voting::admin_token()?;
            let stats = Hasura::with_token(&token, Some("admin-dashboard-view")).query(
                "query ($object: ElectionStatsInput!) {
                  getElectionStats(object: $object) { voters_by_channel { channel count } }
                }",
                json!({"object": {
                    "election_event_id": event,
                    "election_id": election,
                    "start_date": (today - chrono::Days::new(1)).to_string(),
                    "end_date": (today + chrono::Days::new(1)).to_string(),
                    "user_timezone": "UTC",
                }}),
            )?;
            return Ok(
                py::at(py::at(&stats, "getElectionStats")?, "voters_by_channel")?
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|row| row["count"].as_i64())
                    .sum(),
            );
        }
        let rows = Hasura::admin()?.query(
            "query ($election: uuid!) {
              votes: sequent_backend_cast_vote_aggregate(where: {election_id: {_eq: $election},
                status: {_eq: \"valid\"}}) { aggregate { count } }
            }",
            json!({"election": election}),
        )?;
        rows["votes"]["aggregate"]["count"]
            .as_i64()
            .ok_or_else(|| Failure::fail("Hasura gave no count of the election's cast votes"))
    }

    /// Judges and records the case's benchmark.
    fn finish_benchmark(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        let case = self
            .bench
            .take()
            .ok_or_else(|| Failure::fail("This case started no benchmark"))?;
        let shape = benchmark_case::shape(self.electorate, self.areas.len(), self.load.as_ref());
        case.finish(ctx, &shape)
    }
}

// ----- Keywords ---------------------------------------------------------------------------------

fn on(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut PluralityElection, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    ctx.on::<PluralityElection>(|me, ctx| f(me, ctx).map(|()| Value::None))
}

fn integer(args: &Args, name: &str) -> Result<i64, Failure> {
    let value = match args.kwargs.get(name) {
        Some(value) => value,
        None => args.get(name)?,
    };
    py::int(value).map_err(|_| {
        Failure::fail(format!(
            "ValueError: Argument '{name}' got value {} that cannot be converted to integer.",
            py::repr_str(&value.to_robot_string())
        ))
    })
}

fn kw_create(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let size = integer(args, "size")?;
    on(ctx, |me, ctx| me.create_election(ctx, size, 1))
}

fn kw_create_areas(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let size = integer(args, "size")?;
    let areas = usize::try_from(integer(args, "areas")?)
        .map_err(|_| Failure::fail("The number of areas cannot be negative"))?;
    on(ctx, |me, ctx| me.create_election(ctx, size, areas))
}

fn kw_cast_mix(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let entries: Vec<String> = args.varargs.iter().map(Value::to_robot_string).collect();
    let mix = ballot_mix(&entries)?;
    on(ctx, |me, ctx| me.cast_mix(ctx, &mix))
}

fn kw_start_benchmark(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let profile = Profile::parse(&args.get("profile")?.to_robot_string())?;
    let name = ctx.test_name().unwrap_or_default();
    on(ctx, |me, ctx| {
        let case = Case::start(profile, &name);
        let before = case.before();
        ctx.info(format!(
            "Before the case {}; the runner signs {:.0} Ed25519 signatures per second on one core \
             and {:.0} on all.",
            before.quiet.describe(),
            before.rates.single,
            before.rates.multi
        ));
        me.bench = Some(case);
        Ok(())
    })
}

fn kw_finish_benchmark(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, PluralityElection::finish_benchmark)
}

fn kw_results_documents(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, PluralityElection::results_documents)
}

fn kw_cast_load(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let seconds = |name: &str| {
        integer(args, name).and_then(|value| {
            u64::try_from(value)
                .ok()
                .filter(|value| *value > 0)
                .map(Duration::from_secs)
                .ok_or_else(|| {
                    Failure::fail(format!("{name} must be a positive number of seconds"))
                })
        })
    };
    let plan = Plan {
        concurrency: usize::try_from(integer(args, "voters")?)
            .ok()
            .filter(|voters| *voters > 0)
            .ok_or_else(|| Failure::fail("At least one voter must cast at a time"))?,
        measured: seconds("seconds")?,
        warm_up: seconds("warmup")?,
    };
    on(ctx, |me, ctx| me.cast_load(ctx, plan))
}

fn kw_import(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let limit = integer(args, "limit")?;
    on(ctx, |me, ctx| me.check_import(ctx, limit))
}

fn kw_receipts(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, PluralityElection::check_receipts)
}

fn kw_keys(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, PluralityElection::generate_keys)
}

fn kw_open(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        let event = me.event()?;
        me.step(ctx, &["publish", "--election-event-id", &event])?;
        me.set_voting(ctx, "OPEN")
    })
}

fn kw_cast(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let ballots: Vec<String> = args.varargs.iter().map(Value::to_robot_string).collect();
    on(ctx, |me, ctx| me.cast_ballots(ctx, &ballots))
}

fn kw_tally(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, PluralityElection::tally)
}

fn kw_turnout(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (valid, blank, invalid) = (
        integer(args, "valid")?,
        integer(args, "blank")?,
        integer(args, "invalid")?,
    );
    on(ctx, |me, ctx| {
        let totals = me.check_turnout(valid, blank, invalid)?;
        ctx.info(format!(
            "The tally recorded {} ballots from {} eligible voters. It classified {} as valid, including {} blank. \
             It classified {} as invalid.",
            py::str(&totals["total_votes"]),
            grouped(&totals["eligible"]),
            py::str(&totals["total_valid_votes"]),
            py::str(&totals["total_blank_votes"]),
            py::str(&totals["total_invalid_votes"])
        ));
        Ok(())
    })
}

fn kw_candidates(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = args
        .kwargs
        .keys()
        .map(|name| Ok((name.clone(), json!(integer(args, name)?))))
        .collect::<Result<Map<String, Json>, Failure>>()?;
    on(ctx, |me, ctx| {
        let rows = py::at(me.results()?, "candidates")?
            .as_array()
            .cloned()
            .unwrap_or_default();
        equal(
            &json!(rows.len()),
            &json!(expected.len()),
            "Candidate result rows",
        )?;
        let mut totals = Map::new();
        for row in &rows {
            totals.insert(
                py::str(&me.name_of(&row["candidate_id"])?),
                row["cast_votes"].clone(),
            );
        }
        equal(
            &Json::Object(totals.clone()),
            &Json::Object(expected),
            "Persisted candidate totals",
        )?;
        let mut names: Vec<&String> = totals.keys().collect();
        names.sort();
        let shown: Vec<String> = names
            .iter()
            .map(|name| format!("{name} {}", py::str(&totals[*name])))
            .collect();
        ctx.info(format!("Candidate totals were {}.", shown.join(", ")));
        Ok(())
    })
}

fn kw_winners(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected: Vec<Json> = args
        .varargs
        .iter()
        .enumerate()
        .map(|(index, name)| json!([index + 1, name.to_robot_string()]))
        .collect();
    on(ctx, |me, ctx| {
        let mut winners: Vec<(i64, String, Json)> = Vec::new();
        for row in py::at(me.results()?, "candidates")?
            .as_array()
            .into_iter()
            .flatten()
        {
            if !row["winning_position"].is_null() {
                let name = me.name_of(&row["candidate_id"])?;
                winners.push((
                    row["winning_position"].as_i64().unwrap_or(0),
                    py::str(&name),
                    json!([row["winning_position"], name]),
                ));
            }
        }
        winners.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        let actual: Vec<Json> = winners.iter().map(|(_, _, pair)| pair.clone()).collect();
        equal(
            &Json::Array(actual),
            &Json::Array(expected),
            "Persisted winner positions",
        )?;
        let shown: Vec<String> = winners
            .iter()
            .map(|(rank, name, _)| format!("{name} (seat {rank})"))
            .collect();
        ctx.info(format!("The recorded winners were {}.", shown.join(", ")));
        Ok(())
    })
}

fn kw_cleanup(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, _| {
        if let Some(cli) = me.cli.take() {
            cli.close();
        }
        Ok(())
    })
}

/// The library definition.
pub fn library() -> LibraryDef {
    LibraryDef {
        name: "PluralityElection".into(),
        scope: Scope::Test,
        create: || Box::new(PluralityElection::default()),
        keywords: vec![
            KeywordDef::native("a two-seat plurality-at-large election with ${size} eligible voters", &[], kw_create),
            KeywordDef::native(
                "a two-seat plurality-at-large election with ${size} eligible voters in ${areas} areas",
                &[],
                kw_create_areas,
            ),
            KeywordDef::native(
                "the import should keep the area, the area's contest, the titles and a revote limit of ${limit}",
                &[],
                kw_import,
            ),
            KeywordDef::native(
                "every receipt should name the event, hold the submitted ciphertext and carry a cast signature",
                &[],
                kw_receipts,
            ),
            KeywordDef::native("two trustees complete the automatic key ceremony", &[], kw_keys),
            KeywordDef::native("the administrator publishes the ballot and opens online voting", &[], kw_open),
            KeywordDef::native("five different voters cast these ballots", &["*ballots"], kw_cast),
            KeywordDef::native("the voters of every area cast these ballots", &["*mix"], kw_cast_mix),
            KeywordDef::native("the administrator closes voting and completes the tally", &[], kw_tally),
            KeywordDef::native(
                "there should be ${valid} valid ballots, ${blank} blank ballots and ${invalid} invalid ballots",
                &[],
                kw_turnout,
            ),
            KeywordDef::native("the candidate totals should be", &["**expected"], kw_candidates),
            KeywordDef::native("the elected candidates in order should be", &["*expected"], kw_winners),
            KeywordDef::native("this case is the ${profile} benchmark", &[], kw_start_benchmark),
            KeywordDef::native(
                "every benchmark of this case should be within its recorded runs",
                &[],
                kw_finish_benchmark,
            ),
            KeywordDef::native("the results documents should be generated", &[], kw_results_documents),
            KeywordDef::native(
                "${voters} voters at a time cast ballots for ${seconds} seconds after a ${warmup}-second warm-up",
                &[],
                kw_cast_load,
            ),
            KeywordDef::native("remove the local voter fixture and CLI session", &[], kw_cleanup),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_censuses_wait_longer_for_their_import() {
        assert_eq!(import_wait_seconds(1_000), 300);
        assert_eq!(import_wait_seconds(100_000), 4_000);
    }

    #[test]
    fn a_ballot_mix_names_choices_and_counts() {
        let mix = ballot_mix(&["Alice,Bob=4000".into(), " Carol = 1 ".into()]).unwrap();
        assert_eq!(
            mix,
            [("Alice,Bob".to_string(), 4000), ("Carol".to_string(), 1)]
        );
        assert!(ballot_mix(&["Alice".into()]).is_err());
        assert!(ballot_mix(&["Alice=many".into()]).is_err());
        assert!(ballot_mix(&["Alice=0".into()]).is_err());
    }

    #[test]
    fn copies_follow_the_voters_who_cast_the_originals_without_overlap() {
        let mix = ballot_mix(&["A=4".into(), "B=1".into(), "C=3".into()]).unwrap();
        // Voters 0, 1 and 2 cast the originals; 3..6 copy A, none copy B, 6..8 copy C.
        assert_eq!(copy_slices(&mix), [(3, 3), (6, 0), (6, 2)]);
    }

    #[test]
    fn python_formatting() {
        assert_eq!(grouped(&json!(1234567)), "1,234,567");
        assert_eq!(grouped(&json!(12)), "12");
        assert_eq!(
            repr(&json!({"tuple": [2, 2, "automated-ceremonies"]})),
            "(2, 2, 'automated-ceremonies')"
        );
        assert_eq!(
            repr(&json!([[1, "Alice"], [2, "Bob"]])),
            "[(1, 'Alice'), (2, 'Bob')]"
        );
    }

    /// From test_turnout.py `test_two_blanks_are_already_among_the_three_valid_votes`.
    #[test]
    fn two_blanks_are_already_among_the_three_valid_votes() {
        let mut stored = json!({
            "eligible": 5,
            "total_votes": 4,
            "total_valid_votes": 3,
            "total_blank_votes": 2,
            "total_invalid_votes": 1,
        });
        let mut election = PluralityElection {
            electorate: 5,
            results: Some(json!({"contests": [stored.clone()]})),
            ..PluralityElection::default()
        };
        assert!(election.check_turnout(3, 2, 1).is_ok());

        stored["total_votes"] = json!(6);
        election.results = Some(json!({"contests": [stored]}));
        let failure = election.check_turnout(3, 2, 1).unwrap_err();
        assert!(
            failure
                .message
                .starts_with("Persisted ballot totals: expected"),
            "{}",
            failure.message
        );
    }
}
