// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `RandomElectionStack`: a generated election run end to end on the stack.
//!
//! The election is imported with one synthetic voter per ballot (and per
//! abstention) in its area, the trustees complete the automatic key ceremony,
//! the ballot is published, every ballot the voting screen accepts is
//! encrypted and cast by its voter, and the tally's stored results are
//! compared with the reference count.
//!
//! Every paper sheet of the election is entered through harvest
//! (`step-cli step tally-sheet create`) and reviewed as drawn (approved,
//! disapproved or left pending), so windmill's own rule decides which reach
//! velvet (`get_approved_tally_sheets_by_event`,
//! `packages/windmill/src/postgres/tally_sheet.rs`); the core lane, which has
//! no windmill, hands velvet the approved ones.
//!
//! The stack runs a smaller copy of the drawn election, the same on every
//! run: its first [`STACK_BALLOTS`] ballots, and a contest's tie (a full
//! instant-runoff tie or one for the last seats) settled by lot where the
//! election would leave it to an external procedure, which pauses the tally.
//!
//! The lots stored with the results are checked against the reference's ties
//! ([`check::differences`]) and redone from their seeds ([`lot::check_result`]):
//! one seed per tally run, the one its results event records
//! (`annotations.lot`, windmill's `set_results_event_lot`).
//!
//! One pinned election keeps a contest's tie left to an external procedure
//! beside another contest's tie settled by lot: the tally pauses, an
//! administrator resolves the tie (`step-cli step submit-tally-resolution`,
//! the admin portal's `submit_tally_resolution` action), and the rerun must
//! elect the candidate chosen and keep the candidate the first run's lot
//! drew, carried from the first run's seed and results.
//!
//! Another pinned election ties three candidates for two seats left to an
//! external procedure: windmill keeps one tie-break record per seat. The
//! administrator gives both seats, then revises the first seat's decision by
//! naming its record (`step-cli step submit-tally-resolution
//! --resolution-id`), which only the record's id tells apart from the second.
//! The changed decision sets the second seat's record aside (`superseded`)
//! and the rerun waits for the seat again; revising the first seat back while
//! it waits sets the waiting record aside too, and the set-aside decision is
//! never applied. Every stop checks the records and their statuses and the
//! stored results against the reference.

use std::collections::HashMap;

use serde_json::{json, Value as Json};
use std::collections::BTreeMap;

use super::check::{self, Scope as CheckScope};
use super::document;
use super::generate::{self, Plan};
use super::lot::{self, ALGORITHM};
use super::model::{Election, SheetStatus, TieBreaking};
use super::reference::{self, ContestCount, Count, Tally};
use super::report::{self, Lane};
use super::seed_of;
use crate::exec::Ctx;
use crate::libraries::battery_election::{BatteryElection, ERROR_LINE};
use crate::libraries::fixtures::{self, repository_root};
use crate::libraries::journeys::client::{wait_until, Error, Hasura, StepCli};
use crate::libraries::journeys::diagnostics;
use crate::libraries::journeys::voting::{self, Portal};
use crate::libraries::py::{self, assertion};
use crate::libraries::settings::english_name;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

/// The most ballots the stack casts of one election.
pub const STACK_BALLOTS: usize = 30;
/// Seconds the tally may take.
const TALLY_SECONDS: u64 = 900;
/// Seconds the ballot box seals may take.
const SEAL_SECONDS: u64 = 600;

/// The copy of `election` the stack runs, and what changed.
pub fn for_stack(election: &Election) -> (Election, Vec<String>) {
    let mut smaller = election.clone();
    let mut changes = Vec::new();
    if smaller.ballots.len() > STACK_BALLOTS {
        changes.push(format!(
            "the first {STACK_BALLOTS} of {} ballots",
            smaller.ballots.len()
        ));
        smaller.ballots.truncate(STACK_BALLOTS);
    }
    // A contest's tie left to an external procedure pauses the tally until
    // an administrator resolves it (`check_for_tie_resolutions`,
    // `packages/windmill/src/services/ceremonies/tally_resolution.rs`); an
    // area's does not.
    let pending = reference::count(&smaller).contests.iter().any(|contest| {
        contest.rounds.iter().any(|round| round.pending)
            || contest.contest.tie.as_ref().is_some_and(|tie| tie.pending)
    });
    if pending {
        for contest in &mut smaller.contests {
            contest.policies.tie_breaking = TieBreaking::Random;
        }
        changes.push("a contest's tie settled by lot instead of an external procedure".to_string());
    }
    (smaller, changes)
}

/// One election's stack run.
struct Run {
    /// The seed, or `pinned-<file>`.
    name: String,
    /// A pinned election, replayed by its case rather than by seed.
    pinned: bool,
    election: Election,
    expected: Count,
    problems: Vec<String>,
}

#[derive(Default)]
struct RandomElectionStack {
    base: BatteryElection,
    /// Seeds to draw, or pinned elections (by file) with their election.
    sources: Vec<(String, Option<Election>, u64)>,
    runs: Vec<Run>,
    /// The election whose tally waits for an external tie-break.
    resolving: Option<Resolving>,
    /// The election whose tie for two seats waits for an external procedure.
    seats: Option<Seats>,
}

/// An election run as pinned, its ties as its contests leave them: the
/// tally pauses on the tie an external procedure decides.
struct Resolving {
    /// Its file under the pinned elections.
    file: String,
    election: Election,
    expected: Count,
    /// The contest whose tie waits, and the one whose tie the lot settles.
    waiting: usize,
    by_lot: usize,
    stored: Option<Stored>,
    session: Option<String>,
    /// The results the paused run stored.
    first: Option<Json>,
    /// The candidate the administrator chose.
    chosen: Option<String>,
}

impl Library for RandomElectionStack {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn end_test(&mut self, ctx: &mut Ctx<'_>) {
        crate::libraries::evidence::capture_test(ctx, self.base.event.as_deref());
        self.base.cleanup();
    }

    fn close(&mut self) {
        self.base.cleanup();
    }
}

fn on(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut RandomElectionStack, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    ctx.on::<RandomElectionStack>(|me, ctx| f(me, ctx).map(|()| Value::None))
}

/// Stored ids of the election's parts, by name.
struct Stored {
    /// The election's: the lots are drawn in its contests' scopes.
    election: String,
    contests: Vec<String>,
    candidates: Vec<HashMap<String, String>>,
    areas: Vec<String>,
}

impl RandomElectionStack {
    fn import(&mut self, ctx: &mut Ctx<'_>, election: &Election) -> Result<Stored, Failure> {
        let (status, output) = self.base.import(ctx)?;
        if status != 0 || ERROR_LINE.is_match(&output) {
            return Err(assertion(format!(
                "The import was refused:\n{}",
                diagnostics::summary(&output)
            )));
        }
        let event = StepCli::last_id(&output)?;
        self.base.event = Some(event.clone());
        self.base.portal = Some(Portal::new(&event)?);
        self.base.elections = self.base.stored_rows("election", "id external_id")?;
        let contests = self.base.stored_rows("contest", "id presentation")?;
        let candidates = self
            .base
            .stored_rows("candidate", "id contest_id presentation")?;
        let areas = self.base.stored_rows("area", "id name")?;
        let find = |rows: &[Json], name: &str, by: &dyn Fn(&Json) -> Option<Json>| {
            rows.iter()
                .find(|row| by(row) == Some(json!(name)))
                .map(|row| py::str(&row["id"]))
                .ok_or_else(|| assertion(format!("No stored item is named {name}")))
        };
        let contest_ids = election
            .contests
            .iter()
            .map(|contest| find(&contests, &contest.name, &english_name))
            .collect::<Result<Vec<_>, _>>()?;
        let mut candidate_ids = Vec::new();
        for (contest, id) in election.contests.iter().zip(&contest_ids) {
            let mine: Vec<Json> = candidates
                .iter()
                .filter(|row| py::str(&row["contest_id"]) == *id)
                .cloned()
                .collect();
            let mut names = HashMap::new();
            for candidate in &contest.candidates {
                names.insert(
                    find(&mine, &candidate.name, &english_name)?,
                    candidate.name.clone(),
                );
            }
            candidate_ids.push(names);
        }
        let area_ids = election
            .areas
            .iter()
            .map(|area| find(&areas, &area.name, &|row: &Json| row.get("name").cloned()))
            .collect::<Result<Vec<_>, _>>()?;
        self.import_census(ctx, election)?;
        let election_id = py::str(py::at(&py::single(self.base.elections.clone())?, "id")?);
        Ok(Stored {
            election: election_id,
            contests: contest_ids,
            candidates: candidate_ids,
            areas: area_ids,
        })
    }

    /// One voter per ballot, in ballot order, then the abstainers.
    fn import_census(&mut self, ctx: &mut Ctx<'_>, election: &Election) -> Result<(), Failure> {
        let external = py::str(&py::single(self.base.elections.clone())?["external_id"]);
        let mut areas: Vec<&str> = election
            .ballots
            .iter()
            .filter_map(|ballot| election.areas.get(ballot.area))
            .map(|area| area.name.as_str())
            .collect();
        for area in &election.areas {
            areas.extend(std::iter::repeat_n(
                area.name.as_str(),
                area.abstentions as usize,
            ));
        }
        let tag = self.base.tag.clone();
        let rows: Vec<(String, String, String)> = areas
            .iter()
            .enumerate()
            .map(|(index, area)| {
                (
                    format!("e2e-{tag}-a{}", index + 1),
                    (*area).to_string(),
                    external.clone(),
                )
            })
            .collect();
        let path = self.base.cli()?.directory.join("census.csv");
        fixtures::write_rows(&path, &rows, None)
            .map_err(|error| assertion(format!("{error:#}")))?;
        self.base.voters = rows.into_iter().map(|(name, _, _)| name).collect();
        self.base.electorate = self.base.voters.len();
        let event = self.base.event()?;
        let census = path.to_string_lossy().into_owned();
        self.base.step(
            ctx,
            &[
                "import-voters",
                "--election-event-id",
                &event,
                "--file-path",
                &census,
                "--is-local",
            ],
            true,
        )?;
        ctx.info(format!(
            "Imported {} synthetic voters into {} areas.",
            self.base.voters.len(),
            election.areas.len()
        ));
        Ok(())
    }

