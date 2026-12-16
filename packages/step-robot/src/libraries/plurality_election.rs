// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `PluralityElection`: a council election in the isolated backend stack.
//! Ported from `scripts/e2e/robot/PluralityElection.py`.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value as Json};

use super::fixtures;
use super::journeys::client::{self, event_realm, wait_until, Hasura, Keycloak, StepCli};
use super::journeys::voting::{self, Portal};
use super::py::{self, assertion};
use super::settings::is_falsy;
use crate::exec::Ctx;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

/// The trustees the stack bootstraps (`journeys/bootstrap.py` `TRUSTEES`).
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

    fn create_election(&mut self, ctx: &mut Ctx<'_>, size: i64) -> Result<(), Failure> {
        if size < 5 {
            return Err(client::named(
                "ValueError",
                "The five different voters need at least five census entries",
            ));
        }
        let admin = Hasura::admin()?;
        self.cli = Some(StepCli::new()?);
        let tag = py::uuid_hex(12);
        let area = fixtures::area("A").expect("area A");
        let mut document =
            fixtures::election_event(&client::env("VOTING_PORTAL_URL")?, &tag, &[area])
                .map_err(|error| Failure::fail(error.to_string()))?;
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

        let voters = fixtures::census(&tag, &[("A", size as usize)]);
        let census = self.cli()?.directory.join("census.csv");
        fixtures::write_census(
            &census,
            &voters,
            &[("A", py::str(&election["external_id"]))],
        )
        .map_err(|error| Failure::fail(error.to_string()))?;
        let census = census.to_string_lossy().into_owned();
        self.step(
            ctx,
            &[
                "import-voters",
                "--election-event-id",
                &event,
                "--file-path",
                &census,
                "--is-local",
            ],
        )?;
        let realm = event_realm(&event)?;
        let count = Keycloak::new().admin(
            "GET",
            &format!("{realm}/users/count?search=e2e-{tag}-a"),
            None,
            &[200],
        )?;
        equal(&count, &json!(size), "Imported synthetic voters")?;
        self.electorate = size;
        self.voters = voters
            .into_iter()
            .take(5)
            .map(|(username, _)| username)
            .collect();
        ctx.info(format!(
            "Imported one election, one contest, two seats and {} synthetic voters.",
            grouped(&count)
        ));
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
            3.0,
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
                &format!("Published ballot styles for voter {}", receipts.len() + 1),
            )?;
            for name in ["event_url", "style_url"] {
                let url = py::str(py::at(py::at(&files[0], "urls")?, name)?);
                if origin(&url) != storage {
                    return Err(assertion(format!(
                        "Ballot file {name} is not served by the event's object storage"
                    )));
                }
            }
            let (style, _) = Portal::ballot_style(&files[0])?;
            let marks = choices.split(',').map(str::to_string).collect();
            let ballot = Portal::encrypt(ctx, cli, &style, &[(contest.clone(), marks)])?;
            equal(
                py::at(&ballot, "electionId")?,
                &json!(election),
                "Encrypted ballot election",
            )?;
            let (receipt, errors) = Portal::cast(&token, &ballot)?;
            let refused = errors.as_ref().is_some_and(|e| !is_falsy(e));
            let Some(receipt) = receipt.filter(|r| !refused && !is_falsy(r)) else {
                return Err(assertion(format!(
                    "Ballot {} was refused: {}",
                    receipts.len() + 1,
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

    fn tally(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        self.set_voting(ctx, "CLOSED")?;
        let event = self.event()?;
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
            900,
        )?;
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
        Ok(())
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
    on(ctx, |me, ctx| me.create_election(ctx, size))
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
            KeywordDef::native("the administrator closes voting and completes the tally", &[], kw_tally),
            KeywordDef::native(
                "there should be ${valid} valid ballots, ${blank} blank ballots and ${invalid} invalid ballots",
                &[],
                kw_turnout,
            ),
            KeywordDef::native("the candidate totals should be", &["**expected"], kw_candidates),
            KeywordDef::native("the elected candidates in order should be", &["*expected"], kw_winners),
            KeywordDef::native("remove the local voter fixture and CLI session", &[], kw_cleanup),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
