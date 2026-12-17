// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `VelvetCount`: counts one contest with the release `velvet` binary, without
//! a stack. Ported from `scripts/e2e/robot/battery/tally/VelvetCount.py`.
//!
//! A case describes the contest, its areas, the voters' intentions and the
//! paper tally sheets in plain words. This library writes them in the layout
//! windmill hands to velvet (`windmill/src/services/ceremonies/velvet_tally.rs`),
//! puts the decoded ballots where velvet's decode pipe leaves them, runs
//! `velvet run main do-tally` (do-tally, then mark-winners) and reads the
//! result files velvet writes. It counts nothing itself: every expected figure
//! lives in the .robot file.

use std::path::{Path, PathBuf};
use std::time::Duration;

use indexmap::IndexMap;
use serde_json::{json, Map, Value as Json};

use super::fixtures;
use super::process::{self, NotFinished};
use super::py::{self, assertion, repr, repr_str};
use crate::exec::Ctx;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

const CANDIDATES: [&str; 3] = ["Alice", "Bob", "Carol"];
const ALGORITHMS: [&str; 2] = ["plurality-at-large", "instant-runoff"];
const CHANNELS: [&str; 3] = ["PAPER", "POSTAL", "IN_PERSON"];
const DECODED_BALLOTS: &str = "decoded_ballots.json";
const RESULT: &str = "contest_result.json";
const WINNERS: &str = "winners.json";
const TIMEOUT: Duration = Duration::from_secs(300);

