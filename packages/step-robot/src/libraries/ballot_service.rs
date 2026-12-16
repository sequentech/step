// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `BallotService`: the ballot meaning family on the isolated stack, one
//! election per setting row. Ported from `scripts/e2e/robot/battery/ballot/BallotService.py`.
//!
//! A suite builds one event whose elections each carry one row's settings,
//! imports it once, runs one key ceremony and one publication, lets the fixed
//! voters cast in every election, closes voting and runs one tally. Each case
//! then checks one row: the published ballot, the ballot box and the tally.

use std::collections::BTreeMap;

use indexmap::IndexMap;
use serde_json::{json, Map, Value as Json};

use super::battery_election::BatteryElection;
use super::fixtures;
use super::journeys::client::wait_until;
use super::journeys::voting::{self, Portal};
use super::py::{self, assertion};
use super::settings::{english_name, is_falsy};
use crate::exec::Ctx;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

const VOTERS: [&str; 5] = ["Ada", "Bo", "Cy", "Di", "Ed"];
const CANDIDATES: [&str; 4] = ["A", "B", "Blank vote", "Invalid vote"];
const NOT_REPORTED: &str = "not reported";
const DOES_NOT_CAST: &str = "does not cast";
const WHOLLY_BLANK: &str = "wholly blank";
const OVER_VOTE: &str = "votes A and B";
const OVER_VOTE_REFUSED: &str = "does not cast: the packed encoder refuses votes for A and B";
const VOTE_SLOTS: &str = "Plaintext vector contained more elements than the contest's vote slots";
const SETTINGS: [&str; 4] = [
    "blank votes",
    "invalid votes",
    "whole blank ballots",
    "decline",
];
const CONTEST_SETTING: &str = "Mayor contest ";

fn action<'a>(plan: &'a Json, voter: &str) -> Result<&'a str, Failure> {
    plan.get(voter)
        .and_then(Json::as_str)
        .ok_or_else(|| py::key_error(voter))
}

/// The voters whose action is a cast, in the fixed order.
fn casting_voters(plan: &Json) -> Result<Vec<&'static str>, Failure> {
    let mut voters = Vec::new();
    for voter in VOTERS {
        if !action(plan, voter)?.starts_with(DOES_NOT_CAST) {
            voters.push(voter);
        }
    }
    Ok(voters)
}

fn number_of(voter: &str) -> i64 {
    VOTERS
        .iter()
        .position(|known| *known == voter)
        .map_or(0, |index| index as i64 + 1)
}

fn value(text: &Json) -> Json {
    match text {
        Json::String(text) => py::literal(text),
        other => other.clone(),
    }
}

fn equal(actual: &Json, expected: &Json, description: &str) -> Result<(), Failure> {
    if py::eq(actual, expected) {
        Ok(())
    } else {
        Err(assertion(format!(
            "{description}: expected {}, got {}",
            py::repr(expected),
            py::repr(actual)
        )))
    }
}

/// `repr` of a dict with integer keys.
fn int_dict(entries: &BTreeMap<i64, Json>) -> String {
    let items: Vec<String> = entries
        .iter()
        .map(|(key, value)| format!("{key}: {}", py::repr(value)))
        .collect();
    format!("{{{}}}", items.join(", "))
}

#[derive(Default)]
struct RowResult {
    contest: Json,
    election: Json,
    candidates: Map<String, Json>,
}

#[derive(Default)]
struct BallotService {
    stack: BatteryElection,
    rows: IndexMap<String, Json>,
    encryption: Option<String>,
    cast_rows: BTreeMap<String, Vec<&'static str>>,
    cast_ids: BTreeMap<String, BTreeMap<i64, Json>>,
    results: BTreeMap<String, RowResult>,
    refusals: BTreeMap<String, BTreeMap<String, String>>,
    election_ids: IndexMap<String, Json>,
}

