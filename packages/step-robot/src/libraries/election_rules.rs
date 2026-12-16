// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `ElectionRules`: runs the ballot rules without a stack, ported from
//! `scripts/e2e/robot/battery/election/ElectionRules.py`.
//!
//! The election comes from the battery's voting-load fixture, the same one the
//! stack suites import. Publication, selection rules, encryption and slates run
//! in sequent-core through the sequent-core example `battery_rules`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use indexmap::IndexMap;
use serde_json::{json, Value as Json};

use super::process::{self, NotFinished};
use super::py::{self, assertion, repr, repr_str};
use super::{fixtures, scratch};
use crate::exec::Ctx;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

const ABSENT: &str = "<absent>";
const RUN_TIMEOUT: Duration = Duration::from_secs(120);
const STDERR_TAIL: usize = 800;

/// The `battery_rules` example the keywords run.
///
/// # Errors
/// When it is not built.
pub fn runner() -> Result<PathBuf, Failure> {
    process::executable(&[
        process::env_path("STEP_E2E_BATTERY_RULES"),
        process::in_bin_dir("battery_rules"),
        Some(fixtures::repository_root().join(".cache/battery-target/debug/examples/battery_rules")),
    ])
    .ok_or_else(|| {
        assertion(
            "The battery_rules runner is not built: from packages/ run cargo build --locked -p sequent-core \
             --features default_features --example battery_rules",
        )
    })
}

/// Candidate names in `Alice, Bob and Carol` form; `nothing` and `no candidate` are none.
pub fn names(text: &str) -> Vec<String> {
    let text = text.trim();
    if matches!(text, "" | "nothing" | "no candidate") {
        return Vec::new();
    }
    text.replace(" and ", ",")
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(String::from)
        .collect()
}

/// Sets a dotted path in a record, creating parents; `<absent>` removes it.
pub fn put(record: &mut Json, path: &str, value: &Value) -> Result<(), Failure> {
    let parts: Vec<&str> = path.split('.').collect();
    let (last, parents) = parts.split_last().ok_or_else(|| assertion("empty path"))?;
    let mut current = record;
    for part in parents {
        let object = current
            .as_object_mut()
            .ok_or_else(|| assertion(format!("{path}: {part} is not an object")))?;
        let entry = object.entry(part.to_string()).or_insert(Json::Null);
        if entry.is_null() {
            *entry = json!({});
        }
        current = entry;
    }
    let object = current
        .as_object_mut()
        .ok_or_else(|| assertion(format!("{path}: the parent is not an object")))?;
    if matches!(value, Value::Str(text) if text == ABSENT) {
        object.shift_remove(*last);
    } else {
        object.insert((*last).to_string(), py::literal_value(value));
    }
    Ok(())
}

/// Reads a dotted path; a missing step reads `<absent>`.
pub fn get(record: &Json, path: &str) -> Json {
    let mut current = record;
    for part in path.split('.') {
        match current.as_object().and_then(|object| object.get(part)) {
            Some(next) => current = next,
            None => return json!(ABSENT),
        }
    }
    current.clone()
}

fn expected_value(value: &Value) -> Json {
    match value {
        Value::Str(text) if text == ABSENT => json!(ABSENT),
        other => py::literal_value(other),
    }
}

/// The library's state for one test.
#[derive(Default)]
pub struct ElectionRules {
    directory: Option<PathBuf>,
    document: Option<Json>,
    /// The last publication, for `BallotBuilderRefusals`.
    pub published: Option<Json>,
    result: Option<Json>,
    slate_result: Option<Json>,
    /// The malformed selection file the runner was given.
    malformed: Option<String>,
}

impl Library for ElectionRules {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn end_test(&mut self, _ctx: &mut Ctx<'_>) {
        scratch::remove(self.directory.take().as_deref());
    }

    fn close(&mut self) {
        scratch::remove(self.directory.take().as_deref());
    }
}

/// A selection: marks by candidate name and the contest-wide flags.
#[derive(Default)]
struct Marks {
    marks: IndexMap<String, i64>,
    explicit_invalid: bool,
    write_ins: IndexMap<String, String>,
    declined: bool,
    blank: bool,
}

impl Marks {
    fn of(marks: impl IntoIterator<Item = (String, i64)>) -> Self {
        Self {
            marks: marks.into_iter().collect(),
            ..Self::default()
        }
    }
}

impl ElectionRules {
    fn directory(&self) -> Result<&Path, Failure> {
        self.directory
            .as_deref()
            .ok_or_else(|| assertion("No council contest yet: start with 'a council contest with the candidates Alice, Bob and Carol'"))
    }

    fn document(&mut self) -> Result<&mut Json, Failure> {
        self.document
            .as_mut()
            .ok_or_else(|| assertion("No council contest yet: start with 'a council contest with the candidates Alice, Bob and Carol'"))
    }

    fn run(&self, ctx: &mut Ctx<'_>, arguments: &[String]) -> Result<Json, Failure> {
        let command = arguments.first().cloned().unwrap_or_default();
        let out = self.directory()?.join("result.json");
        let _ = std::fs::remove_file(&out);
        let program = runner()?;
        let mut full = vec!["--out".to_string(), out.to_string_lossy().into_owned()];
        full.extend(arguments.iter().cloned());
        let finished = match process::run(ctx, &program, &full, RUN_TIMEOUT, None, &[]) {
            Ok(finished) => finished,
            Err(NotFinished::TimedOut(_)) => {
                ctx.check_timeout()?;
                return Err(assertion(format!(
                    "battery_rules {command} did not finish in {}s",
                    RUN_TIMEOUT.as_secs()
                )));
            }
            Err(NotFinished::Spawn(error)) => {
                return Err(assertion(format!(
                    "battery_rules {command} could not start: {error}"
                )))
            }
        };
        if finished.code != 0 {
            let tail = py::tail(finished.stderr.trim(), STDERR_TAIL);
            return Err(assertion(format!(
                "battery_rules {command} exited {}: {tail}",
                finished.code
            )));
        }
        if !out.is_file() {
            return Err(assertion(format!(
                "battery_rules {command} wrote no result"
            )));
        }
        let text = std::fs::read_to_string(&out)
            .map_err(|error| assertion(format!("reading {}: {error}", out.display())))?;
        let document: Json = serde_json::from_str(&text).map_err(|error| {
            assertion(format!(
                "battery_rules {command} wrote a result that is not JSON: {error}"
            ))
        })?;
        if document.get("ok") != Some(&Json::Bool(true)) {
            return Err(assertion(format!(
                "battery_rules {command} reported a failure: {}",
                py::head(&repr(&document), STDERR_TAIL)
            )));
        }
        Ok(document.get("result").cloned().unwrap_or(Json::Null))
    }