/// `VELVET_BIN`, else the CI image's binary directory, else the shared local build.
pub(crate) fn velvet_binary() -> Result<PathBuf, Failure> {
    let bin_dir =
        process::env_path("STEP_E2E_BIN_DIR").unwrap_or_else(|| PathBuf::from("/opt/step-e2e/bin"));
    [
        process::env_path("VELVET_BIN"),
        Some(bin_dir.join("velvet")),
        Some(fixtures::repository_root().join(".cache/battery-target/debug/velvet")),
    ]
    .into_iter()
    .flatten()
    .find(|path| path.is_file())
    .ok_or_else(|| {
        assertion("No velvet binary: set VELVET_BIN or build it with `cargo build --locked -p velvet --bin velvet` from packages/")
    })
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

/// Candidate counts, in the order given.
type Counts = Vec<(String, i64)>;

fn counts_json(counts: &Counts) -> Json {
    Json::Object(
        counts
            .iter()
            .map(|(name, count)| (name.clone(), json!(count)))
            .collect(),
    )
}

fn check_candidates(counts: &Counts) -> Result<(), Failure> {
    let mut unknown: Vec<&str> = counts
        .iter()
        .map(|(name, _)| name.as_str())
        .filter(|name| !CANDIDATES.contains(name))
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    unknown.sort_unstable();
    unknown.dedup();
    Err(py::value_error(format!(
        "Unknown candidates {}",
        py::repr_list(&unknown)
    )))
}

/// `_counts(pairs)` for `Alice=4` arguments: each count read with `int()`,
/// then the names checked.
fn counts_from_pairs(pairs: &[(String, Value)]) -> Result<Counts, Failure> {
    let mut counts: IndexMap<String, i64> = IndexMap::new();
    for (name, value) in pairs {
        counts.insert(name.clone(), py::int(value)?);
    }
    let counts: Counts = counts.into_iter().collect();
    check_candidates(&counts)?;
    Ok(counts)
}

/// A keyword's `**expected` as given; `_check_totals` reads them after the result.
fn kwargs_pairs(args: &Args) -> Vec<(String, Value)> {
    args.kwargs
        .iter()
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// Counts passed on as `**counts`.
fn int_pairs(counts: Counts) -> Vec<(String, Value)> {
    counts
        .into_iter()
        .map(|(name, count)| (name, Value::Int(count)))
        .collect()
}

/// `_counts(text)` for `Alice 4, Bob 3`: `dict(item.strip().rsplit(" ", 1) for item in
/// text.split(","))`, then each count read with `int()` and the names checked.
fn counts_from_text(text: &str) -> Result<Counts, Failure> {
    let mut pairs: IndexMap<String, Value> = IndexMap::new();
    for (index, item) in text.split(',').enumerate() {
        let (name, value) = item.trim().rsplit_once(' ').ok_or_else(|| {
            py::value_error(format!(
                "dictionary update sequence element #{index} has length 1; 2 is required"
            ))
        })?;
        pairs.insert(name.to_string(), Value::str(value));
    }
    counts_from_pairs(&pairs.into_iter().collect::<Vec<_>>())
}

#[derive(Clone)]
struct Area {
    id: String,
    parent: Option<String>,
    weight: Option<i64>,
    operation: Option<String>,
}

struct Sheet {
    area: String,
    channel: String,
    votes: Counts,
}

#[derive(Default)]
struct VelvetCount {
    algorithm: Option<String>,
    ids: IndexMap<String, String>,
    areas: IndexMap<String, Area>,
    ballots: IndexMap<String, Vec<Vec<String>>>,
    sheets: Vec<Sheet>,
    workdir: Option<PathBuf>,
    output: Option<PathBuf>,
    config: Option<PathBuf>,
    outcome: Option<(i32, String)>,
}

impl Library for VelvetCount {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

fn write_json(path: &Path, value: &Json) -> Result<(), Failure> {
    std::fs::write(path, py::dumps(value))
        .map_err(|e| assertion(format!("writing {}: {e}", path.display())))
}

fn mkdirs(path: &Path) -> Result<(), Failure> {
    std::fs::create_dir_all(path)
        .map_err(|e| assertion(format!("creating {}: {e}", path.display())))
}

fn read(path: &Path) -> Result<Json, Failure> {
    if !path.is_file() {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        return Err(assertion(format!(
            "velvet wrote no {name} at {}",
            path.display()
        )));
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| assertion(format!("reading {}: {e}", path.display())))?;
    serde_json::from_str(&text).map_err(|error| {
        assertion(format!(
            "velvet wrote malformed JSON at {}: {error}",
            path.display()
        ))
    })
}

fn totals(result: &Json) -> Result<Json, Failure> {
    let mut out = Map::new();
    for row in py::at(result, "candidate_result")?
        .as_array()
        .into_iter()
        .flatten()
    {
        let name = py::str(py::at(py::at(row, "candidate")?, "name")?);
        out.insert(name, py::at(row, "total_count")?.clone());
    }
    Ok(Json::Object(out))
}

fn rounds_of(result: &Json) -> Result<Vec<Json>, Failure> {
    Ok(py::at(py::at(result, "process_results")?, "rounds")?
        .as_array()
        .cloned()
        .unwrap_or_default())
}

impl VelvetCount {
    fn id(&self, key: &str) -> Result<&str, Failure> {
        self.ids.get(key).map(String::as_str).ok_or_else(|| {
            if self.ids.is_empty() {
                Failure::fail("AttributeError: 'VelvetCount' object has no attribute 'ids'")
            } else {
                py::key_error(key)
            }
        })
    }

    fn area(&mut self, name: &str) -> Result<&mut Area, Failure> {
        self.areas.get_mut(name).ok_or_else(|| py::key_error(name))
    }

    fn add_area(&mut self, name: &str, parent: Option<&str>) {
        self.areas.insert(
            name.to_string(),
            Area {
                id: py::uuid4(),
                parent: parent.map(str::to_string),
                weight: None,
                operation: None,
            },
        );
    }

    fn candidate(&self, name: &str) -> Result<Json, Failure> {
        Ok(json!({
            "id": self.id(name)?, "tenant_id": self.id("tenant")?,
            "election_event_id": self.id("event")?, "election_id": self.id("election")?,
            "contest_id": self.id("contest")?, "name": name, "name_i18n": null,
            "description": null, "description_i18n": null, "alias": null, "alias_i18n": null,
            "candidate_type": null, "presentation": null, "annotations": null,
        }))
    }

    fn ranked(&self) -> bool {
        self.algorithm.as_deref() == Some("instant-runoff")
    }

    fn contest(&self) -> Result<Json, Failure> {
        let ranked = self.ranked();
        let candidates = CANDIDATES
            .iter()
            .map(|name| self.candidate(name))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(json!({
            "id": self.id("contest")?, "tenant_id": self.id("tenant")?,
            "election_event_id": self.id("event")?, "election_id": self.id("election")?,
            "name": "Mayor", "name_i18n": null, "description": null, "description_i18n": null,
            "alias": null, "alias_i18n": null, "max_votes": if ranked { 3 } else { 1 }, "min_votes": 0,
            "winning_candidates_num": 1, "voting_type": null,
            "counting_algorithm": self.algorithm, "is_encrypted": true, "is_acclaimed": false,
            "candidates": candidates,
            "presentation": null, "created_at": null, "annotations": null,
            "tie_breaking_policy": null,
        }))
    }

    fn ballot_style(&self, name: &str, contest: &Json) -> Result<Json, Failure> {
        let area = self.areas.get(name).ok_or_else(|| py::key_error(name))?;
        let annotations = if area.weight.is_some() || area.operation.is_some() {
            json!({"weight": area.weight, "tally_operation": area.operation})
        } else {
            Json::Null
        };
        Ok(json!({
            "id": py::uuid4(), "tenant_id": self.id("tenant")?,
            "election_event_id": self.id("event")?, "election_id": self.id("election")?,
            "area_id": area.id, "contests": [contest], "area_annotations": annotations,
        }))
    }

    fn decoded(&self, preference: &[String]) -> Result<Json, Failure> {
        let marks: &[String] = if self.ranked() {
            preference
        } else {
            &preference[..preference.len().min(1)]
        };
        let mut unknown: Vec<&str> = marks
            .iter()
            .map(String::as_str)
            .filter(|m| !CANDIDATES.contains(m))
            .collect();
        if !unknown.is_empty() {
            unknown.sort_unstable();
            unknown.dedup();
            return Err(py::value_error(format!(
                "Unknown candidates {} in {}",
                py::repr_list(&unknown),
                py::repr_list(preference)
            )));
        }
        let choices = CANDIDATES
            .iter()
            .map(|name| {
                let selected = marks
                    .iter()
                    .position(|mark| mark == name)
                    .map_or(-1, |index| index as i64);
                Ok(json!({"id": self.id(name)?, "selected": selected, "write_in_text": null}))
            })
            .collect::<Result<Vec<_>, Failure>>()?;
        Ok(json!({
            "contest_id": self.id("contest")?, "is_explicit_invalid": false,
            "is_decline_to_vote": false, "is_blank_ballot": false, "invalid_errors": [],
            "invalid_alerts": [],
            "choices": choices,
        }))
    }

    fn sheet_json(&self, sheet: &Sheet) -> Result<Json, Failure> {
        let total: i64 = sheet.votes.iter().map(|(_, count)| count).sum();
        let area_id = self
            .areas
            .get(&sheet.area)
            .ok_or_else(|| py::key_error(&sheet.area))?
            .id
            .clone();
        let mut candidate_results = Map::new();
        for (name, count) in &sheet.votes {
            let id = self.id(name)?.to_string();
            candidate_results.insert(
                id.clone(),
                json!({"candidate_id": id, "total_votes": count}),
            );
        }
        Ok(json!({
            "id": py::uuid4(), "tenant_id": self.id("tenant")?,
            "election_event_id": self.id("event")?, "election_id": self.id("election")?,
            "contest_id": self.id("contest")?, "area_id": area_id, "created_at": null,
            "last_updated_at": null, "labels": null, "annotations": null,
            "reviewed_at": null, "reviewed_by_user_id": null,
            "content": {
                "area_id": area_id, "contest_id": self.id("contest")?, "total_votes": total,
                "total_valid_votes": total,
                "invalid_votes": {"total_invalid": 0, "implicit_invalid": 0, "explicit_invalid": 0},
                "total_blank_votes": 0, "blank_ballots": null, "census": total,
                "candidate_results": candidate_results,
                "annotations": null,
            },
            "channel": sheet.channel, "deleted_at": null, "created_by_user_id": "battery",
            "status": "APPROVED", "version": 1, "import_id": null,
        }))
    }

    fn write_input(&mut self) -> Result<PathBuf, Failure> {
        let workdir = tempfile::Builder::new()
            .prefix("battery-velvet-")
            .tempdir()
            .map_err(|e| assertion(format!("creating a temporary directory: {e}")))?
            .keep();
        let (inputs, output) = (workdir.join("input"), workdir.join("output"));
        self.workdir = Some(workdir.clone());
        self.output = Some(output.clone());
        let election = format!("election__{}", self.id("election")?);
        let contest_dir = format!("contest__{}", self.id("contest")?);
        let contest = self.contest()?;
        let configs = inputs.join("default/configs").join(&election);
        mkdirs(&configs.join(&contest_dir))?;
        write_json(
            &configs.join(&contest_dir).join("contest-config.json"),
            &contest,
        )?;
        let mut tree = Vec::new();
        for (name, area) in &self.areas {
            let parent = match &area.parent {
                Some(parent) => Some(
                    self.areas
                        .get(parent)
                        .ok_or_else(|| py::key_error(parent))?
                        .id
                        .clone(),
                ),
                None => None,
            };
            tree.push(json!({
                "id": area.id, "tenant_id": self.id("tenant")?, "annotations": null,
                "election_event_id": self.id("event")?, "parent_id": parent,
            }));
            let ballots = self
                .ballots
                .get(name)
                .into_iter()
                .flatten()
                .map(|preference| self.decoded(preference))
                .collect::<Result<Vec<_>, _>>()?;
            let area_dir = configs
                .join(&contest_dir)
                .join(format!("area__{}", area.id));
            std::fs::create_dir(&area_dir)
                .map_err(|e| assertion(format!("creating {}: {e}", area_dir.display())))?;
            write_json(
                &area_dir.join("area-config.json"),
                &json!({
                    "id": area.id, "name": name, "tenant_id": self.id("tenant")?,
                    "election_event_id": self.id("event")?, "election_id": self.id("election")?,
                    "census": ballots.len(), "parent_id": parent, "auditable_votes": 0,
                    "votes_by_channel": if ballots.is_empty() { Json::Null } else { json!({"ONLINE": ballots.len()}) },
                }),
            )?;
            let decoded = output
                .join("velvet-decode-ballots")
                .join(&election)
                .join(&contest_dir)
                .join(format!("area__{}", area.id));
            mkdirs(&decoded)?;
            write_json(&decoded.join(DECODED_BALLOTS), &Json::Array(ballots))?;
        }
        let voters: usize = self.ballots.values().map(Vec::len).sum();
        let styles = self
            .areas
            .keys()
            .map(|name| self.ballot_style(name, &contest))
            .collect::<Result<Vec<_>, _>>()?;
        write_json(
            &configs.join("election-config.json"),
            &json!({
                "id": self.id("election")?, "name": "City election", "alias": "City election",
                "description": "", "annotations": {}, "election_event_annotations": {},
                "tenant_id": self.id("tenant")?, "election_event_id": self.id("event")?,
                "census": voters,
                "total_votes": voters,
                "ballot_styles": styles,
                "areas": tree, "dates": null, "presentation": null,
            }),
        )?;
        for sheet in &self.sheets {
            let document = self.sheet_json(sheet)?;
            let folder = inputs
                .join("default/tally_sheets")
                .join(&election)
                .join(&contest_dir)
                .join(format!("area__{}", py::str(&document["area_id"])))
                .join(format!("tally_sheet__{}", py::str(&document["id"])));
            mkdirs(&folder)?;
            write_json(&folder.join("tally-sheet.json"), &document)?;
        }
        let config = json!({"version": "0.0.0", "stages": {"order": ["main"], "main": {"pipeline": [
            {"id": "do-tally", "pipe": "DoTally", "config": null},
            {"id": "mark-winners", "pipe": "MarkWinners", "config": null},
        ]}}});
        let config_path = workdir.join("velvet-config.json");
        write_json(&config_path, &config)?;
        self.config = Some(config_path);
        Ok(inputs)
    }

    fn run(&mut self, ctx: &mut Ctx<'_>) -> Result<i32, Failure> {
        let inputs = self.write_input()?;
        let binary = velvet_binary()?;
        let args: Vec<String> = vec![
            "run".into(),
            "main".into(),
            "do-tally".into(),
            "--config".into(),
            self.config
                .as_ref()
                .expect("written")
                .to_string_lossy()
                .into_owned(),
            "--input-dir".into(),
            inputs.to_string_lossy().into_owned(),
            "--output-dir".into(),
            self.output
                .as_ref()
                .expect("written")
                .to_string_lossy()
                .into_owned(),
        ];
        let finished = match process::run(ctx, &binary, &args, TIMEOUT, None, &[("NO_COLOR", "1")])
        {
            Ok(finished) => finished,
            Err(NotFinished::TimedOut(_)) => {
                ctx.check_timeout()?;
                return Err(assertion(format!(
                    "velvet did not finish in {}s",
                    TIMEOUT.as_secs()
                )));
            }
            Err(NotFinished::Spawn(error)) => {
                return Err(assertion(format!("velvet could not start: {error}")))
            }
        };
        self.outcome = Some((
            finished.code,
            format!("{}{}", finished.stderr, finished.stdout),
        ));
        ctx.info(format!("velvet exited with status {}.", finished.code));
        Ok(finished.code)
    }

    fn output_text(&self) -> String {
        self.outcome
            .as_ref()
            .map(|(_, text)| text.clone())
            .unwrap_or_default()
    }

    fn contest_dir(&self, pipe: &str) -> Result<PathBuf, Failure> {
        let output = self.output.as_ref().ok_or_else(|| {
            Failure::fail("AttributeError: 'VelvetCount' object has no attribute 'output'")
        })?;
        Ok(output
            .join(pipe)
            .join(format!("election__{}", self.id("election")?))
            .join(format!("contest__{}", self.id("contest")?)))
    }

    fn area_dir(&self, area: &str) -> Result<PathBuf, Failure> {
        let id = &self.areas.get(area).ok_or_else(|| py::key_error(area))?.id;
        Ok(self
            .contest_dir("velvet-do-tally")?
            .join(format!("area__{id}")))
    }

    fn contest_result(&self) -> Result<Json, Failure> {
        read(&self.contest_dir("velvet-do-tally")?.join(RESULT))
    }

    fn check_totals(
        &self,
        ctx: &mut Ctx<'_>,
        result: &Json,
        expected: &[(String, Value)],
        description: &str,
    ) -> Result<(), Failure> {
        let totals = totals(result)?;
        let expected = counts_from_pairs(expected)?;
        equal(&totals, &counts_json(&expected), description)?;
        let shown: Vec<String> = totals
            .as_object()
            .into_iter()
            .flatten()
            .map(|(name, value)| format!("{name} {}", py::str(value)))
            .collect();
        ctx.info(format!("{description}: {}", shown.join(", ")));
        Ok(())
    }

    fn round(&self, number: &str) -> Result<Json, Failure> {
        let rounds = rounds_of(&self.contest_result()?)?;
        let index = py::int(&Value::str(number))? - 1;
        let index = if index < 0 {
            rounds.len() as i64 + index
        } else {
            index
        };
        usize::try_from(index)
            .ok()
            .and_then(|index| rounds.get(index).cloned())
            .ok_or_else(|| Failure::fail("IndexError: list index out of range"))
    }
}

fn on(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut VelvetCount, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    ctx.on::<VelvetCount>(|me, ctx| f(me, ctx).map(|()| Value::None))
}

// ----- Keywords ---------------------------------------------------------------------------------

fn contest(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let algorithm = args.string("algorithm")?;
    on(ctx, |me, _| {
        if !ALGORITHMS.contains(&algorithm.as_str()) {
            return Err(py::value_error(
                "Counting algorithm must be one of ('plurality-at-large', 'instant-runoff')",
            ));
        }
        me.algorithm = Some(algorithm);
        me.ids = [
            "tenant", "event", "election", "contest", "Alice", "Bob", "Carol",
        ]
        .iter()
        .map(|name| (name.to_string(), py::uuid4()))
        .collect();
        Ok(())
    })
}

fn flat_areas(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, _| {
        me.add_area("North", None);
        me.add_area("South", None);
        Ok(())
    })
}

/// Region is linked to the contest too, so velvet can report its roll-up.
fn nested_areas(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, _| {
        me.add_area("Region", None);
        me.add_area("North", Some("Region"));
        me.add_area("South", Some("Region"));
        Ok(())
    })
}

/// `area.annotations.weight`, which publication copies into the area's ballot style.
fn area_weight(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (area, weight) = (args.string("area")?, py::int(args.get("weight")?)?);
    on(ctx, |me, _| {
        me.area(&area)?.weight = Some(weight);
        Ok(())
    })
}

/// `area.annotations.tally_operation`, copied into the area's ballot style.
fn area_operation(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (area, operation) = (args.string("area")?, args.string("operation")?);
    on(ctx, |me, _| {
        me.area(&area)?.operation = Some(operation);
        Ok(())
    })
}

/// One preference order per voter, written `Carol>Bob`.
fn voters_prefer(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let area = args.string("area")?;
    let preferences: Vec<Vec<String>> = args
        .varargs
        .iter()
        .map(|preference| {
            preference
                .to_robot_string()
                .split('>')
                .map(|name| name.trim().to_string())
                .collect()
        })
        .collect();
    on(ctx, |me, _| {
        me.ballots.entry(area).or_default().extend(preferences);
        Ok(())
    })
}

/// The approved sheet windmill hands to velvet (only approved, reviewed sheets reach the count).
fn approved_sheet(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (area, channel) = (args.string("area")?, args.string("channel")?);
    if !CHANNELS.contains(&channel.as_str()) {
        return Err(py::value_error(
            "Tally sheet channel must be one of ('PAPER', 'POSTAL', 'IN_PERSON')",
        ));
    }
    let votes = counts_from_pairs(&kwargs_pairs(args))?;
    on(ctx, |me, _| {
        me.sheets.push(Sheet {
            area,
            channel,
            votes,
        });
        Ok(())
    })
}

fn count_runs(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        let status = me.run(ctx)?;
        if status != 0 {
            return Err(assertion(format!(
                "velvet refused the count (exit {status}):\n{}",
                py::tail(&me.output_text(), 1500)
            )));
        }
        // velvet reports a missing input file and carries on with exit 0, so a
        // result file that is not there is a failure, not an empty count.
        me.contest_result().map(|_| ())
    })
}