    /// Encrypts and casts ballot `index` as voter `index + 1`.
    fn cast(
        &mut self,
        ctx: &mut Ctx<'_>,
        election: &Election,
        stored: &Stored,
        index: usize,
    ) -> Result<(), Failure> {
        let number = index as i64 + 1;
        let ballot = election
            .ballots
            .get(index)
            .ok_or_else(|| assertion(format!("No ballot {index}")))?;
        let (files, _) = self.base.voter_files(ctx, number)?;
        let mine = self.base.of_election(files)?;
        let (style, _) = Portal::ballot_style(&py::single(mine)?)?;
        let mut selections = Vec::new();
        for contest in py::at(&style, "contests")?.as_array().into_iter().flatten() {
            let id = py::str(py::at(contest, "id")?);
            let position = stored
                .contests
                .iter()
                .position(|stored_id| *stored_id == id)
                .ok_or_else(|| assertion(format!("Voter {number} sees an unknown contest {id}")))?;
            let (Some(generated), Some(vote), Some(names)) = (
                election.contests.get(position),
                ballot.votes.get(position),
                stored.candidates.get(position),
            ) else {
                return Err(assertion(format!("Contest {id} is not in the election")));
            };
            let choices: Vec<Json> = contest["candidates"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|candidate| {
                    let candidate_id = py::str(&candidate["id"]);
                    let index = names
                        .get(&candidate_id)
                        .and_then(|name| generated.candidates.iter().position(|c| c.name == *name));
                    let selected = index
                        .and_then(|index| vote.marks.iter().find(|mark| mark.candidate == index))
                        .map_or(-1, |mark| mark.position as i64);
                    let text = index.and_then(|index| vote.write_ins.get(&index));
                    json!({"id": candidate_id, "selected": selected, "write_in_text": text})
                })
                .collect();
            selections.push(json!({
                "contest_id": id, "is_explicit_invalid": vote.explicit_invalid,
                "is_decline_to_vote": false, "is_blank_ballot": false,
                "invalid_errors": [], "invalid_alerts": [], "choices": choices,
            }));
        }
        let finished = voting::run_encrypt(
            ctx,
            self.base.cli()?,
            &style,
            &Json::Array(selections),
            Some(300),
        )?;
        if finished.code != 0 {
            return Err(assertion(format!(
                "Encrypting voter {number}'s ballot failed:\n{}",
                py::tail(&finished.stderr, 800)
            )));
        }
        let encrypted = py::splitlines(finished.stdout.trim())
            .last()
            .and_then(|line| serde_json::from_str::<Json>(line).ok())
            .filter(Json::is_object)
            .ok_or_else(|| {
                assertion(format!(
                    "Encrypting voter {number}'s ballot printed no ballot"
                ))
            })?;
        let outcome = self.base.submit_ballot(ctx, number, &encrypted)?;
        if !outcome.accepted {
            return Err(assertion(outcome.describe()));
        }
        Ok(())
    }

    fn stored_sheet_ids(&self) -> Result<Vec<Json>, Failure> {
        Ok(Hasura::admin()?
            .rows(
                "query ($event: uuid!) {
                  rows: sequent_backend_tally_sheet(where: {election_event_id: {_eq: $event}}) { id }
                }",
                json!({"event": self.base.event()?}),
            )?
            .into_iter()
            .map(|row| row["id"].clone())
            .collect())
    }

    /// Enters every paper sheet through harvest and reviews it as drawn.
    fn enter_sheets(
        &mut self,
        ctx: &mut Ctx<'_>,
        election: &Election,
        stored: &Stored,
    ) -> Result<(), Failure> {
        let event = self.base.event()?;
        for (number, sheet) in election.sheets.iter().enumerate() {
            let (Some(contest), Some(contest_id), Some(names), Some(area_id)) = (
                election.contests.get(sheet.contest),
                stored.contests.get(sheet.contest),
                stored.candidates.get(sheet.contest),
                stored.areas.get(sheet.area),
            ) else {
                return Err(assertion(format!("Sheet {number} is not in the election")));
            };
            let mut results = serde_json::Map::new();
            for (candidate, votes) in contest.candidates.iter().zip(&sheet.votes) {
                let id = names
                    .iter()
                    .find(|(_, name)| **name == candidate.name)
                    .map(|(id, _)| id.clone());
                if let (true, Some(id)) = (candidate.kind.counts(), id) {
                    results.insert(
                        id.clone(),
                        json!({"candidate_id": id, "total_votes": votes}),
                    );
                }
            }
            let invalid = sheet.invalid_explicit + sheet.invalid_implicit;
            let content = json!({
                "area_id": area_id, "contest_id": contest_id, "total_votes": sheet.total(),
                "total_valid_votes": sheet.valid(),
                "invalid_votes": {"total_invalid": invalid, "implicit_invalid": sheet.invalid_implicit,
                    "explicit_invalid": sheet.invalid_explicit},
                "total_blank_votes": sheet.blank, "census": sheet.total(), "candidate_results": results,
            });
            let path = self
                .base
                .cli()?
                .directory
                .join(format!("random-sheet-{number}.json"));
            std::fs::write(&path, py::dumps(&content))
                .map_err(|error| assertion(format!("writing {}: {error}", path.display())))?;
            let before = self.stored_sheet_ids()?;
            let path = path.to_string_lossy().into_owned();
            let (_, output) = self.base.step(
                ctx,
                &[
                    "tally-sheet",
                    "create",
                    "--election-event-id",
                    &event,
                    "--area-id",
                    area_id,
                    "--contest-id",
                    contest_id,
                    "--channel",
                    sheet.channel.as_str(),
                    "--content-file",
                    &path,
                ],
                true,
            )?;
            if ERROR_LINE.is_match(&output) {
                return Err(assertion(format!(
                    "Entering paper sheet {number} was refused:\n{}",
                    py::tail(&output, 600)
                )));
            }
            let id = py::single(
                self.stored_sheet_ids()?
                    .into_iter()
                    .filter(|id| !before.contains(id))
                    .collect(),
            )?;
            if sheet.status != SheetStatus::Pending {
                let (_, output) = self.base.step(
                    ctx,
                    &[
                        "tally-sheet",
                        "review",
                        "--election-event-id",
                        &event,
                        "--tally-sheet-id",
                        &py::str(&id),
                        "--status",
                        sheet.status.as_str(),
                    ],
                    true,
                )?;
                if ERROR_LINE.is_match(&output) {
                    return Err(assertion(format!(
                        "Reviewing paper sheet {number} as {} was refused:\n{}",
                        sheet.status.as_str(),
                        py::tail(&output, 600)
                    )));
                }
            }
        }
        if !election.sheets.is_empty() {
            ctx.info(format!(
                "Entered {} paper sheets through harvest, reviewed as drawn.",
                election.sheets.len()
            ));
        }
        Ok(())
    }

    /// Starts the electoral results tally; returns its session.
    fn start_tally(&mut self, ctx: &mut Ctx<'_>) -> Result<String, Failure> {
        self.base.wait_for_ballot_box_seals(ctx, SEAL_SECONDS)?;
        let event = self.base.event()?;
        let (_, output) = self.base.step(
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
        StepCli::last_id(&output)
    }

    fn tally(&mut self, ctx: &mut Ctx<'_>) -> Result<Json, Failure> {
        let session = self.start_tally(ctx)?;
        self.base.completed(
            ctx,
            "sequent_backend_tally_session",
            &session,
            "Electoral results tally",
            TALLY_SECONDS,
        )?;
        stored_results(&session)
    }

    /// Imports `election`, completes the key ceremony, casts every ballot
    /// the voting screen accepts and enters its paper sheets.
    fn prepare(&mut self, ctx: &mut Ctx<'_>, election: &Election) -> Result<Stored, Failure> {
        self.base = BatteryElection::default();
        self.base.new_event(0)?;
        let built = document::build_from(self.base.document.clone(), election)?;
        self.base.document = built.json;
        let stored = self.import(ctx, election)?;
        self.base.key_ceremony(ctx)?;
        self.base.publish(ctx)?;
        self.base.set_event_voting(ctx, "OPEN")?;
        let refused = reference::count(election).refused;
        let mut cast = 0;
        for index in 0..election.ballots.len() {
            if !refused.contains(&index) {
                self.cast(ctx, election, &stored, index)?;
                cast += 1;
            }
        }
        ctx.info(format!(
            "{cast} voters cast their ballots; the voting screen refuses {} more.",
            refused.len()
        ));
        self.base.set_event_voting(ctx, "CLOSED")?;
        self.enter_sheets(ctx, election, &stored)?;
        Ok(stored)
    }

    /// Runs `election`; returns the stored count and what is wrong with its
    /// parent areas' stored results and with the lots stored with them.
    fn run_one(
        &mut self,
        ctx: &mut Ctx<'_>,
        election: &Election,
    ) -> Result<(Count, Vec<String>), Failure> {
        let stored = self.prepare(ctx, election)?;
        let results = self.tally(ctx)?;
        let mut problems = area_row_problems(election, &stored, &results);
        // The session's only run carries nothing.
        problems.extend(lot_problems(election, &stored, &results, &[]));
        Ok((stored_count(election, &stored, &results), problems))
    }
}