    fn write(&self, name: &str, value: &Json) -> Result<String, Failure> {
        let path = self.directory()?.join(name);
        std::fs::write(&path, py::dumps(value))
            .map_err(|error| assertion(format!("writing {}: {error}", path.display())))?;
        Ok(path.to_string_lossy().into_owned())
    }

    fn contest(&mut self) -> Result<&mut Json, Failure> {
        self.document()?
            .get_mut("contests")
            .and_then(|c| c.get_mut(0))
            .ok_or_else(|| assertion("The event has no contest"))
    }

    fn election(&mut self) -> Result<&mut Json, Failure> {
        self.document()?
            .get_mut("elections")
            .and_then(|e| e.get_mut(0))
            .ok_or_else(|| assertion("The event has no election"))
    }

    fn candidate(&mut self, name: &str) -> Result<&mut Json, Failure> {
        self.document()?
            .get_mut("candidates")
            .and_then(Json::as_array_mut)
            .and_then(|candidates| {
                candidates
                    .iter_mut()
                    .find(|c| fixtures::display_name(c) == Some(name))
            })
            .ok_or_else(|| assertion(format!("No candidate named {name}")))
    }

    fn publish(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        let document = self.document()?.clone();
        let path = self.write("document.json", &document)?;
        let published = self.run(ctx, &["publish".into(), path])?;
        ctx.info(format!(
            "Publication: {}",
            py::head(&py::dumps(&published), 2000)
        ));
        self.published = Some(published);
        Ok(())
    }

    /// The publication, publishing first if needed.
    pub fn published(&mut self, ctx: &mut Ctx<'_>) -> Result<&Json, Failure> {
        if self.published.is_none() {
            self.publish(ctx)?;
        }
        Ok(self.published.as_ref().expect("published above"))
    }

    fn style(&mut self, ctx: &mut Ctx<'_>) -> Result<Json, Failure> {
        let published = self.published(ctx)?;
        if let Some(refused) = published.get("refused") {
            return Err(assertion(format!(
                "Publication was refused: {}",
                py::str(refused)
            )));
        }
        let styles = published
            .get("styles")
            .and_then(Json::as_array)
            .cloned()
            .unwrap_or_default();
        py::single(styles)
    }

    fn selection(&mut self, ctx: &mut Ctx<'_>, marks: &Marks) -> Result<(Json, Json), Failure> {
        let style = self.style(ctx)?;
        let mut selection = Vec::new();
        for contest in style
            .get("contests")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            let candidates = contest
                .get("candidates")
                .and_then(Json::as_array)
                .cloned()
                .unwrap_or_default();
            let known: Vec<&str> = candidates
                .iter()
                .filter_map(|c| c.get("name").and_then(Json::as_str))
                .collect();
            let mut unknown: Vec<&String> = marks
                .marks
                .keys()
                .filter(|name| !known.contains(&name.as_str()))
                .collect();
            if !unknown.is_empty() {
                unknown.sort();
                unknown.dedup();
                return Err(assertion(format!(
                    "Unknown candidates {}",
                    py::repr_list(&unknown)
                )));
            }
            let choices: Vec<Json> = candidates
                .iter()
                .map(|candidate| {
                    let name = candidate.get("name").and_then(Json::as_str).unwrap_or_default();
                    json!({
                        "id": candidate.get("id").cloned().unwrap_or(Json::Null),
                        "selected": marks.marks.get(name).copied().unwrap_or(-1),
                        "write_in_text": marks.write_ins.get(name).map_or(Json::Null, |text| json!(text)),
                    })
                })
                .collect();
            selection.push(json!({
                "contest_id": contest.get("id").cloned().unwrap_or(Json::Null),
                "is_explicit_invalid": marks.explicit_invalid,
                "is_decline_to_vote": marks.declined,
                "is_blank_ballot": marks.blank,
                "invalid_errors": [],
                "invalid_alerts": [],
                "choices": choices,
            }));
        }
        Ok((style, Json::Array(selection)))
    }

    fn interpret(&mut self, ctx: &mut Ctx<'_>, marks: &Marks) -> Result<(), Failure> {
        let (style, selection) = self.selection(ctx, marks)?;
        let style_path = self.write("style.json", &style)?;
        let selection_path = self.write("selection.json", &selection)?;
        let result = self.run(ctx, &["interpret".into(), style_path, selection_path])?;
        ctx.info(format!("Interpretation: {}", py::dumps(&result)));
        self.result = Some(result);
        self.check_round_trip(&style, &selection)
    }

    /// The decoded marks must be the marks the case gave.
    ///
    /// The portal re-encodes every selection and refuses it if the marks change
    /// (wasm.rs test_contest_reencoding_js). It compares after the
    /// normalisation (util/normalize_vote.rs:14,84), which leaves out the
    /// explicit invalid option and counts any plurality mark as a first choice,
    /// so the expected marks follow the same two rules.
    fn check_round_trip(&self, style: &Json, selection: &Json) -> Result<(), Failure> {
        let result = self.result()?;
        let contests = style
            .get("contests")
            .and_then(Json::as_array)
            .cloned()
            .unwrap_or_default();
        let given_all = selection.as_array().cloned().unwrap_or_default();
        for decoded in result
            .get("contests")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            if !decoded.get("encoded").is_some_and(truthy) {
                continue;
            }
            let id = decoded.get("contest_id").cloned().unwrap_or(Json::Null);
            let given = given_all
                .iter()
                .find(|g| g.get("contest_id") == Some(&id))
                .ok_or_else(|| py::key_error(&py::str(&id)))?;
            let contest = contests
                .iter()
                .find(|c| c.get("id") == Some(&id))
                .ok_or_else(|| py::key_error(&py::str(&id)))?;
            let invalid: Vec<&Json> = contest
                .get("candidates")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .filter(|c| {
                    c.get("presentation")
                        .and_then(|p| p.get("is_explicit_invalid"))
                        .is_some_and(truthy)
                })
                .filter_map(|c| c.get("id"))
                .collect();
            let plurality = contest.get("counting_algorithm") == Some(&json!("plurality-at-large"));
            let pairs = |choices: Option<&Json>, normalise: bool| -> Vec<(String, i64)> {
                let mut out: Vec<(String, i64)> = Vec::new();
                for c in choices
                    .and_then(Json::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|c| c.get("id").is_some_and(|id| !invalid.contains(&id)))
                {
                    let selected = c.get("selected").and_then(Json::as_i64).unwrap_or(-1);
                    let selected = if normalise && plurality && selected >= 0 {
                        0
                    } else {
                        selected
                    };
                    dict_insert(
                        &mut out,
                        c.get("id").map(py::str).unwrap_or_default(),
                        selected,
                    );
                }
                out
            };
            let expected = pairs(given.get("choices"), true);
            let actual = pairs(decoded.get("choices"), false);
            if !dict_eq(&actual, &expected) {
                return Err(assertion(format!(
                    "The marks changed in encoding: gave {}, decoded {}",
                    dict_repr(&expected),
                    dict_repr(&actual)
                )));
            }
        }
        Ok(())
    }

    fn result(&self) -> Result<&Json, Failure> {
        self.result
            .as_ref()
            .ok_or_else(|| assertion("The voter has not marked a ballot yet"))
    }

    fn slate_result(&self) -> Result<&Json, Failure> {
        self.slate_result
            .as_ref()
            .ok_or_else(|| assertion("No slate has been chosen yet"))
    }

    fn contest_result(&self) -> Result<Json, Failure> {
        let contests: Vec<Json> = self
            .result()?
            .get("contests")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter(|c| !c.get("acclaimed").is_some_and(truthy))
            .cloned()
            .collect();
        py::single(contests)
    }

    fn messages(&self, kind: &str, messages: &str) -> Result<(), Failure> {
        let mut expected = if messages == "none" {
            Vec::new()
        } else {
            names(messages)
        };
        expected.sort();
        let mut actual: Vec<String> = self
            .contest_result()?
            .get(kind)
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .map(py::str)
            .collect();
        actual.sort();
        if actual != expected {
            return Err(assertion(format!(
                "Contest {kind}: expected {}, got {}",
                py::repr_list(&expected),
                py::repr_list(&actual)
            )));
        }
        Ok(())
    }

    fn candidate_names_by_id(&mut self, ctx: &mut Ctx<'_>) -> Result<Vec<(Json, String)>, Failure> {
        let style = self.style(ctx)?;
        Ok(style
            .get("contests")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("candidates"))
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .map(|c| {
                (
                    c.get("id").cloned().unwrap_or(Json::Null),
                    c.get("name").map(py::str).unwrap_or_default(),
                )
            })
            .collect())
    }

    fn no_slate_problems(&self, what: &str) -> Result<&Json, Failure> {
        let result = self.slate_result()?;
        if let Some(problems) = result.get("problems") {
            return Err(assertion(format!(
                "The {what} refused: {}",
                py::str(problems)
            )));
        }
        Ok(result)
    }
}

