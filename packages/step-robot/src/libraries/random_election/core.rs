// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Counts a generated election with the product's own tools, without a stack.
//!
//! `battery_rules publish` builds the ballot styles from the import document
//! as windmill does on publication; `battery_rules decode` encodes and decodes
//! every voter's ballot as the voting portal and windmill do and gives the
//! voting screen's verdict. The plaintext integers of the ballots the screen
//! lets through are laid out as windmill hands them to velvet after
//! decryption (`ballots.csv` per contest and area,
//! `packages/windmill/src/services/ceremonies/velvet_tally.rs`); velvet runs
//! its own decode-ballots, do-tally and mark-winners, and its result files
//! are read back. Only encryption and the mixnet are left out.
//!
//! Velvet draws its lots from a seed given by the election's seed
//! ([`super::lot::seed_for`], the do-tally pipe's `lot_seed`), so an
//! election draws the same lots on every run, and each recorded draw is
//! redone from it ([`super::lot::check_result`]).
//!
//! Each area's census is velvet's input, as windmill gives it from the
//! voters registered in the area: the core lane writes the area's voters,
//! who cast a ballot or abstained, so a leaf area's census only shows the
//! input came through. Velvet sums the census of a contest and of a parent's
//! aggregate itself (`do_tally.rs`), and the stack lane checks the census
//! windmill computes from the voters it registered.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value as Json};
use std::collections::BTreeMap;

use super::document::Document;
use super::lot;
use super::model::{Election, SheetStatus};
use super::reference::{micro_percent, ContestCount, Count, Published, Round, SeatTie, Tally};
use crate::exec::Ctx;
use crate::libraries::process::{self, NotFinished};
use crate::libraries::{election_rules, py, velvet_count};

const TIMEOUT: Duration = Duration::from_secs(300);
const BALLOTS: &str = "default/ballots";
const BALLOTS_FILE: &str = "ballots.csv";
const RESULT: &str = "contest_result.json";
const WINNERS: &str = "winners.json";
const AGGREGATE: &str = "aggregate";
const DO_TALLY: &str = "velvet-do-tally";
const MARK_WINNERS: &str = "velvet-mark-winners";
/// The percentages of a contest result (`ContestResult`,
/// `packages/velvet/src/pipes/do_tally/do_tally.rs`) that
/// [`super::check::invariants`] checks.
pub const PERCENTAGES: [&str; 8] = [
    "percentage_total_votes",
    "percentage_total_valid_votes",
    "percentage_total_invalid_votes",
    "percentage_total_blank_votes",
    "percentage_blank_votes_explicit",
    "percentage_blank_votes_implicit",
    "percentage_invalid_votes_explicit",
    "percentage_invalid_votes_implicit",
];
/// The electronic channel of the cast ballots.
const ONLINE: &str = "ONLINE";

/// The product tools the core lane runs.
#[derive(Clone, Debug)]
pub struct Tools {
    /// `battery_rules`.
    pub rules: PathBuf,
    /// `velvet`.
    pub velvet: PathBuf,
}

impl Tools {
    /// The tools as the other core suites find them.
    ///
    /// # Errors
    /// When one is not built.
    pub fn find() -> Result<Self, String> {
        Ok(Self {
            rules: election_rules::runner().map_err(|failure| failure.message)?,
            velvet: velvet_count::velvet_binary().map_err(|failure| failure.message)?,
        })
    }
}

/// The product's count of an election.
#[derive(Clone, Debug)]
pub struct Counted {
    /// The count, in the reference's terms.
    pub count: Count,
    /// Ballots the voting screen let through.
    pub accepted: u64,
    /// What is wrong with the lots velvet recorded
    /// ([`super::lot::check_result`]).
    pub lots: Vec<String>,
}

fn write(path: &Path, value: &Json) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("creating {}: {error}", parent.display()))?;
    }
    std::fs::write(path, py::dumps(value))
        .map_err(|error| format!("writing {}: {error}", path.display()))
}

fn read(path: &Path) -> Result<Json, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("reading {}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("parsing {}: {error}", path.display()))
}

