// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Native election stories, run only inside the bootstrapped disposable Compose driver.
mod access;
mod authoring;
mod channels;
mod contracts;
mod downloads;
mod fixture;
mod import_checks;
mod period;
#[path = "../plurality_evidence/mod.rs"]
mod plurality_evidence;
mod portal;
mod revote;
mod setup;

use anyhow::{bail, ensure, Context, Result};
use plurality_evidence::{Candidate, Check, Failure, Observed};
use reqwest::{blocking::Client, redirect::Policy};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use uuid::Uuid;

const HASURA: &str = "http://graphql-engine:8080/v1/graphql";
const KEYCLOAK: &str = "http://keycloak:8090";
const PORTAL: &str = "http://localhost:3000";
const S3: &str = "http://minio:9000";
const OUT: &str = "/out/explorer";
const CHECKPOINT: &str = "/opt/step-e2e/bin/step-election-checkpoint";

fn array(value: &Value) -> Result<&[Value]> {
    value
        .as_array()
        .map(Vec::as_slice)
        .context("Expected array")
}
fn one(value: &Value) -> Result<&Value> {
    let [row] = array(value)? else {
        bail!("Expected exactly one row")
    };
    Ok(row)
}
fn text(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| !s.is_empty())
        .context("Expected nonempty string")
}

fn safe_failure(error: &anyhow::Error, fallback: Check) -> Failure {
    if let Some(failure) = error.downcast_ref::<Failure>() {
        return if matches!(failure.check, Check::Stage) {
            Failure {
                check: fallback,
                ..*failure
            }
        } else {
            *failure
        };
    }
    let actual = error
        .downcast_ref::<reqwest::Error>()
        .map_or(Observed::Unavailable, |http| {
            if let Some(status) = http.status() {
                Observed::HttpStatus(status.as_u16())
            } else if http.is_timeout() {
                Observed::Timeout
            } else if http.is_decode() {
                Observed::InvalidResponse
            } else {
                Observed::RequestFailed
            }
        });
    Failure::new(fallback, actual)
}

fn phase<T>(result: Result<T>, check: Check) -> Result<T> {
    result.map_err(|err| safe_failure(&err, check).into())
}

fn expect_rows(value: Option<&Value>, count: usize, check: Check) -> Result<&[Value]> {
    let rows = value
        .and_then(Value::as_array)
        .ok_or_else(|| Failure::new(check, Observed::kind(value)))?;
    if rows.len() != count {
        return Err(Failure::new(check, Observed::count(rows.len() as u64)).into());
    }
    Ok(rows)
}

fn expect_count(value: Option<&Value>, expected: u64, check: Check) -> Result<()> {
    match value.and_then(Value::as_u64) {
        Some(count) if count == expected => Ok(()),
        Some(count) => Err(Failure::new(check, Observed::count(count)).into()),
        None => Err(Failure::new(check, Observed::kind(value)).into()),
    }
}

fn verify_turnout(results: &Value, electorate: usize) -> Result<()> {
    let rows = expect_rows(results.get("contests"), 1, Check::ContestRows)?;
    for (field, number, check) in [
        (
            "eligible",
            electorate as u64,
            Check::Electorate(electorate as u16),
        ),
        ("total_votes", 5, Check::TotalBallots),
        ("total_valid_votes", 5, Check::ValidBallots),
        ("total_blank_votes", 0, Check::BlankBallots),
        ("total_invalid_votes", 0, Check::InvalidBallots),
    ] {
        expect_count(rows[0].get(field), number, check)?;
    }
    Ok(())
}

fn named_rows<'a>(
    results: &'a Value,
    names: &BTreeMap<String, String>,
) -> Result<Vec<(Candidate, &'a Value)>> {
    let rows = expect_rows(results.get("candidates"), 3, Check::CandidateRows)?;
    let mut seen = HashSet::new();
    rows.iter()
        .map(|row| {
            let name = row["candidate_id"]
                .as_str()
                .and_then(|id| names.get(id))
                .map(String::as_str);
            let candidate = Candidate::ALL
                .into_iter()
                .find(|c| Some(c.name()) == name)
                .ok_or_else(|| Failure::new(Check::CandidateRoster, Observed::Mismatch))?;
            if !seen.insert(candidate.name()) {
                return Err(Failure::new(Check::CandidateRoster, Observed::Duplicate).into());
            }
            Ok((candidate, row))
        })
        .collect()
}