fn truthy(value: &Json) -> bool {
    match value {
        Json::Null => false,
        Json::Bool(flag) => *flag,
        Json::Number(number) => number.as_f64() != Some(0.0),
        Json::String(text) => !text.is_empty(),
        Json::Array(items) => !items.is_empty(),
        Json::Object(map) => !map.is_empty(),
    }
}

/// `dict[key] = value`: a new key goes last, a known one keeps its place.
fn dict_insert(pairs: &mut Vec<(String, i64)>, key: String, value: i64) {
    match pairs.iter_mut().find(|(known, _)| *known == key) {
        Some(entry) => entry.1 = value,
        None => pairs.push((key, value)),
    }
}

/// Python's `==` on two dicts: the same keys with the same values, in any order.
fn dict_eq(left: &[(String, i64)], right: &[(String, i64)]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .all(|(key, value)| right.iter().any(|(k, v)| k == key && v == value))
}

/// Python's `repr` of a dict, in insertion order.
fn dict_repr(pairs: &[(String, i64)]) -> String {
    format!(
        "{{{}}}",
        pairs
            .iter()
            .map(|(key, value)| format!("{}: {value}", repr_str(key)))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn text(args: &Args, name: &str) -> Result<String, Failure> {
    args.string(name)
}

// ----- Keywords ---------------------------------------------------------------------------------

fn malformed_selection(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let reason = text(args, "reason")?;
    ctx.on::<ElectionRules>(|me, ctx| {
        let style = me.style(ctx)?;
        let style = me.write("style.json", &style)?;
        let broken = me.directory()?.join("broken.json");
        std::fs::write(&broken, "{ this is not json").map_err(|e| assertion(e.to_string()))?;
        me.malformed = Some(broken.to_string_lossy().into_owned());
        match me.run(
            ctx,
            &[
                "interpret".into(),
                style,
                broken.to_string_lossy().into_owned(),
            ],
        ) {
            Err(error) => {
                if !error.message.contains(&reason) {
                    return Err(assertion(format!(
                        "Failure {} does not mention {}",
                        error.message,
                        repr_str(&reason)
                    )));
                }
                ctx.info(format!(
                    "The runner failure was reported as: {}",
                    error.message
                ));
                Ok(Value::None)
            }
            Ok(_) => Err(assertion("The runner accepted a malformed selection")),
        }
    })
}

fn council_contest(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    ctx.on::<ElectionRules>(|me, _ctx| {
        scratch::remove(me.directory.take().as_deref());
        let root = scratch::run_root().map_err(|e| assertion(format!("{e:#}")))?;
        let directory = tempfile::Builder::new()
            .prefix("battery-rules-")
            .tempdir_in(&root)
            .map_err(|e| {
                assertion(format!(
                    "creating a directory under {}: {e}",
                    root.display()
                ))
            })?
            .keep();
        me.directory = Some(directory);
        me.document = Some(
            fixtures::council_event("http://voting-portal.invalid", &py::uuid_hex(12))
                .map_err(|e| assertion(format!("{e:#}")))?,
        );
        me.published = None;
        me.result = None;
        Ok(Value::None)
    })
}

fn set_contest(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (path, value) = (text(args, "path")?, args.get("value")?.clone());
    ctx.on::<ElectionRules>(|me, _| put(me.contest()?, &path, &value).map(|()| Value::None))
}

fn set_election(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (path, value) = (text(args, "path")?, args.get("value")?.clone());
    ctx.on::<ElectionRules>(|me, _| put(me.election()?, &path, &value).map(|()| Value::None))
}

fn set_event(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (path, value) = (text(args, "path")?, args.get("value")?.clone());
    ctx.on::<ElectionRules>(|me, _| {
        let event = me
            .document()?
            .get_mut("election_event")
            .ok_or_else(|| py::key_error("election_event"))?;
        put(event, &path, &value).map(|()| Value::None)
    })
}

fn set_candidate(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (name, path, value) = (
        text(args, "name")?,
        text(args, "path")?,
        args.get("value")?.clone(),
    );
    ctx.on::<ElectionRules>(|me, _| put(me.candidate(&name)?, &path, &value).map(|()| Value::None))
}

fn store_slates(me: &mut ElectionRules, value: Json) -> Result<(), Failure> {
    let election = me.election()?;
    let mut annotations = match election.get("annotations") {
        Some(Json::Object(map)) if !map.is_empty() => Json::Object(map.clone()),
        _ => json!({}),
    };
    annotations["sequent.slates"] = value;
    election["annotations"] = annotations;
    Ok(())
}

fn set_slates(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let value = py::from_value(args.get("text")?);
    ctx.on::<ElectionRules>(|me, _| store_slates(me, value).map(|()| Value::None))
}

/// Writes `sequent.slates`; `{Alice}` stands for Alice's candidate id and `{contest}` for the contest id.
fn set_slates_by_name(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let mut text = text(args, "text")?;
    ctx.on::<ElectionRules>(|me, _| {
        let contest_id = py::str(me.contest()?.get("id").unwrap_or(&Json::Null));
        let mut replacements = vec![("{contest}".to_string(), contest_id)];
        for candidate in me
            .document()?
            .get("candidates")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            let name = fixtures::display_name(candidate)
                .map_or_else(|| "None".to_string(), str::to_string);
            replacements.push((
                format!("{{{name}}}"),
                py::str(candidate.get("id").unwrap_or(&Json::Null)),
            ));
        }
        for (placeholder, identifier) in replacements {
            text = text.replace(&placeholder, &identifier);
        }
        store_slates(me, Json::String(text)).map(|()| Value::None)
    })
}

fn add_marker(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (kind, name) = (text(args, "kind")?, text(args, "name")?);
    let flag = match kind.as_str() {
        "an explicit invalid" => "is_explicit_invalid",
        "an explicit blank" => "is_explicit_blank",
        "a write-in" => "is_write_in",
        _ => {
            return Err(py::value_error(format!(
                "Unknown option kind {}",
                repr_str(&kind)
            )))
        }
    };
    ctx.on::<ElectionRules>(|me, _| {
        let candidates = py::list_mut(py::at_mut(me.document()?, "candidates")?)?;
        let mut candidate = candidates
            .first()
            .cloned()
            .ok_or_else(|| Failure::fail("IndexError: list index out of range"))?;
        py::set(&mut candidate, "id", json!(py::uuid4()))?;
        fixtures::set_name_checked(&mut candidate, &name)?;
        py::set(
            py::at_mut(&mut candidate, "presentation")?,
            flag,
            json!(true),
        )?;
        candidates.push(candidate);
        Ok(Value::None)
    })
}

fn publish(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    ctx.on::<ElectionRules>(|me, ctx| me.publish(ctx).map(|()| Value::None))
}

fn publication_succeeds(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    ctx.on::<ElectionRules>(|me, ctx| me.style(ctx).map(|_| Value::None))
}

fn publication_refused(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let reason = text(args, "reason")?;
    ctx.on::<ElectionRules>(|me, ctx| {
        let refused = me.published(ctx)?.get("refused").cloned();
        let Some(refused) = refused.filter(|r| !r.is_null()) else {
            return Err(assertion("Publication succeeded; a refusal was expected"));
        };
        if !py::str(&refused).contains(&reason) {
            return Err(assertion(format!(
                "Refusal {} does not mention {}",
                repr(&refused),
                repr_str(&reason)
            )));
        }
        Ok(Value::None)
    })
}

fn published_value(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (part, path, value) = (
        text(args, "part")?,
        text(args, "path")?,
        args.get("value")?.clone(),
    );
    ctx.on::<ElectionRules>(|me, ctx| {
        let style = me.style(ctx)?;
        let contest = || {
            style
                .get("contests")
                .and_then(|c| c.get(0))
                .cloned()
                .ok_or_else(|| py::key_error("contests"))
        };
        let record = if let Some(name) = part.strip_prefix("candidate ") {
            let candidates: Vec<Json> = contest()?
                .get("candidates")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .filter(|c| c.get("name") == Some(&json!(name)))
                .cloned()
                .collect();
            py::single(candidates)?
        } else {
            match part.as_str() {
                "contest" => contest()?,
                "election" => style.clone(),
                "election presentation" => py::at(&style, "election_presentation")?.clone(),
                "contest presentation" => py::at(&contest()?, "presentation")?.clone(),
                other => return Err(py::key_error(other)),
            }
        };
        let actual = get(&record, &path);
        let expected = expected_value(&value);
        if !py::eq(&actual, &expected) {
            return Err(assertion(format!(
                "Published {part} {path}: expected {}, got {}",
                repr(&expected),
                repr(&actual)
            )));
        }
        Ok(Value::None)
    })
}

fn interpret(ctx: &mut Ctx<'_>, marks: Marks) -> KwResult {
    ctx.on::<ElectionRules>(|me, ctx| me.interpret(ctx, &marks).map(|()| Value::None))
}

fn mark(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let candidates = names(&text(args, "candidates")?);
    interpret(ctx, Marks::of(candidates.into_iter().map(|name| (name, 0))))
}

fn rank(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let candidates = names(&text(args, "candidates")?);
    interpret(
        ctx,
        Marks::of(
            candidates
                .into_iter()
                .enumerate()
                .map(|(rank, name)| (name, rank as i64)),
        ),
    )
}

fn positions(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let marks: Result<Vec<(String, i64)>, Failure> = args
        .kwargs
        .iter()
        .map(|(name, value)| Ok((name.clone(), py::int(value)? - 1)))
        .collect();
    interpret(ctx, Marks::of(marks?))
}

fn mark_invalid(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = text(args, "name")?;
    interpret(
        ctx,
        Marks {
            explicit_invalid: true,
            ..Marks::of([(name, 0)])
        },
    )
}

fn decline(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    interpret(
        ctx,
        Marks {
            declined: true,
            ..Marks::default()
        },
    )
}

fn blank_ballot(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    interpret(
        ctx,
        Marks {
            blank: true,
            ..Marks::default()
        },
    )
}

fn write_in(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (written, line) = (text(args, "text")?, text(args, "line")?);
    let mut marks = Marks::of([(line.clone(), 0)]);
    marks.write_ins.insert(line, written);
    interpret(ctx, marks)
}

fn acclaimed(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    ctx.on::<ElectionRules>(|me, _| {
        let result = me.result()?;
        let contests = result
            .get("contests")
            .and_then(Json::as_array)
            .cloned()
            .unwrap_or_default();
        let contest = py::single(contests)?;
        if contest.get("acclaimed") != Some(&json!(true)) {
            return Err(assertion(format!(
                "The contest was encoded: {}",
                repr(&contest)
            )));
        }
        let encryption = py::at(result, "encryption")?;
        if !py::at(encryption, "accepted").is_ok_and(truthy) {
            return Err(assertion(format!(
                "Encryption refused: {}",
                repr(encryption)
            )));
        }
        Ok(Value::None)
    })
}

/// `stop` is the Next button rule, `warn` the warning dialog rule of the voting screen.
fn next_outcome(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let outcome = text(args, "outcome")?;
    let (blocks, warns) = match outcome.as_str() {
        "stop" => (Some(true), None),
        "not stop" => (Some(false), None),
        "warn" => (None, Some(true)),
        "not warn" => (None, Some(false)),
        other => return Err(py::key_error(other)),
    };
    ctx.on::<ElectionRules>(|me, _| {
        let result = me.result()?;
        if let Some(blocks) = blocks {
            let actual = py::at(result, "blocks_next")?;
            if !py::eq(actual, &json!(blocks)) {
                return Err(assertion(format!(
                    "Expected the rules to {outcome} the voter; the next button rule returned {}",
                    repr(actual)
                )));
            }
        }
        if let Some(warns) = warns {
            let actual = py::at(result, "warns_at_next")?;
            if !py::eq(actual, &json!(warns)) {
                return Err(assertion(format!(
                    "Expected the rules to {outcome} the voter; the warning dialog rule returned {}",
                    repr(actual)
                )));
            }
        }
        Ok(Value::None)
    })
}

fn contest_state(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let state = text(args, "state")?;
    ctx.on::<ElectionRules>(|me, _| {
        let contest = me.contest_result()?;
        let actual = if truthy(py::at(&contest, "invalid")?) {
            "invalid"
        } else if truthy(py::at(&contest, "blank")?) {
            "blank"
        } else {
            "valid"
        };
        if actual != state {
            return Err(assertion(format!(
                "Expected the contest to count as {state}, it counts as {actual}: {}",
                repr(&contest)
            )));
        }
        Ok(Value::None)
    })
}

fn errors(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let messages = text(args, "messages")?;
    ctx.on::<ElectionRules>(|me, _| me.messages("errors", &messages).map(|()| Value::None))
}

fn alerts(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let messages = text(args, "messages")?;
    ctx.on::<ElectionRules>(|me, _| me.messages("alerts", &messages).map(|()| Value::None))
}

fn decoded_marks(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    ctx.on::<ElectionRules>(|me, ctx| {
        let ids = me.candidate_names_by_id(ctx)?;
        let mut actual = Vec::new();
        for choice in me
            .contest_result()?
            .get("choices")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            let selected = choice.get("selected").and_then(Json::as_i64).unwrap_or(-1);
            if selected >= 0 {
                let id = choice.get("id").cloned().unwrap_or(Json::Null);
                let name = ids
                    .iter()
                    .find(|(known, _)| *known == id)
                    .map(|(_, name)| name.clone());
                let name = name.ok_or_else(|| py::key_error(&py::str(&id)))?;
                dict_insert(&mut actual, name, selected + 1);
            }
        }
        // expected = {name: int(value) for name, value in expected.items()}, after `actual`.
        let mut expected = Vec::new();
        for (name, value) in &args.kwargs {
            dict_insert(&mut expected, name.clone(), py::int(value)?);
        }
        if !dict_eq(&actual, &expected) {
            return Err(assertion(format!(
                "Decoded marks: expected {}, got {}",
                dict_repr(&expected),
                dict_repr(&actual)
            )));
        }
        Ok(Value::None)
    })
}