/// The results the newest run of tally session `session` stored, with its
/// results event (`event`, whose annotations hold the run's lots).
fn stored_results(session: &str) -> Result<Json, Failure> {
    let admin = Hasura::admin()?;
    let execution = py::single(admin.rows(
        "query ($session: uuid!) {
          rows: sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $session},
            results_event_id: {_is_null: false}}, order_by: [{created_at: desc}, {current_message_id: desc}], limit: 1) { results_event_id }
        }",
        json!({"session": session}),
    )?)?;
    let fields = "contest_id elegible_census total_votes total_valid_votes explicit_invalid_votes \
                      implicit_invalid_votes explicit_blank_votes implicit_blank_votes";
    Ok(admin.query(
            &format!(
                "query ($result: uuid!) {{
                  contests: sequent_backend_results_contest(where: {{results_event_id: {{_eq: $result}}}}) {{ {fields} annotations }}
                  candidates: sequent_backend_results_contest_candidate(where: {{results_event_id: {{_eq: $result}}}}) {{
                    contest_id candidate_id cast_votes winning_position }}
                  areas: sequent_backend_results_area_contest(where: {{results_event_id: {{_eq: $result}}}}) {{ area_id {fields} annotations }}
                  area_candidates: sequent_backend_results_area_contest_candidate(where: {{results_event_id: {{_eq: $result}}}}) {{
                    area_id contest_id candidate_id cast_votes winning_position }}
                  event: sequent_backend_results_event(where: {{id: {{_eq: $result}}}}) {{ id annotations }}
                }}"
            ),
            json!({"result": py::at(&execution, "results_event_id")?}),
        )?)
}

fn rows<'a>(results: &'a Json, key: &str) -> impl Iterator<Item = &'a Json> {
    results[key].as_array().into_iter().flatten()
}

fn number(row: &Json, key: &str) -> u64 {
    row[key].as_u64().unwrap_or(0)
}

/// A stored result row and its candidates' rows as a [`Tally`].
fn stored_tally<'a>(
    row: Option<&Json>,
    candidates: impl Iterator<Item = &'a Json>,
    names: &HashMap<String, String>,
) -> Tally {
    let mut tally = Tally::default();
    if let Some(row) = row {
        // windmill stores velvet's tie for the last seats with the result
        // (`save_results`, annotations.tie_break).
        tally.tie = super::core::seat_tie_of(&row["annotations"], names);
        tally.census = number(row, "elegible_census");
        tally.total_votes = number(row, "total_votes");
        tally.valid = number(row, "total_valid_votes");
        tally.invalid_explicit = number(row, "explicit_invalid_votes");
        tally.invalid_implicit = number(row, "implicit_invalid_votes");
        tally.blank_explicit = number(row, "explicit_blank_votes");
        tally.blank_implicit = number(row, "implicit_blank_votes");
    }
    let mut elected = Vec::new();
    for candidate in candidates {
        let id = py::str(&candidate["candidate_id"]);
        let name = names.get(&id).cloned().unwrap_or(id);
        tally
            .candidates
            .insert(name.clone(), number(candidate, "cast_votes"));
        if let Some(position) = candidate["winning_position"].as_u64() {
            elected.push((position, name));
        }
    }
    elected.sort();
    tally.published.positions = elected.iter().map(|(position, _)| *position).collect();
    tally.winners = elected.into_iter().map(|(_, name)| name).collect();
    tally
}

/// The stored results in the reference's terms; areas by name, leaves only.
fn stored_count(election: &Election, stored: &Stored, results: &Json) -> Count {
    let contests = election
        .contests
        .iter()
        .enumerate()
        .map(|(index, contest)| {
            let id = stored.contests.get(index).cloned().unwrap_or_default();
            let names = stored.candidates.get(index).cloned().unwrap_or_default();
            let of_contest = |row: &&Json| py::str(&row["contest_id"]) == id;
            let row = rows(results, "contests").find(of_contest);
            let total = stored_tally(row, rows(results, "candidates").filter(of_contest), &names);
            // windmill stores velvet's runoff with the contest result
            // (`save_results`, annotations.process_results).
            let rounds = row
                .map(|row| super::core::rounds_of(&row["annotations"], &names))
                .unwrap_or_default();
            let mut areas = BTreeMap::new();
            for (area_index, area) in election.areas.iter().enumerate() {
                let area_id = stored.areas.get(area_index).cloned().unwrap_or_default();
                let here = |row: &&Json| of_contest(row) && py::str(&row["area_id"]) == area_id;
                areas.insert(
                    area.name.clone(),
                    stored_tally(
                        rows(results, "areas").find(here),
                        rows(results, "area_candidates").filter(here),
                        &names,
                    ),
                );
            }
            ContestCount {
                name: contest.name.clone(),
                contest: total,
                areas,
                aggregates: BTreeMap::new(),
                rounds,
            }
        })
        .collect();
    Count {
        refused: Vec::new(),
        contests,
    }
}

/// What is wrong with the lots stored with the results
/// ([`super::lot::check_result`]): the stack lets velvet draw its own seed,
/// so each draw is redone from the seed it recorded, in its contest's scope.
/// Every lot of the run is drawn from one seed, the one its results event
/// records (`annotations.lot`), and a draw carried from an earlier run
/// names a seed and results the run's record carried. Both the draws and
/// the ties the run carried must come from `carried_from`, the earlier runs
/// of the tally session the test saw (none for its first run): the record
/// under test names its own origins, so they cannot vouch for themselves.
fn lot_problems(
    election: &Election,
    stored: &Stored,
    results: &Json,
    carried_from: &[lot::Origin],
) -> Vec<String> {
    let mut found = Vec::new();
    let run = &results["event"][0]["annotations"]["lot"];
    if run["algorithm"] != ALGORITHM {
        found.push(format!(
            "the results event records no lot of {ALGORITHM}: {run}"
        ));
    }
    let seed = run["seed"].as_str().unwrap_or_default();
    let carried: Vec<(String, Option<String>)> = run["carried_ties"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|tie| {
            (
                py::str(&tie["origin"]["seed"]),
                tie["origin"]["results"].as_str().map(str::to_string),
            )
        })
        .collect();
    for (seed, results) in &carried {
        let origin = (seed.clone(), results.clone().unwrap_or_default());
        if !carried_from.contains(&origin) {
            found.push(format!(
                "the run carried a tie drawn from seed {seed} of results {results:?}, \
                 which no earlier run of the tally session drew from (expected {carried_from:?})"
            ));
        }
    }
    let mut check = |row: &Json, at: &str, scope: &str| {
        let expected = lot::Expected {
            seed: None,
            scope: Some(scope),
            carried_from,
        };
        found.extend(lot::check_result(&row["annotations"], at, expected));
        let (own, from) = lot::seeds_of(&row["annotations"]);
        for other in own.iter().filter(|other| *other != seed) {
            found.push(format!(
                "{at}: lot drawn from seed {other}, the run's is {seed:?}"
            ));
        }
        for origin in from.iter().filter(|origin| !carried.contains(origin)) {
            found.push(format!(
                "{at}: a draw carried from {origin:?}, which the run did not carry"
            ));
        }
    };
    for (index, contest) in election.contests.iter().enumerate() {
        let id = stored.contests.get(index).cloned().unwrap_or_default();
        let scope = lot::scope_of(&stored.election, &id);
        let of_contest = |row: &&Json| py::str(&row["contest_id"]) == id;
        for row in rows(results, "contests").filter(of_contest) {
            check(row, &format!("contest {}", contest.name), &scope);
        }
        for (area_index, area) in election.areas.iter().enumerate() {
            let area_id = stored.areas.get(area_index).cloned().unwrap_or_default();
            let here = |row: &&Json| of_contest(row) && py::str(&row["area_id"]) == area_id;
            for row in rows(results, "areas").filter(here) {
                let at = format!("contest {} area {}", contest.name, area.name);
                check(row, &at, &scope);
            }
        }
    }
    found
}

/// Each area has exactly one stored result of each contest, its own
/// ballots: windmill's `save_results` stores the reports velvet's
/// `read_reports` gives, which leave out the children aggregates. The
/// comparison with the reference takes one row per area, so a second row
/// (an aggregate stored beside it, or a duplicate) is reported here.
fn area_row_problems(election: &Election, stored: &Stored, results: &Json) -> Vec<String> {
    let mut found = Vec::new();
    for (index, contest) in election.contests.iter().enumerate() {
        let id = stored.contests.get(index).cloned().unwrap_or_default();
        for (area_index, area) in election.areas.iter().enumerate() {
            let Some(area_id) = stored.areas.get(area_index) else {
                continue;
            };
            let count = rows(results, "areas")
                .filter(|row| {
                    py::str(&row["contest_id"]) == id && py::str(&row["area_id"]) == *area_id
                })
                .count();
            if count > 1 {
                found.push(format!(
                    "contest {} area {}: {count} stored results, not one (its own ballots)",
                    contest.name, area.name
                ));
            }
        }
    }
    found
}

fn kw_seeds(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let seed = seed_of(args.get("seed")?)?;
    let count = seed_of(args.get("count")?)?.max(1);
    on(ctx, |me, ctx| {
        let seeds: Vec<u64> = std::iter::once(seed)
            .chain(generate::derived_seeds(
                seed,
                usize::try_from(count - 1).unwrap_or(0),
            ))
            .collect();
        ctx.info(format!("Random elections of seeds {seeds:?} on the stack."));
        me.sources
            .extend(seeds.into_iter().map(|seed| (seed.to_string(), None, seed)));
        Ok(())
    })
}

fn kw_pinned(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        let list = super::SeedList::load().map_err(assertion)?;
        if list.stack.is_empty() {
            return Err(assertion(format!(
                "{} pins no election for the stack",
                super::SEEDS_FILE
            )));
        }
        for pinned in &list.stack {
            let election = pinned.load().map_err(assertion)?;
            ctx.info(format!("Pinned {}: {}", pinned.election, pinned.note));
            let name = format!(
                "pinned-{}",
                pinned.election.trim_end_matches(".json").replace('/', "-")
            );
            let seed = election.seed;
            me.sources.push((name, Some(election), seed));
        }
        Ok(())
    })
}