fn count_refused(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let text = args.string("text")?;
    on(ctx, |me, ctx| {
        let status = me.run(ctx)?;
        if status == 0 {
            return Err(assertion("velvet accepted the count"));
        }
        let output = me.output_text();
        if !output.contains(&text) {
            return Err(assertion(format!(
                "velvet failed (exit {status}) without {}:\n{}",
                repr_str(&text),
                py::tail(&output, 1500)
            )));
        }
        ctx.info(format!(
            "velvet refused the count (exit {status}) mentioning {}.",
            repr_str(&text)
        ));
        Ok(())
    })
}

fn contest_totals_of(ctx: &mut Ctx<'_>, expected: Vec<(String, Value)>) -> KwResult {
    on(ctx, |me, ctx| {
        let result = me.contest_result()?;
        me.check_totals(ctx, &result, &expected, "Contest totals")
    })
}

fn area_totals_of(ctx: &mut Ctx<'_>, area: String, expected: Vec<(String, Value)>) -> KwResult {
    on(ctx, |me, ctx| {
        let result = read(&me.area_dir(&area)?.join(RESULT))?;
        me.check_totals(ctx, &result, &expected, &format!("{area} totals"))
    })
}

fn region_rollup_of(ctx: &mut Ctx<'_>, expected: Vec<(String, Value)>) -> KwResult {
    on(ctx, |me, ctx| {
        let result = read(&me.area_dir("Region")?.join("aggregate").join(RESULT))?;
        me.check_totals(ctx, &result, &expected, "Region roll-up")
    })
}