fn verify_winners(rows: &[(Candidate, &Value)]) -> Result<()> {
    for (candidate, row) in rows {
        let position = row.get("winning_position");
        let check = Check::WinnerPosition(*candidate);
        if let Some(expected) = candidate.position() {
            expect_count(position, expected, check)?;
        } else if position != Some(&Value::Null) {
            let actual = position
                .and_then(Value::as_u64)
                .map(Observed::count)
                .unwrap_or_else(|| Observed::kind(position));
            return Err(Failure::new(check, actual).into());
        }
    }
    Ok(())
}

fn last_id(output: &str) -> Result<String> {
    output
        .split(|c: char| !c.is_ascii_hexdigit() && c != '-')
        .rev()
        .find(|s| s.len() == 36 && Uuid::parse_str(s).is_ok())
        .map(str::to_owned)
        .context("Missing Step ID")
}

// The fixture has one contest, one election and one area (checked in setup).
// Look up the expected box independently of turnout: empty boxes seal too.
fn council_sealed(data: &Value, election: &str) -> Result<bool> {
    let invalid = || Failure::new(Check::WaitSeal, Observed::InvalidResponse);
    let areas = expect_rows(data.get("areas"), 1, Check::WaitSeal)?;
    let area = areas[0]["id"].as_str().ok_or_else(invalid)?;
    let seals = data["seals"].as_array().ok_or_else(invalid)?;
    if seals.is_empty() {
        return Ok(false);
    }
    let [seal] = seals.as_slice() else {
        return Err(invalid().into());
    };
    if seal["election_id"] != election || seal["area_id"] != area {
        return Err(invalid().into());
    }
    match seal["status"].as_str() {
        Some("published") => Ok(true),
        Some("pending" | "sealed") => Ok(false),
        Some("failed") => Err(Failure::new(Check::WaitSeal, Observed::SealFailed).into()),
        _ => Err(invalid().into()),
    }
}

fn tally_id(output: &str) -> Result<String> {
    let id = output
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("Success! Successfully started Tally ceremony. ID:")
        })
        .ok_or_else(|| Failure::new(Check::StartTally, Observed::MissingSessionId))?
        .trim();
    if id.len() != 36 || Uuid::parse_str(id).is_err() {
        return Err(Failure::new(Check::StartTally, Observed::InvalidSessionId).into());
    }
    Ok(id.to_owned())
}

struct Driver {
    http: Client,
    scratch: TempDir,
    tenant: String,
    tag: String,
    size: usize,
    event: String,
    election: String,
    contest: String,
    names: BTreeMap<String, String>,
}

impl Driver {
    fn new(size: usize) -> Result<Self> {
        let scratch = tempfile::tempdir()?;
        let cli = Path::new("/opt/step-e2e/bin/step-cli");
        let target = scratch.path().join("step-cli");
        // The CLI stores its authentication state beside its executable.
        if fs::hard_link(cli, &target).is_err() {
            fs::copy(cli, &target)?;
        }
        Ok(Self {
            http: Client::builder()
                .redirect(Policy::none())
                .no_proxy()
                .timeout(Duration::from_secs(120))
                .build()?,
            scratch,
            size,
            tenant: Uuid::parse_str(&env::var("SUPER_ADMIN_TENANT_ID")?)?.to_string(),
            tag: Uuid::new_v4().simple().to_string()[..12].to_owned(),
            event: String::new(),
            election: String::new(),
            contest: String::new(),
            names: BTreeMap::new(),
        })
    }

    fn realm(&self) -> String {
        format!("tenant-{}-event-{}", self.tenant, self.event)
    }

    fn cli_output(&self, command: &str, args: &[&str]) -> Result<std::process::Output> {
        Ok(Command::new(self.scratch.path().join("step-cli"))
            .arg(command)
            .args(args)
            .env("HOME", self.scratch.path())
            .env("NO_COLOR", "1")
            .output()
            .map_err(|_| Failure::new(Check::Stage, Observed::CliFailed))?)
    }