fn decoded_write_in(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (line, written) = (text(args, "line")?, text(args, "text")?);
    ctx.on::<ElectionRules>(|me, ctx| {
        let ids = me.candidate_names_by_id(ctx)?;
        let candidate = py::single(ids.into_iter().filter(|(_, name)| *name == line).collect())?;
        let choices: Vec<Json> = me
            .contest_result()?
            .get("choices")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter(|c| c.get("id") == Some(&candidate.0))
            .cloned()
            .collect();
        let choice = py::single(choices)?;
        let expected = if written == "nothing" {
            Json::Null
        } else {
            json!(written)
        };
        let actual = choice.get("write_in_text").cloned().unwrap_or(Json::Null);
        if actual != expected {
            return Err(assertion(format!(
                "Decoded write-in: expected {}, got {}",
                repr(&expected),
                repr(&actual)
            )));
        }
        Ok(Value::None)
    })
}

fn not_encodable(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let reason = text(args, "reason")?;
    ctx.on::<ElectionRules>(|me, _| {
        let contest = me.contest_result()?;
        if contest.get("encoded").is_none_or(truthy) {
            return Err(assertion(format!(
                "The selection was encoded: {}",
                repr(&contest)
            )));
        }
        let error = py::at(&contest, "encoding_error")?;
        if !py::str(error).contains(&reason) {
            return Err(assertion(format!(
                "Encoding error {} does not mention {}",
                repr(error),
                repr_str(&reason)
            )));
        }
        Ok(Value::None)
    })
}