fn contest_totals(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    contest_totals_of(ctx, kwargs_pairs(args))
}

fn area_totals(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    area_totals_of(ctx, args.string("area")?, kwargs_pairs(args))
}

fn region_rollup(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    region_rollup_of(ctx, kwargs_pairs(args))
}

fn contest_totals_text(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = counts_from_text(&args.string("text")?)?;
    contest_totals_of(ctx, int_pairs(expected))
}

fn area_totals_text(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (area, expected) = (
        args.string("area")?,
        counts_from_text(&args.string("text")?)?,
    );
    area_totals_of(ctx, area, int_pairs(expected))
}

fn region_rollup_text(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = counts_from_text(&args.string("text")?)?;
    region_rollup_of(ctx, int_pairs(expected))
}

fn area_without_candidates(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let area = args.string("area")?;
    on(ctx, |me, _| {
        let result = read(&me.area_dir(&area)?.join(RESULT))?;
        equal(
            py::at(&result, "candidate_result")?,
            &json!([]),
            &format!("{area} candidate rows"),
        )
    })
}

fn region_rollup_without_candidates(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, _| {
        let result = read(&me.area_dir("Region")?.join("aggregate").join(RESULT))?;
        equal(
            py::at(&result, "candidate_result")?,
            &json!([]),
            "Region roll-up candidate rows",
        )
    })
}