fn kw_run(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        let product = crate::libraries::product::product()?;
        let plan = Plan::load(&repository_root(), &product).map_err(assertion)?;
        for (name, pinned, seed) in me.sources.clone() {
            let pinned_election = pinned.is_some();
            let drawn = match pinned {
                Some(election) => election,
                None => generate::generate(&plan, seed, &product).map_err(assertion)?,
            };
            let (election, changes) = for_stack(&drawn);
            if !changes.is_empty() {
                ctx.info(format!(
                    "Election {name} on the stack: {}.",
                    changes.join("; ")
                ));
            }
            let expected = reference::count(&election);
            let accepted = (election.ballots.len() - expected.refused.len()) as u64;
            let outcome = me.run_one(ctx, &election);
            let archived = me.base.archive_and_cleanup(ctx);
            let problems = match outcome {
                Ok((actual, parents)) => {
                    let mut problems = check::differences(&expected, &actual, CheckScope::Stack);
                    problems.extend(parents);
                    problems.extend(check::invariants(
                        &election,
                        &actual,
                        accepted,
                        CheckScope::Stack,
                    ));
                    if !problems.is_empty() {
                        write_record(
                            ctx,
                            &name,
                            &election,
                            &drawn,
                            &expected,
                            Some(&actual),
                            &problems,
                            &product,
                        )?;
                    }
                    problems
                }
                Err(failure) => vec![format!(
                    "the election did not complete: {}",
                    failure.message
                )],
            };
            archived?;
            me.runs.push(Run {
                pinned: pinned_election,
                name,
                election,
                expected,
                problems,
            });
        }
        Ok(())
    })
}

#[allow(clippy::too_many_arguments)]
fn write_record(
    ctx: &mut Ctx<'_>,
    name: &str,
    election: &Election,
    drawn: &Election,
    expected: &Count,
    actual: Option<&Count>,
    problems: &[String],
    product: &str,
) -> Result<(), Failure> {
    let test = ctx.test_name().unwrap_or_default();
    report::write(
        ctx.output_dir(),
        name,
        &report::Record {
            lane: Lane::Stack,
            test: &test,
            product,
            election,
            expected,
            actual,
            problems,
            shrunk_from: &super::shrink::Size::of(drawn),
        },
    )
    .map_err(assertion)?;
    Ok(())
}

fn kw_all_match(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        if me.runs.is_empty() {
            return Err(assertion("No random election ran on the stack"));
        }
        let product = crate::libraries::product::product()?;
        let mut failures = Vec::new();
        for run in &me.runs {
            let contests: Vec<String> = run
                .expected
                .contests
                .iter()
                .map(|contest| format!("{} won by {:?}", contest.name, contest.contest.winners))
                .collect();
            ctx.info(format!(
                "Election {}: {} ballots, {} refused; {}.",
                run.name,
                run.election.ballots.len(),
                run.expected.refused.len(),
                contests.join(", ")
            ));
            if !run.problems.is_empty() {
                failures.push(format!(
                    "Election {}:\n    {}\n  {}",
                    run.name,
                    run.problems.join("\n    "),
                    if run.pinned {
                        format!(
                            "Replay: {} --lanes stack --paths {} --test \"{}\"",
                            crate::tools::product::runner_command(&product),
                            report::STACK_SUITE,
                            report::PINNED_STACK_CASE
                        )
                    } else {
                        report::replay_lines(Lane::Stack, run.election.seed, &product)
                    }
                ));
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(assertion(format!(
                "The stored results differ from the reference:\n{}",
                failures.join("\n")
            )))
        }
    })
}

fn kw_archive(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, ctx| me.base.archive_and_cleanup(ctx))
}

/// The contest of `expected` whose tie waits for an external procedure and
/// the one whose tie the lot settles: one of each, each a tie of the
/// contest's own count.
fn resolving_contests(expected: &Count) -> Result<(usize, usize), String> {
    let with_tie = |pending: bool| -> Vec<usize> {
        expected
            .contests
            .iter()
            .enumerate()
            .filter(|(_, contest)| {
                contest
                    .contest
                    .tie
                    .as_ref()
                    .is_some_and(|tie| tie.pending == pending)
            })
            .map(|(index, _)| index)
            .collect()
    };
    match (with_tie(true).as_slice(), with_tie(false).as_slice()) {
        ([waiting], [by_lot]) => Ok((*waiting, *by_lot)),
        (waiting, by_lot) => Err(format!(
            "the election must tie one contest left to an external procedure and one settled \
             by lot; contests {waiting:?} and {by_lot:?} tie"
        )),
    }
}

/// The tie-break resolutions of tally session `session` once it waits for
/// one, failing when it ends without waiting.
fn wait_for_tie_break(ctx: &mut Ctx<'_>, session: &str) -> Result<Vec<Json>, Failure> {
    let admin = Hasura::admin()?;
    let query = "query ($session: uuid!) {
      sessions: sequent_backend_tally_session(where: {id: {_eq: $session}}) { execution_status }
      resolutions: sequent_backend_tally_session_resolution(where: {tally_session_id: {_eq: $session}}) {
        contest_id resolution_type status resolution_data
      }
    }";
    wait_until(
        ctx,
        "the tally waiting for a tie-break",
        |_| {
            let seen = admin.query(query, json!({"session": session}))?;
            let status = seen["sessions"][0]["execution_status"].clone();
            if status == json!("FAILED")
                || status == json!("SUCCESS")
                || status == json!("CANCELLED")
            {
                return Err(Error::Fail(assertion(format!(
                    "The tally ended in {} without waiting for a tie-break",
                    py::str(&status)
                ))));
            }
            let resolutions = seen["resolutions"].as_array().cloned().unwrap_or_default();
            Ok(
                (status == json!("AWAITING_INPUT") && !resolutions.is_empty())
                    .then_some(resolutions),
            )
        },
        TALLY_SECONDS,
        3.0,
    )
}

/// The seed the results event of `results` records for its run.
fn run_seed(results: &Json) -> String {
    py::str(&results["event"][0]["annotations"]["lot"]["seed"])
}

impl RandomElectionStack {
    fn resolving(&mut self) -> Result<Resolving, Failure> {
        self.resolving
            .take()
            .ok_or_else(|| assertion("No pinned election waits for a tie-break"))
    }

    fn until_waiting(&mut self, ctx: &mut Ctx<'_>, run: &mut Resolving) -> Result<(), Failure> {
        let stored = self.prepare(ctx, &run.election)?;
        let session = self.start_tally(ctx)?;
        let resolutions = wait_for_tie_break(ctx, &session)?;
        let names = stored
            .candidates
            .get(run.waiting)
            .cloned()
            .unwrap_or_default();
        let contest_id = stored
            .contests
            .get(run.waiting)
            .cloned()
            .unwrap_or_default();
        let tie = run.expected.contests[run.waiting]
            .contest
            .tie
            .clone()
            .unwrap_or_default();
        let mut problems = Vec::new();
        // One resolution waits: the tie of the contest's own count, as the
        // reference has it; its breakdowns' ties wait without one of their own.
        let resolution = py::single(resolutions)?;
        let mut tied: Vec<String> = resolution["resolution_data"]["tied_candidate_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|id| {
                let id = py::str(id);
                names.get(&id).cloned().unwrap_or(id)
            })
            .collect();
        tied.sort();
        if resolution["resolution_type"] != json!("irv_tie_break")
            || resolution["status"] != json!("pending")
            || py::str(&resolution["contest_id"]) != contest_id
            || tied != tie.tied
        {
            problems.push(format!(
                "the tally waits for {resolution}, not for the tie of {:?} in contest {}",
                tie.tied, run.expected.contests[run.waiting].name
            ));
        }
        // windmill links the paused run's results event to its execution,
        // creates the pending record and sets AWAITING_INPUT in one
        // transaction (`execute_tally_session`), so the wait above already
        // sees the results linked.
        let results = stored_results(&session)?;
        let actual = stored_count(&run.election, &stored, &results);
        problems.extend(check::differences(
            &run.expected,
            &actual,
            CheckScope::Stack,
        ));
        problems.extend(area_row_problems(&run.election, &stored, &results));
        // The session's first run carries nothing.
        problems.extend(lot_problems(&run.election, &stored, &results, &[]));
        let drawn = actual.contests[run.by_lot]
            .contest
            .tie
            .as_ref()
            .map(|tie| tie.drawn.clone())
            .unwrap_or_default();
        ctx.info(format!(
            "The tally waits for the tie of {:?} in contest {}; the lot (seed {}) drew {drawn:?} in contest {}.",
            tie.tied,
            run.expected.contests[run.waiting].name,
            run_seed(&results),
            run.expected.contests[run.by_lot].name
        ));
        run.stored = Some(stored);
        run.session = Some(session);
        run.first = Some(results);
        if problems.is_empty() {
            Ok(())
        } else {
            Err(assertion(format!(
                "The paused tally of {} differs from the reference:\n    {}",
                run.file,
                problems.join("\n    ")
            )))
        }
    }

    fn resolve(
        &mut self,
        ctx: &mut Ctx<'_>,
        run: &mut Resolving,
        name: &str,
    ) -> Result<(), Failure> {
        let (Some(stored), Some(session)) = (run.stored.as_ref(), run.session.clone()) else {
            return Err(assertion("The tally did not wait for a tie-break"));
        };
        let contest_id = stored
            .contests
            .get(run.waiting)
            .cloned()
            .unwrap_or_default();
        let candidate = stored
            .candidates
            .get(run.waiting)
            .into_iter()
            .flatten()
            .find(|(_, candidate)| *candidate == name)
            .map(|(id, _)| id.clone())
            .ok_or_else(|| assertion(format!("No candidate {name} in the waiting contest")))?;
        let event = self.base.event()?;
        let resolution = format!("{contest_id}:{candidate}");
        let (_, output) = self.base.step(
            ctx,
            &[
                "submit-tally-resolution",
                "--election-event-id",
                &event,
                "--tally-id",
                &session,
                "--resolution",
                &resolution,
            ],
            true,
        )?;
        // step-cli reports a refused resolution on its output, not its status.
        if !output.contains("Success!") {
            return Err(assertion(format!(
                "The resolution for {name} was refused:\n{}",
                diagnostics::summary(&output)
            )));
        }
        self.base.completed(
            ctx,
            "sequent_backend_tally_session",
            &session,
            "The tally rerun after the tie-break resolution",
            TALLY_SECONDS,
        )?;
        run.chosen = Some(name.to_string());
        Ok(())
    }
}