impl Library for BallotService {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

fn candidate(template: &Json, contest: &Json, name: &str) -> Result<Json, Failure> {
    let mut candidate = template.clone();
    py::set(&mut candidate, "id", json!(py::uuid4()))?;
    py::set(&mut candidate, "contest_id", py::at(contest, "id")?.clone())?;
    py::set(&mut candidate, "type", Json::Null)?;
    let presentation = py::at(&candidate, "presentation")?;
    let mut presentation: Map<String, Json> = presentation
        .as_object()
        .ok_or_else(|| {
            Failure::fail(format!(
                "AttributeError: '{}' object has no attribute 'items'",
                py::type_name(presentation)
            ))
        })?
        .iter()
        .filter(|(key, _)| {
            !matches!(
                key.as_str(),
                "is_explicit_invalid" | "is_explicit_blank" | "invalid_vote_position"
            )
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    presentation.insert("is_explicit_blank".into(), json!(name == "Blank vote"));
    presentation.insert("is_explicit_invalid".into(), json!(name == "Invalid vote"));
    presentation.insert("is_write_in".into(), json!(false));
    py::set(&mut candidate, "presentation", Json::Object(presentation))?;
    fixtures::set_name_checked(&mut candidate, name)?;
    Ok(candidate)
}

impl BallotService {
    fn build(
        &mut self,
        ctx: &mut Ctx<'_>,
        encryption: &str,
        rows: IndexMap<String, Json>,
    ) -> Result<(), Failure> {
        let stack = &mut self.stack;
        stack.new_event(VOTERS.len())?;
        let document = &mut stack.document;
        let event = py::at_mut(document, "election_event")?;
        if let Json::Object(map) = event {
            map.entry("presentation").or_insert_with(|| json!({}));
        }
        py::set(
            py::at_mut(event, "presentation")?,
            "contest_encryption_policy",
            json!(encryption),
        )?;
        let election_template = py::single(py::list(py::at(document, "elections")?)?.clone())?;
        let contest_template = py::single(py::list(py::at(document, "contests")?)?.clone())?;
        let link_template = py::single(py::list(py::at(document, "area_contests")?)?.clone())?;
        let candidate_template = py::index(py::at(document, "candidates")?, 0)?.clone();
        let (mut elections, mut contests, mut links, mut candidates) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (index, (name, row)) in rows.iter().enumerate() {
            let number = index + 1;
            let setting = |key: &str| py::at(row, key).cloned();
            let mut election = election_template.clone();
            py::set(&mut election, "id", json!(py::uuid4()))?;
            let external_id = format!(
                "{}-{number}",
                py::str(py::at(&election_template, "external_id")?)
            );
            py::set(&mut election, "external_id", json!(external_id))?;
            fixtures::set_name_checked(&mut election, name)?;
            let presentation = py::at_mut(&mut election, "presentation")?;
            py::set(
                presentation,
                "blank_ballots_policy",
                setting("whole blank ballots")?,
            )?;
            py::set(presentation, "decline_to_vote_policy", setting("decline")?)?;
            let mut contest = contest_template.clone();
            for (key, value) in [
                ("id", json!(py::uuid4())),
                ("election_id", py::at(&election, "id")?.clone()),
                ("min_votes", json!(0)),
                ("max_votes", json!(1)),
                ("winning_candidates_num", json!(1)),
                ("counting_algorithm", json!("plurality-at-large")),
                ("external_id", json!(format!("mayor-{number}"))),
            ] {
                py::set(&mut contest, key, value)?;
            }
            fixtures::set_name_checked(&mut contest, "Mayor")?;
            let presentation = py::at_mut(&mut contest, "presentation")?;
            py::set(presentation, "blank_vote_policy", setting("blank votes")?)?;
            py::set(
                presentation,
                "invalid_vote_policy",
                setting("invalid votes")?,
            )?;
            py::set(presentation, "under_vote_policy", json!("allowed"))?;
            py::set(presentation, "over_vote_policy", json!("allowed"))?;
            for (key, raw) in row.as_object().into_iter().flatten() {
                if let Some(path) = key.strip_prefix(CONTEST_SETTING) {
                    py::set(presentation, path, value(raw))?;
                }
            }
            let mut link = link_template.clone();
            py::set(&mut link, "id", json!(py::uuid4()))?;
            py::set(&mut link, "contest_id", py::at(&contest, "id")?.clone())?;
            for name in CANDIDATES {
                candidates.push(candidate(&candidate_template, &contest, name)?);
            }
            if py::at(&contest, "presentation")?
                .get("allow_writeins")
                .is_some_and(|w| !is_falsy(w))
            {
                let mut slot = candidate(&candidate_template, &contest, "Write-in")?;
                py::set(
                    py::at_mut(&mut slot, "presentation")?,
                    "is_write_in",
                    json!(true),
                )?;
                candidates.push(slot);
            }
            elections.push(election);
            contests.push(contest);
            links.push(link);
        }
        document["elections"] = Json::Array(elections);
        document["contests"] = Json::Array(contests);
        document["area_contests"] = Json::Array(links);
        document["candidates"] = Json::Array(candidates);
        let count = rows.len();
        self.rows = rows;
        self.encryption = Some(encryption.to_string());
        self.stack.overlay.push((
            "event".into(),
            "presentation.contest_encryption_policy".into(),
            Some(json!(encryption)),
        ));
        ctx.info(format!(
            "One {encryption} event with {count} elections, one Mayor contest each \
             (A, B, an explicit blank and an explicit invalid option, 0 to 1 choice)."
        ));
        Ok(())
    }

    fn open_voting(&mut self, ctx: &mut Ctx<'_>, status: &str) -> Result<(), Failure> {
        let event = self.stack.event()?;
        self.stack.step(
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
            true,
        )?;
        Ok(())
    }

    fn import_and_publish(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        self.stack.import_event(ctx)?;
        self.stack.key_ceremony(ctx)?;
        self.stack.publish(ctx)?;
        let count = self.rows.len();
        let stack = &self.stack;
        wait_until(
            ctx,
            &format!("{count} published ballot styles"),
            |_| Ok((stack.published_styles()?.len() == count).then_some(())),
            300,
            2.0,
        )?;
        let mut by_name: Vec<(Json, Json)> = Vec::new();
        for row in self.stack.stored_rows("election", "id presentation")? {
            let name = english_name(&row).unwrap_or(Json::Null);
            by_name.retain(|(known, _)| *known != name);
            by_name.push((name, py::at(&row, "id")?.clone()));
        }
        self.election_ids = self
            .rows
            .keys()
            .map(|name| {
                by_name
                    .iter()
                    .find(|(known, _)| *known == json!(name))
                    .map(|(_, id)| (name.clone(), id.clone()))
                    .ok_or_else(|| py::key_error(name))
            })
            .collect::<Result<_, _>>()?;
        self.open_voting(ctx, "OPEN")
    }

    fn election_id(&self, row: &str) -> Result<Json, Failure> {
        self.election_ids
            .get(row)
            .cloned()
            .ok_or_else(|| py::key_error(row))
    }

    fn plan(&self, row: &str) -> Result<&Json, Failure> {
        self.rows.get(row).ok_or_else(|| py::key_error(row))
    }

    fn style(&mut self, ctx: &mut Ctx<'_>, number: i64, row: &str) -> Result<Json, Failure> {
        let (files, _) = self.stack.voter_files(ctx, number)?;
        let id = self.election_id(row)?;
        let file = py::single(
            files
                .into_iter()
                .filter(|f| f.get("election_id") == Some(&id))
                .collect(),
        )?;
        Ok(Portal::ballot_style(&file)?.0)
    }

    fn cast_all(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        let rows: Vec<(String, Json)> = self
            .rows
            .iter()
            .map(|(name, plan)| (name.clone(), plan.clone()))
            .collect();
        for (row, plan) in rows {
            let casting = casting_voters(&plan)?;
            let whole_blank = action(&plan, "Ed")?.contains(WHOLLY_BLANK);
            let (mut accepted, mut ids) = (Vec::new(), BTreeMap::new());
            for voter in VOTERS {
                let planned = action(&plan, voter)?;
                if planned != OVER_VOTE_REFUSED {
                    continue;
                }
                let style = self.style(ctx, number_of(voter), &row)?;
                let selection = selection(voter, &style, false, Some(planned))?;
                let finished =
                    voting::run_encrypt(ctx, self.stack.cli()?, &style, &selection, None)?;
                if finished.code == 0 {
                    return Err(assertion(format!("{row}: {voter}'s over-vote was encoded")));
                }
                self.refusals
                    .entry(row.clone())
                    .or_default()
                    .insert(voter.to_string(), py::tail(&finished.stderr, 500));
                ctx.info(format!(
                    "{row}: the encoder refused {voter}'s ballot: {}",
                    py::tail(&finished.stderr, 300)
                ));
            }
            for voter in casting {
                let number = number_of(voter);
                let style = self.style(ctx, number, &row)?;
                let selection = selection(
                    voter,
                    &style,
                    voter == "Ed" && whole_blank,
                    Some(action(&plan, voter)?),
                )?;
                let finished =
                    voting::run_encrypt(ctx, self.stack.cli()?, &style, &selection, None)?;
                if finished.code != 0 {
                    return Err(assertion(format!(
                        "step-cli load encrypt failed: {}",
                        py::tail(&finished.stderr, 500)
                    )));
                }
                let ballot = Portal::encrypted(&finished)?;
                let token = self
                    .stack
                    .tokens
                    .get(&number)
                    .cloned()
                    .ok_or_else(|| Failure::fail(format!("KeyError: {number}")))?;
                let (receipt, errors) = Portal::cast(&token, &ballot)?;
                let refused = errors.as_ref().is_some_and(|e| !is_falsy(e));
                match receipt.filter(|r| {
                    !refused && !is_falsy(r) && r.get("ballot_id") == ballot.get("ballotId")
                }) {
                    Some(receipt) => {
                        accepted.push(voter);
                        ids.insert(number, py::at(&receipt, "ballot_id")?.clone());
                    }
                    None => {
                        return Err(assertion(format!(
                            "{row}: {voter}'s ballot was not accepted: {}",
                            errors.as_ref().map_or_else(|| "None".into(), py::repr)
                        )));
                    }
                }
            }
            let shown = if accepted.is_empty() {
                "nobody".to_string()
            } else {
                accepted.join(", ")
            };
            ctx.info(format!("{row}: accepted ballots from {shown}."));
            self.cast_rows.insert(row.clone(), accepted);
            self.cast_ids.insert(row, ids);
        }
        Ok(())
    }

    fn tally(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        self.open_voting(ctx, "CLOSED")?;
        self.stack.wait_for_ballot_box_seals(ctx, 600)?;
        let event = self.stack.event()?;
        let (_, output) = self.stack.step(
            ctx,
            &[
                "start-tally",
                "--election-event-id",
                &event,
                "--tally-type",
                "ELECTORAL_RESULTS",
            ],
            true,
        )?;
        let session = super::journeys::client::StepCli::last_id(&output)?;
        self.stack.completed(
            ctx,
            "sequent_backend_tally_session",
            &session,
            "Electoral results tally",
            1800,
        )?;
        let admin = super::journeys::client::Hasura::admin()?;
        let execution = py::single(admin.rows(
            "query ($session: uuid!) {
              rows: sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $session},
                results_event_id: {_is_null: false}}, order_by: {current_message_id: desc}, limit: 1) { results_event_id }
            }",
            json!({"session": session}),
        )?)?;
        let data = admin.query(
            "query ($result: uuid!) {
              elections: sequent_backend_results_election(where: {results_event_id: {_eq: $result}}) {
                election_id blank_ballots
              }
              contests: sequent_backend_results_contest(where: {results_event_id: {_eq: $result}}) {
                election_id contest_id elegible_census total_votes total_valid_votes total_blank_votes
                explicit_blank_votes implicit_blank_votes total_invalid_votes explicit_invalid_votes
                implicit_invalid_votes annotations
              }
              candidates: sequent_backend_results_contest_candidate(where: {results_event_id: {_eq: $result}}) {
                election_id candidate_id cast_votes
              }
            }",
            json!({"result": py::at(&execution, "results_event_id")?}),
        )?;
        let of = |key: &str, id: &Json| -> Vec<Json> {
            data.get(key)
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .filter(|r| r.get("election_id") == Some(id))
                .cloned()
                .collect()
        };
        for (row, id) in &self.election_ids {
            let mut candidates = Map::new();
            for result in of("candidates", id) {
                let candidate = py::str(py::at(&result, "candidate_id")?);
                let name = self
                    .stack
                    .names
                    .get(&candidate)
                    .ok_or_else(|| py::key_error(&candidate))?;
                candidates.insert(py::str(name), py::at(&result, "cast_votes")?.clone());
            }
            self.results.insert(
                row.clone(),
                RowResult {
                    contest: py::single(of("contests", id))?,
                    election: py::single(of("elections", id))?,
                    candidates,
                },
            );
        }
        Ok(())
    }

    fn published(&self, row: &str) -> Result<Json, Failure> {
        let id = self.election_id(row)?;
        let styles: Vec<Json> = self
            .stack
            .published_styles()?
            .into_iter()
            .filter(|s| s.get("election_id") == Some(&id))
            .collect();
        if styles.len() != 1 {
            return Err(assertion(format!(
                "{row}: expected one published ballot style, found {}",
                styles.len()
            )));
        }
        Ok(styles.into_iter().next().expect("one style"))
    }

    fn result(&self, row: &str) -> Result<&RowResult, Failure> {
        self.results.get(row).ok_or_else(|| py::key_error(row))
    }
}