fn sorted_entries(
    directory: &Path,
    keep: impl Fn(&std::fs::DirEntry) -> Option<String>,
) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| keep(&entry))
        .collect();
    found.sort();
    found
}

fn no_rollup(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, _| {
        let contest = me.contest_dir("velvet-do-tally")?;
        let found = sorted_entries(&contest, |entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let aggregate = entry.path().join("aggregate");
            (name.starts_with("area__") && aggregate.exists())
                .then(|| aggregate.to_string_lossy().into_owned())
        });
        if found.is_empty() {
            return Ok(());
        }
        // sorted(glob(...)) is a list of paths; repr shows each as PosixPath('...').
        let shown: Vec<String> = found
            .iter()
            .map(|path| format!("PosixPath({})", py::repr_str(path)))
            .collect();
        Err(assertion(format!(
            "Roll-up folders: expected [], got [{}]",
            shown.join(", ")
        )))
    })
}

fn contest_ballots(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (valid, total) = (py::int(args.get("valid")?)?, py::int(args.get("total")?)?);
    on(ctx, |me, _| {
        let result = me.contest_result()?;
        let actual = (
            py::at(&result, "total_valid_votes")?.clone(),
            py::at(&result, "total_votes")?.clone(),
        );
        if py::eq(&actual.0, &json!(valid)) && py::eq(&actual.1, &json!(total)) {
            return Ok(());
        }
        Err(assertion(format!(
            "Contest valid and total ballots: expected ({valid}, {total}), got ({}, {})",
            repr(&actual.0),
            repr(&actual.1)
        )))
    })
}