    fn cli(&self, command: &str, args: &[&str]) -> Result<String> {
        let output = self.cli_output(command, args)?;
        if !output.status.success() {
            return Err(Failure::new(Check::Stage, Observed::CliFailed).into());
        }
        let stdout = String::from_utf8(output.stdout)
            .map_err(|_| Failure::new(Check::Stage, Observed::InvalidResponse))?;
        // A few legacy commands print Error! but exit successfully. Neither
        // CLI diagnostics nor raw HTTP errors are safe Explorer artifacts.
        ensure!(
            !stdout
                .lines()
                .chain(String::from_utf8_lossy(&output.stderr).lines())
                .any(|line| line.trim_start().starts_with("Error!")),
            Failure::new(Check::Stage, Observed::CliRefused)
        );
        Ok(stdout)
    }

    fn configure(&self) -> Result<()> {
        self.cli(
            "step",
            &[
                "config",
                "--tenant-id",
                &self.tenant,
                "--endpoint-url",
                HASURA,
                "--keycloak-url",
                KEYCLOAK,
                "--keycloak-user",
                &env::var("ADMIN_USERNAME")?,
                "--keycloak-password",
                &env::var("ADMIN_PASSWORD")?,
                "--keycloak-client-id",
                "api-key-client",
                "--keycloak-client-secret",
                &env::var("API_KEY_CLIENT_SECRET")?,
            ],
        )?;
        Ok(())
    }

    fn step(&self, args: &[&str]) -> Result<String> {
        self.configure()?;
        self.cli("step", args)
    }

    fn write(&self, name: &str, data: impl AsRef<[u8]>) -> Result<String> {
        let path = self.scratch.path().join(name);
        fs::write(&path, data)?;
        Ok(path
            .to_str()
            .context("Invalid scratch directory")?
            .to_owned())
    }

    fn encrypt(&self, style: &Value, choices: &Value) -> Result<Value> {
        let style = self.write("style.json", serde_json::to_vec(style)?)?;
        let choices = self.write("choices.json", serde_json::to_vec(choices)?)?;
        Ok(serde_json::from_str(
            &self.cli("load", &["encrypt", &style, &choices, "1"])?,
        )?)
    }

    fn execute(&self, token: Option<&str>, query: &str, variables: Value) -> Result<Value> {
        let post = self
            .http
            .post(HASURA)
            .json(&json!({"query":query,"variables":variables}));
        let post = match token {
            Some(token) => post.bearer_auth(token),
            None => post.header("x-hasura-admin-secret", env::var("HASURA_ADMIN_SECRET")?),
        };
        let response = post.send()?;
        if response.status() != 200 {
            return Err(Failure::new(
                Check::Stage,
                Observed::HttpStatus(response.status().as_u16()),
            )
            .into());
        }
        Ok(response.json()?)
    }

    fn query(&self, token: Option<&str>, query: &str, variables: Value) -> Result<Value> {
        let mut response = self.execute(token, query, variables)?;
        if !response["errors"].is_null() || !response["data"].is_object() {
            return Err(Failure::new(Check::Stage, Observed::InvalidResponse).into());
        }
        Ok(response["data"].take())
    }

    fn import(&mut self, doc: &Value) -> Result<()> {
        self.import_configuration(&serde_json::to_vec(doc)?)?;
        self.import_census(text(&doc["elections"][0]["external_id"])?)
    }

    fn import_configuration(&mut self, bytes: &[u8]) -> Result<()> {
        let doc: Value = serde_json::from_slice(bytes)?;
        let file = self.write("event.json", bytes)?;
        self.event =
            last_id(&self.step(&["import-election", "--file-path", &file, "--is-local"])?)?;
        let rows = self.query(None,"query ($event: uuid!) {
          elections: sequent_backend_election(where:{election_event_id:{_eq:$event}}){id external_id voting_channels}
          contests: sequent_backend_contest(where:{election_event_id:{_eq:$event}}){
            id counting_algorithm min_votes max_votes winning_candidates_num
          }
          candidates: sequent_backend_candidate(where:{election_event_id:{_eq:$event}}){id presentation}
        }", json!({"event":self.event}))?;
        let election = one(&rows["elections"])?;
        ensure!(
            election["external_id"] == doc["elections"][0]["external_id"]
                && election["voting_channels"] == doc["elections"][0]["voting_channels"],
            "Imported election differs"
        );
        self.election = text(&election["id"])?.to_owned();
        let contest = one(&rows["contests"])?;
        self.contest = text(&contest["id"])?.to_owned();
        for key in [
            "counting_algorithm",
            "min_votes",
            "max_votes",
            "winning_candidates_num",
        ] {
            ensure!(
                contest[key] == doc["contests"][0][key],
                "Wrong persisted contest setting: {key}"
            );
        }
        for candidate in array(&rows["candidates"])? {
            let key = text(&candidate["id"])?;
            let name = text(&candidate["presentation"]["i18n"]["en"]["name"])?;
            ensure!(
                self.names.insert(key.to_owned(), name.to_owned()).is_none(),
                "Duplicate candidate"
            );
        }
        let mut names: Vec<_> = self.names.values().map(String::as_str).collect();
        names.sort();
        ensure!(names == fixture::CANDIDATES, "Wrong candidate roster");
        Ok(())
    }