/// Checks that `got`, a result whose tie the reference leaves to an external
/// procedure (`expected`), took the administrator's decisions `given`, one
/// per seat in seat order: its tie is the same (candidates, seats, votes),
/// still waits while seats are left, its seats went to `given` without a lot,
/// and it elects the candidates elected above the tie and then `given`. Then
/// sets `got` back to the reference's terms, for the rest of the comparison.
fn took_resolution(
    problems: &mut Vec<String>,
    at: &str,
    expected: &Tally,
    got: &mut Tally,
    given: &[String],
) {
    let tie = expected.tie.clone().unwrap_or_default();
    let resolved = got.tie.as_ref().is_some_and(|got| {
        got.tied == tie.tied
            && got.seats == tie.seats
            && got.votes == tie.votes
            && got.pending == ((given.len() as u64) < tie.seats)
            && got.drawn == given
            && got.draws.is_empty()
    });
    let (above, filled) = got
        .winners
        .split_at(expected.winners.len().min(got.winners.len()));
    let mut filled = filled.to_vec();
    filled.sort();
    let mut wanted = given.to_vec();
    wanted.sort();
    if !resolved || above != expected.winners.as_slice() || filled != wanted {
        problems.push(format!(
            "{at}: the decisions for {given:?} give {:?} elected and the tie {:?}",
            got.winners, got.tie
        ));
    }
    got.tie = Some(tie);
    got.winners = expected.winners.clone();
    got.published.positions = (1..=got.winners.len() as u64).collect();
}

/// What is wrong with the rerun of `run` after its tie-break resolution:
/// new results; the waiting contest electing the chosen candidate with its
/// tie resolved and not drawn, and so each breakdown that ties the same
/// candidates (velvet applies the contest's resolution to the same tie,
/// `tie_break::decide`), while a breakdown's other tie still waits; every
/// lot of the first run carried from its seed and results with the same
/// candidates; the rerun's own seed a fresh one; and the rest as the
/// reference counts it.
fn resolved_problems(run: &Resolving, results: &Json) -> Result<Vec<String>, Failure> {
    let (Some(stored), Some(first), Some(chosen)) =
        (run.stored.as_ref(), run.first.as_ref(), run.chosen.as_ref())
    else {
        return Err(assertion("No tie-break was resolved"));
    };
    let mut problems = Vec::new();
    let first_id = py::str(&first["event"][0]["id"]);
    let second_id = py::str(&results["event"][0]["id"]);
    if first_id == second_id {
        problems.push(format!(
            "the rerun stored no new results: results event {first_id} again"
        ));
    }
    let (first_seed, second_seed) = (run_seed(first), run_seed(results));
    if first_seed == second_seed {
        problems.push(format!(
            "the rerun drew from the first run's seed {first_seed}, not a fresh one"
        ));
    }
    let before = stored_count(&run.election, stored, first);
    let mut actual = stored_count(&run.election, stored, results);
    // The waiting contest elects the chosen candidate, by the resolution, and
    // so does each breakdown that ties the same candidates.
    let waiting = &run.expected.contests[run.waiting];
    let tied = waiting.contest.tie.as_ref().map(|tie| tie.tied.clone());
    let got = &mut actual.contests[run.waiting];
    took_resolution(
        &mut problems,
        &format!("contest {}", waiting.name),
        &waiting.contest,
        &mut got.contest,
        std::slice::from_ref(chosen),
    );
    for (area, expected) in &waiting.areas {
        let same = expected
            .tie
            .as_ref()
            .is_some_and(|tie| tie.pending && Some(&tie.tied) == tied.as_ref());
        if let (true, Some(got)) = (same, got.areas.get_mut(area)) {
            let at = format!("contest {} area {area}", waiting.name);
            took_resolution(
                &mut problems,
                &at,
                expected,
                got,
                std::slice::from_ref(chosen),
            );
        }
    }
    // Each tie the first run drew is carried, with the candidates it drew.
    let by_lot = &run.expected.contests[run.by_lot].name;
    let origin = (first_seed.clone(), Some(first_id.clone()));
    let tallies = |count: &Count| -> Vec<(String, Option<SeatTieDraws>)> {
        let contest = &count.contests[run.by_lot];
        std::iter::once((format!("contest {by_lot}"), &contest.contest))
            .chain(
                contest
                    .areas
                    .iter()
                    .map(|(area, tally)| (format!("contest {by_lot} area {area}"), tally)),
            )
            .map(|(at, tally)| {
                (
                    at,
                    tally
                        .tie
                        .as_ref()
                        .map(|tie| (tie.drawn.clone(), tie.draws.clone())),
                )
            })
            .collect()
    };
    for ((at, then), (_, now)) in tallies(&before).into_iter().zip(tallies(&actual)) {
        let (Some((drawn, _)), Some((again, draws))) = (then, now) else {
            problems.push(format!("{at}: no tie settled by lot in both runs"));
            continue;
        };
        if drawn != again
            || draws.is_empty()
            || draws
                .iter()
                .any(|draw| draw.carried.as_ref() != Some(&origin))
        {
            problems.push(format!(
                "{at}: the first run drew {drawn:?}, the rerun {again:?} with draws {draws:?}, \
                 not carried from seed {first_seed} of results {first_id}"
            ));
        }
    }
    problems.extend(check::differences(
        &run.expected,
        &actual,
        CheckScope::Stack,
    ));
    problems.extend(area_row_problems(&run.election, stored, results));
    // The rerun may carry only the first run's draws.
    problems.extend(lot_problems(
        &run.election,
        stored,
        results,
        &[(first_seed.clone(), first_id.clone())],
    ));
    Ok(problems)
}

/// The candidates a tie's lot drew, and its recorded draws.
type SeatTieDraws = (Vec<String>, Vec<lot::Draw>);

/// An election run as pinned whose one contest ties three candidates for two
/// seats left to an external procedure: windmill keeps a tie-break record per
/// seat (`handle_pending_irv_resolutions`), the first for the three tied
/// candidates, the next for the two the first decision leaves. A changed
/// decision on the first seat sets the later seat's record aside
/// (`superseded`), and the rerun waits for that seat again in a new record.
struct Seats {
    /// Its file under the pinned elections.
    file: String,
    election: Election,
    /// The reference count; its contest's tie waits for both seats.
    expected: Count,
    /// The tie, as the reference counts it.
    tie: reference::SeatTie,
    stored: Option<Stored>,
    session: Option<String>,
    /// The session's tie-break records the case expects, oldest first.
    records: Vec<SeatRecord>,
}

/// A tie-break record of the two-seat case: its id (empty until the case
/// has seen it), the names it ties, sorted, the name it gives the seat to
/// and its status (`pending`, `resolved` or `superseded`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct SeatRecord {
    id: String,
    tied: Vec<String>,
    given: Option<String>,
    status: String,
}

impl SeatRecord {
    /// A record the rerun is to create: waiting for the seat `tied` tie for.
    fn waiting(tied: Vec<String>) -> Self {
        SeatRecord {
            tied,
            status: "pending".to_string(),
            ..SeatRecord::default()
        }
    }

    fn of(record: &Json, names: &HashMap<String, String>) -> Self {
        let (tied, given) = record_names(record, names);
        SeatRecord {
            id: py::str(&record["id"]),
            tied,
            given,
            status: py::str(&record["status"]),
        }
    }
}

/// What differs between the session's tie-break records `got` and those the
/// case expects, `want` (both oldest first): as many records, each for the
/// same tied candidates, given to the same candidate and in the same status,
/// and a record the case has seen keeps its id. A stale record reused for
/// another tie shows as one record too few.
fn record_problems(want: &[SeatRecord], got: &[SeatRecord]) -> Vec<String> {
    if want.len() != got.len() {
        return vec![format!(
            "{} tie-break records, not {}: {got:?}",
            got.len(),
            want.len()
        )];
    }
    want.iter()
        .zip(got)
        .enumerate()
        .filter(|(_, (want, got))| {
            (!want.id.is_empty() && want.id != got.id)
                || want.tied != got.tied
                || want.given != got.given
                || want.status != got.status
        })
        .map(|(index, (want, got))| format!("record {} is {got:?}, not {want:?}", index + 1))
        .collect()
}

/// The contest of `expected` whose tie for two seats waits for an external
/// procedure, and the tie; the election must have no other tie.
fn two_seat_tie(expected: &Count) -> Result<(usize, reference::SeatTie), String> {
    let ties: Vec<(usize, &reference::SeatTie)> = expected
        .contests
        .iter()
        .enumerate()
        .filter_map(|(index, contest)| contest.contest.tie.as_ref().map(|tie| (index, tie)))
        .collect();
    match ties.as_slice() {
        [(index, tie)] if tie.pending && tie.seats == 2 && tie.tied.len() == 3 => {
            Ok((*index, (*tie).clone()))
        }
        _ => Err(format!(
            "the election must tie three candidates for two seats of one contest, left to an \
             external procedure; it ties {:?}",
            ties.iter().map(|(_, tie)| tie).collect::<Vec<_>>()
        )),
    }
}

/// The tally session's status and its tie-break records, oldest first.
fn seat_records(session: &str) -> Result<(Json, Vec<Json>), Failure> {
    let seen = Hasura::admin()?.query(
        "query ($session: uuid!) {
          sessions: sequent_backend_tally_session(where: {id: {_eq: $session}}) { execution_status }
          records: sequent_backend_tally_session_resolution(where: {tally_session_id: {_eq: $session}},
            order_by: {created_at: asc}) { id contest_id resolution_type status resolution_data }
        }",
        json!({"session": session}),
    )?;
    let records = seen["records"].as_array().cloned().unwrap_or_default();
    Ok((seen["sessions"][0]["execution_status"].clone(), records))
}