fn contest_winner(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    on(ctx, |me, _| {
        let winners = read(&me.contest_dir("velvet-mark-winners")?.join(WINNERS))?;
        let mut first = Vec::new();
        for winner in winners.as_array().into_iter().flatten() {
            if py::eq(py::at(winner, "winning_position")?, &json!(1)) {
                first.push(py::at(py::at(winner, "candidate")?, "name")?.clone());
            }
        }
        equal(&Json::Array(first), &json!([name]), "Contest winner")
    })
}

fn breakdown(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (channel, expected) = (args.string("channel")?, kwargs_pairs(args));
    on(ctx, |me, ctx| {
        let result = read(
            &me.contest_dir("velvet-do-tally")?
                .join("breakdowns")
                .join(&channel)
                .join(RESULT),
        )?;
        me.check_totals(ctx, &result, &expected, &format!("{channel} breakdown"))
    })
}

fn no_breakdown(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, _| {
        let found = sorted_entries(
            &me.contest_dir("velvet-do-tally")?.join("breakdowns"),
            |entry| Some(entry.file_name().to_string_lossy().into_owned()),
        );
        equal(&json!(found), &json!([]), "Tally sheet breakdowns")
    })
}

fn participation(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected: Counts = args
        .kwargs
        .iter()
        .map(|(name, value)| Ok((name.clone(), py::int(value)?)))
        .collect::<Result<_, Failure>>()?;
    on(ctx, |me, _| {
        let result = me.contest_result()?;
        let metrics = result
            .get("extended_metrics")
            .filter(|m| !super::settings::is_falsy(m));
        let actual = metrics
            .and_then(|m| m.get("votes_by_channel"))
            .filter(|v| !super::settings::is_falsy(v))
            .cloned()
            .unwrap_or_else(|| json!({}));
        equal(&actual, &counts_json(&expected), "Participation by channel")
    })
}

