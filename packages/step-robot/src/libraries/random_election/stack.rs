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
//! The stack runs a smaller copy of the drawn election, the same on every
//! run: its first [`STACK_BALLOTS`] ballots, no paper sheets (the core lane
//! counts them), and a full instant-runoff tie settled by lot where the
//! election would wait for an external procedure, which pauses the tally.

use std::collections::HashMap;

use serde_json::{json, Value as Json};
use std::collections::BTreeMap;

use super::check::{self, Scope as CheckScope};
use super::document;
use super::generate::{self, Plan};
use super::model::{Election, TieBreaking};
use super::reference::{self, ContestCount, Count, Tally};
use super::report::{self, Lane};
use super::seed_of;
use crate::exec::Ctx;
use crate::libraries::battery_election::{BatteryElection, ERROR_LINE};
use crate::libraries::fixtures::{self, repository_root};
use crate::libraries::journeys::client::{Hasura, StepCli};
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
    if !smaller.sheets.is_empty() {
        changes.push(format!(
            "{} paper sheets left to the core lane",
            smaller.sheets.len()
        ));
        smaller.sheets.clear();
    }
    let pending = reference::count(&smaller)
        .contests
        .iter()
        .any(|contest| contest.rounds.iter().any(|round| round.pending));
    if pending {
        for contest in &mut smaller.contests {
            contest.policies.tie_breaking = TieBreaking::Random;
        }
        changes.push("a full tie settled by lot instead of an external procedure".to_string());
    }
    (smaller, changes)
}

/// One election's stack run.
struct Run {
    election: Election,
    expected: Count,
    problems: Vec<String>,
}

#[derive(Default)]
struct RandomElectionStack {
    base: BatteryElection,
    seeds: Vec<u64>,
    runs: Vec<Run>,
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
        Ok(Stored {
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
                    let selected = names
                        .get(&candidate_id)
                        .and_then(|name| generated.candidates.iter().position(|c| c.name == *name))
                        .and_then(|index| vote.marks.iter().find(|mark| mark.candidate == index))
                        .map_or(-1, |mark| mark.position as i64);
                    json!({"id": candidate_id, "selected": selected, "write_in_text": null})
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

    fn tally(&mut self, ctx: &mut Ctx<'_>) -> Result<Json, Failure> {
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
        let session = StepCli::last_id(&output)?;
        self.base.completed(
            ctx,
            "sequent_backend_tally_session",
            &session,
            "Electoral results tally",
            TALLY_SECONDS,
        )?;
        let admin = Hasura::admin()?;
        let execution = py::single(admin.rows(
            "query ($session: uuid!) {
              rows: sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $session},
                results_event_id: {_is_null: false}}, order_by: {current_message_id: desc}, limit: 1) { results_event_id }
            }",
            json!({"session": session}),
        )?)?;
        let fields =
            "contest_id elegible_census total_votes total_valid_votes explicit_invalid_votes \
                      implicit_invalid_votes explicit_blank_votes implicit_blank_votes";
        Ok(admin.query(
            &format!(
                "query ($result: uuid!) {{
                  contests: sequent_backend_results_contest(where: {{results_event_id: {{_eq: $result}}}}) {{ {fields} }}
                  candidates: sequent_backend_results_contest_candidate(where: {{results_event_id: {{_eq: $result}}}}) {{
                    contest_id candidate_id cast_votes winning_position }}
                  areas: sequent_backend_results_area_contest(where: {{results_event_id: {{_eq: $result}}}}) {{ area_id {fields} }}
                  area_candidates: sequent_backend_results_area_contest_candidate(where: {{results_event_id: {{_eq: $result}}}}) {{
                    area_id contest_id candidate_id cast_votes winning_position }}
                }}"
            ),
            json!({"result": py::at(&execution, "results_event_id")?}),
        )?)
    }

    fn run_one(&mut self, ctx: &mut Ctx<'_>, election: &Election) -> Result<Count, Failure> {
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
        let results = self.tally(ctx)?;
        Ok(stored_count(election, &stored, &results))
    }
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
            let total = stored_tally(
                rows(results, "contests").find(of_contest),
                rows(results, "candidates").filter(of_contest),
                &names,
            );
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
                rounds: Vec::new(),
            }
        })
        .collect();
    Count {
        refused: Vec::new(),
        contests,
    }
}

fn kw_seeds(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let seed = seed_of(args.get("seed")?)?;
    let count = seed_of(args.get("count")?)?.max(1);
    on(ctx, |me, ctx| {
        me.seeds = std::iter::once(seed)
            .chain(generate::derived_seeds(
                seed,
                usize::try_from(count - 1).unwrap_or(0),
            ))
            .collect();
        ctx.info(format!(
            "Random elections of seeds {:?} on the stack.",
            me.seeds
        ));
        Ok(())
    })
}

fn kw_run(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        let product = crate::libraries::product::product()?;
        let plan = Plan::load(&repository_root(), &product).map_err(assertion)?;
        for seed in me.seeds.clone() {
            let drawn = generate::generate(&plan, seed, &product).map_err(assertion)?;
            let (election, changes) = for_stack(&drawn);
            if !changes.is_empty() {
                ctx.info(format!("Seed {seed} on the stack: {}.", changes.join("; ")));
            }
            let expected = reference::count(&election);
            let accepted = (election.ballots.len() - expected.refused.len()) as u64;
            let outcome = me.run_one(ctx, &election);
            let archived = me.base.archive_and_cleanup(ctx);
            let problems = match outcome {
                Ok(actual) => {
                    let mut problems =
                        check::differences(&election, &expected, &actual, CheckScope::Stack);
                    problems.extend(check::invariants(
                        &election,
                        &actual,
                        accepted,
                        CheckScope::Stack,
                    ));
                    if !problems.is_empty() {
                        write_record(
                            ctx,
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
                election,
                expected,
                problems,
            });
        }
        Ok(())
    })
}

fn write_record(
    ctx: &mut Ctx<'_>,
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
                "Seed {}: {} ballots, {} refused; {}.",
                run.election.seed,
                run.election.ballots.len(),
                run.expected.refused.len(),
                contests.join(", ")
            ));
            if !run.problems.is_empty() {
                failures.push(format!(
                    "Seed {}:\n    {}\n  {}",
                    run.election.seed,
                    run.problems.join("\n    "),
                    report::replay_lines(Lane::Stack, run.election.seed, &product)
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
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stack_runs_a_small_copy_without_sheets_or_a_pending_tie() {
        let plan = Plan::load(&repository_root(), "ovcs").expect("plan");
        for seed in 1..=120 {
            let drawn = generate::generate(&plan, seed, "ovcs").expect("election");
            let (election, changes) = for_stack(&drawn);
            assert!(election.ballots.len() <= STACK_BALLOTS);
            assert!(election.sheets.is_empty());
            assert!(election.problems().is_empty());
            assert_eq!(changes.is_empty(), election == drawn);
            assert!(!reference::count(&election)
                .contests
                .iter()
                .any(|contest| contest.rounds.iter().any(|round| round.pending)));
        }
    }
}