fn encryption_refused(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let reason = text(args, "reason")?;
    ctx.on::<ElectionRules>(|me, _| {
        let encryption = py::at(me.result()?, "encryption")?;
        if truthy(py::at(encryption, "accepted")?) {
            return Err(assertion(
                "The ballot was encrypted; a refusal was expected",
            ));
        }
        let error = py::at(encryption, "error")?;
        if !py::str(error).contains(&reason) {
            return Err(assertion(format!(
                "Refusal {} does not mention {}",
                repr(error),
                repr_str(&reason)
            )));
        }
        Ok(Value::None)
    })
}

fn encryption(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let outcome = text(args, "outcome")?;
    ctx.on::<ElectionRules>(|me, _| {
        let encryption = py::at(me.result()?, "encryption")?;
        let accepted = truthy(py::at(encryption, "accepted")?);
        if outcome == "be encrypted" && !accepted {
            return Err(assertion(format!(
                "Encryption refused: {}",
                repr(encryption)
            )));
        }
        if outcome == "not be encrypted" && accepted {
            return Err(assertion(
                "The ballot was encrypted; a refusal was expected",
            ));
        }
        if outcome != "be encrypted" && outcome != "not be encrypted" {
            return Err(py::value_error(&outcome));
        }
        Ok(Value::None)
    })
}