    fn import_census(&self, external_id: &str) -> Result<()> {
        let file = self.write(
            "census.csv",
            fixture::census(&self.tag, self.size, external_id)?,
        )?;
        self.step(&[
            "import-voters",
            "--election-event-id",
            &self.event,
            "--file-path",
            &file,
            "--is-local",
        ])?;
        let token: Value = self
            .http
            .post(format!(
                "{KEYCLOAK}/realms/master/protocol/openid-connect/token"
            ))
            .form(&[
                ("grant_type", "password"),
                ("client_id", "admin-cli"),
                ("username", &env::var("KEYCLOAK_ADMIN")?),
                ("password", &env::var("KEYCLOAK_ADMIN_PASSWORD")?),
                ("scope", "openid"),
            ])
            .send()?
            .error_for_status()?
            .json()?;
        let count: usize = self
            .http
            .get(format!(
                "{KEYCLOAK}/admin/realms/{}/users/count?search=e2e-{}-a",
                self.realm(),
                self.tag
            ))
            .bearer_auth(text(&token["access_token"])?)
            .send()?
            .error_for_status()?
            .json()?;
        ensure!(count == self.size, "Wrong census count");
        Ok(())
    }

    fn completed(&self, table: &str, id: &str, seconds: u64) -> Result<()> {
        let query = format!(
            "query ($id:uuid!) {{ rows: {table}(where:{{id:{{_eq:$id}}}}) {{execution_status}} }}"
        );
        let start = Instant::now();
        loop {
            let data = self.query(None, &query, json!({"id":id}))?;
            let rows = expect_rows(data.get("rows"), 1, Check::Stage)?;
            match rows[0]["execution_status"]
                .as_str()
                .ok_or_else(|| Failure::new(Check::Stage, Observed::InvalidResponse))?
            {
                "SUCCESS" => return Ok(()),
                "FAILED" => return Err(Failure::new(Check::Stage, Observed::Failed).into()),
                "CANCELLED" => return Err(Failure::new(Check::Stage, Observed::Cancelled).into()),
                _ if start.elapsed() >= Duration::from_secs(seconds) => {
                    return Err(Failure::new(Check::Stage, Observed::SessionPending).into())
                }
                _ => (),
            }
            thread::sleep(Duration::from_secs(3));
        }
    }

    fn ceremony(&self) -> Result<()> {
        let id = last_id(&self.step(&[
            "start-key-ceremony",
            "--election-event-id",
            &self.event,
            "--threshold",
            "2",
            "--automatic",
        ])?)?;
        self.completed("sequent_backend_keys_ceremony", &id, 600)?;
        let data = self.query(None,"query ($id:uuid!) {
          keys: sequent_backend_keys_ceremony(where:{id:{_eq:$id}}){threshold trustee_ids settings status}
        }",json!({"id":id}))?;
        let row = one(&data["keys"])?;
        let ids = array(&row["trustee_ids"])?
            .iter()
            .map(text)
            .collect::<Result<HashSet<_>>>()?;
        ensure!(
            row["threshold"] == 2
                && ids.len() == 2
                && row["settings"]["policy"] == "automated-ceremonies",
            "Wrong trustee quorum or policy"
        );
        let status = &row["status"];
        ensure!(
            !status["public_key"].is_null() && status["public_key"] != "",
            "Missing public key"
        );
        let mut trustees = vec![];
        for trustee in array(&status["trustees"])? {
            ensure!(
                trustee["status"] == "KEY_GENERATED",
                "Trustee did not confirm"
            );
            trustees.push(text(&trustee["name"])?);
        }
        trustees.sort();
        ensure!(trustees == ["trustee1", "trustee2"], "Wrong trustees");
        Ok(())
    }