fn run(ctx: &mut Ctx<'_>, program: &Path, args: &[String], what: &str) -> Result<String, String> {
    match process::run(ctx, program, args, TIMEOUT, None, &[("NO_COLOR", "1")]) {
        Ok(finished) if finished.code == 0 => Ok(finished.stdout),
        Ok(finished) => Err(format!(
            "{what} exited {}: {}",
            finished.code,
            py::tail(
                format!("{}{}", finished.stderr, finished.stdout).trim(),
                1500
            )
        )),
        Err(NotFinished::TimedOut(_)) => {
            Err(format!("{what} did not finish in {}s", TIMEOUT.as_secs()))
        }
        Err(NotFinished::Spawn(error)) => Err(format!("{what} could not start: {error}")),
    }
}

/// Runs `battery_rules COMMAND FILES...` and returns its result.
fn rules(
    ctx: &mut Ctx<'_>,
    tools: &Tools,
    dir: &Path,
    command: &str,
    files: &[&Path],
) -> Result<Json, String> {
    let out = dir.join(format!("{command}-result.json"));
    let mut args = vec![
        "--out".to_string(),
        out.to_string_lossy().into_owned(),
        command.to_string(),
    ];
    args.extend(files.iter().map(|file| file.to_string_lossy().into_owned()));
    run(
        ctx,
        &tools.rules,
        &args,
        &format!("battery_rules {command}"),
    )?;
    let document = read(&out)?;
    if document.get("ok") != Some(&Json::Bool(true)) {
        return Err(format!(
            "battery_rules {command} failed: {}",
            document["error"]
        ));
    }
    Ok(document["result"].clone())
}

/// The voter's selection as the voting portal hands it to the encoder.
fn selection(election: &Election, document: &Document, index: usize) -> Json {
    let Some(ballot) = election.ballots.get(index) else {
        return json!([]);
    };
    let contests: Vec<Json> = election
        .contests
        .iter()
        .zip(&ballot.votes)
        .enumerate()
        .map(|(contest_index, (contest, vote))| {
            let ids = document
                .candidates
                .get(contest_index)
                .cloned()
                .unwrap_or_default();
            let choices: Vec<Json> = contest
                .candidates
                .iter()
                .enumerate()
                .map(|(candidate, _)| {
                    let selected = vote
                        .marks
                        .iter()
                        .find(|mark| mark.candidate == candidate)
                        .map_or(-1, |mark| mark.position as i64);
                    json!({"id": ids.get(candidate), "selected": selected,
                        "write_in_text": vote.write_ins.get(&candidate)})
                })
                .collect();
            json!({
                "contest_id": document.contests.get(contest_index),
                "is_explicit_invalid": vote.explicit_invalid,
                "is_decline_to_vote": false, "is_blank_ballot": false,
                "invalid_errors": [], "invalid_alerts": [], "choices": choices,
            })
        })
        .collect();
    Json::Array(contests)
}

/// A paper sheet as windmill stores it (`TallySheet`, `packages/sequent-core/src/types/tally_sheets.rs`).
fn sheet(election: &Election, document: &Document, index: usize) -> Option<Json> {
    let sheet = election.sheets.get(index)?;
    let contest = election.contests.get(sheet.contest)?;
    let contest_id = document.contests.get(sheet.contest)?;
    let ids = document.candidates.get(sheet.contest)?;
    let area_id = document.areas.get(sheet.area)?;
    let mut results = serde_json::Map::new();
    for ((candidate, votes), id) in contest.candidates.iter().zip(&sheet.votes).zip(ids) {
        if candidate.kind.counts() {
            results.insert(
                id.clone(),
                json!({"candidate_id": id, "total_votes": votes}),
            );
        }
    }
    let invalid = sheet.invalid_explicit + sheet.invalid_implicit;
    Some(json!({
        "id": py::uuid4(), "tenant_id": document.tenant, "election_event_id": document.event,
        "election_id": document.election, "contest_id": contest_id, "area_id": area_id,
        "created_at": null, "last_updated_at": null, "labels": null, "annotations": null,
        "reviewed_at": null, "reviewed_by_user_id": null,
        "content": {
            "area_id": area_id, "contest_id": contest_id, "total_votes": sheet.total(),
            "total_valid_votes": sheet.valid(),
            "invalid_votes": {"total_invalid": invalid, "implicit_invalid": sheet.invalid_implicit,
                "explicit_invalid": sheet.invalid_explicit},
            "total_blank_votes": sheet.blank, "blank_ballots": null, "census": sheet.total(),
            "candidate_results": results, "annotations": null,
        },
        "channel": sheet.channel.as_str(), "deleted_at": null, "created_by_user_id": "battery",
        "status": sheet.status.as_str(), "version": 1, "import_id": null,
    }))
}