/// Read back: velvet records the area weight it used in the area's result.
fn applied_weight(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (area, weight) = (args.string("area")?, py::int(args.get("weight")?)?);
    on(ctx, |me, _| {
        let result = read(&me.area_dir(&area)?.join(RESULT))?;
        equal(
            py::at(py::at(&result, "extended_metrics")?, "weight")?,
            &json!(weight),
            &format!("Weight applied to {area}"),
        )
    })
}

fn rounds(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let count = py::int(args.get("count")?)?;
    on(ctx, |me, _| {
        let rounds = rounds_of(&me.contest_result()?)?;
        equal(&json!(rounds.len()), &json!(count), "Runoff rounds")
    })
}

fn eliminated(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (number, name) = (args.string("number")?, args.string("name")?);
    on(ctx, |me, _| {
        let round = me.round(&number)?;
        let names: Vec<Json> = round
            .get("eliminated_candidates")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .map(|candidate| py::at(candidate, "name").cloned())
            .collect::<Result<_, _>>()?;
        equal(
            &Json::Array(names),
            &json!([name]),
            &format!("Candidates eliminated in round {number}"),
        )
    })
}

fn round_totals(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (number, expected) = (args.string("number")?, kwargs_pairs(args));
    on(ctx, |me, _| {
        let round = me.round(&number)?;
        let mut totals = Map::new();
        for outcome in py::at(&round, "candidates_wins")?
            .as_object()
            .into_iter()
            .flat_map(|map| map.values())
        {
            totals.insert(
                py::str(py::at(outcome, "name")?),
                py::at(outcome, "wins")?.clone(),
            );
        }
        equal(
            &Json::Object(totals),
            &counts_json(&counts_from_pairs(&expected)?),
            &format!("Round {number} totals"),
        )
    })
}