/// The selection the voting portal holds for this voter.
fn selection(
    voter: &str,
    style: &Json,
    whole_blank: bool,
    planned: Option<&str>,
) -> Result<Json, Failure> {
    let contest = py::single(
        py::at(style, "contests")?
            .as_array()
            .cloned()
            .unwrap_or_default(),
    )?;
    let mut names: Vec<(Json, Json)> = Vec::new();
    for candidate in contest
        .get("candidates")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
    {
        let id = py::at(candidate, "id")?.clone();
        names.retain(|(known, _)| *known != id);
        names.push((id, english_name(candidate).unwrap_or(Json::Null)));
    }
    let offered = py::at(style, "election_event_presentation")?.get("contest_encryption_policy")
        == Some(&json!("multiple-contests"));
    let election = style
        .get("election_presentation")
        .filter(|e| !is_falsy(e))
        .cloned()
        .unwrap_or_else(|| json!({}));
    if voter == "Di"
        && !(offered && election.get("decline_to_vote_policy") == Some(&json!("enabled")))
    {
        return Err(assertion(
            "The published ballot offers no decline; Di cannot decline",
        ));
    }
    if whole_blank && !(offered && election.get("blank_ballots_policy") == Some(&json!("enabled")))
    {
        return Err(assertion(
            "The published ballot offers no whole-ballot blank mark",
        ));
    }
    let over_vote = matches!(planned, Some(OVER_VOTE | OVER_VOTE_REFUSED));
    let chosen: Vec<&str> = if over_vote {
        vec!["A", "B"]
    } else {
        match voter {
            "Ada" => vec!["A"],
            "Cy" => vec!["Blank vote"],
            _ => vec![],
        }
    };
    let choices: Vec<Json> = names
        .iter()
        .map(|(id, name)| {
            let selected = chosen.iter().any(|choice| json!(choice) == *name);
            json!({"id": id, "selected": if selected { 0 } else { -1 }, "write_in_text": null})
        })
        .collect();
    Ok(json!([{
        "contest_id": py::at(&contest, "id")?,
        "is_explicit_invalid": voter == "Bo" && !over_vote,
        "is_decline_to_vote": voter == "Di",
        "is_blank_ballot": whole_blank,
        "invalid_errors": [],
        "invalid_alerts": [],
        "choices": choices,
    }]))
}

// ----- Keywords ---------------------------------------------------------------------------------

fn on(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut BallotService, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    ctx.on::<BallotService>(|me, ctx| f(me, ctx).map(|()| Value::None))
}

fn kw_build(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let encryption = args.string("encryption")?;
    let rows: IndexMap<String, Json> = args
        .kwargs
        .iter()
        .map(|(name, row)| (name.clone(), py::from_value(row)))
        .collect();
    on(ctx, |me, ctx| me.build(ctx, &encryption, rows))
}

fn kw_import(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, BallotService::import_and_publish)
}

fn kw_cast_all(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, BallotService::cast_all)
}

fn kw_tally(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, BallotService::tally)
}

fn kw_check_published(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let row = args.string("row")?;
    on(ctx, |me, ctx| {
        let style = me.published(&row)?;
        let contest = py::single(
            py::at(&style, "contests")?
                .as_array()
                .cloned()
                .unwrap_or_default(),
        )?;
        let get = |value: &Json, key: &str| value.get(key).cloned().unwrap_or(Json::Null);
        let presentation = py::at(&contest, "presentation")?;
        let election = py::at(&style, "election_presentation")?;
        let mut actual = Map::new();
        actual.insert("blank votes".into(), get(presentation, "blank_vote_policy"));
        actual.insert(
            "invalid votes".into(),
            get(presentation, "invalid_vote_policy"),
        );
        actual.insert(
            "whole blank ballots".into(),
            get(election, "blank_ballots_policy"),
        );
        actual.insert("decline".into(), get(election, "decline_to_vote_policy"));
        actual.insert(
            "encryption".into(),
            get(
                py::at(&style, "election_event_presentation")?,
                "contest_encryption_policy",
            ),
        );
        let plan = me.plan(&row)?;
        let mut expected = Map::new();
        for key in SETTINGS {
            expected.insert(
                key.into(),
                plan.get(key).cloned().ok_or_else(|| py::key_error(key))?,
            );
        }
        expected.insert(
            "encryption".into(),
            me.encryption.as_ref().map_or(Json::Null, |e| json!(e)),
        );
        let shown: Vec<String> = actual
            .iter()
            .map(|(key, value)| format!("{key} = {}", py::str(value)))
            .collect();
        equal(
            &Json::Object(actual),
            &Json::Object(expected),
            &format!("{row} published settings"),
        )?;
        ctx.info(format!("{row} published: {}", shown.join("; ")));
        Ok(())
    })
}

fn kw_check_layout(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (row, mode) = (args.string("row")?, args.string("mode")?);
    on(ctx, |me, _| {
        let actual = me
            .published(&row)?
            .get("multi_contest_encoding_mode")
            .cloned()
            .unwrap_or(Json::Null);
        equal(
            &actual,
            &json!(mode),
            &format!("{row} published multi_contest_encoding_mode"),
        )
    })
}

fn kw_check_refused(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (voter, row) = (args.string("voter")?, args.string("row")?);
    on(ctx, |me, _| {
        let refusal = me.refusals.get(&row).and_then(|r| r.get(&voter));
        match refusal {
            Some(text) if text.contains(VOTE_SLOTS) && text.contains("(2 > 1)") => Ok(()),
            other => Err(assertion(format!(
                "{row}: {voter}'s ballot was not refused for its vote slots: {}",
                other.map_or_else(|| "None".to_string(), Clone::clone)
            ))),
        }
    })
}

fn kw_contest_setting(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (row, path) = (args.string("row")?, args.string("path")?);
    let expected = value(&py::from_value(args.get("value")?));
    on(ctx, |me, ctx| {
        let id = me.election_id(&row)?;
        let stored = py::single(
            me.stack
                .stored_rows("contest", "id election_id presentation")?
                .into_iter()
                .filter(|c| c.get("election_id") == Some(&id))
                .collect(),
        )?;
        let stored_value = stored
            .get("presentation")
            .filter(|p| !is_falsy(p))
            .and_then(|p| p.get(&path))
            .cloned()
            .unwrap_or(Json::Null);
        equal(
            &stored_value,
            &expected,
            &format!("{row} stored Mayor {path}"),
        )?;
        let contest = py::single(
            py::at(&me.published(&row)?, "contests")?
                .as_array()
                .cloned()
                .unwrap_or_default(),
        )?;
        let published = py::at(&contest, "presentation")?
            .get(&path)
            .cloned()
            .unwrap_or(Json::Null);
        equal(
            &published,
            &expected,
            &format!("{row} published Mayor {path}"),
        )?;
        ctx.info(format!(
            "{row}: stored and published Mayor {path} = {}",
            py::dumps(&expected)
        ));
        Ok(())
    })
}