fn choose_slate(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (slate, candidates) = (text(args, "slate")?, names(&text(args, "candidates")?));
    ctx.on::<ElectionRules>(|me, ctx| {
        let (style, selection) =
            me.selection(ctx, &Marks::of(candidates.into_iter().map(|n| (n, 0))))?;
        let style = me.write("style.json", &style)?;
        let selection = me.write("selection.json", &selection)?;
        let result = me.run(ctx, &["apply-slate".into(), style, slate, selection])?;
        ctx.info(format!("Slate choice: {}", py::dumps(&result)));
        me.slate_result = Some(result);
        Ok(Value::None)
    })
}

fn slate_selection(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let mut expected = names(&text(args, "candidates")?);
    expected.sort();
    ctx.on::<ElectionRules>(|me, ctx| {
        me.no_slate_problems("slate was")?;
        let ids = me.candidate_names_by_id(ctx)?;
        let selection = me
            .slate_result()?
            .get("selection")
            .and_then(Json::as_array)
            .cloned()
            .unwrap_or_default();
        let contest = py::single(selection)?;
        let mut actual = Vec::new();
        for choice in contest
            .get("choices")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            if choice.get("selected").and_then(Json::as_i64).unwrap_or(-1) >= 0 {
                let id = choice.get("id").cloned().unwrap_or(Json::Null);
                let name = ids
                    .iter()
                    .find(|(known, _)| *known == id)
                    .map(|(_, n)| n.clone());
                actual.push(name.ok_or_else(|| py::key_error(&py::str(&id)))?);
            }
        }
        actual.sort();
        if actual != expected {
            return Err(assertion(format!(
                "Selection after the slate: {}",
                py::repr_list(&actual)
            )));
        }
        Ok(Value::None)
    })
}

fn slate_removes(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let outcome = text(args, "outcome")?;
    let expected = match outcome.as_str() {
        "remove" => true,
        "keep" => false,
        other => return Err(py::key_error(other)),
    };
    ctx.on::<ElectionRules>(|me, _| {
        let result = me.slate_result()?;
        if !result
            .get("removes_choices")
            .is_some_and(|actual| py::eq(actual, &json!(expected)))
        {
            return Err(assertion(format!("Slate change report: {}", repr(result))));
        }
        Ok(Value::None)
    })
}

fn published_slate(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (slate, field, value) = (
        text(args, "slate")?,
        text(args, "field")?,
        args.get("value")?.clone(),
    );
    ctx.on::<ElectionRules>(|me, _| {
        let result = me.no_slate_problems("slates were")?;
        let slates = result
            .get("config")
            .and_then(|c| c.get("slates"))
            .and_then(Json::as_array)
            .cloned()
            .unwrap_or_default();
        let found = py::single(
            slates
                .into_iter()
                .filter(|s| s.get("id") == Some(&json!(slate)))
                .collect(),
        )?;
        let actual = found.get(&field).cloned().unwrap_or_else(|| json!(ABSENT));
        if !py::eq(&actual, &py::literal_value(&value)) {
            return Err(assertion(format!(
                "Slate {slate} {field}: expected {}, got {}",
                repr(&py::from_value(&value)),
                repr(&actual)
            )));
        }
        Ok(Value::None)
    })
}

fn published_slates(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = names(&text(args, "ids")?);
    ctx.on::<ElectionRules>(|me, _| {
        let result = me.no_slate_problems("slates were")?;
        let actual: Vec<String> = result
            .get("config")
            .and_then(|c| c.get("slates"))
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .map(|s| s.get("id").map(py::str).unwrap_or_default())
            .collect();
        if actual != expected {
            return Err(assertion(format!(
                "Published slates: {}",
                py::repr_list(&actual)
            )));
        }
        Ok(Value::None)
    })
}

fn mobile_lists(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let state = args.get("state")?.clone();
    ctx.on::<ElectionRules>(|me, _| {
        let result = me.slate_result()?;
        let actual = result
            .get("config")
            .and_then(|c| c.get("mobile_candidate_lists"))
            .cloned()
            .unwrap_or(Json::Null);
        if !py::eq(&actual, &py::from_value(&state)) {
            return Err(assertion(format!(
                "Slate configuration read: {}",
                repr(result)
            )));
        }
        Ok(Value::None)
    })
}