/// The pending tie-break record of tally session `session` once its tally
/// waits for one, failing when it ends without waiting.
fn wait_for_seat(ctx: &mut Ctx<'_>, session: &str) -> Result<Json, Failure> {
    // A completed tally a revision reruns may still read SUCCESS when the
    // wait starts: only a SUCCESS after another status ends it.
    let mut ran = false;
    wait_until(
        ctx,
        "the tally waiting for a seat's tie-break",
        |_| {
            let (status, records) = seat_records(session).map_err(Error::Fail)?;
            let ended = status == json!("SUCCESS") && ran;
            ran |= status != json!("SUCCESS");
            if ended || status == json!("FAILED") || status == json!("CANCELLED") {
                return Err(Error::Fail(assertion(format!(
                    "The tally ended in {} without waiting for a seat's tie-break",
                    py::str(&status)
                ))));
            }
            Ok((status == json!("AWAITING_INPUT"))
                .then(|| {
                    records
                        .into_iter()
                        .find(|record| record["status"] == json!("pending"))
                })
                .flatten())
        },
        TALLY_SECONDS,
        3.0,
    )
}

/// The names of the candidates a tie-break record ties, sorted, and the name
/// of the candidate it was given, if any.
fn record_names(record: &Json, names: &HashMap<String, String>) -> (Vec<String>, Option<String>) {
    let name = |id: &Json| {
        let id = py::str(id);
        names.get(&id).cloned().unwrap_or(id)
    };
    let data = &record["resolution_data"];
    let mut tied: Vec<String> = data["tied_candidate_ids"]
        .as_array()
        .into_iter()
        .flatten()
        .map(name)
        .collect();
    tied.sort();
    let given = Some(&data["resolved_by_candidate_id"])
        .filter(|id| !id.is_null())
        .map(name);
    (tied, given)
}

/// `tied` without `taken`, sorted.
fn left_after(tied: &[String], taken: &[&str]) -> Vec<String> {
    let mut left: Vec<String> = tied
        .iter()
        .filter(|name| !taken.contains(&name.as_str()))
        .cloned()
        .collect();
    left.sort();
    left
}

/// The seats the expected records give, in seat order: the first seat's
/// live record, then the live record of the seat it leaves.
fn seats_given(records: &[SeatRecord]) -> Vec<String> {
    records
        .iter()
        .filter(|record| record.status == "resolved")
        .filter_map(|record| record.given.clone())
        .collect()
}

/// What is wrong with `results`, the stored results of a run of the
/// two-seat case once the seats `given` (in seat order) are decided: the
/// contest, and the area that ties the same candidates, must keep the tie
/// with those seats filled by the decisions and the rest waiting, elect
/// exactly those candidates, and count the rest as the reference does; one
/// stored row per area; and a lot record of the run that carries nothing
/// (the election has no tie settled by lot).
fn seat_result_problems(
    run: &Seats,
    stored: &Stored,
    results: &Json,
    given: &[String],
) -> Vec<String> {
    let mut problems = Vec::new();
    let mut actual = stored_count(&run.election, stored, results);
    let wanted = &run.expected.contests[0];
    let got = &mut actual.contests[0];
    took_resolution(
        &mut problems,
        &format!("contest {}", wanted.name),
        &wanted.contest,
        &mut got.contest,
        given,
    );
    for (area, expected) in &wanted.areas {
        let same = expected
            .tie
            .as_ref()
            .is_some_and(|tie| tie.pending && tie.tied == run.tie.tied);
        if let (true, Some(got)) = (same, got.areas.get_mut(area)) {
            let at = format!("contest {} area {area}", wanted.name);
            took_resolution(&mut problems, &at, expected, got, given);
        }
    }
    problems.extend(check::differences(
        &run.expected,
        &actual,
        CheckScope::Stack,
    ));
    problems.extend(area_row_problems(&run.election, stored, results));
    problems.extend(lot_problems(&run.election, stored, results, &[]));
    problems
}

impl RandomElectionStack {
    fn seats(&mut self) -> Result<Seats, Failure> {
        self.seats
            .take()
            .ok_or_else(|| assertion("No pinned election ties two seats"))
    }

    /// The contest's stored id and its candidates' names by id.
    fn seat_contest(run: &Seats) -> Result<(String, HashMap<String, String>), Failure> {
        let stored = run
            .stored
            .as_ref()
            .ok_or_else(|| assertion("The election was not run"))?;
        Ok((
            stored.contests.first().cloned().unwrap_or_default(),
            stored.candidates.first().cloned().unwrap_or_default(),
        ))
    }

    /// Checks that `record`, the pending one, is the contest's and ties `tied`.
    fn check_waiting(run: &Seats, record: &Json, tied: &[String]) -> Result<(), Failure> {
        let (contest_id, names) = Self::seat_contest(run)?;
        let (got, _) = record_names(record, &names);
        if py::str(&record["contest_id"]) != contest_id
            || record["resolution_type"] != json!("irv_tie_break")
            || got != tied
        {
            return Err(assertion(format!(
                "The tally of {} waits for {record}, not for the seat {tied:?} tie for",
                run.file
            )));
        }
        Ok(())
    }

    /// Checks a stop of the case (`at`): the session's tie-break records are
    /// the expected ones (and the case learns the ids of new ones), and the
    /// newest run's stored results fill the seats the live records give and
    /// count the rest as the reference does.
    fn check_stop(ctx: &mut Ctx<'_>, run: &mut Seats, at: &str) -> Result<(), Failure> {
        let (_, names) = Self::seat_contest(run)?;
        let session = run.session.clone().unwrap_or_default();
        let (_, records) = seat_records(&session)?;
        let got: Vec<SeatRecord> = records
            .iter()
            .map(|record| SeatRecord::of(record, &names))
            .collect();
        let mut problems = record_problems(&run.records, &got);
        if problems.is_empty() {
            run.records = got;
        }
        let given = seats_given(&run.records);
        let stored = run
            .stored
            .as_ref()
            .ok_or_else(|| assertion("The election was not run"))?;
        let results = stored_results(&session)?;
        problems.extend(seat_result_problems(run, stored, &results, &given));
        if !problems.is_empty() {
            return Err(assertion(format!(
                "{at} of {}:\n    {}",
                run.file,
                problems.join("\n    ")
            )));
        }
        let statuses: Vec<String> = run
            .records
            .iter()
            .map(|record| format!("{:?} {} {:?}", record.tied, record.status, record.given))
            .collect();
        ctx.info(format!(
            "{at}: the seats go to {given:?}; records {}.",
            statuses.join(", ")
        ));
        Ok(())
    }

    /// Submits the decision giving the seat of `record` (or, without one,
    /// the contest's waiting seat) to the candidate named `name`.
    fn give_seat(
        &mut self,
        ctx: &mut Ctx<'_>,
        run: &Seats,
        name: &str,
        record: Option<&str>,
    ) -> Result<(), Failure> {
        let (contest_id, names) = Self::seat_contest(run)?;
        let session = run.session.clone().unwrap_or_default();
        let candidate = names
            .iter()
            .find(|(_, candidate)| *candidate == name)
            .map(|(id, _)| id.clone())
            .ok_or_else(|| assertion(format!("No candidate {name} in the tied contest")))?;
        let event = self.base.event()?;
        let resolution = format!("{contest_id}:{candidate}");
        let mut args = vec![
            "submit-tally-resolution",
            "--election-event-id",
            &event,
            "--tally-id",
            &session,
            "--resolution",
            &resolution,
        ];
        if let Some(record) = record {
            args.extend(["--resolution-id", record]);
        }
        let (_, output) = self.base.step(ctx, &args, true)?;
        // step-cli reports a refused resolution on its output, not its status.
        if !output.contains("Success!") {
            return Err(assertion(format!(
                "The resolution giving a seat to {name} was refused:\n{}",
                diagnostics::summary(&output)
            )));
        }
        Ok(())
    }

    /// Waits for the rerun to wait on the seat the first seat's live
    /// decision leaves, in a new record, and checks the stop.
    fn wait_for_seat_left(ctx: &mut Ctx<'_>, run: &mut Seats, at: &str) -> Result<(), Failure> {
        let session = run.session.clone().unwrap_or_default();
        let record = wait_for_seat(ctx, &session)?;
        let first = seats_given(&run.records)
            .first()
            .cloned()
            .ok_or_else(|| assertion("No seat was given"))?;
        let left = left_after(&run.tie.tied, &[first.as_str()]);
        Self::check_waiting(run, &record, &left)?;
        run.records.push(SeatRecord::waiting(left));
        Self::check_stop(ctx, run, at)
    }

    fn seats_until_waiting(&mut self, ctx: &mut Ctx<'_>, run: &mut Seats) -> Result<(), Failure> {
        let stored = self.prepare(ctx, &run.election)?;
        let session = self.start_tally(ctx)?;
        run.stored = Some(stored);
        run.session = Some(session.clone());
        let record = wait_for_seat(ctx, &session)?;
        Self::check_waiting(run, &record, &run.tie.tied)?;
        run.records = vec![SeatRecord::waiting(run.tie.tied.clone())];
        Self::check_stop(ctx, run, "The paused tally")
    }

    /// Gives the waiting seat to `name` and expects its record resolved.
    fn give_waiting_seat(
        &mut self,
        ctx: &mut Ctx<'_>,
        run: &mut Seats,
        name: &str,
    ) -> Result<(), Failure> {
        self.give_seat(ctx, run, name, None)?;
        let waiting = run
            .records
            .iter_mut()
            .find(|record| record.status == "pending")
            .ok_or_else(|| assertion("No seat waits for a decision"))?;
        waiting.status = "resolved".to_string();
        waiting.given = Some(name.to_string());
        Ok(())
    }

    fn give_both_seats(
        &mut self,
        ctx: &mut Ctx<'_>,
        run: &mut Seats,
        first: &str,
        second: &str,
    ) -> Result<(), Failure> {
        self.give_waiting_seat(ctx, run, first)?;
        Self::wait_for_seat_left(
            ctx,
            run,
            &format!("The rerun after the first seat went to {first}"),
        )?;
        self.give_waiting_seat(ctx, run, second)?;
        let session = run.session.clone().unwrap_or_default();
        self.base.completed(
            ctx,
            "sequent_backend_tally_session",
            &session,
            "The tally rerun after both seats' resolutions",
            TALLY_SECONDS,
        )?;
        Self::check_stop(
            ctx,
            run,
            &format!("The tally after the seats went to {first} and {second}"),
        )
    }