fn kw_check_cast(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let row = args.string("row")?;
    let actions: Map<String, Json> = args
        .kwargs
        .iter()
        .map(|(key, value)| (key.clone(), py::from_value(value)))
        .collect();
    on(ctx, |me, ctx| {
        let plan = me.plan(&row)?.clone();
        let mut planned = Map::new();
        for voter in VOTERS {
            planned.insert(
                voter.into(),
                plan.get(voter)
                    .cloned()
                    .ok_or_else(|| py::key_error(voter))?,
            );
        }
        let actions = Json::Object(actions);
        equal(
            &actions,
            &Json::Object(planned),
            &format!("{row} voter actions"),
        )?;
        let expected = casting_voters(&actions)?;
        let cast = me
            .cast_rows
            .get(&row)
            .map_or(Json::Null, |voters| json!(voters));
        equal(&cast, &json!(expected), &format!("{row} accepted ballots"))?;
        let id = py::str(&me.election_id(&row)?);
        let stored = me.stack.ballot_box_ballots(ctx, &id)?;
        equal(
            &json!(stored.len()),
            &json!(expected.len()),
            &format!("{row} ballots in the ballot box"),
        )?;
        let mut numbers: Vec<i64> = expected.iter().map(|voter| number_of(voter)).collect();
        numbers.sort_unstable();
        let mut voters: Vec<Json> = stored
            .iter()
            .map(|r| r.get("voter").cloned().unwrap_or(Json::Null))
            .collect();
        voters.sort_by_key(|v| v.as_i64().unwrap_or(0));
        equal(
            &Json::Array(voters),
            &json!(numbers),
            &format!("{row} voters with a stored ballot"),
        )?;
        let ids = me.cast_ids.get(&row).cloned().unwrap_or_default();
        let boxed: BTreeMap<i64, Json> = stored
            .iter()
            .filter(|r| r.get("ballot_id_source") == Some(&json!("box")))
            .map(|r| {
                (
                    r.get("voter").and_then(Json::as_i64).unwrap_or(0),
                    r.get("ballot_id").cloned().unwrap_or(Json::Null),
                )
            })
            .collect();
        let from_cast: BTreeMap<i64, Json> = boxed
            .keys()
            .map(|n| (*n, ids.get(n).cloned().unwrap_or(Json::Null)))
            .collect();
        if boxed != from_cast {
            return Err(assertion(format!(
                "{row} ballot IDs the box returned: expected {}, got {}",
                int_dict(&from_cast),
                int_dict(&boxed)
            )));
        }
        ctx.info(format!(
            "{row}: {} stored ballots, {} identified by the box.",
            stored.len(),
            boxed.len()
        ));
        Ok(())
    })
}

fn check_counts(me: &BallotService, row: &str, counts: [i64; 5]) -> Result<(), Failure> {
    let [valid, eb, ib, invalid, implicit] = counts;
    let contest = &me.result(row)?.contest;
    let keys = [
        "elegible_census",
        "total_votes",
        "total_valid_votes",
        "total_blank_votes",
        "explicit_blank_votes",
        "implicit_blank_votes",
        "total_invalid_votes",
        "explicit_invalid_votes",
        "implicit_invalid_votes",
    ];
    let mut actual = Map::new();
    for key in keys {
        actual.insert(key.into(), py::at(contest, key)?.clone());
    }
    let expected = json!({
        "elegible_census": VOTERS.len(),
        "total_votes": valid + invalid + implicit,
        "total_valid_votes": valid,
        "total_blank_votes": eb + ib,
        "explicit_blank_votes": eb,
        "implicit_blank_votes": ib,
        "total_invalid_votes": invalid + implicit,
        "explicit_invalid_votes": invalid,
        "implicit_invalid_votes": implicit,
    });
    equal(
        &Json::Object(actual),
        &expected,
        &format!("{row} persisted totals"),
    )
}

fn ints(args: &Args, names: &[&str]) -> Result<Vec<i64>, Failure> {
    names.iter().map(|name| py::int(args.get(name)?)).collect()
}

fn kw_counts(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let row = args.string("row")?;
    let n = ints(args, &["valid", "eb", "ib", "invalid"])?;
    on(ctx, |me, _| {
        check_counts(me, &row, [n[0], n[1], n[2], n[3], 0])
    })
}

fn kw_counts_implicit(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let row = args.string("row")?;
    let n = ints(args, &["valid", "eb", "ib", "invalid", "implicit"])?;
    on(ctx, |me, _| {
        check_counts(me, &row, [n[0], n[1], n[2], n[3], n[4]])
    })
}

fn kw_candidates(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let row = args.string("row")?;
    let expected = args
        .kwargs
        .iter()
        .map(|(name, votes)| Ok((name.clone(), json!(py::int(votes)?))))
        .collect::<Result<Map<String, Json>, Failure>>()?;
    on(ctx, |me, _| {
        equal(
            &Json::Object(me.result(&row)?.candidates.clone()),
            &Json::Object(expected),
            &format!("{row} persisted candidate totals"),
        )
    })
}

fn kw_ballot_marks(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (row, declined, blank) = (
        args.string("row")?,
        py::int(args.get("declined")?)?,
        args.string("blank_ballots")?,
    );
    let expected_blank = if blank == NOT_REPORTED {
        Json::Null
    } else {
        json!(py::int(&Value::Str(blank.clone()))?)
    };
    on(ctx, |me, _| {
        let result = me.result(&row)?;
        let mut annotations = result
            .contest
            .get("annotations")
            .filter(|a| !is_falsy(a))
            .cloned()
            .unwrap_or_else(|| json!({}));
        if let Json::String(text) = &annotations {
            annotations = py::json_loads(text)?;
        }
        let metrics = annotations
            .get("extended_metrics")
            .filter(|m| !is_falsy(m))
            .cloned()
            .unwrap_or_else(|| json!({}));
        equal(
            metrics.get("total_declined_to_vote").unwrap_or(&Json::Null),
            &json!(declined),
            &format!("{row} declined ballots"),
        )?;
        let stored = py::at(&result.election, "blank_ballots")?;
        equal(
            stored,
            &expected_blank,
            &format!("{row} whole blank ballots of the election result"),
        )
    })
}

fn kw_teardown(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, ctx| me.stack.archive_and_cleanup(ctx))
}

/// The library definition.
pub fn library() -> LibraryDef {
    LibraryDef {
        name: "BallotService".into(),
        scope: Scope::Suite,
        create: || Box::new(BallotService::default()),
        keywords: vec![
            KeywordDef::native("one ${encryption} event holds an election for every row", &["**rows"], kw_build),
            KeywordDef::native(
                "the administrator imports it, completes the key ceremony and publishes every ballot",
                &[],
                kw_import,
            ),
            KeywordDef::native("the fixed voters cast as each row says", &[], kw_cast_all),
            KeywordDef::native("the administrator closes voting and completes one tally", &[], kw_tally),
            KeywordDef::native("${row} publishes the ballot it was configured with", &[], kw_check_published),
            KeywordDef::native("${row} publishes the ${mode} packed layout", &[], kw_check_layout),
            KeywordDef::native("the packed encoder refused ${voter}'s votes for A and B in ${row}", &[], kw_check_refused),
            KeywordDef::native(
                "the published ballot of ${row} carries the Mayor contest setting \"${path}\" as ${value}",
                &[],
                kw_contest_setting,
            ),
            KeywordDef::native("${row} stored a ballot from each voter who casts", &["**actions"], kw_check_cast),
            KeywordDef::native(
                "${row} counts ${valid} valid (${eb} explicit and ${ib} implicit blank) and ${invalid} explicit invalid",
                &[],
                kw_counts,
            ),
            KeywordDef::native(
                "${row} counts ${valid} valid (${eb} explicit and ${ib} implicit blank), ${invalid} explicit and ${implicit} implicit invalid",
                &[],
                kw_counts_implicit,
            ),
            KeywordDef::native("${row} gives candidate totals", &["**expected"], kw_candidates),
            KeywordDef::native("${row} records ${declined} declined and ${blank_ballots} whole blank ballots", &[], kw_ballot_marks),
            KeywordDef::native("archive the event and remove the local fixture", &[], kw_teardown),
        ],
    }
}