fn malformed_selection_result(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    ctx.on::<ElectionRules>(|me, ctx| {
        let out = me.directory()?.join("result.json");
        let document: Json = std::fs::read_to_string(&out)
            .map_err(|error| error.to_string())
            .and_then(|text| serde_json::from_str(&text).map_err(|error| error.to_string()))
            .map_err(|error| assertion(format!("The runner left no readable result: {error}")))?;
        if document.get("ok") != Some(&Json::Bool(false)) {
            return Err(assertion(format!(
                "The runner's result is not a failure: {}",
                py::str(&document)
                    .chars()
                    .take(STDERR_TAIL)
                    .collect::<String>()
            )));
        }
        let malformed = me.malformed.clone().ok_or_else(|| {
            Failure::fail("AttributeError: 'ElectionRules' object has no attribute 'malformed'")
        })?;
        let expected = format!("parsing {malformed}");
        let error = document
            .get("error")
            .map(py::str)
            .unwrap_or_else(|| "None".into());
        if !error.contains(&expected) {
            return Err(assertion(format!(
                "The runner's error {} does not mention {}",
                repr_str(&error.chars().take(STDERR_TAIL).collect::<String>()),
                repr_str(&expected)
            )));
        }
        ctx.info(format!("The runner's result reports: {error}"));
        Ok(Value::None)
    })
}