    fn voting(&self, status: &str) -> Result<()> {
        self.step(&[
            "update-event-voting-status",
            "--election-event-id",
            &self.event,
            "--voting-status",
            status,
            "--voting-channel",
            "ONLINE",
        ])?;
        let data = self.query(
            None,
            "query ($event:uuid!) {
          events: sequent_backend_election_event(where:{id:{_eq:$event}}){status}
          elections: sequent_backend_election(where:{election_event_id:{_eq:$event}}){status}
        }",
            json!({"event":self.event}),
        )?;
        for scope in ["events", "elections"] {
            ensure!(
                one(&data[scope])?["status"]["voting_status"] == status,
                "Voting status did not change"
            );
        }
        Ok(())
    }

    fn wait_for_council_seal(&self) -> Result<()> {
        // Closing voting queues sealing asynchronously. Do not submit a tally
        // until the board acknowledgement is persisted (same bound as BatteryElection).
        let start = Instant::now();
        loop {
            let data = self.query(
                None,
                "query ($event: uuid!) {
                areas: sequent_backend_area(where:{election_event_id:{_eq:$event}}){id}
                seals: sequent_backend_ballot_box_seal(where:{election_event_id:{_eq:$event}}){
                    election_id area_id status
                }
            }",
                json!({"event": self.event}),
            )?;
            if council_sealed(&data, &self.election)? {
                return Ok(());
            }
            if start.elapsed() >= Duration::from_secs(600) {
                return Err(Failure::new(Check::WaitSeal, Observed::SealPending).into());
            }
            thread::sleep(Duration::from_secs(3));
        }
    }

    fn tally(&self) -> Result<(String, Value)> {
        phase(self.voting("CLOSED"), Check::Close)?;
        phase(self.wait_for_council_seal(), Check::WaitSeal)?;
        let output = phase(
            self.step(&[
                "start-tally",
                "--election-event-id",
                &self.event,
                "--tally-type",
                "ELECTORAL_RESULTS",
            ]),
            Check::StartTally,
        )?;
        let id = tally_id(&output)?;
        phase(
            self.completed("sequent_backend_tally_session", &id, 900),
            Check::WaitTally,
        )?;
        phase(
            (|| {
                let data = self.query(None,"query ($session:uuid!){
          executions: sequent_backend_tally_session_execution(where:{tally_session_id:{_eq:$session},
            results_event_id:{_is_null:false}},order_by:{current_message_id:desc},limit:1){results_event_id}
        }",json!({"session":id}))?;
                let runs = expect_rows(data.get("executions"), 1, Check::TallyExecutions)?;
                let result = text(&runs[0]["results_event_id"])?;
                let results = self.query(None,"query ($result:uuid!, $contest:uuid!){
          contests: sequent_backend_results_contest(where:{results_event_id:{_eq:$result},contest_id:{_eq:$contest}}){
            eligible:elegible_census total_votes total_valid_votes total_blank_votes total_invalid_votes
          }
          candidates: sequent_backend_results_contest_candidate(where:{results_event_id:{_eq:$result},contest_id:{_eq:$contest}}){
            candidate_id cast_votes winning_position
          }
        }",json!({"result":result,"contest":self.contest}))?;
                Ok((result.to_owned(), results))
            })(),
            Check::ReadResults,
        )
    }

    fn verify(&self, results: &Value) -> Result<()> {
        let mut child = Command::new(CHECKPOINT)
            .arg(self.size.to_string())
            .arg(Path::new(OUT).join("tally-summary.json"))
            .stdin(Stdio::piped())
            .spawn()?;
        let sent = serde_json::to_writer(
            child.stdin.take().context("Missing checkpoint pipe")?,
            &json!({"candidate_names":self.names,"results":results}),
        );
        ensure!(
            child.wait()?.success(),
            "Rust checkpoint rejected persisted results"
        );
        sent?;
        Ok(())
    }
}