/// Ported from ballot/test_ballot_service.py. The stack is faked: Hasura and the
/// ballot files by [`FakeHttp`], step-cli by a shell script. Those tests run in a
/// child process as OVCS, whose cast votes are read from the voters' ballot box.
#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;

    use super::*;
    use crate::output::Status;
    use crate::test_support::{
        fake_step_cli, run_suite, step_cli_lane, Answer, FakeHttp, Outcome, Probe,
    };

    fn row() -> Json {
        json!({
            "blank votes": "warn",
            "invalid votes": "not-allowed",
            "whole blank ballots": "enabled",
            "decline": "disabled",
            "Ada": "votes A",
            "Bo": "does not cast: the voting screen refuses the invalid mark",
            "Cy": "chooses the blank option",
            "Di": "does not cast: the ballot offers no decline",
            "Ed": "leaves Mayor empty, ballot marked wholly blank",
            "Mayor contest allow_writeins": "true",
        })
    }

    fn with(mut row: Json, changes: Json) -> Json {
        for (key, value) in changes.as_object().into_iter().flatten() {
            row[key] = value.clone();
        }
        row
    }

    fn style_with(encryption: &str, decline: &str, blank_ballots: &str) -> Json {
        let candidates: Vec<Json> = [
            ("a", "A"),
            ("b", "B"),
            ("blank", "Blank vote"),
            ("invalid", "Invalid vote"),
        ]
        .iter()
        .map(|(id, name)| json!({"id": id, "presentation": {"i18n": {"en": {"name": name}}}}))
        .collect();
        json!({
            "election_event_presentation": {"contest_encryption_policy": encryption},
            "election_presentation": {
                "decline_to_vote_policy": decline,
                "blank_ballots_policy": blank_ballots,
            },
            "contests": [{"id": "mayor", "candidates": candidates}],
        })
    }

    fn style(encryption: &str) -> Json {
        style_with(encryption, "enabled", "enabled")
    }

    /// The selected choices of a one-contest selection, and the contest.
    fn chosen(selection: &Json) -> (Json, Vec<Json>) {
        let contest = selection[0].clone();
        let ids = contest["choices"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|choice| choice["selected"] == json!(0))
            .map(|choice| choice["id"].clone())
            .collect();
        (contest, ids)
    }

    fn select(voter: &str, encryption: &str, whole_blank: bool) -> (Json, Vec<Json>) {
        chosen(&selection(voter, &style(encryption), whole_blank, None).unwrap())
    }

    // ----- Document --------------------------------------------------------------------------

    /// From `Document.test_each_row_gets_one_contest_and_only_the_write_in_row_gets_a_slot`.
    #[test]
    fn each_row_gets_one_contest_and_only_the_write_in_row_gets_a_slot() {
        let built = Rc::new(RefCell::new(Json::Null));
        let document = built.clone();
        let build: Probe = Box::new(move |ctx| {
            let rows: IndexMap<String, Json> = [
                ("Row 01".to_string(), row()),
                (
                    "Row 02".to_string(),
                    with(
                        row(),
                        json!({"decline": "enabled", "Mayor contest allow_writeins": "false"}),
                    ),
                ),
            ]
            .into_iter()
            .collect();
            let made = ctx.with_library::<BallotService, _>("BallotService", |me, ctx| {
                me.build(ctx, "multiple-contests", rows)
                    .map(|()| me.stack.document.clone())
            })??;
            *document.borrow_mut() = made;
            Ok(())
        });
        let outcome = suite("    Probe build\n", vec![("build", build)]);
        assert_eq!(outcome.status, Status::Pass, "{}", outcome.message);
        let document = built.borrow();
        let count = |key: &str| document[key].as_array().unwrap().len();
        assert_eq!(count("elections"), 2);
        assert_eq!(count("contests"), 2);
        assert_eq!(count("area_contests"), 2);
        assert_eq!(count("candidates"), 9);
        assert_eq!(
            document["election_event"]["presentation"]["contest_encryption_policy"],
            json!("multiple-contests")
        );
        let (first, second) = (&document["elections"][0], &document["elections"][1]);
        assert_eq!(
            first["presentation"]["decline_to_vote_policy"],
            json!("disabled")
        );
        assert_eq!(
            second["presentation"]["decline_to_vote_policy"],
            json!("enabled")
        );
        let contest = &document["contests"][0];
        assert_eq!(contest["election_id"], first["id"]);
        assert_eq!(
            (&contest["min_votes"], &contest["max_votes"]),
            (&json!(0), &json!(1))
        );
        let presentation = &contest["presentation"];
        assert_eq!(presentation["blank_vote_policy"], json!("warn"));
        assert_eq!(presentation["invalid_vote_policy"], json!("not-allowed"));
        assert_eq!(presentation["allow_writeins"], json!(true));
        let markers: BTreeMap<String, (Json, Json)> = document["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["contest_id"] == contest["id"])
            .map(|c| {
                let p = &c["presentation"];
                (
                    p["i18n"]["en"]["name"].as_str().unwrap().to_string(),
                    (
                        p["is_explicit_blank"].clone(),
                        p["is_explicit_invalid"].clone(),
                    ),
                )
            })
            .collect();
        let expected: BTreeMap<String, (Json, Json)> = [
            ("A", false, false),
            ("B", false, false),
            ("Blank vote", true, false),
            ("Invalid vote", false, true),
            ("Write-in", false, false),
        ]
        .iter()
        .map(|(name, blank, invalid)| ((*name).to_string(), (json!(blank), json!(invalid))))
        .collect();
        assert_eq!(markers, expected);
        let write_ins: Vec<&Json> = document["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["presentation"]["is_write_in"] == json!(true))
            .map(|c| &c["contest_id"])
            .collect();
        assert_eq!(write_ins, [&contest["id"]]);
    }

    /// From `Plan.test_voters_who_do_not_cast_are_left_out`.
    #[test]
    fn voters_who_do_not_cast_are_left_out() {
        assert_eq!(casting_voters(&row()).unwrap(), ["Ada", "Cy", "Ed"]);
    }

    // ----- Selections ------------------------------------------------------------------------

    /// From `Selections.test_each_voter_holds_the_portal_selection`.
    #[test]
    fn each_voter_holds_the_portal_selection() {
        let encryption = "multiple-contests";
        let (ada, chosen) = select("Ada", encryption, false);
        assert_eq!(chosen, [json!("a")]);
        assert!(
            !(ada["is_explicit_invalid"] == json!(true)
                || ada["is_decline_to_vote"] == json!(true))
        );
        let (bo, chosen) = select("Bo", encryption, false);
        assert_eq!((chosen, &bo["is_explicit_invalid"]), (vec![], &json!(true)));
        let (_, chosen) = select("Cy", encryption, false);
        assert_eq!(chosen, [json!("blank")]);
        let (di, chosen) = select("Di", encryption, false);
        assert_eq!((chosen, &di["is_decline_to_vote"]), (vec![], &json!(true)));
        let (ed, chosen) = select("Ed", encryption, true);
        assert_eq!((chosen, &ed["is_blank_ballot"]), (vec![], &json!(true)));
    }

    fn refusal(voter: &str, style: &Json, whole_blank: bool) -> String {
        selection(voter, style, whole_blank, None)
            .unwrap_err()
            .message
    }

    /// From `Selections.test_no_decline_where_the_portal_offers_none`.
    #[test]
    fn no_decline_where_the_portal_offers_none() {
        assert!(refusal("Di", &style("single-contest"), false).contains("no decline"));
        let declined = style_with("multiple-contests", "disabled", "enabled");
        assert!(refusal("Di", &declined, false).contains("no decline"));
    }

    /// From `Selections.test_no_whole_blank_mark_where_the_portal_offers_none`.
    #[test]
    fn no_whole_blank_mark_where_the_portal_offers_none() {
        assert!(refusal("Ed", &style("single-contest"), true).contains("whole-ballot blank"));
        let unoffered = style_with("multiple-contests", "enabled", "disabled");
        assert!(refusal("Ed", &unoffered, true).contains("whole-ballot blank"));
    }

    // ----- Over-votes ------------------------------------------------------------------------

    /// From `OverVotes.test_an_over_vote_holds_both_candidates_and_no_marker`.
    #[test]
    fn an_over_vote_holds_both_candidates_and_no_marker() {
        let (bo, chosen) =
            chosen(&selection("Bo", &style("multiple-contests"), false, Some(OVER_VOTE)).unwrap());
        assert_eq!(
            (chosen, &bo["is_explicit_invalid"]),
            (vec![json!("a"), json!("b")], &json!(false))
        );
    }

    /// From `OverVotes.test_a_refused_over_vote_is_not_a_cast`.
    #[test]
    fn a_refused_over_vote_is_not_a_cast() {
        assert_eq!(
            casting_voters(&with(row(), json!({"Bo": OVER_VOTE_REFUSED}))).unwrap(),
            ["Ada", "Cy", "Ed"]
        );
        assert_eq!(
            casting_voters(&with(row(), json!({"Bo": OVER_VOTE}))).unwrap(),
            ["Ada", "Bo", "Cy", "Ed"]
        );
    }

    // ----- The faked stack -------------------------------------------------------------------

    /// The published style of `Row 01`'s election e1 in area a1, as `PUBLISHED` in Python.
    fn published() -> Json {
        json!({
            "election_id": "e1",
            "area_id": "a1",
            "election_event_presentation": {"contest_encryption_policy": "multiple-contests"},
            "election_presentation": {
                "blank_ballots_policy": "enabled", "decline_to_vote_policy": "enabled"
            },
            "contests": [{"presentation": {"blank_vote_policy": "warn", "invalid_vote_policy": "allowed",
                                           "allow_writeins": true}}],
        })
    }

    /// What the fake stack answers.
    #[derive(Clone)]
    struct Stack {
        /// The tally's result rows.
        results: Json,
        /// The published styles.
        styles: Vec<Json>,
        /// Each voter token's cast votes in the ballot box.
        votes: BTreeMap<String, Json>,
        /// The ballot box seals.
        seals: Json,
    }

    impl Default for Stack {
        fn default() -> Self {
            let mut other = published();
            other["election_id"] = json!("e2");
            let vote = |election: &str, ballot: Json| {
                json!([{"id": "v", "election_id": election, "area_id": "a1", "ballot_id": ballot,
                        "status": "valid"}])
            };
            Self {
                results: json!({}),
                styles: vec![published(), other],
                // Ada and Ed's boxes name their ballots; Cy's hides it, so the
                // library takes Cy's receipt. Bo's ballot is another election's.
                votes: [
                    ("t1", vote("e1", json!("b-ada"))),
                    ("t2", vote("e2", json!("b-elsewhere"))),
                    ("t3", vote("e1", Json::Null)),
                    ("t5", vote("e1", json!("b-ed"))),
                ]
                .into_iter()
                .map(|(token, votes)| (token.to_string(), votes))
                .collect(),
                seals: json!([
                    {"election_id": "e1", "area_id": "a1", "status": "published"},
                    {"election_id": "e2", "area_id": "a1", "status": "published"},
                ]),
            }
        }
    }

    impl Stack {
        fn answer(self) -> Answer {
            Box::new(move |request| {
                let (query, token) = (
                    request.query(),
                    request
                        .header("Authorization")
                        .and_then(|value| value.strip_prefix("Bearer "))
                        .unwrap_or_default()
                        .to_string(),
                );
                let rows = |rows: Json| json!({"rows": rows});
                let data = if query.contains("results_election") {
                    self.results.clone()
                } else if query.contains("sequent_backend_ballot_publication(") {
                    rows(json!([{"id": "p1"}]))
                } else if query.contains("sequent_backend_ballot_style(") {
                    rows(Json::Array(
                        self.styles
                            .iter()
                            .map(|s| {
                                json!({"election_id": s["election_id"], "area_id": "a1",
                                            "ballot_eml": s.to_string()})
                            })
                            .collect(),
                    ))
                } else if query.contains("sequent_backend_contest(") {
                    rows(json!([{"id": "c1", "election_id": "e1",
                                 "presentation": published()["contests"][0]["presentation"]}]))
                } else if query.contains("tally_session_execution") {
                    rows(json!([{"results_event_id": "r1"}]))
                } else if query.contains("sequent_backend_tally_session(") {
                    rows(json!([{"execution_status": "SUCCESS"}]))
                } else if query.contains("sequent_backend_election_event(") {
                    rows(json!([{"presentation": {}}]))
                } else if query.contains("sequent_backend_ballot_box_seal(") {
                    rows(self.seals.clone())
                } else if query.contains("get_voter_cast_votes") && !token.is_empty() {
                    json!({"get_voter_cast_votes": self.votes.get(&token).cloned().unwrap_or(json!([]))})
                } else {
                    return (200, json!({"errors": [{"message": query}]}).to_string());
                };
                (200, json!({"data": data}).to_string())
            })
        }
    }

    /// The lane of a test: its step-cli is a fake that logs its calls to `calls`.
    struct Lane {
        calls: PathBuf,
    }

    impl Lane {
        /// The step commands run so far, step-cli's own `config` left out.
        fn steps(&self) -> Vec<String> {
            std::fs::read_to_string(&self.calls)
                .unwrap_or_default()
                .lines()
                .filter_map(|line| line.split_whitespace().nth(1))
                .filter(|command| *command != "config")
                .map(str::to_string)
                .collect()
        }
    }

    /// In the child, as OVCS: a lane whose fake step-cli answers `script`.
    fn lane(test: &str, script: &str) -> Option<Lane> {
        let directory = step_cli_lane(
            module_path!(),
            test,
            &[("STEP_E2E_PRODUCT", std::ffi::OsStr::new("ovcs"))],
        )?;
        let calls = directory.join("step-cli-calls");
        fake_step_cli(&directory.join("bin").join("step-cli"), &calls, script);
        Some(Lane { calls })
    }

    /// Serves `stack` and points the clients at it.
    fn serve(stack: Stack) -> FakeHttp {
        let http = FakeHttp::serve(stack.answer());
        http.point_the_stack_here();
        http
    }

    /// `service()` of the Python test: event ev, Row 01 as election e1, the
    /// candidates' names, five signed-in voters and Cy's receipt.
    fn set_up() -> Probe {
        Box::new(|ctx| {
            ctx.with_library::<BallotService, _>("BallotService", |me, _| {
                let stack = &mut me.stack;
                stack.event = Some("ev".into());
                stack.names = [
                    ("ca", "A"),
                    ("cb", "B"),
                    ("cblank", "Blank vote"),
                    ("cinvalid", "Invalid vote"),
                ]
                .iter()
                .map(|(id, name)| ((*id).to_string(), json!(name)))
                .collect();
                stack.voters = VOTERS.iter().map(|v| v.to_lowercase()).collect();
                stack.tokens = (1..=5).map(|n| (n, format!("t{n}"))).collect();
                stack.receipts.insert(3, vec!["b-cy".into()]);
                me.encryption = Some("multiple-contests".into());
                me.election_ids.insert("Row 01".into(), json!("e1"));
                me.rows.insert(
                    "Row 01".into(),
                    with(
                        row(),
                        json!({"blank votes": "warn", "invalid votes": "allowed", "decline": "enabled"}),
                    ),
                );
            })
        })
    }

    /// Sets the ballot IDs the library recorded at cast time, and who cast.
    fn cast(ids: &'static [(i64, &'static str)]) -> Probe {
        Box::new(move |ctx| {
            ctx.with_library::<BallotService, _>("BallotService", |me, _| {
                me.cast_rows
                    .insert("Row 01".into(), vec!["Ada", "Cy", "Ed"]);
                me.cast_ids.insert(
                    "Row 01".into(),
                    ids.iter().map(|(n, id)| (*n, json!(id))).collect(),
                );
            })
        })
    }

    /// The one case of a suite with `BallotService` and the probes.
    fn suite(case: &str, probes: Vec<(&str, Probe)>) -> Outcome {
        run_suite(
            &format!(
                "*** Settings ***\nLibrary    BallotService\nLibrary    Probes\n\n\
                 *** Test Cases ***\nCase\n{case}"
            ),
            probes,
        )
        .remove(0)
    }

    /// The case after `set_up`.
    fn after_set_up(lines: &str, mut probes: Vec<(&str, Probe)>) -> Outcome {
        probes.push(("set up", set_up()));
        suite(&format!("    Probe set up\n{lines}"), probes)
    }

    fn passes(outcome: &Outcome) {
        assert_eq!(outcome.status, Status::Pass, "{}", outcome.message);
    }

    fn fails(outcome: &Outcome, start: &str) {
        assert_eq!(outcome.status, Status::Fail, "passed");
        assert!(outcome.message.starts_with(start), "{}", outcome.message);
    }

    const ACTIONS: &str = "    Row 01 stored a ballot from each voter who casts    Ada=votes A    \
        Bo=does not cast: the voting screen refuses the invalid mark    Cy=chooses the blank option    \
        Di=does not cast: the ballot offers no decline    Ed=leaves Mayor empty, ballot marked wholly blank\n";

    // ----- Real shapes -----------------------------------------------------------------------

    /// From `RealShapes.test_published_settings_read_from_the_parsed_style`.
    #[test]
    fn published_settings_read_from_the_parsed_style() {
        if lane("published_settings_read_from_the_parsed_style", "").is_none() {
            return;
        }
        let _http = serve(Stack::default());
        passes(&after_set_up(
            "    Row 01 publishes the ballot it was configured with\n",
            vec![],
        ));
    }

    /// From `RealShapes.test_published_contest_setting_and_stored_row`.
    #[test]
    fn published_contest_setting_and_stored_row() {
        if lane("published_contest_setting_and_stored_row", "").is_none() {
            return;
        }
        let _http = serve(Stack::default());
        let setting = |value: &str| {
            format!("    The published ballot of Row 01 carries the Mayor contest setting \"allow_writeins\" as {value}\n")
        };
        passes(&after_set_up(&setting("true"), vec![]));
        fails(
            &after_set_up(&setting("false"), vec![]),
            "Row 01 stored Mayor allow_writeins: expected",
        );
    }

    /// From `RealShapes.test_stored_ballots_match_the_voters_who_cast`.
    #[test]
    fn stored_ballots_match_the_voters_who_cast() {
        if lane("stored_ballots_match_the_voters_who_cast", "").is_none() {
            return;
        }
        let _http = serve(Stack::default());
        passes(&after_set_up(
            &format!("    Probe cast\n{ACTIONS}"),
            vec![("cast", cast(&[(1, "b-ada"), (3, "b-cy"), (5, "b-ed")]))],
        ));
    }

    /// From `RealShapes.test_stored_ballots_are_read_from_the_election_ballot_box`:
    /// OVCS keeps cast votes in the event's ballot box, not `sequent_backend_cast_vote`,
    /// and only the row's election counts (Bo's ballot in e2 does not).
    #[test]
    fn stored_ballots_are_read_from_the_election_ballot_box() {
        if lane("stored_ballots_are_read_from_the_election_ballot_box", "").is_none() {
            return;
        }
        let http = serve(Stack::default());
        passes(&after_set_up(
            &format!("    Probe cast\n{ACTIONS}"),
            vec![("cast", cast(&[(1, "b-ada"), (3, "b-cy"), (5, "b-ed")]))],
        ));
        let queries = http.queries();
        assert!(queries.iter().any(|q| q.contains("get_voter_cast_votes")));
        assert!(!queries
            .iter()
            .any(|q| q.contains("sequent_backend_cast_vote")));
    }

    /// From `RealShapes.test_a_stored_ballot_from_a_voter_who_did_not_cast_fails`.
    #[test]
    fn a_stored_ballot_from_a_voter_who_did_not_cast_fails() {
        if lane("a_stored_ballot_from_a_voter_who_did_not_cast_fails", "").is_none() {
            return;
        }
        let mut stack = Stack::default();
        stack.votes.insert(
            "t2".into(),
            json!([{"id": "v", "election_id": "e1", "area_id": "a1", "ballot_id": "b-bo", "status": "valid"}]),
        );
        let _http = serve(stack);
        fails(
            &after_set_up(
                &format!("    Probe cast\n{ACTIONS}"),
                vec![("cast", cast(&[(1, "b-ada"), (2, "b-bo"), (3, "b-cy")]))],
            ),
            "Row 01 ballots in the ballot box: expected",
        );
    }

    /// From `RealShapes.test_a_box_ballot_id_other_than_the_receipt_fails`.
    #[test]
    fn a_box_ballot_id_other_than_the_receipt_fails() {
        if lane("a_box_ballot_id_other_than_the_receipt_fails", "").is_none() {
            return;
        }
        let _http = serve(Stack::default());
        fails(
            &after_set_up(
                &format!("    Probe cast\n{ACTIONS}"),
                vec![("cast", cast(&[(1, "b-other"), (3, "b-cy"), (5, "b-ed")]))],
            ),
            "Row 01 ballot IDs the box returned: expected {1: 'b-other', 5: 'b-ed'}, \
             got {1: 'b-ada', 5: 'b-ed'}",
        );
    }

    /// From `RealShapes.test_a_receipt_sourced_id_is_not_compared`: a "receipt" row
    /// carries the ID the library recorded, so equality would prove nothing.
    #[test]
    fn a_receipt_sourced_id_is_not_compared() {
        if lane("a_receipt_sourced_id_is_not_compared", "").is_none() {
            return;
        }
        let _http = serve(Stack::default());
        passes(&after_set_up(
            &format!("    Probe cast\n{ACTIONS}"),
            vec![("cast", cast(&[(1, "b-ada"), (3, "b-other"), (5, "b-ed")]))],
        ));
    }

    /// From `RealShapes.test_encoder_refusal_is_looked_up_by_voter_then_row_as_spoken`.
    #[test]
    fn encoder_refusal_is_looked_up_by_voter_then_row_as_spoken() {
        let refused_for = |voter: &str| {
            let refused: Probe = Box::new(|ctx| {
                ctx.with_library::<BallotService, _>("BallotService", |me, _| {
                    me.refusals.insert(
                        "Over-votes refused".into(),
                        [("Bo".to_string(), format!("{VOTE_SLOTS} (2 > 1)"))]
                            .into_iter()
                            .collect(),
                    );
                })
            });
            suite(
                &format!(
                    "    Probe refused\n    The packed encoder refused {voter}'s votes for A and B in Over-votes refused\n"
                ),
                vec![("refused", refused)],
            )
        };
        passes(&refused_for("Bo"));
        fails(
            &refused_for("Ada"),
            "Over-votes refused: Ada's ballot was not refused for its vote slots: None",
        );
    }

    const TALLY: &str = "    The administrator closes voting and completes one tally\n";

    /// From `RealShapes.test_no_tally_starts_before_all_seals_are_ready`.
    #[test]
    fn no_tally_starts_before_all_seals_are_ready() {
        let Some(lane) = lane("no_tally_starts_before_all_seals_are_ready", "") else {
            return;
        };
        let _http = serve(Stack {
            seals: json!([{"election_id": "e1", "area_id": "a1", "status": "failed",
                           "failure_reason": "unsealed"}]),
            ..Stack::default()
        });
        fails(
            &after_set_up(TALLY, vec![]),
            "A ballot box seal failed: unsealed",
        );
        assert_eq!(lane.steps(), ["update-event-voting-status"]);
    }

    /// From `RealShapes.test_tally_rows_bigints_and_extended_metrics`.
    #[test]
    fn tally_rows_bigints_and_extended_metrics() {
        let script = "start-tally) echo 'Tally session 0b1c0000-0000-4000-8000-0000000000a1' ;;";
        let Some(lane) = lane("tally_rows_bigints_and_extended_metrics", script) else {
            return;
        };
        let candidates: Vec<Json> = [("ca", 1), ("cb", 0), ("cblank", 1), ("cinvalid", 1)]
            .iter()
            .map(
                |(id, votes)| json!({"election_id": "e1", "candidate_id": id, "cast_votes": votes}),
            )
            .collect();
        let stack = Stack {
            results: json!({
                "elections": [{"election_id": "e1", "blank_ballots": 1}],
                "contests": [{
                    "election_id": "e1", "contest_id": "c1", "elegible_census": 5, "total_votes": 4,
                    "total_valid_votes": 3, "total_blank_votes": 2, "explicit_blank_votes": 1,
                    "implicit_blank_votes": 1, "total_invalid_votes": 1, "explicit_invalid_votes": 1,
                    "implicit_invalid_votes": 0,
                    "annotations": {"extended_metrics": {"total_declined_to_vote": 1}},
                }],
                "candidates": candidates,
            }),
            ..Stack::default()
        };
        let _http = serve(stack);
        passes(&after_set_up(
            &format!(
                "{TALLY}    Row 01 counts 3 valid (1 explicit and 1 implicit blank) and 1 explicit invalid\n    \
                 Row 01 gives candidate totals    A=1    B=0    Blank vote=1    Invalid vote=1\n    \
                 Row 01 records 1 declined and 1 whole blank ballots\n"
            ),
            vec![],
        ));
        assert_eq!(lane.steps(), ["update-event-voting-status", "start-tally"]);
        fails(
            &after_set_up(
                &format!(
                    "{TALLY}    Row 01 records 1 declined and not reported whole blank ballots\n"
                ),
                vec![],
            ),
            "Row 01 whole blank ballots of the election result: expected None, got 1",
        );
    }

    /// From `OverVotes.test_the_published_layout_and_implicit_invalid_count`.
    #[test]
    fn the_published_layout_and_implicit_invalid_count() {
        if lane("the_published_layout_and_implicit_invalid_count", "").is_none() {
            return;
        }
        let mut layout = published();
        layout["multi_contest_encoding_mode"] = json!("expanded-capacity");
        let _http = serve(Stack {
            styles: vec![layout],
            ..Stack::default()
        });
        passes(&after_set_up(
            "    Row 01 publishes the expanded-capacity packed layout\n",
            vec![],
        ));
        fails(
            &after_set_up("    Row 01 publishes the legacy packed layout\n", vec![]),
            "Row 01 published multi_contest_encoding_mode: expected 'legacy', got 'expanded-capacity'",
        );
        let results = || -> Probe {
            Box::new(|ctx| {
                ctx.with_library::<BallotService, _>("BallotService", |me, _| {
                    me.results.insert(
                        "Row 01".into(),
                        RowResult {
                            contest: json!({
                                "elegible_census": 5, "total_votes": 4, "total_valid_votes": 3,
                                "total_blank_votes": 2, "explicit_blank_votes": 1, "implicit_blank_votes": 1,
                                "total_invalid_votes": 1, "explicit_invalid_votes": 0,
                                "implicit_invalid_votes": 1}),
                            ..RowResult::default()
                        },
                    );
                })
            })
        };
        passes(&after_set_up(
            "    Probe results\n    Row 01 counts 3 valid (1 explicit and 1 implicit blank), 0 explicit and 1 implicit invalid\n",
            vec![("results", results())],
        ));
        fails(
            &after_set_up(
                "    Probe results\n    Row 01 counts 3 valid (1 explicit and 1 implicit blank) and 1 explicit invalid\n",
                vec![("results", results())],
            ),
            "Row 01 persisted totals: expected",
        );
    }

    // ----- The encoder -----------------------------------------------------------------------

    /// The step-cli arm of `load encrypt`: `over_vote` answers a selection of A and
    /// B (two choices marked in choices.json), anything else is encrypted.
    fn encoder(over_vote: &str) -> String {
        format!(
            "encrypt)\n  if [ \"$(grep -o '\"selected\": 0' \"$4\" | wc -l)\" -eq 2 ]; then {over_vote}; fi\n  \
             echo '{{\"ballotId\": \"x\", \"electionId\": \"e1\", \"content\": \"c\"}}' ;;"
        )
    }

    /// `encoder()` of the Python test: Row L as election e1 and five signed-in voters.
    fn encoder_set_up() -> Probe {
        Box::new(|ctx| {
            ctx.with_library::<BallotService, _>("BallotService", |me, _| {
                me.rows.insert(
                    "Row L".into(),
                    with(row(), json!({"Bo": OVER_VOTE_REFUSED})),
                );
                me.election_ids.insert("Row L".into(), json!("e1"));
                let stack = &mut me.stack;
                stack.event = Some("ev".into());
                stack.voters = VOTERS.iter().map(|v| v.to_lowercase()).collect();
                stack.tokens = (1..=5).map(|n| (n, format!("t{n}"))).collect();
                stack.portal = Some(Portal::new("ev")?);
                Ok::<(), Failure>(())
            })?
        })
    }

    /// Serves the voter status, whose one ballot file shows every voter
    /// `style("multiple-contests")`, and a cast mutation that accepts each ballot.
    fn serve_portal() -> FakeHttp {
        let shown = style("multiple-contests");
        let http = FakeHttp::serve(Box::new(move |request: &crate::test_support::Request| {
            let query = request.query();
            if request.path.ends_with("/style.json") {
                return (200, json!({"ballot_eml": shown.to_string()}).to_string());
            }
            if request.path.ends_with("/event.json") {
                return (200, "{}".into());
            }
            let host = request.header("Host").unwrap_or_default().to_string();
            let data = if query.contains("get_ballot_files_urls") {
                json!({
                    "get_ballot_files_urls": {"files": [{"election_id": "e1", "urls": {
                        "event_url": format!("http://{host}/event.json"),
                        "style_url": format!("http://{host}/style.json"),
                    }}]},
                    "cast_votes": [],
                })
            } else if query.contains("insert_cast_vote") {
                json!({"insert_cast_vote": {"ballot_id": request.json()["variables"]["ballotId"]}})
            } else {
                return (200, json!({"errors": [{"message": query}]}).to_string());
            };
            (200, json!({"data": data}).to_string())
        }));
        http.point_the_stack_here();
        http
    }

    const CAST_ALL: &str = "    The fixed voters cast as each row says\n";

    /// From `OverVotes.test_the_encoder_refusal_is_observed_not_assumed`.
    #[test]
    fn the_encoder_refusal_is_observed_not_assumed() {
        let refused = format!("echo \"{VOTE_SLOTS} (2 > 1)\" >&2; exit 1");
        let Some(lane) = lane(
            "the_encoder_refusal_is_observed_not_assumed",
            &encoder(&refused),
        ) else {
            return;
        };
        let _http = serve_portal();
        let cast_rows = Rc::new(RefCell::new(None));
        let kept = cast_rows.clone();
        let keep: Probe = Box::new(move |ctx| {
            let rows = ctx.with_library::<BallotService, _>("BallotService", |me, _| {
                me.cast_rows.get("Row L").cloned()
            })?;
            *kept.borrow_mut() = rows;
            Ok(())
        });
        passes(&suite(
            &format!(
                "    Probe set up\n{CAST_ALL}    Probe keep\n    \
                 The packed encoder refused Bo's votes for A and B in Row L\n"
            ),
            vec![("set up", encoder_set_up()), ("keep", keep)],
        ));
        assert_eq!(*cast_rows.borrow(), Some(vec!["Ada", "Cy", "Ed"]));
        let encodings = std::fs::read_to_string(&lane.calls)
            .unwrap()
            .lines()
            .filter(|line| line.starts_with("load encrypt"))
            .count();
        assert_eq!(encodings, 4);

        let encoded =
            "echo '{\"ballotId\": \"x\", \"electionId\": \"e1\", \"content\": \"c\"}'; exit 0";
        fake_step_cli(
            &lane.calls.with_file_name("bin").join("step-cli"),
            &lane.calls,
            &encoder(encoded),
        );
        fails(
            &suite(
                &format!("    Probe set up\n{CAST_ALL}"),
                vec![("set up", encoder_set_up())],
            ),
            "Row L: Bo's over-vote was encoded",
        );
    }

    /// From `OverVotes.test_a_refusal_for_another_reason_fails`.
    #[test]
    fn a_refusal_for_another_reason_fails() {
        let Some(_lane) = lane(
            "a_refusal_for_another_reason_fails",
            &encoder("echo 'network down' >&2; exit 1"),
        ) else {
            return;
        };
        let _http = serve_portal();
        fails(
            &suite(
                &format!(
                    "    Probe set up\n{CAST_ALL}    \
                     The packed encoder refused Bo's votes for A and B in Row L\n"
                ),
                vec![("set up", encoder_set_up())],
            ),
            "Row L: Bo's ballot was not refused for its vote slots: network down",
        );
    }
}