    /// Revises the first seat for `name`, naming its record: the record
    /// changes, and a changed decision sets every later live record of the
    /// contest aside (resolved or still waiting), which stays set aside.
    fn revise_first_seat(
        &mut self,
        ctx: &mut Ctx<'_>,
        run: &mut Seats,
        name: &str,
    ) -> Result<(), Failure> {
        let Some(first) = run.records.first().cloned() else {
            return Err(assertion("No seat was given"));
        };
        self.give_seat(ctx, run, name, Some(&first.id))?;
        let changed = first.given.as_deref() != Some(name);
        for (index, record) in run.records.iter_mut().enumerate() {
            if index == 0 {
                record.given = Some(name.to_string());
            } else if changed && record.status != "superseded" {
                record.status = "superseded".to_string();
            }
        }
        let (_, names) = Self::seat_contest(run)?;
        let session = run.session.clone().unwrap_or_default();
        let (_, records) = seat_records(&session)?;
        // The rerun the revision starts may already have added the record
        // of the seat it waits for: the next stop checks that one.
        let got: Vec<SeatRecord> = records
            .iter()
            .take(run.records.len())
            .map(|record| SeatRecord::of(record, &names))
            .collect();
        let problems = record_problems(&run.records, &got);
        if !problems.is_empty() {
            return Err(assertion(format!(
                "Revising the first seat of {} for {name}:\n    {}",
                run.file,
                problems.join("\n    ")
            )));
        }
        ctx.info(format!(
            "Record {} of the first seat now gives it to {name}; {} later record(s) set aside.",
            first.id,
            run.records
                .iter()
                .filter(|record| record.status == "superseded")
                .count()
        ));
        Ok(())
    }

    fn seat_left_after_revision(
        &mut self,
        ctx: &mut Ctx<'_>,
        run: &mut Seats,
    ) -> Result<(), Failure> {
        // The revised first seat leaves a tie no live record decides: the
        // rerun waits for it in a new record, never in a set-aside one.
        let first = seats_given(&run.records)
            .first()
            .cloned()
            .unwrap_or_default();
        Self::wait_for_seat_left(
            ctx,
            run,
            &format!("The rerun after the first seat was revised for {first}"),
        )
    }

    fn give_seat_left(
        &mut self,
        ctx: &mut Ctx<'_>,
        run: &mut Seats,
        name: &str,
    ) -> Result<(), Failure> {
        self.give_waiting_seat(ctx, run, name)?;
        let session = run.session.clone().unwrap_or_default();
        self.base.completed(
            ctx,
            "sequent_backend_tally_session",
            &session,
            "The tally rerun after the seat left was given",
            TALLY_SECONDS,
        )?;
        Self::check_stop(
            ctx,
            run,
            &format!("The tally after the seat left went to {name}"),
        )
    }
}

fn kw_seats_election(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let file = args.string("file")?;
    on(ctx, |me, ctx| {
        let pinned = super::PinnedElection {
            seed: None,
            election: file.clone(),
            note: String::new(),
        };
        let election = pinned.load().map_err(assertion)?;
        let expected = reference::count(&election);
        let (contest, tie) = two_seat_tie(&expected).map_err(assertion)?;
        if contest != 0 || election.contests.len() != 1 {
            return Err(assertion(format!(
                "{file} must hold only the contest that ties"
            )));
        }
        ctx.info(format!(
            "Pinned {file}: contest {} ties {:?} for two seats, left to an external procedure.",
            election.contests[0].name, tie.tied
        ));
        me.seats = Some(Seats {
            file,
            election,
            expected,
            tie,
            stored: None,
            session: None,
            records: Vec::new(),
        });
        Ok(())
    })
}

/// Runs `step` on the pinned election that ties two seats.
fn with_seats(
    ctx: &mut Ctx<'_>,
    step: impl FnOnce(&mut RandomElectionStack, &mut Ctx<'_>, &mut Seats) -> Result<(), Failure>,
) -> KwResult {
    on(ctx, |me, ctx| {
        let mut run = me.seats()?;
        let outcome = step(me, ctx, &mut run);
        me.seats = Some(run);
        outcome
    })
}

fn kw_seats_until_waiting(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    with_seats(ctx, |me, ctx, run| me.seats_until_waiting(ctx, run))
}

fn kw_give_both_seats(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (first, second) = (args.string("first")?, args.string("second")?);
    with_seats(ctx, |me, ctx, run| {
        me.give_both_seats(ctx, run, &first, &second)
    })
}

fn kw_revise_first_seat(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    with_seats(ctx, |me, ctx, run| me.revise_first_seat(ctx, run, &name))
}

fn kw_seat_left(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    with_seats(ctx, |me, ctx, run| me.seat_left_after_revision(ctx, run))
}

fn kw_give_seat_left(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    with_seats(ctx, |me, ctx, run| me.give_seat_left(ctx, run, &name))
}

fn kw_resolving_election(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let file = args.string("file")?;
    on(ctx, |me, ctx| {
        let pinned = super::PinnedElection {
            seed: None,
            election: file.clone(),
            note: String::new(),
        };
        let election = pinned.load().map_err(assertion)?;
        let expected = reference::count(&election);
        let (waiting, by_lot) = resolving_contests(&expected).map_err(assertion)?;
        ctx.info(format!(
            "Pinned {file}: contest {} leaves its tie to an external procedure, contest {} settles its tie by lot.",
            expected.contests[waiting].name, expected.contests[by_lot].name
        ));
        me.resolving = Some(Resolving {
            file,
            election,
            expected,
            waiting,
            by_lot,
            stored: None,
            session: None,
            first: None,
            chosen: None,
        });
        Ok(())
    })
}

fn kw_until_waiting(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        let mut run = me.resolving()?;
        let outcome = me.until_waiting(ctx, &mut run);
        me.resolving = Some(run);
        outcome
    })
}

fn kw_resolve(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    on(ctx, |me, ctx| {
        let mut run = me.resolving()?;
        let outcome = me.resolve(ctx, &mut run, &name);
        me.resolving = Some(run);
        outcome
    })
}

fn kw_resolved(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        let run = me.resolving()?;
        let session = run.session.clone().unwrap_or_default();
        let outcome = stored_results(&session).and_then(|results| {
            ctx.info(format!(
                "The rerun stored results event {} (lot seed {}).",
                py::str(&results["event"][0]["id"]),
                run_seed(&results)
            ));
            resolved_problems(&run, &results)
        });
        let file = run.file.clone();
        me.resolving = Some(run);
        let problems = outcome?;
        if problems.is_empty() {
            Ok(())
        } else {
            Err(assertion(format!(
                "The rerun of {file} after the tie-break resolution:\n    {}",
                problems.join("\n    ")
            )))
        }
    })
}