/// The library definition.
pub fn library() -> LibraryDef {
    LibraryDef {
        name: "ElectionRules".into(),
        scope: Scope::Test,
        create: || Box::new(ElectionRules::default()),
        keywords: vec![
            KeywordDef::native(
                "checking a selection file that is not JSON should fail because ${reason}",
                &[],
                malformed_selection,
            ),
            KeywordDef::native(
                "the runner's result file should say it could not parse the selection file",
                &[],
                malformed_selection_result,
            ),
            KeywordDef::native(
                "a council contest with the candidates Alice, Bob and Carol",
                &[],
                council_contest,
            ),
            KeywordDef::native("the contest setting ${path} is ${value}", &[], set_contest),
            KeywordDef::native(
                "the election setting ${path} is ${value}",
                &[],
                set_election,
            ),
            KeywordDef::native("the event setting ${path} is ${value}", &[], set_event),
            KeywordDef::native(
                "candidate ${name} setting ${path} is ${value}",
                &[],
                set_candidate,
            ),
            KeywordDef::native("the election slates annotation is", &["text"], set_slates),
            KeywordDef::native("the slate configuration is", &["text"], set_slates_by_name),
            KeywordDef::native(
                "the contest also offers ${kind} option ${name}",
                &[],
                add_marker,
            ),
            KeywordDef::native("the ballot style is built", &[], publish),
            KeywordDef::native(
                "building the ballot style should succeed",
                &[],
                publication_succeeds,
            ),
            KeywordDef::native(
                "building the ballot style should be refused because ${reason}",
                &[],
                publication_refused,
            ),
            KeywordDef::native(
                "the ballot style ${part} setting ${path} should be ${value}",
                &[],
                published_value,
            ),
            KeywordDef::native("the voter marks ${candidates}", &[], mark),
            KeywordDef::native("the voter ranks ${candidates}", &[], rank),
            KeywordDef::native(
                "the voter gives these positions",
                &["**positions"],
                positions,
            ),
            KeywordDef::native("the voter gives these points", &["**points"], positions),
            KeywordDef::native(
                "the voter marks only the explicit invalid option ${name}",
                &[],
                mark_invalid,
            ),
            KeywordDef::native("the voter declines to vote", &[], decline),
            KeywordDef::native(
                "the voter casts an entirely blank ballot",
                &[],
                blank_ballot,
            ),
            KeywordDef::native("the voter writes in ${text} on ${line}", &[], write_in),
            KeywordDef::native(
                "the contest should be left out of the encrypted ballot as acclaimed",
                &[],
                acclaimed,
            ),
            KeywordDef::native(
                "the ballot rules should ${outcome} the voter before continuing",
                &[],
                next_outcome,
            ),
            KeywordDef::native("the contest should count as ${state}", &[], contest_state),
            KeywordDef::native("the contest errors should be ${messages}", &[], errors),
            KeywordDef::native("the contest alerts should be ${messages}", &[], alerts),
            KeywordDef::native(
                "the decoded marks should be",
                &["**expected"],
                decoded_marks,
            ),
            KeywordDef::native(
                "the decoded write-in on ${line} should be ${text}",
                &[],
                decoded_write_in,
            ),
            KeywordDef::native(
                "the selection should not be encodable because ${reason}",
                &[],
                not_encodable,
            ),
            KeywordDef::native(
                "encryption should be refused because ${reason}",
                &[],
                encryption_refused,
            ),
            KeywordDef::native("the ballot should ${outcome}", &[], encryption),
            KeywordDef::native(
                "the voter chooses slate ${slate} after marking ${candidates}",
                &[],
                choose_slate,
            ),
            KeywordDef::native(
                "the selection should become ${candidates}",
                &[],
                slate_selection,
            ),
            KeywordDef::native(
                "choosing the slate should ${outcome} a mark the voter made",
                &[],
                slate_removes,
            ),
            KeywordDef::native(
                "the ballot style slate ${slate} should have ${field} ${value}",
                &[],
                published_slate,
            ),
            KeywordDef::native(
                "the ballot style slates should be ${ids}",
                &[],
                published_slates,
            ),
            KeywordDef::native(
                "the phone candidate lists should start ${state}",
                &[],
                mobile_lists,
            ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::Status;
    use crate::test_support::{in_child, is_child, run_suite, Outcome, Probe};
    use std::cell::RefCell;
    use std::rc::Rc;

    // Ported from WorkingDirectoryTests in election/test_election_rules.py: each
    // case runs in a child process whose run root (STEP_E2E_TMP_ROOT) is a fresh directory.

    /// The run root in the child; `None` in the parent once the child passed.
    fn run_root(test: &str) -> Option<PathBuf> {
        if is_child() {
            return std::env::var_os(scratch::ROOT_VARIABLE).map(PathBuf::from);
        }
        let root = tempfile::tempdir().unwrap();
        in_child(
            module_path!(),
            test,
            &[(scratch::ROOT_VARIABLE, root.path().as_os_str())],
        );
        None
    }

    /// The cases with `ElectionRules` and the probes.
    fn run(cases: &str, probes: Vec<(&str, Probe)>) -> Vec<Outcome> {
        run_suite(
            &format!(
                "*** Settings ***\nLibrary    ElectionRules\nLibrary    Probes\n\n\
                 *** Test Cases ***\n{cases}"
            ),
            probes,
        )
    }

    const CONTEST: &str = "    A council contest with the candidates Alice, Bob and Carol\n";

    /// A probe that keeps the case's working directory in `seen`.
    fn remember(seen: &Rc<RefCell<Vec<Option<PathBuf>>>>) -> Probe {
        let seen = seen.clone();
        Box::new(move |ctx| {
            let directory = ctx
                .with_library::<ElectionRules, _>("ElectionRules", |me, _| me.directory.clone())?;
            seen.borrow_mut().push(directory);
            Ok(())
        })
    }

    fn entries(root: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(root)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect()
    }

    /// From `test_the_directory_is_made_under_the_run_root`.
    #[test]
    fn the_directory_is_made_under_the_run_root() {
        let Some(root) = run_root("the_directory_is_made_under_the_run_root") else {
            return;
        };
        let seen = Rc::new(RefCell::new(Vec::new()));
        let outcomes = run(
            &format!("Case\n{CONTEST}    Probe remember\n"),
            vec![("remember", remember(&seen))],
        );
        assert_eq!(outcomes[0].status, Status::Pass, "{}", outcomes[0].message);
        let directory = seen.borrow()[0].clone().unwrap();
        assert_eq!(directory.parent(), Some(root.as_path()));
        assert!(directory
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("battery-rules-"));
    }

    /// From `test_a_passing_case_removes_its_directory`.
    #[test]
    fn a_passing_case_removes_its_directory() {
        if run_root("a_passing_case_removes_its_directory").is_none() {
            return;
        }
        let seen = Rc::new(RefCell::new(Vec::new()));
        let write = remember(&seen);
        let mut remember_and_write = write;
        let kept = seen.clone();
        let probe: Probe = Box::new(move |ctx| {
            remember_and_write(ctx)?;
            let directory = kept.borrow().last().cloned().flatten().unwrap();
            std::fs::write(directory.join("result.json"), "{}").unwrap();
            Ok(())
        });
        let ended = Rc::new(RefCell::new(None));
        let after = ended.clone();
        let end: Probe = Box::new(move |ctx| {
            // What the runner does when the case ends, as `_end_test` did.
            let left = ctx.with_library::<ElectionRules, _>("ElectionRules", |me, ctx| {
                me.end_test(ctx);
                me.directory.clone()
            })?;
            *after.borrow_mut() = Some(left);
            Ok(())
        });
        let outcomes = run(
            &format!("Ended by hand\n{CONTEST}    Probe write\n    Probe end\n\nEnded by the runner\n{CONTEST}    Probe write\n"),
            vec![("write", probe), ("end", end)],
        );
        assert!(
            outcomes.iter().all(|o| o.status == Status::Pass),
            "{outcomes:?}"
        );
        assert_eq!(*ended.borrow(), Some(None));
        let seen = seen.borrow();
        assert_eq!(seen.len(), 2);
        for directory in seen.iter() {
            assert!(!directory.as_ref().unwrap().exists());
        }
    }

    /// From `test_a_failing_case_removes_its_directory`.
    #[test]
    fn a_failing_case_removes_its_directory() {
        if run_root("a_failing_case_removes_its_directory").is_none() {
            return;
        }
        let seen = Rc::new(RefCell::new(Vec::new()));
        let outcomes = run(
            &format!("Case\n{CONTEST}    Probe remember\n    Fail    on purpose\n"),
            vec![("remember", remember(&seen))],
        );
        assert_eq!(outcomes[0].status, Status::Fail);
        assert!(!seen.borrow()[0].as_ref().unwrap().exists());
    }

    /// From `test_a_second_contest_in_one_case_replaces_the_first_directory`.
    #[test]
    fn a_second_contest_in_one_case_replaces_the_first_directory() {
        let Some(root) = run_root("a_second_contest_in_one_case_replaces_the_first_directory")
        else {
            return;
        };
        let seen = Rc::new(RefCell::new(Vec::new()));
        let listed = Rc::new(RefCell::new(Vec::new()));
        let (list, under) = (listed.clone(), root.clone());
        let list: Probe = Box::new(move |_| {
            list.borrow_mut().extend(entries(&under));
            Ok(())
        });
        let outcomes = run(
            &format!("Case\n{CONTEST}    Probe first\n{CONTEST}    Probe second\n    Probe list\n"),
            vec![
                ("first", remember(&seen)),
                ("second", remember(&seen)),
                ("list", list),
            ],
        );
        assert_eq!(outcomes[0].status, Status::Pass, "{}", outcomes[0].message);
        let seen = seen.borrow();
        let (first, second) = (seen[0].clone().unwrap(), seen[1].clone().unwrap());
        assert!(!first.exists());
        assert_eq!(*listed.borrow(), [second]);
        assert_eq!(entries(&root), Vec::<PathBuf>::new());
    }

    /// From `test_a_case_that_made_no_directory_ends_cleanly`.
    #[test]
    fn a_case_that_made_no_directory_ends_cleanly() {
        if run_root("a_case_that_made_no_directory_ends_cleanly").is_none() {
            return;
        }
        let ended = Rc::new(RefCell::new(None));
        let after = ended.clone();
        let end: Probe = Box::new(move |ctx| {
            let left = ctx.with_library::<ElectionRules, _>("ElectionRules", |me, ctx| {
                me.end_test(ctx);
                me.directory.clone()
            })?;
            *after.borrow_mut() = Some(left);
            Ok(())
        });
        let outcomes = run("Case\n    Probe end\n", vec![("end", end)]);
        assert_eq!(outcomes[0].status, Status::Pass, "{}", outcomes[0].message);
        assert_eq!(*ended.borrow(), Some(None));
    }

    #[test]
    fn names_read_like_the_test_data() {
        assert_eq!(names("Alice, Bob and Carol"), ["Alice", "Bob", "Carol"]);
        assert!(names("no candidate").is_empty());
        assert_eq!(names(" Alice "), ["Alice"]);
    }

    #[test]
    fn put_and_get_follow_dotted_paths() {
        let mut record = json!({"presentation": null});
        put(&mut record, "presentation.a.b", &Value::str("3")).expect("put");
        assert_eq!(get(&record, "presentation.a.b"), json!(3));
        put(&mut record, "presentation.a.b", &Value::str(ABSENT)).expect("put");
        assert_eq!(get(&record, "presentation.a.b"), json!(ABSENT));
        put(&mut record, "name", &Value::str("plain text")).expect("put");
        assert_eq!(record["name"], json!("plain text"));
    }
}