fn manifest(step: usize, state: &str, size: usize, failure: Option<&Failure>) -> Result<()> {
    let sha = env::var("STEP_E2E_BUILD_SHA").unwrap_or_default();
    let mut child = Command::new(CHECKPOINT)
        .args([
            "manifest",
            OUT,
            state,
            &step.to_string(),
            &sha,
            "--native",
            &size.to_string(),
        ])
        .stdin(if failure.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .spawn()?;
    let sent = failure.map(|failure| -> Result<()> {
        serde_json::to_writer(
            child.stdin.take().context("Missing evidence pipe")?,
            failure,
        )?;
        Ok(())
    });
    ensure!(child.wait()?.success(), "Explorer manifest failed");
    sent.transpose()?;
    Ok(())
}

fn replay_target(args: &[String]) -> Result<Option<usize>> {
    match args {
        [] => Ok(None),
        [flag, name] if flag == "--replay-to" => plurality_evidence::REPLAY
            .iter()
            .find_map(|(step, value)| (*value == name).then_some(Some(*step)))
            .context("Invalid replay checkpoint"),
        _ => bail!("Use --replay-to with a single named checkpoint"),
    }
}

fn run(size: usize, step: &mut usize, replay: Option<usize>) -> Result<()> {
    let mut advance = |index| {
        *step = index;
        let stop = replay == Some(index);
        manifest(index, if stop { "skipped" } else { "running" }, size, None)?;
        Ok::<bool, anyhow::Error>(stop)
    };
    advance(0)?;
    let mut driver = Driver::new(size)?;
    driver.import(&fixture::document(&driver.tag)?)?;
    setup::verify_persisted(&driver)?;
    if advance(1)? {
        return Ok(());
    }
    driver.ceremony()?;
    if advance(2)? {
        return Ok(());
    }
    driver.step(&["publish", "--election-event-id", &driver.event])?;
    driver.voting("OPEN")?;
    if advance(3)? {
        return Ok(());
    }
    driver.cast_five()?;
    if advance(4)? {
        return Ok(());
    }
    let (result_id, results) = driver.tally()?;
    advance(5)?;
    verify_turnout(&results, size)?;
    advance(6)?;
    let rows = named_rows(&results, &driver.names)?;
    for (candidate, row) in &rows {
        expect_count(
            row.get("cast_votes"),
            candidate.count(),
            Check::CandidateVotes(*candidate),
        )?;
    }
    advance(7)?;
    verify_winners(&rows)?;
    phase(driver.verify(&results), Check::Checkpoint)?;
    if advance(8)? {
        return Ok(());
    }
    phase(
        downloads::stage_tally_report(&driver, &result_id),
        Check::TallyReport,
    )?;
    advance(9)?;
    phase(setup::verify_and_stage(&driver), Check::SetupImport)?;
    driver
        .scratch
        .close()
        .map_err(|_| Failure::new(Check::TallyReport, Observed::ReportScratchCleanupFailed))?;
    manifest(9, "passed", size, None)
}

fn main() -> Result<()> {
    for (key, expected) in [
        ("STEP_E2E_NATIVE_PLURALITY", "true"),
        ("STEP_E2E_OUTPUT_DIR", "/out"),
        ("STEP_E2E_BIN_DIR", "/opt/step-e2e/bin"),
        ("KEYCLOAK_URL", KEYCLOAK),
        ("HASURA_ENDPOINT", HASURA),
        ("VOTING_PORTAL_URL", PORTAL),
        ("AWS_S3_PRIVATE_URI", S3),
    ] {
        ensure!(
            env::var(key).as_deref() == Ok(expected),
            "Requires disposable Compose driver: {key}"
        );
    }
    let mut args = env::args().skip(1);
    let first = args.next();
    let replay = replay_target(&args.collect::<Vec<_>>())?;
    if first.as_deref() == Some("--authoring") {
        ensure!(replay.is_none(), "Authoring checks do not support replay");
        return authoring::run(Path::new(OUT));
    }
    if first.as_deref() == Some("--access-checks") {
        ensure!(replay.is_none(), "Access checks do not support replay");
        return access::run(Path::new(OUT));
    }
    if first.as_deref() == Some("--voting-checks") {
        ensure!(replay.is_none(), "Voting checks do not support replay");
        let periods = period::run(Path::new(OUT));
        let channels = channels::run(Path::new(OUT));
        periods?;
        return channels;
    }
    if first.as_deref() == Some("--import-checks") {
        ensure!(replay.is_none(), "Import checks do not support replay");
        return import_checks::run(Path::new(OUT));
    }
    if first.as_deref() == Some("--election-contracts") {
        ensure!(replay.is_none(), "Contracts do not support replay");
        return contracts::run_elections(Path::new(OUT));
    }
    if first.as_deref() == Some("--event-contracts") {
        ensure!(replay.is_none(), "Contracts do not support replay");
        return contracts::run(Path::new(OUT));
    }
    if first.as_deref() == Some("--revote-stack") {
        ensure!(replay.is_none(), "Revote checks do not support replay");
        return revote::run(Path::new(OUT));
    }
    if first.as_deref() == Some("--revote-contract") {
        ensure!(
            replay.is_none(),
            "Replay is only supported for the council story"
        );
        return revote::baseline(Path::new(OUT));
    }
    let size = first.as_deref().unwrap_or("5").parse()?;
    ensure!(
        (5..=1000).contains(&size),
        "Provide 5 to 1000 eligible voters"
    );
    fs::create_dir_all(OUT)?;
    let mut step = 0;
    if let Err(error) = run(size, &mut step, replay) {
        let failure = safe_failure(&error, Check::Stage);
        // Do not publish arbitrary errors, URLs, or product values.
        if manifest(step, "failed", size, Some(&failure)).is_err() {
            eprintln!("Could not update the Explorer manifest");
        }
        bail!("Native step {}: {failure}", step + 1);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replay_is_opt_in_and_stops_only_after_verified_milestones() {
        assert_eq!(replay_target(&[]).unwrap(), None);
        for (name, completed) in [
            ("imported", 1),
            ("ceremony", 2),
            ("open", 3),
            ("cast", 4),
            ("tally", 8),
        ] {
            assert_eq!(
                replay_target(&["--replay-to".into(), name.into()]).unwrap(),
                Some(completed)
            );
        }
        assert!(replay_target(&["--replay-to".into(), "passed".into()]).is_err());
        assert!(replay_target(&["--replay-to".into()]).is_err());
    }

    #[test]
    fn wait_for_the_exact_council_box_even_when_empty() {
        let mut data = json!({"areas":[{"id":"a"}],"seals":[]});
        assert!(!council_sealed(&data, "e").unwrap());
        for status in ["pending", "sealed", "published", "failed"] {
            data["seals"] = json!([{"election_id":"e","area_id":"a","status":status}]);
            let state = council_sealed(&data, "e");
            if status == "failed" {
                assert!(state.is_err());
            } else {
                assert_eq!(state.unwrap(), status == "published");
            }
        }
        data["seals"][0]["status"] = json!("published");
        assert!(council_sealed(&data, "other").is_err());
        data["seals"][0]["area_id"] = json!("other");
        assert!(council_sealed(&data, "e").is_err());
    }

    #[test]
    fn tally_requires_a_success_line_and_valid_session_id() {
        let prefix = "Success! Successfully started Tally ceremony. ID:";
        let id = Uuid::new_v4().to_string();
        assert_eq!(tally_id(&format!("{prefix} {id}\n")).unwrap(), id);
        for (line, expected) in [
            (format!("event {id}"), "missing"),
            (format!("{prefix} nope"), "invalid"),
        ] {
            let error = tally_id(&line).unwrap_err().to_string();
            assert!(error.contains(expected));
            assert!(!error.contains(&id));
        }
    }

    #[test]
    fn only_accept_exact_row_and_cli_id() {
        assert!(one(&json!([])).is_err());
        assert!(one(&json!([{}, {}])).is_err());
        assert!(last_id("Success!").is_err());
        let id = Uuid::new_v4().to_string();
        assert_eq!(
            last_id(&format!("{} Success! ID {id}", Uuid::new_v4())).unwrap(),
            id
        );
    }
    #[test]
    fn observes_tally_count_and_winner_position_without_identifiers() {
        let results = json!({"contests":[{"eligible":1000,"total_votes":4,"total_valid_votes":4,
            "total_blank_votes":0,"total_invalid_votes":0,"private":"not-for-report"}]});
        let error = verify_turnout(&results, 1000).unwrap_err();
        let failure = safe_failure(&error, Check::Stage);
        assert_eq!(failure.detail(), "total ballots");
        assert_eq!(failure.expected(), "5");
        assert_eq!(failure.actual_label(), "4");
        assert!(!failure.to_string().contains("not-for-report"));

        let row = json!({"winning_position":2,"candidate_id":"private-candidate"});
        let error = verify_winners(&[(Candidate::Alice, &row)]).unwrap_err();
        assert_eq!(
            safe_failure(&error, Check::Stage).to_string(),
            "Alice's winner position (expected 1; observed 2)"
        );
    }
}