fn cleanup(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, _| {
        if let Some(workdir) = &me.workdir {
            let _ = std::fs::remove_dir_all(workdir);
        }
        Ok(())
    })
}

/// The library definition.
pub fn library() -> LibraryDef {
    LibraryDef {
        name: "VelvetCount".into(),
        scope: Scope::Test,
        create: || Box::new(VelvetCount::default()),
        keywords: vec![
            KeywordDef::native(
                "a contest electing one of Alice, Bob and Carol by ${algorithm}",
                &[],
                contest,
            ),
            KeywordDef::native(
                "the areas North and South stand side by side",
                &[],
                flat_areas,
            ),
            KeywordDef::native(
                "the areas North and South are children of Region",
                &[],
                nested_areas,
            ),
            KeywordDef::native(
                "${area} carries the area weight ${weight}",
                &[],
                area_weight,
            ),
            KeywordDef::native(
                "${area} uses the area tally operation ${operation}",
                &[],
                area_operation,
            ),
            KeywordDef::native(
                "the voters of ${area} prefer",
                &["*preferences"],
                voters_prefer,
            ),
            KeywordDef::native(
                "${area} has an approved ${channel} tally sheet counting",
                &["**votes"],
                approved_sheet,
            ),
            KeywordDef::native("the count runs", &[], count_runs),
            KeywordDef::native(
                "the count is refused with a message containing \"${text}\"",
                &[],
                count_refused,
            ),
            KeywordDef::native("the contest totals are", &["**expected"], contest_totals),
            KeywordDef::native(
                "the results of ${area} alone are",
                &["**expected"],
                area_totals,
            ),
            KeywordDef::native(
                "the results of ${area} list no candidate totals",
                &[],
                area_without_candidates,
            ),
            KeywordDef::native(
                "the Region roll-up of its child areas is",
                &["**expected"],
                region_rollup,
            ),
            KeywordDef::native(
                "the Region roll-up lists no candidate totals",
                &[],
                region_rollup_without_candidates,
            ),
            KeywordDef::native("no area reports a roll-up of child areas", &[], no_rollup),
            KeywordDef::native(
                "the ballots counted for the contest are ${valid} valid out of ${total}",
                &[],
                contest_ballots,
            ),
            KeywordDef::native("the contest totals read ${text}", &[], contest_totals_text),
            KeywordDef::native(
                "the results of ${area} alone read ${text}",
                &[],
                area_totals_text,
            ),
            KeywordDef::native(
                "the Region roll-up of its child areas reads ${text}",
                &[],
                region_rollup_text,
            ),
            KeywordDef::native("the contest winner is ${name}", &[], contest_winner),
            KeywordDef::native(
                "the ${channel} tally sheet breakdown of the contest is",
                &["**expected"],
                breakdown,
            ),
            KeywordDef::native(
                "the contest has no tally sheet breakdown",
                &[],
                no_breakdown,
            ),
            KeywordDef::native(
                "the contest participation by channel is",
                &["**expected"],
                participation,
            ),
            KeywordDef::native(
                "the weight velvet applied to ${area} is ${weight}",
                &[],
                applied_weight,
            ),
            KeywordDef::native("the instant-runoff count took ${count} rounds", &[], rounds),
            KeywordDef::native(
                "round ${number} of the instant-runoff count eliminated ${name}",
                &[],
                eliminated,
            ),
            KeywordDef::native(
                "round ${number} of the instant-runoff count gave",
                &["**expected"],
                round_totals,
            ),
            KeywordDef::native("remove the count's working files", &[], cleanup),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_read_text_and_refuse_unknown_candidates() {
        assert_eq!(
            counts_from_text("Alice 4, Bob 3").expect("counts"),
            vec![("Alice".into(), 4), ("Bob".into(), 3)]
        );
        let error = counts_from_text("Dave 1").expect_err("unknown");
        assert_eq!(error.message, "ValueError: Unknown candidates ['Dave']");
    }
}