/// The `RandomElectionStack` library.
pub fn library() -> LibraryDef {
    LibraryDef {
        name: "RandomElectionStack".into(),
        scope: Scope::Test,
        create: || Box::new(RandomElectionStack::default()),
        keywords: vec![
            KeywordDef::native(
                "the random elections of seed ${seed} for the stack, ${count} in all",
                &[],
                kw_seeds,
            ),
            KeywordDef::native("the pinned stack elections", &[], kw_pinned),
            KeywordDef::native(
                "each election is imported, voted and tallied on the stack",
                &[],
                kw_run,
            ),
            KeywordDef::native(
                "every stored result matches the reference and keeps the invariants",
                &[],
                kw_all_match,
            ),
            KeywordDef::native("archive the random election event", &[], kw_archive),
            KeywordDef::native(
                "the pinned stack election ${file}, its ties as its contests leave them",
                &[],
                kw_resolving_election,
            ),
            KeywordDef::native(
                "it is imported, voted and tallied on the stack until the tally waits for a tie-break",
                &[],
                kw_until_waiting,
            ),
            KeywordDef::native(
                "an administrator resolves the waiting tie for ${name}",
                &[],
                kw_resolve,
            ),
            KeywordDef::native(
                "the rerun elects the chosen candidate and keeps the candidates the lot drew",
                &[],
                kw_resolved,
            ),
            KeywordDef::native(
                "the pinned stack election ${file}, its tie for two seats left to an external procedure",
                &[],
                kw_seats_election,
            ),
            KeywordDef::native(
                "it is imported, voted and tallied on the stack until the tally waits for the first seat",
                &[],
                kw_seats_until_waiting,
            ),
            KeywordDef::native(
                "an administrator gives the first seat to ${first} and the second to ${second}",
                &[],
                kw_give_both_seats,
            ),
            KeywordDef::native(
                "the administrator revises the first seat for ${name}, naming its record",
                &[],
                kw_revise_first_seat,
            ),
            KeywordDef::native(
                "the rerun sets the later seat aside and waits for the seat the revision leaves",
                &[],
                kw_seat_left,
            ),
            KeywordDef::native(
                "giving the seat left to ${name} elects both",
                &[],
                kw_give_seat_left,
            ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stack_runs_a_small_copy_with_every_sheet_and_without_a_pending_tie() {
        let plan = Plan::load(&repository_root(), "ovcs").expect("plan");
        for seed in 1..=120 {
            let drawn = generate::generate(&plan, seed, "ovcs").expect("election");
            let (election, changes) = for_stack(&drawn);
            assert!(election.ballots.len() <= STACK_BALLOTS);
            // Every sheet, whatever its status: windmill's rule decides.
            assert_eq!(election.sheets, drawn.sheets);
            assert!(election.problems().is_empty());
            assert_eq!(changes.is_empty(), election == drawn);
            assert!(!reference::count(&election).contests.iter().any(|contest| {
                contest.rounds.iter().any(|round| round.pending)
                    || contest.contest.tie.as_ref().is_some_and(|tie| tie.pending)
            }));
        }
    }

    /// Review F11 (live run): a parent area has one stored row, its own
    /// ballots; the area check expected two and must now catch a second.
    #[test]
    fn each_area_has_one_stored_result_per_contest() {
        let plan = Plan::load(&repository_root(), "ovcs").expect("plan");
        let election = (1..=200)
            .map(|seed| generate::generate(&plan, seed, "ovcs").expect("election"))
            .find(|election| !election.parents().is_empty())
            .expect("an election with a parent area");
        let stored = Stored {
            election: "e".to_string(),
            contests: (0..election.contests.len())
                .map(|i| format!("c{i}"))
                .collect(),
            candidates: Vec::new(),
            areas: (0..election.areas.len()).map(|i| format!("a{i}")).collect(),
        };
        let row = |contest: &str, area: &str| json!({"contest_id": contest, "area_id": area});
        let mut areas: Vec<Json> = Vec::new();
        for contest in &stored.contests {
            for area in &stored.areas {
                areas.push(row(contest, area));
            }
        }
        let results = json!({"areas": areas.clone()});
        assert!(area_row_problems(&election, &stored, &results).is_empty());
        let parent = election.parents()[0];
        areas.push(row("c0", &stored.areas[parent]));
        let found = area_row_problems(&election, &stored, &json!({"areas": areas}));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("2 stored results, not one"), "{found:?}");
    }

    /// Review F11: the stack scope skipped parent areas; their stored row
    /// is the area's own ballots and is compared like any other.
    #[test]
    fn the_stack_compares_parent_areas_too() {
        let plan = Plan::load(&repository_root(), "ovcs").expect("plan");
        let election = (1..=200)
            .map(|seed| generate::generate(&plan, seed, "ovcs").expect("election"))
            .find(|election| !election.parents().is_empty())
            .expect("an election with a parent area");
        let expected = reference::count(&election);
        let mut actual = expected.clone();
        let parent = election.areas[election.parents()[0]].name.clone();
        actual.contests[0]
            .areas
            .get_mut(&parent)
            .expect("the parent's own result")
            .valid += 1;
        let found = check::differences(&expected, &actual, CheckScope::Stack);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains(&parent), "{found:?}");
    }

    /// The pinned election of the two-seat case ties Ada, Bo and Cy for both
    /// of Board's seats, left to an external procedure, and nothing else.
    #[test]
    fn the_two_seat_case_ties_three_candidates_for_two_seats() {
        let pinned = super::super::PinnedElection {
            seed: None,
            election: "stack-external-tie-two-seats.json".to_string(),
            note: String::new(),
        };
        let election = pinned.load().expect("the pinned election");
        assert!(election.ballots.len() <= STACK_BALLOTS);
        let expected = reference::count(&election);
        let (contest, tie) = two_seat_tie(&expected).expect("a tie for two seats");
        assert_eq!(contest, 0);
        assert_eq!(tie.tied, vec!["Ada", "Bo", "Cy"]);
        assert!(expected.contests[0].contest.winners.is_empty());
        // Giving the first seat to Ada leaves Bo and Cy for the second;
        // revising it for Cy leaves Ada and Bo.
        assert_eq!(left_after(&tie.tied, &["Ada"]), vec!["Bo", "Cy"]);
        assert_eq!(left_after(&tie.tied, &["Cy"]), vec!["Ada", "Bo"]);
        // The tie-break case's election is not a two-seat one.
        let other = super::super::PinnedElection {
            seed: None,
            election: "stack-external-and-lot-ties.json".to_string(),
            note: String::new(),
        };
        let other = reference::count(&other.load().expect("the pinned election"));
        assert!(two_seat_tie(&other).is_err());
    }

    fn seat(id: &str, tied: &[&str], given: Option<&str>, status: &str) -> SeatRecord {
        SeatRecord {
            id: id.to_string(),
            tied: tied.iter().map(|name| name.to_string()).collect(),
            given: given.map(str::to_string),
            status: status.to_string(),
        }
    }

    /// Review round 6, finding 4: each stop of the two-seat case checks the
    /// session's records. Revising the first seat while the second waits
    /// must leave the waiting record set aside and a new one for the seat
    /// the revision leaves: a stale record reused for it is caught.
    #[test]
    fn the_two_seat_case_checks_every_record_and_its_status() {
        let want = vec![
            seat("s1", &["Ada", "Bo", "Cy"], Some("Ada"), "resolved"),
            seat("s2", &["Bo", "Cy"], Some("Bo"), "superseded"),
            seat("s3", &["Ada", "Bo"], None, "superseded"),
            SeatRecord::waiting(vec!["Bo".to_string(), "Cy".to_string()]),
        ];
        let mut got = want.clone();
        got[3].id = "s4".to_string();
        assert!(record_problems(&want, &got).is_empty());
        assert_eq!(seats_given(&want), vec!["Ada".to_string()]);
        // The stale waiting record reused: one record too few.
        let reused = vec![
            want[0].clone(),
            want[1].clone(),
            seat("s3", &["Ada", "Bo"], None, "pending"),
        ];
        let found = record_problems(&want, &reused);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("3 tie-break records, not 4"), "{found:?}");
        // A set-aside decision still live, or a known record's id changed.
        let mut live = got.clone();
        live[1].status = "resolved".to_string();
        assert!(record_problems(&want, &live)[0].starts_with("record 2 is"));
        let mut other = got.clone();
        other[0].id = "elsewhere".to_string();
        assert!(record_problems(&want, &other)[0].starts_with("record 1 is"));
        // Both seats given, in seat order.
        let mut done = got;
        done[3].status = "resolved".to_string();
        done[3].given = Some("Cy".to_string());
        assert_eq!(
            seats_given(&done),
            vec!["Ada".to_string(), "Cy".to_string()]
        );
    }

    /// The stored tie of a two-seat result must keep waiting until both
    /// seats are given, fill them in seat order and elect exactly them.
    #[test]
    fn a_result_takes_the_decisions_of_each_seat_given() {
        let tie = reference::SeatTie {
            tied: vec!["Ada".to_string(), "Bo".to_string(), "Cy".to_string()],
            seats: 2,
            votes: 5,
            pending: true,
            ..Default::default()
        };
        let expected = Tally {
            tie: Some(tie.clone()),
            ..Default::default()
        };
        let stored = |drawn: &[&str], pending: bool, winners: &[&str]| Tally {
            tie: Some(reference::SeatTie {
                drawn: drawn.iter().map(|name| name.to_string()).collect(),
                pending,
                ..tie.clone()
            }),
            winners: winners.iter().map(|name| name.to_string()).collect(),
            ..Default::default()
        };
        let names = |list: &[&str]| -> Vec<String> { list.iter().map(|n| n.to_string()).collect() };
        let cases = [
            (stored(&[], true, &[]), names(&[]), true),
            (stored(&["Cy"], true, &["Cy"]), names(&["Cy"]), true),
            (
                stored(&["Cy", "Ada"], false, &["Ada", "Cy"]),
                names(&["Cy", "Ada"]),
                true,
            ),
            // Still waiting with both seats given; a seat given to another;
            // a candidate elected without a decision.
            (
                stored(&["Cy", "Ada"], true, &["Ada", "Cy"]),
                names(&["Cy", "Ada"]),
                false,
            ),
            (stored(&["Bo"], true, &["Bo"]), names(&["Cy"]), false),
            (stored(&["Cy"], true, &["Cy", "Bo"]), names(&["Cy"]), false),
        ];
        for (mut got, given, ok) in cases {
            let mut problems = Vec::new();
            took_resolution(&mut problems, "contest Board", &expected, &mut got, &given);
            assert_eq!(problems.is_empty(), ok, "{given:?}: {problems:?}");
            assert_eq!(got.tie, expected.tie);
            assert!(got.winners.is_empty());
        }
    }

    #[test]
    fn a_record_names_its_tied_candidates_and_the_one_given_the_seat() {
        let names: HashMap<String, String> = [("c-1", "Cy"), ("a-1", "Ada"), ("b-1", "Bo")]
            .into_iter()
            .map(|(id, name)| (id.to_string(), name.to_string()))
            .collect();
        let record = json!({"resolution_data": {
            "tied_candidate_ids": ["c-1", "a-1", "b-1"], "resolved_by_candidate_id": "c-1"}});
        assert_eq!(
            record_names(&record, &names),
            (
                vec!["Ada".to_string(), "Bo".to_string(), "Cy".to_string()],
                Some("Cy".to_string())
            )
        );
        let pending = json!({"resolution_data": {
            "tied_candidate_ids": ["b-1", "c-1"], "resolved_by_candidate_id": null}});
        assert_eq!(
            record_names(&pending, &names),
            (vec!["Bo".to_string(), "Cy".to_string()], None)
        );
    }

    /// The pinned election of the tie-break case pauses on Mayor's tie and
    /// settles Council's by lot, in the contest and in its areas alike.
    #[test]
    fn the_resolution_case_ties_one_contest_by_procedure_and_one_by_lot() {
        let pinned = super::super::PinnedElection {
            seed: None,
            election: "stack-external-and-lot-ties.json".to_string(),
            note: String::new(),
        };
        let election = pinned.load().expect("the pinned election");
        assert!(election.ballots.len() <= STACK_BALLOTS);
        let expected = reference::count(&election);
        assert_eq!(resolving_contests(&expected), Ok((0, 1)));
        let waiting = expected.contests[0].contest.tie.clone().expect("a tie");
        assert_eq!(waiting.tied, vec!["Ada", "Bo"]);
        assert!(waiting.pending);
        // City ties Mayor's candidates as the contest does, so the
        // resolution settles it too; Harbour ties all three and still waits.
        let areas = &expected.contests[0].areas;
        let city = areas["City"].tie.clone().expect("City ties");
        let harbour = areas["Harbour"].tie.clone().expect("Harbour ties");
        assert!(city.pending && harbour.pending);
        assert_eq!(city.tied, waiting.tied);
        assert_eq!(harbour.tied, vec!["Ada", "Bo", "Cy"]);
        // Council's ties, in the contest and both areas, are drawn by lot.
        for area in expected.contests[1].areas.values() {
            assert!(area.tie.as_ref().is_some_and(|tie| !tie.pending));
        }
        // The stack's copy of a drawn election would settle Mayor by lot.
        let (copy, changes) = for_stack(&election);
        assert!(!changes.is_empty());
        assert!(resolving_contests(&reference::count(&copy)).is_err());
    }
}