/// Counts `election` with the product's tools in `dir`.
///
/// # Errors
/// When a tool fails or writes something unexpected.
pub fn count(
    ctx: &mut Ctx<'_>,
    tools: &Tools,
    election: &Election,
    document: &Document,
    dir: &Path,
) -> Result<Counted, String> {
    let document_path = dir.join("document.json");
    write(&document_path, &document.json)?;
    let published = rules(ctx, tools, dir, "publish", &[&document_path])?;
    if let Some(refusal) = published.get("refused") {
        return Err(format!("publishing the ballot was refused: {refusal}"));
    }
    let styles = published["styles"].clone();
    let styles_path = dir.join("styles.json");
    write(&styles_path, &styles)?;
    let ballots: Vec<Json> = (0..election.ballots.len())
        .map(|index| {
            let area = election.ballots.get(index).map_or(0, |ballot| ballot.area);
            json!({"area_id": document.areas.get(area), "selection": selection(election, document, index)})
        })
        .collect();
    let ballots_path = dir.join("ballots.json");
    write(&ballots_path, &Json::Array(ballots))?;
    let decoded = rules(ctx, tools, dir, "decode", &[&styles_path, &ballots_path])?;
    let verdicts = decoded["ballots"].as_array().cloned().unwrap_or_default();
    if verdicts.len() != election.ballots.len() {
        return Err(format!(
            "battery_rules decoded {} of {} ballots",
            verdicts.len(),
            election.ballots.len()
        ));
    }

    let inputs = dir.join("input");
    let output = dir.join("output");
    let election_dir = format!("election__{}", document.election);
    let configs = inputs.join("default/configs").join(&election_dir);
    let mut refused = Vec::new();
    // Plaintext integers per contest and area.
    let mut by_place: HashMap<(usize, usize), Vec<String>> = HashMap::new();
    for (index, (ballot, verdict)) in election.ballots.iter().zip(&verdicts).enumerate() {
        if verdict["blocks_next"] != Json::Bool(false) {
            refused.push(index);
            continue;
        }
        for (contest, decoded) in verdict["contests"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let Some(plaintext) = decoded["plaintext"].as_str() else {
                return Err(format!(
                    "battery_rules gave no plaintext for contest {contest} of ballot {index}: {decoded}"
                ));
            };
            by_place
                .entry((contest, ballot.area))
                .or_default()
                .push(plaintext.to_string());
        }
    }
    let accepted = (election.ballots.len() - refused.len()) as u64;
    let style_list = styles.as_array().cloned().unwrap_or_default();
    let tree: Vec<Json> = election
        .areas
        .iter()
        .enumerate()
        .map(|(index, area)| {
            json!({"id": document.areas.get(index), "tenant_id": document.tenant, "annotations": null,
                "election_event_id": document.event,
                "parent_id": area.parent.and_then(|parent| document.areas.get(parent))})
        })
        .collect();
    let census: Vec<u64> = (0..election.areas.len())
        .map(|area| {
            election
                .ballots
                .iter()
                .filter(|ballot| ballot.area == area)
                .count() as u64
                + election
                    .areas
                    .get(area)
                    .map_or(0, |found| found.abstentions)
        })
        .collect();
    write(
        &configs.join("election-config.json"),
        &json!({
            "id": document.election, "name": "City election", "alias": "City election",
            "description": "", "annotations": {}, "election_event_annotations": {},
            "tenant_id": document.tenant, "election_event_id": document.event,
            "census": census.iter().sum::<u64>(), "total_votes": accepted,
            "ballot_styles": style_list, "areas": tree, "dates": null, "presentation": null,
        }),
    )?;
    for (contest_index, contest_id) in document.contests.iter().enumerate() {
        let contest_dir = format!("contest__{contest_id}");
        let config = style_list
            .iter()
            .flat_map(|style| style["contests"].as_array().cloned().unwrap_or_default())
            .find(|contest| contest["id"] == json!(contest_id))
            .ok_or_else(|| format!("no ballot style has contest {contest_id}"))?;
        write(
            &configs.join(&contest_dir).join("contest-config.json"),
            &config,
        )?;
        for (area_index, area) in election.areas.iter().enumerate() {
            let area_id = document.areas.get(area_index).cloned().unwrap_or_default();
            let ballots = by_place
                .remove(&(contest_index, area_index))
                .unwrap_or_default();
            let channels = if ballots.is_empty() {
                Json::Null
            } else {
                json!({ONLINE: ballots.len()})
            };
            write(
                &configs
                    .join(&contest_dir)
                    .join(format!("area__{area_id}"))
                    .join("area-config.json"),
                &json!({
                    "id": area_id, "name": area.name, "tenant_id": document.tenant,
                    "election_event_id": document.event, "election_id": document.election,
                    "census": census.get(area_index), "auditable_votes": 0,
                    "parent_id": area.parent.and_then(|parent| document.areas.get(parent)),
                    "votes_by_channel": channels,
                }),
            )?;
            let folder = inputs
                .join(BALLOTS)
                .join(&election_dir)
                .join(&contest_dir)
                .join(format!("area__{area_id}"));
            std::fs::create_dir_all(&folder)
                .map_err(|error| format!("{}: {error}", folder.display()))?;
            std::fs::write(folder.join(BALLOTS_FILE), ballots.join("\n"))
                .map_err(|error| format!("{}: {error}", folder.display()))?;
        }
    }
    // Windmill hands velvet the approved sheets only (its query,
    // `get_approved_tally_sheets_by_event` in
    // `packages/windmill/src/postgres/tally_sheet.rs`, is the rule; velvet
    // has none). The stack lane enters every sheet and so checks the rule.
    for index in 0..election.sheets.len() {
        let approved = election
            .sheets
            .get(index)
            .is_some_and(|found| found.status == SheetStatus::Approved);
        let Some(item) = sheet(election, document, index).filter(|_| approved) else {
            continue;
        };
        let folder = inputs
            .join("default/tally_sheets")
            .join(&election_dir)
            .join(format!("contest__{}", py::str(&item["contest_id"])))
            .join(format!("area__{}", py::str(&item["area_id"])))
            .join(format!("tally_sheet__{}", py::str(&item["id"])));
        write(&folder.join("tally-sheet.json"), &item)?;
    }
    let config = dir.join("velvet-config.json");
    let seed = lot::seed_for(election.seed);
    write(
        &config,
        &json!({"version": "0.0.0", "stages": {"order": ["main"], "main": {"pipeline": [
            {"id": "decode-ballots", "pipe": "DecodeBallots", "config": null},
            {"id": "do-tally", "pipe": "DoTally", "config": {"lot_seed": seed}},
            {"id": "mark-winners", "pipe": "MarkWinners", "config": null},
        ]}}}),
    )?;
    let args: Vec<String> = [
        "run",
        "main",
        "decode-ballots",
        "--config",
        &config.to_string_lossy(),
        "--input-dir",
        &inputs.to_string_lossy(),
        "--output-dir",
        &output.to_string_lossy(),
    ]
    .iter()
    .map(|arg| (*arg).to_string())
    .collect();
    run(ctx, &tools.velvet, &args, "velvet")?;
    let mut lots = Vec::new();
    let contests = election
        .contests
        .iter()
        .enumerate()
        .map(|(index, contest)| {
            read_contest(
                election,
                document,
                index,
                &contest.name,
                &output.join(DO_TALLY).join(&election_dir),
                &output.join(MARK_WINNERS).join(&election_dir),
                (&seed, &mut lots),
            )
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(Counted {
        count: Count { refused, contests },
        accepted,
        lots,
    })
}

fn number(value: &Json, pointer: &str) -> u64 {
    value.pointer(pointer).and_then(Json::as_u64).unwrap_or(0)
}

/// A tie for the last seats of a count as a result records it (`tie_break`
/// of a contest result, or of the annotations windmill stores with it).
pub fn seat_tie_of(result: &Json, names: &HashMap<String, String>) -> Option<SeatTie> {
    let tie = result.get("tie_break").filter(|tie| !tie.is_null())?;
    let name = |id: &str| names.get(id).cloned().unwrap_or_else(|| id.to_string());
    let named = |list: &Json| -> Vec<String> {
        list.as_array()
            .into_iter()
            .flatten()
            .map(|id| name(&py::str(id)))
            .collect()
    };
    let mut tied = named(&tie["tied_candidate_ids"]);
    tied.sort();
    Some(SeatTie {
        tied,
        seats: number(tie, "/seats"),
        votes: number(tie, "/vote_count"),
        pending: !tie["pending_tie_resolution"].is_null(),
        drawn: named(&tie["elected_candidate_ids"]),
        draws: lot::draws_of(&tie["lot"], &name),
    })
}

fn tally_at(
    results: &Path,
    winners: &Path,
    names: &HashMap<String, String>,
    lots: (lot::Expected<'_>, &mut Vec<String>),
    at: &str,
) -> Result<Tally, String> {
    let result = read(&results.join(RESULT))?;
    let (expected, found) = lots;
    found.extend(lot::check_result(&result, at, expected));
    let mut percentages: BTreeMap<String, u64> = PERCENTAGES
        .iter()
        .filter_map(|field| {
            result[*field]
                .as_f64()
                .map(|value| ((*field).to_string(), micro_percent(value)))
        })
        .collect();
    for entry in result["candidate_result"].as_array().into_iter().flatten() {
        let id = py::str(&entry["candidate"]["id"]);
        if let Some(value) = entry["percentage_votes"].as_f64() {
            let name = names.get(&id).cloned().unwrap_or(id);
            percentages.insert(format!("candidate {name}"), micro_percent(value));
        }
    }
    let candidates: BTreeMap<String, u64> = result["candidate_result"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| {
            let id = py::str(&entry["candidate"]["id"]);
            (
                names.get(&id).cloned().unwrap_or(id),
                number(entry, "/total_count"),
            )
        })
        .collect();
    let mut elected: Vec<(u64, String)> = read(&winners.join(WINNERS))?
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| {
            let id = py::str(&entry["candidate"]["id"]);
            (
                number(entry, "/winning_position"),
                names.get(&id).cloned().unwrap_or(id),
            )
        })
        .collect();
    elected.sort();
    let positions = elected.iter().map(|(position, _)| *position).collect();
    Ok(Tally {
        census: number(&result, "/census"),
        ballots: number(&result, "/extended_metrics/total_ballots"),
        total_votes: number(&result, "/total_votes"),
        valid: number(&result, "/total_valid_votes"),
        invalid_explicit: number(&result, "/invalid_votes/explicit"),
        invalid_implicit: number(&result, "/invalid_votes/implicit"),
        blank_explicit: number(&result, "/blank_votes/explicit"),
        blank_implicit: number(&result, "/blank_votes/implicit"),
        over_votes: number(&result, "/extended_metrics/over_votes"),
        under_votes: number(&result, "/extended_metrics/under_votes"),
        votes_actually: number(&result, "/extended_metrics/votes_actually"),
        expected_votes: number(&result, "/extended_metrics/expected_votes"),
        candidates,
        winners: elected.into_iter().map(|(_, name)| name).collect(),
        tie: seat_tie_of(&result, names),
        published: Published {
            positions,
            percentages,
        },
    })
}

/// The rounds of `RunoffStatus` (`process_results` of a contest result, or
/// of the annotations windmill stores with it), with each full tie the lot
/// settled as its `Random` resolution records it.
pub fn rounds_of(result: &Json, names: &HashMap<String, String>) -> Vec<Round> {
    let name = |id: &Json| {
        let id = py::str(id);
        names.get(&id).cloned().unwrap_or(id)
    };
    let mut rounds: Vec<Round> = result["process_results"]["rounds"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|round| Round {
            wins: round["candidates_wins"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(id, outcome)| (name(&json!(id)), number(outcome, "/wins")))
                .collect(),
            winner: round["winner"].get("id").map(name),
            eliminated: round["eliminated_candidates"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|candidate| name(&candidate["id"]))
                .collect(),
            exhausted: number(round, "/exhausted_ballots_count"),
            by_lot: Vec::new(),
            drawn: None,
            pending: false,
            draws: Vec::new(),
        })
        .collect();
    // Each recorded draw goes to its round, for the comparison with the
    // reference's tie (`check::rounds`).
    let by_id = |id: &str| names.get(id).cloned().unwrap_or_else(|| id.to_string());
    for draw in lot::draws_of(&result["process_results"]["lot"], &by_id) {
        let index = draw
            .round
            .and_then(|number| usize::try_from(number).ok())
            .and_then(|number| number.checked_sub(1))
            .unwrap_or(usize::MAX);
        match rounds.get_mut(index) {
            Some(round) => round.draws.push(draw),
            // A draw outside the rounds goes to the last, which then has a
            // draw the reference does not.
            None => {
                if let Some(last) = rounds.last_mut() {
                    last.draws.push(draw);
                }
            }
        }
    }
    // determine_winner_by_lot records each draw: the round (from 1), the
    // tied candidates and the one drawn.
    for resolution in result["process_results"]["tie_resolutions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|resolution| resolution["method_used"] == json!("Random"))
    {
        let Some(round) = resolution["round_number"]
            .as_u64()
            .and_then(|number| usize::try_from(number).ok())
            .and_then(|number| number.checked_sub(1))
            .and_then(|index| rounds.get_mut(index))
        else {
            continue;
        };
        round.by_lot = resolution["tied_candidate_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .map(name)
            .collect();
        round.drawn = resolution
            .get("resolved_by_candidate_id")
            .filter(|id| !id.is_null())
            .map(name);
    }
    let pending = !result["process_results"]["pending_tie_resolution"].is_null();
    if let Some(last) = rounds.last_mut() {
        last.pending = pending;
    }
    rounds
}

fn read_contest(
    election: &Election,
    document: &Document,
    index: usize,
    name: &str,
    results: &Path,
    winners: &Path,
    lots: (&str, &mut Vec<String>),
) -> Result<ContestCount, String> {
    let (seed, found) = lots;
    let contest_id = document.contests.get(index).cloned().unwrap_or_default();
    let scope = lot::scope_of(&document.election, &contest_id);
    // The core lane counts once: no draw is carried.
    let expected = lot::Expected {
        seed: Some(seed),
        scope: Some(&scope),
        carried_from: &[],
    };
    let names: HashMap<String, String> = election
        .contests
        .get(index)
        .map(|contest| {
            contest
                .candidates
                .iter()
                .zip(document.candidates.get(index).into_iter().flatten())
                .map(|(candidate, id)| (id.clone(), candidate.name.clone()))
                .collect()
        })
        .unwrap_or_default();
    let results = results.join(format!("contest__{contest_id}"));
    let winners = winners.join(format!("contest__{contest_id}"));
    let at = format!("contest {name}");
    let contest = tally_at(&results, &winners, &names, (expected, &mut *found), &at)?;
    let rounds = rounds_of(&read(&results.join(RESULT))?, &names);
    let mut areas = BTreeMap::new();
    let mut aggregates = BTreeMap::new();
    let parents = election.parents();
    for (area_index, area) in election.areas.iter().enumerate() {
        let folder = format!(
            "area__{}",
            document.areas.get(area_index).cloned().unwrap_or_default()
        );
        let at = format!("contest {name} area {}", area.name);
        areas.insert(
            area.name.clone(),
            tally_at(
                &results.join(&folder),
                &winners.join(&folder),
                &names,
                (expected, &mut *found),
                &at,
            )?,
        );
        if parents.contains(&area_index) {
            let at = format!("contest {name} aggregate {}", area.name);
            aggregates.insert(
                area.name.clone(),
                tally_at(
                    &results.join(&folder).join(AGGREGATE),
                    &winners.join(&folder).join(AGGREGATE),
                    &names,
                    (expected, &mut *found),
                    &at,
                )?,
            );
        }
    }
    Ok(ContestCount {
        name: name.to_string(),
        contest,
        areas,
        aggregates,
        rounds,
    })
}
