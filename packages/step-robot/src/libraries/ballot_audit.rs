// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `BallotAudit`: ballot meaning keywords over the `battery_audit_ballot`
//! example, ported from `scripts/e2e/robot/battery/ballot/BallotAudit.py`.
//!
//! Every observation comes from the product's code run by the example: publication
//! (`create_ballot_style`), the voting screen rules, encryption, ciphertext
//! verification, trustee decryption and decoding. This library only builds
//! the synthetic voter selections, runs the example and compares its answers
//! with the literal expectations of the `.robot` files. It never logs the
//! private key, the randomness or the revealed plaintext of a ballot.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Map, Value as Json};

use super::ballot_backgrounds::{BACKGROUND, BACKGROUND_REFERENCE};
use super::fixtures;
use super::process::{self, NotFinished};
use super::product::is_ovcs;
use super::py::{self, assertion, repr, repr_str};
use super::settings::is_falsy;
use crate::exec::Ctx;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

const EXAMPLE: &str = "battery_audit_ballot";
const TIMEOUT: Duration = Duration::from_secs(120);
const NOT_REACHED: &str = "-";
const STOPPED: &str = "must change the ballot";
const NOT_SHOWN: &str = "not shown";
/// Not a setting: what the voting portal does with an empty ballot under the
/// row's settings (VotingScreen.tsx isBlankBallotsPolicyEnabled), stated per row.
const PORTAL_BLANK_MARK: &str = "portal marks an empty ballot wholly blank";

/// The five settings a row gives, and what each one sets.
const SETTINGS: [(&str, &str); 5] = [
    (
        "blank votes",
        "contest blank_vote_policy (Mayor and Council)",
    ),
    ("invalid votes", "Mayor invalid_vote_policy"),
    ("whole blank ballots", "election blank_ballots_policy"),
    ("decline", "election decline_to_vote_policy"),
    ("encryption", "event contest_encryption_policy"),
];

/// EOverVotePolicy values (sequent-core ballot.rs). Publication packs contests
/// in the expanded-capacity layout when any contest allows over-votes,
/// otherwise legacy (ballot_style.rs resolve_multi_contest_encoding_mode).
const OVER_VOTE_POLICIES: [&str; 5] = [
    "allowed",
    "allowed-with-msg",
    "allowed-with-msg-and-alert",
    "not-allowed-with-msg-and-alert",
    "not-allowed-with-msg-and-disable",
];

fn is_setting(key: &str) -> bool {
    SETTINGS.iter().any(|(name, _)| *name == key)
}

fn example_binary() -> Result<PathBuf, Failure> {
    [
        process::env_path("STEP_BALLOT_AUDIT_BIN"),
        process::in_bin_dir(EXAMPLE),
        Some(fixtures::repository_root().join(".cache/battery-target/debug/examples").join(EXAMPLE)),
    ]
    .into_iter()
    .flatten()
    .find(|path| path.is_file())
    .ok_or_else(|| {
        assertion(format!(
            "No {EXAMPLE} binary. Build it from packages/ with: cargo build --locked -p sequent-core --features \
             default_features --example {EXAMPLE}"
        ))
    })
}

/// Runs one command; returns its `result`. Fails on a non-zero exit.
fn run_example(ctx: &mut Ctx<'_>, command: &str, request: &Json) -> Result<Json, Failure> {
    let directory = tempfile::Builder::new()
        .prefix("ballot-audit-")
        .tempdir()
        .map_err(|e| assertion(format!("creating a temporary directory: {e}")))?;
    let request_path = directory.path().join("request.json");
    let out_path = directory.path().join("response.json");
    std::fs::write(&request_path, py::dumps(request))
        .map_err(|e| assertion(format!("writing the request: {e}")))?;
    let program = example_binary()?;
    let args = vec![
        command.to_string(),
        "--in".into(),
        request_path.to_string_lossy().into_owned(),
        "--out".into(),
        out_path.to_string_lossy().into_owned(),
    ];
    let finished = match process::run(ctx, &program, &args, TIMEOUT, None, &[]) {
        Ok(finished) => finished,
        Err(NotFinished::TimedOut(_)) => {
            ctx.check_timeout()?;
            return Err(Failure::fail(format!(
                "TimeoutExpired: {}",
                process::timeout_expired(
                    &process::command_line(&program, &args),
                    TIMEOUT.as_secs()
                )
            )));
        }
        Err(NotFinished::Spawn(error)) => {
            return Err(assertion(format!(
                "{EXAMPLE} {command} could not start: {error}"
            )))
        }
    };
    if finished.code != 0 {
        let detail = std::fs::read_to_string(&out_path).unwrap_or_default();
        return Err(assertion(format!(
            "{EXAMPLE} {command} exited {}: {} {}",
            finished.code,
            py::tail(&detail, 400),
            py::tail(&finished.stderr, 400)
        )));
    }
    let text = std::fs::read_to_string(&out_path)
        .map_err(|e| Failure::fail(format!("FileNotFoundError: {}: {e}", out_path.display())))?;
    let document: Json = py::json_loads(&text)?;
    if document.get("ok").is_none_or(is_falsy) {
        let error = document
            .get("error")
            .map_or_else(|| "None".to_string(), py::str);
        return Err(assertion(format!("{EXAMPLE} {command}: {error}")));
    }
    document
        .get("result")
        .cloned()
        .ok_or_else(|| py::key_error("result"))
}

/// The key a style published with `public_key` carries.
///
/// `create_ballot_style` (sequent-core ballot_style.rs) writes a real key with
/// `is_demo` false. On OVCS it also names the election's key ceremony and the
/// PublicKeyConfig (ballot.rs) also serialises `configuration_id`, which the tool
/// leaves unset (windmill fills it from the DKG board). The release 10.1
/// PublicKeyConfig has only `public_key` and `is_demo`.
/// The town hall ballot the audit rows publish.
fn fixture() -> PathBuf {
    fixtures::repository_root().join("scripts/e2e/robot/battery/ballot/fixtures/town-hall.json")
}

/// Sets the over-vote policy of every contest of the fixture rows.
fn apply_over_votes(rows: &mut Json, policy: &str) -> Result<(), Failure> {
    if !OVER_VOTE_POLICIES.contains(&policy) {
        return Err(assertion(format!(
            "Unknown over-vote policy {}",
            repr_str(policy)
        )));
    }
    for contest in py::list_mut(py::at_mut(rows, "contests")?)? {
        presentation_set(contest, "over_vote_policy", json!(policy))?;
    }
    Ok(())
}

fn expected_ballot_key(rows: &Json, public_key: &Json) -> Result<Json, Failure> {
    if !is_ovcs()? {
        return Ok(json!({"public_key": public_key, "is_demo": false}));
    }
    Ok(json!({
        "public_key": public_key,
        "is_demo": false,
        "keys_ceremony_id": rows.get("election").and_then(|e| e.get("keys_ceremony_id")).cloned().unwrap_or(Json::Null),
        "configuration_id": null,
    }))
}

/// `item.name`, else `presentation.i18n.en.name`.
fn english_name(item: &Json) -> Json {
    if let Some(name) = item.get("name").filter(|name| !is_falsy(name)) {
        return name.clone();
    }
    item.get("presentation")
        .filter(|p| !is_falsy(p))
        .and_then(|p| p.get("i18n"))
        .filter(|i| !is_falsy(i))
        .and_then(|i| i.get("en"))
        .filter(|e| !is_falsy(e))
        .and_then(|e| e.get("name"))
        .cloned()
        .unwrap_or(Json::Null)
}

fn named(item: &Json, name: &str) -> bool {
    english_name(item) == json!(name)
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

fn contests(value: &Json) -> Vec<Json> {
    value
        .get("contests")
        .and_then(Json::as_array)
        .cloned()
        .unwrap_or_default()
}

fn row_contest<'a>(rows: &'a mut Json, name: &str) -> Result<&'a mut Json, Failure> {
    let list = py::list_mut(py::at_mut(rows, "contests")?)?;
    let indexes: Vec<usize> = list
        .iter()
        .enumerate()
        .filter(|(_, c)| named(c, name))
        .map(|(i, _)| i)
        .collect();
    let index = py::single(indexes)?;
    Ok(&mut list[index])
}

fn sorted_texts(values: impl Iterator<Item = Json>) -> Vec<Json> {
    let mut seen: Vec<Json> = Vec::new();
    for value in values {
        if !seen.contains(&value) {
            seen.push(value);
        }
    }
    seen.sort_by_key(py::str);
    seen
}

/// A tuple's `repr`.
fn tuple(values: &[Json]) -> String {
    format!(
        "({})",
        values.iter().map(repr).collect::<Vec<_>>().join(", ")
    )
}

fn reference_background() -> Map<String, Json> {
    BACKGROUND_REFERENCE
        .iter()
        .map(|(name, value)| ((*name).to_string(), json!(value)))
        .collect()
}

#[derive(Default)]
struct BallotAudit {
    rows: Option<Json>,
    style: Option<Json>,
    private_key: Option<Json>,
    selection: Option<Json>,
    screen: Option<String>,
    encrypted: Option<Json>,
    voter: Option<String>,
}

impl Library for BallotAudit {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl BallotAudit {
    fn style(&self) -> Result<&Json, Failure> {
        self.style
            .as_ref()
            .ok_or_else(|| assertion("No ballot style has been published yet"))
    }

    fn encrypted(&self) -> Result<&Json, Failure> {
        self.encrypted
            .as_ref()
            .ok_or_else(|| Failure::fail("TypeError: 'NoneType' object is not subscriptable"))
    }

    fn voter(&self) -> String {
        self.voter.clone().unwrap_or_else(|| "None".into())
    }

    /// Applies the five settings to the fixture rows and publishes them. An
    /// optional `over-votes` entry sets every contest's over-vote policy; the
    /// fixture's own is `allowed`.
    fn publish(&mut self, ctx: &mut Ctx<'_>, mut row: Map<String, Json>) -> Result<(), Failure> {
        let background = row.shift_remove("background");
        let over_votes = row.shift_remove("over-votes");
        let settings: Map<String, Json> = row
            .into_iter()
            .filter(|(key, _)| key != PORTAL_BLANK_MARK)
            .collect();
        let mut given: Vec<&String> = settings.keys().collect();
        given.sort();
        let mut known: Vec<&str> = SETTINGS.iter().map(|(name, _)| *name).collect();
        known.sort_unstable();
        equal(&json!(given), &json!(known), "Ballot settings given")?;
        let fixture = fixture();
        let text = std::fs::read_to_string(&fixture)
            .map_err(|e| assertion(format!("reading {}: {e}", fixture.display())))?;
        let mut rows: Json = py::json_loads(&text)?;
        if let Some(background) = background.as_ref().filter(|b| !is_falsy(b)) {
            apply_background(&mut rows, background)?;
        }
        if let Some(policy) = over_votes.as_ref().filter(|o| !is_falsy(o)) {
            apply_over_votes(&mut rows, &py::str(policy))?;
        }
        let setting = |key: &str| settings.get(key).cloned().ok_or_else(|| py::key_error(key));
        for contest in py::list_mut(py::at_mut(&mut rows, "contests")?)? {
            presentation_set(contest, "blank_vote_policy", setting("blank votes")?)?;
        }
        presentation_set(
            row_contest(&mut rows, "Mayor")?,
            "invalid_vote_policy",
            setting("invalid votes")?,
        )?;
        let election = py::at_mut(py::at_mut(&mut rows, "election")?, "presentation")?;
        py::set(
            election,
            "blank_ballots_policy",
            setting("whole blank ballots")?,
        )?;
        py::set(election, "decline_to_vote_policy", setting("decline")?)?;
        presentation_set(
            py::at_mut(&mut rows, "election_event")?,
            "contest_encryption_policy",
            setting("encryption")?,
        )?;
        let keys = run_example(ctx, "keygen", &json!({}))?;
        self.private_key = Some(py::at(&keys, "private_key")?.clone());
        let public_key = py::at(&keys, "public_key")?.clone();
        let mut request = rows.clone();
        request["public_key"] = public_key.clone();
        let published = run_example(ctx, "publish", &request)?;
        let refusal = py::at(&published, "refusal")?;
        if !is_falsy(refusal) {
            return Err(assertion(format!(
                "Publication was refused: {}",
                py::str(refusal)
            )));
        }
        self.style = Some(py::at(&published, "ballot_style")?.clone());
        self.rows = Some(rows);
        self.check_published(ctx, &settings, &public_key)?;
        if let Some(policy) = over_votes.filter(|o| !is_falsy(o)) {
            let policies = sorted_texts(contests(self.style()?).iter().map(|c| {
                c.get("presentation")
                    .and_then(|p| p.get("over_vote_policy"))
                    .cloned()
                    .unwrap_or(Json::Null)
            }));
            equal(
                &Json::Array(policies),
                &json!([policy]),
                "Over-vote policy read back from the published ballot style",
            )?;
        }
        Ok(())
    }

    fn check_published(
        &self,
        ctx: &mut Ctx<'_>,
        settings: &Map<String, Json>,
        public_key: &Json,
    ) -> Result<(), Failure> {
        let style = self.style()?;
        let blank = sorted_texts(
            contests(style)
                .iter()
                .map(|c| py::at(py::at(c, "presentation")?, "blank_vote_policy").cloned())
                .collect::<Result<Vec<_>, _>>()?
                .into_iter(),
        );
        let mayor = self.contest("Mayor")?;
        let election = py::at(style, "election_presentation")?;
        let effective: Map<String, Json> = [
            ("blank votes", Json::Array(blank)),
            (
                "invalid votes",
                py::at(py::at(&mayor, "presentation")?, "invalid_vote_policy")?.clone(),
            ),
            (
                "whole blank ballots",
                py::at(election, "blank_ballots_policy")?.clone(),
            ),
            (
                "decline",
                py::at(election, "decline_to_vote_policy")?.clone(),
            ),
            (
                "encryption",
                py::at(
                    py::at(style, "election_event_presentation")?,
                    "contest_encryption_policy",
                )?
                .clone(),
            ),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect();
        let mut expected = settings.clone();
        expected.insert(
            "blank votes".into(),
            json!([settings.get("blank votes").cloned().unwrap_or(Json::Null)]),
        );
        equal(
            &Json::Object(effective.clone()),
            &Json::Object(expected),
            "Settings read back from the published ballot style",
        )?;
        let rows = self.rows.as_ref().expect("set before the check");
        equal(
            py::at(style, "public_key")?,
            &expected_ballot_key(rows, public_key)?,
            "Ballot key",
        )?;
        let shown: Vec<String> = SETTINGS
            .iter()
            .map(|(key, description)| format!("{description} = {}", py::str(&effective[*key])))
            .collect();
        let mode = style
            .get("multi_contest_encoding_mode")
            .map_or_else(|| "None".to_string(), py::str);
        ctx.info(format!(
            "Published ballot style: {}; packed layout mode = {mode}.",
            shown.join("; ")
        ));
        Ok(())
    }

    fn contest(&self, name: &str) -> Result<Json, Failure> {
        py::single(
            contests(self.style()?)
                .into_iter()
                .filter(|c| named(c, name))
                .collect(),
        )
    }

    fn contest_by_id(&self, id: &Json) -> Result<Json, Failure> {
        py::single(
            contests(self.style()?)
                .into_iter()
                .filter(|c| c.get("id") == Some(id))
                .collect(),
        )
    }

    fn published_background(&self, style: Option<&Json>) -> Result<Map<String, Json>, Failure> {
        let style = match style {
            Some(style) => style,
            None => self.style()?,
        };
        let mut by_name: Vec<(Json, Json)> = Vec::new();
        for contest in contests(style) {
            let name = english_name(&contest);
            by_name.retain(|(known, _)| *known != name);
            by_name.push((name, contest));
        }
        let mayor = by_name
            .iter()
            .find(|(name, _)| *name == json!("Mayor"))
            .map(|(_, c)| c)
            .ok_or_else(|| py::key_error("Mayor"))?;
        let candidates = mayor
            .get("candidates")
            .and_then(Json::as_array)
            .cloned()
            .unwrap_or_default();
        let mut orders: Vec<String> = by_name
            .iter()
            .map(|(_, contest)| {
                contest
                    .get("presentation")
                    .and_then(|p| p.get("candidates_order"))
                    .map_or_else(|| "None".to_string(), py::str)
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        orders.sort();
        let position = |name: &str| -> Result<Json, Failure> {
            let candidate = candidates
                .iter()
                .rev()
                .find(|c| named(c, name))
                .ok_or_else(|| py::key_error(name))?;
            Ok(candidate
                .get("presentation")
                .and_then(|p| p.get("sort_order"))
                .cloned()
                .unwrap_or(Json::Null))
        };
        let positions = [position("A")?, position("B")?];
        let listing = match (positions[0].as_i64(), positions[1].as_i64()) {
            (Some(1), Some(2)) => "A first".to_string(),
            (Some(2), Some(1)) => "B first".to_string(),
            _ => tuple(&positions),
        };
        let election = py::at(style, "election_presentation")?;
        let confirm = match election.get("cast_vote_confirm") {
            Some(Json::Bool(true)) => "on",
            Some(Json::Bool(false)) => "off",
            Some(Json::Number(n)) if n.as_f64() == Some(1.0) => "on",
            Some(Json::Number(n)) if n.as_f64() == Some(0.0) => "off",
            _ => "unset",
        };
        let audit = election
            .get("audit_button_cfg")
            .map_or_else(|| "None".to_string(), py::str);
        Ok([
            (
                "candidate order",
                if orders.len() == 1 {
                    orders[0].clone()
                } else {
                    orders.join("/")
                },
            ),
            ("Mayor listing", listing),
            ("audit button", audit),
            ("cast confirmation", confirm.to_string()),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_string(), Json::String(value)))
        .collect())
    }

    /// Builds the selection the voting portal holds for this intention.
    fn mark(
        &mut self,
        ctx: &mut Ctx<'_>,
        voter: &str,
        intention: &Map<String, Json>,
        wholly_blank: &str,
    ) -> Result<(), Failure> {
        self.voter = Some(voter.to_string());
        let decline = intention.get("decline") == Some(&json!("yes"));
        // The portal marks a ballot wholly blank only when every contest is
        // left empty; any other intention keeps the mark clear.
        let wholly_blank = if decline || intention.values().any(|value| !is_falsy(value)) {
            "no"
        } else {
            wholly_blank
        };
        let mut selection = Vec::new();
        for contest in contests(self.style()?) {
            let choice = if decline {
                json!("")
            } else {
                let name = english_name(&contest);
                intention
                    .iter()
                    .find(|(key, _)| json!(key) == name)
                    .map(|(_, value)| value.clone())
                    .unwrap_or(json!(""))
            };
            let choices: Vec<Json> = contest
                .get("candidates")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .map(|candidate| {
                    json!({
                        "id": candidate.get("id").cloned().unwrap_or(Json::Null),
                        "selected": if english_name(candidate) == choice { 0 } else { -1 },
                        "write_in_text": null,
                    })
                })
                .collect();
            selection.push(json!({
                "contest_id": contest.get("id").cloned().unwrap_or(Json::Null),
                "is_explicit_invalid": choice == json!("invalid"),
                "is_decline_to_vote": decline,
                "is_blank_ballot": wholly_blank == "yes",
                "invalid_errors": [],
                "invalid_alerts": [],
                "choices": choices,
            }));
        }
        self.selection = Some(Json::Array(selection));
        ctx.info(format!(
            "{voter}'s intention: {}; wholly blank mark: {wholly_blank}.",
            repr(&Json::Object(intention.clone()))
        ));
        Ok(())
    }

    fn describe(&self, contest: &Json) -> Result<String, Failure> {
        let id = py::at(contest, "contest_id")?;
        let style_contest = self.contest_by_id(id)?;
        let candidates = style_contest
            .get("candidates")
            .and_then(Json::as_array)
            .cloned()
            .unwrap_or_default();
        let mut names = Vec::new();
        for selected in py::at(contest, "selected_candidate_ids")?
            .as_array()
            .into_iter()
            .flatten()
        {
            let candidate = candidates
                .iter()
                .rev()
                .find(|c| c.get("id") == Some(selected))
                .ok_or_else(|| py::key_error(&py::str(selected)))?;
            names.push(py::str(&english_name(candidate)));
        }
        names.sort();
        let mut text = if names.is_empty() {
            "nothing".to_string()
        } else {
            names.join(", ")
        };
        if !is_falsy(py::at(contest, "is_explicit_invalid")?) {
            text.push_str(" + invalid mark");
        }
        for kind in ["errors", "alerts"] {
            let keys: Vec<String> = py::at(contest, &format!("invalid_{kind}"))?
                .as_array()
                .into_iter()
                .flatten()
                .map(|key| {
                    let key = py::str(key);
                    key.strip_prefix("errors.")
                        .map_or(key.clone(), str::to_string)
                })
                .collect();
            if !keys.is_empty() {
                text.push_str(&format!("; {kind}: {}", keys.join(", ")));
            }
        }
        Ok(text)
    }

    fn meaning(&self, contests: &Json) -> Result<Map<String, Json>, Failure> {
        let list = contests.as_array().cloned().unwrap_or_default();
        let mut meaning = Map::new();
        for contest in &list {
            let name = py::str(&english_name(
                &self.contest_by_id(py::at(contest, "contest_id")?)?,
            ));
            meaning.insert(name, Json::String(self.describe(contest)?));
        }
        let distinct = |key: &str| -> Result<BTreeSet<bool>, Failure> {
            list.iter()
                .map(|c| Ok(!is_falsy(py::at(c, key)?)))
                .collect()
        };
        let (declined, blank) = (
            distinct("is_decline_to_vote")?,
            distinct("is_blank_ballot")?,
        );
        let marks = if declined.len() > 1 || blank.len() > 1 {
            "mixed"
        } else if declined == BTreeSet::from([true]) {
            "declined"
        } else if blank == BTreeSet::from([true]) {
            "whole blank"
        } else {
            "none"
        };
        meaning.insert("marks".into(), json!(marks));
        Ok(meaning)
    }
}

fn apply_background(rows: &mut Json, background: &Json) -> Result<(), Failure> {
    let value = |key: &str| {
        background
            .get(key)
            .cloned()
            .ok_or_else(|| py::key_error(key))
    };
    for contest in py::list_mut(py::at_mut(rows, "contests")?)? {
        presentation_set(contest, "candidates_order", value("candidate order")?)?;
    }
    let mayor_id = py::at(row_contest(rows, "Mayor")?, "id")?.clone();
    let positions = match value("Mayor listing")? {
        Json::String(listing) if listing == "A first" => (1, 2),
        Json::String(listing) if listing == "B first" => (2, 1),
        Json::String(other) => return Err(py::key_error(&other)),
        other => return Err(Failure::fail(format!("KeyError: {}", repr(&other)))),
    };
    for candidate in py::list_mut(py::at_mut(rows, "candidates")?)? {
        if *py::at(candidate, "contest_id")? == mayor_id
            && (named(candidate, "A") || named(candidate, "B"))
        {
            let position = if named(candidate, "B") {
                positions.1
            } else {
                positions.0
            };
            presentation_set(candidate, "sort_order", json!(position))?;
        }
    }
    let election = py::at_mut(py::at_mut(rows, "election")?, "presentation")?;
    py::set(election, "audit_button_cfg", value("audit button")?)?;
    py::set(
        election,
        "cast_vote_confirm",
        json!(value("cast confirmation")? == json!("on")),
    )?;
    Ok(())
}

/// `item["presentation"][key] = value`.
fn presentation_set(item: &mut Json, key: &str, value: Json) -> Result<(), Failure> {
    py::set(py::at_mut(item, "presentation")?, key, value)
}

fn dict(value: &Value) -> Result<Map<String, Json>, Failure> {
    match py::from_value(value) {
        Json::Object(map) => Ok(map),
        other => Err(Failure::fail(format!(
            "TypeError: {} is not a mapping",
            repr(&other)
        ))),
    }
}

fn kwargs(args: &Args) -> Map<String, Json> {
    args.kwargs
        .iter()
        .map(|(key, value)| (key.clone(), py::from_value(value)))
        .collect()
}

fn on(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut BallotAudit, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    ctx.on::<BallotAudit>(|me, ctx| f(me, ctx).map(|()| Value::None))
}

// ----- Keywords ---------------------------------------------------------------------------------

fn publish(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let row = kwargs(args);
    on(ctx, |me, ctx| me.publish(ctx, row))
}

/// Publishes the five settings with the background, then the reference
/// background. Fails unless the published style carries every background
/// value and differs from the reference publication, so a dropped write cannot pass.
fn publish_with_background(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (settings, background) = (dict(args.get("settings")?)?, dict(args.get("background")?)?);
    on(ctx, |me, ctx| {
        let reference = reference_background();
        let mut row = settings.clone();
        row.insert("background".into(), Json::Object(reference.clone()));
        me.publish(ctx, row)?;
        let reference_style = me.style()?.clone();
        let mut row = settings;
        row.insert("background".into(), Json::Object(background.clone()));
        me.publish(ctx, row)?;
        let effective = me.published_background(None)?;
        equal(
            &Json::Object(effective.clone()),
            &Json::Object(background.clone()),
            "Background read back from the published ballot style",
        )?;
        let mut changed = Vec::new();
        for (key, _) in BACKGROUND {
            let given = background.get(key).ok_or_else(|| py::key_error(key))?;
            if *given != reference[key] {
                changed.push(key);
            }
        }
        changed.sort_unstable();
        let reference_read = me.published_background(Some(&reference_style))?;
        let mut differing: Vec<&str> = BACKGROUND
            .iter()
            .map(|(key, _)| *key)
            .filter(|key| reference_read[*key] != effective[*key])
            .collect();
        differing.sort_unstable();
        equal(
            &json!(differing),
            &json!(changed),
            "Background settings that differ from the reference publication",
        )?;
        if changed.is_empty() {
            return Err(assertion("The background equals the reference background"));
        }
        let shown: Vec<String> = BACKGROUND
            .iter()
            .map(|(key, _)| format!("{key} = {}", py::str(&effective[*key])))
            .collect();
        ctx.info(format!(
            "Background read back from the published ballot style: {}. Differs from the reference in: {}.",
            shown.join("; "),
            changed.join(", ")
        ));
        Ok(())
    })
}

fn publish_reference(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let settings = dict(args.get("settings")?)?;
    on(ctx, |me, ctx| {
        let reference = reference_background();
        let mut row = settings;
        row.insert("background".into(), Json::Object(reference.clone()));
        me.publish(ctx, row)?;
        equal(
            &Json::Object(me.published_background(None)?),
            &Json::Object(reference.clone()),
            "Reference background read back",
        )?;
        let shown: Vec<String> = reference
            .iter()
            .map(|(key, value)| format!("{key} = {}", py::str(value)))
            .collect();
        ctx.info(format!(
            "Reference background read back from the published ballot style: {}",
            shown.join("; ")
        ));
        Ok(())
    })
}

/// Publishes twice, changing only `setting`, and compares the OVCS packed plaintexts.
fn packed_pair(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (verdict, setting) = (args.string("verdict")?, args.string("setting")?);
    let (first, second) = (
        py::from_value(args.get("first")?),
        py::from_value(args.get("second")?),
    );
    let base = kwargs(args);
    on(ctx, |me, ctx| {
        let intention: Map<String, Json> = [
            ("Mayor".to_string(), json!("A")),
            ("Council".to_string(), json!("X")),
        ]
        .into_iter()
        .collect();
        let mut inputs = Vec::new();
        for value in [&first, &second] {
            let mut row = base.clone();
            if is_setting(&setting) {
                row.insert(setting.clone(), value.clone());
                me.publish(ctx, row)?;
            } else {
                let mut background = reference_background();
                background.insert(setting.clone(), value.clone());
                row.insert("background".into(), Json::Object(background));
                me.publish(ctx, row)?;
                let read = me.published_background(None)?;
                let read = read.get(&setting).ok_or_else(|| py::key_error(&setting))?;
                equal(read, value, &format!("{setting} read back"))?;
            }
            me.mark(ctx, "Ada", &intention, "no")?;
            inputs.push(json!({"ballot_style": me.style()?, "selections": me.selection}));
        }
        let result = run_example(
            ctx,
            "packed_plaintexts_equal",
            &json!({"first": inputs[0], "second": inputs[1]}),
        )?;
        let refusal = py::at(&result, "refusal")?;
        if !is_falsy(refusal) {
            return Err(assertion(format!(
                "The packed encoder refused: {}",
                py::str(refusal)
            )));
        }
        let actual = if is_falsy(py::at(&result, "equal")?) {
            "differently"
        } else {
            "the same"
        };
        let (first, second) = (py::str(&first), py::str(&second));
        ctx.info(format!(
            "Packed plaintexts of Ada's selection with {setting} {first} / {second}: {actual}."
        ));
        equal(
            &json!(actual),
            &json!(verdict),
            &format!("Packed plaintexts with {setting} {first} and {second}"),
        )
    })
}

fn check_encoding_mode(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let mode = args.string("mode")?;
    on(ctx, |me, _| {
        let actual = me
            .style()?
            .get("multi_contest_encoding_mode")
            .cloned()
            .unwrap_or(Json::Null);
        equal(&actual, &json!(mode), "Packed layout mode")
    })
}

fn mark(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let voter = args.string("voter")?;
    let intention = dict(args.get("intention")?)?;
    let wholly_blank = args.string("wholly_blank")?;
    on(ctx, |me, ctx| {
        me.mark(ctx, &voter, &intention, &wholly_blank)
    })
}

/// Whether the voter declined: every contest of the selection carries the
/// decline, as the portal's decline control marks it.
fn declines(selection: &Json) -> Result<bool, Failure> {
    let contests = py::list(selection)?;
    Ok(!contests.is_empty()
        && contests
            .iter()
            .all(|contest| contest.get("is_decline_to_vote") == Some(&json!(true))))
}

fn check_screen(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = args.string("expected")?;
    on(ctx, |me, ctx| {
        let selection = me
            .selection
            .clone()
            .ok_or_else(|| Failure::fail("TypeError: 'NoneType' object is not iterable"))?;
        let declined = declines(&selection)?;
        if (expected == NOT_SHOWN) != declined {
            return Err(assertion(if declined {
                format!(
                    "A decline goes from the start screen to review without the voting screen, \
                     which so says nothing; expected it to say {}",
                    repr_str(&expected)
                )
            } else {
                "Only a decline skips the voting screen, and this ballot is not declined".into()
            }));
        }
        if declined {
            me.screen = None;
            ctx.info("A decline goes from the start screen to review without the voting screen.");
            return Ok(());
        }
        let unmarked: Vec<Json> = py::list(&selection)?
            .iter()
            .map(|contest| {
                // {**contest, "is_blank_ballot": False, "is_decline_to_vote": False}
                let mut contest = match contest {
                    Json::Object(map) => Json::Object(map.clone()),
                    other => {
                        return Err(Failure::fail(format!(
                            "TypeError: 'dict' object argument after ** must be a mapping, not {}",
                            py::type_name(other)
                        )))
                    }
                };
                py::set(&mut contest, "is_blank_ballot", json!(false))?;
                py::set(&mut contest, "is_decline_to_vote", json!(false))?;
                Ok(contest)
            })
            .collect::<Result<_, Failure>>()?;
        let screen = run_example(
            ctx,
            "screen",
            &json!({"ballot_style": me.style()?, "selections": unmarked}),
        )?;
        let refusal = py::at(&screen, "refusal")?;
        if !is_falsy(refusal) {
            return Err(assertion(format!(
                "The voting screen could not encode the ballot: {}",
                py::str(refusal)
            )));
        }
        let (next_refused, warning) = (
            py::at(&screen, "next_refused")?,
            py::at(&screen, "warning_dialog")?,
        );
        let actual = if !is_falsy(next_refused) {
            STOPPED
        } else if !is_falsy(warning) {
            "warned"
        } else {
            "continues"
        };
        me.screen = Some(actual.to_string());
        ctx.info(format!(
            "Voting screen: next refused={}, warning dialog={}.",
            py::str(next_refused),
            py::str(warning)
        ));
        equal(
            &json!(actual),
            &json!(expected),
            &format!("{}'s voting screen", me.voter()),
        )
    })
}

fn check_encryption(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = args.string("expected")?;
    on(ctx, |me, ctx| {
        if expected == NOT_REACHED {
            let screen = me.screen.as_ref().map_or(Json::Null, |s| json!(s));
            equal(&screen, &json!(STOPPED), "Reason no ballot is encrypted")?;
            me.encrypted = None;
            return Ok(());
        }
        let result = run_example(
            ctx,
            "encrypt",
            &json!({"ballot_style": me.style()?, "selections": me.selection}),
        )?;
        let actual = if is_falsy(py::at(&result, "encrypted")?) {
            me.encrypted = None;
            ctx.info(format!(
                "The encoder refused the ballot: {}",
                py::str(py::at(&result, "refusal")?)
            ));
            "refused"
        } else {
            me.encrypted = Some(result.clone());
            "accepted"
        };
        ctx.info(format!(
            "Encrypted with the {} layout.",
            py::str(py::at(&result, "layout")?)
        ));
        let voter = me.voter();
        if let Some(reason) = expected.strip_prefix("refused: ") {
            equal(
                &json!(actual),
                &json!("refused"),
                &format!("{voter}'s ballot"),
            )?;
            let refusal = py::at(&result, "refusal")?;
            if !py::str(refusal).contains(reason) {
                return Err(assertion(format!(
                    "Refusal should mention {}, got {}",
                    repr_str(reason),
                    repr(refusal)
                )));
            }
            Ok(())
        } else {
            equal(
                &json!(actual),
                &json!(expected),
                &format!("{voter}'s ballot"),
            )
        }
    })
}

fn check_opened(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = kwargs(args);
    on(ctx, |me, ctx| {
        if expected.values().all(|value| *value == json!(NOT_REACHED)) {
            return equal(
                me.encrypted.as_ref().unwrap_or(&Json::Null),
                &Json::Null,
                "Opened ballot",
            );
        }
        let encrypted = me.encrypted()?.clone();
        let ballot = py::at(&encrypted, "auditable_ballot")?.clone();
        let verified = run_example(
            ctx,
            "verify",
            &json!({
                "auditable_ballot": ballot,
                "ballot_style": me.style()?,
                "expected_ballot_id": py::at(&encrypted, "ballot_id")?,
            }),
        )?;
        equal(
            py::at(&verified, "ciphertext_verified")?,
            &json!(true),
            "Ciphertext matches its opening",
        )?;
        equal(
            py::at(&verified, "ballot_id_matches_file")?,
            &json!(true),
            "Recomputed ballot ID",
        )?;
        equal(
            py::at(&verified, "ballot_style_matches")?,
            &json!(true),
            "Embedded ballot style",
        )?;
        equal(
            py::at(&verified, "decode_error")?,
            &Json::Null,
            "Decoding the opened ballot",
        )?;
        let opened = Json::Object(me.meaning(py::at(&verified, "contests")?)?);
        ctx.info(format!("Opened challenge ballot reads: {}", repr(&opened)));
        let voter = me.voter();
        let expected = Json::Object(expected.clone());
        equal(
            &opened,
            &expected,
            &format!("{voter}'s opened challenge ballot"),
        )?;

        let private_key = me.private_key.clone().unwrap_or(Json::Null);
        let decrypted = run_example(
            ctx,
            "decrypt",
            &json!({"auditable_ballot": ballot, "private_key": private_key}),
        )?;
        equal(
            py::at(&decrypted, "plaintexts_match")?,
            &json!(true),
            "Trustee decryption equals the opening",
        )?;
        equal(
            py::at(&decrypted, "decode_error")?,
            &Json::Null,
            "Decoding the decrypted ballot",
        )?;
        let counted = Json::Object(me.meaning(py::at(&decrypted, "contests")?)?);
        ctx.info(format!(
            "Decrypted with the trustee key, the ballot reads: {}",
            repr(&counted)
        ));
        equal(&counted, &expected, &format!("{voter}'s decrypted ballot"))?;

        let tampered = run_example(
            ctx,
            "tamper",
            &json!({"auditable_ballot": ballot, "part": "plaintext"}),
        )?;
        let check = run_example(
            ctx,
            "verify",
            &json!({"auditable_ballot": py::at(&tampered, "auditable_ballot")?}),
        )?;
        equal(
            py::at(&check, "ciphertext_verified")?,
            &json!(false),
            "A ballot whose opening was changed",
        )
    })
}

fn encrypt_challenge(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let voter = args.string("voter")?;
    on(ctx, |me, ctx| {
        me.voter = Some(voter.clone());
        let encrypted = run_example(
            ctx,
            "encrypt",
            &json!({"ballot_style": me.style()?, "selections": me.selection}),
        )?;
        let accepted = py::at(&encrypted, "encrypted")?.clone();
        me.encrypted = Some(encrypted);
        equal(
            &accepted,
            &json!(true),
            &format!("{voter}'s ballot encrypted"),
        )
    })
}

fn tampered_fails(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let part = args.string("part")?;
    on(ctx, |me, ctx| {
        let ballot = py::at(me.encrypted()?, "auditable_ballot")?.clone();
        let tampered = run_example(
            ctx,
            "tamper",
            &json!({"auditable_ballot": ballot, "part": part}),
        )?;
        let check = run_example(
            ctx,
            "verify",
            &json!({"auditable_ballot": py::at(&tampered, "auditable_ballot")?}),
        )?;
        equal(
            py::at(&check, "ciphertext_verified")?,
            &json!(false),
            &format!("Ballot with changed {part}"),
        )?;
        ctx.info(format!(
            "Verification of the changed ballot: {}",
            py::str(py::at(&check, "verification_error")?)
        ));
        Ok(())
    })
}

fn untampered_verifies(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        let encrypted = me.encrypted()?.clone();
        let check = run_example(
            ctx,
            "verify",
            &json!({
                "auditable_ballot": py::at(&encrypted, "auditable_ballot")?,
                "expected_ballot_id": py::at(&encrypted, "ballot_id")?,
            }),
        )?;
        let actual = [
            py::at(&check, "ciphertext_verified")?.clone(),
            py::at(&check, "ballot_id_matches_expected")?.clone(),
        ];
        if py::eq(&actual[0], &json!(true)) && py::eq(&actual[1], &json!(true)) {
            return Ok(());
        }
        Err(assertion(format!(
            "Unchanged ballot verification and ballot ID: expected (True, True), got {}",
            tuple(&actual)
        )))
    })
}

/// Layout of the encrypted file itself: one string of packed contests or a list.
fn check_layout(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let layout = args.string("layout")?;
    on(ctx, |me, ctx| {
        let ballot = py::at(me.encrypted()?, "auditable_ballot")?.clone();
        let opened = run_example(ctx, "verify", &json!({"auditable_ballot": ballot}))?;
        equal(
            py::at(&opened, "layout")?,
            &json!(layout),
            "Layout of the encrypted ballot file",
        )
    })
}

fn wrong_key(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        let other = run_example(ctx, "keygen", &json!({}))?;
        let ballot = py::at(me.encrypted()?, "auditable_ballot")?.clone();
        let result = run_example(
            ctx,
            "decrypt",
            &json!({"auditable_ballot": ballot, "private_key": py::at(&other, "private_key")?}),
        )?;
        equal(
            py::at(&result, "plaintexts_match")?,
            &json!(false),
            "Decryption with another key",
        )
    })
}

/// The library definition.
pub fn library() -> LibraryDef {
    LibraryDef {
        name: "BallotAudit".into(),
        scope: Scope::Test,
        create: || Box::new(BallotAudit::default()),
        keywords: vec![
            KeywordDef::native("the town hall ballot is published with", &["**row"], publish),
            KeywordDef::native("the town hall ballot is published under the background", &["settings", "background"], publish_with_background),
            KeywordDef::native("the town hall ballot is published with the reference background", &["settings"], publish_reference),
            KeywordDef::native(
                "Ada's same selection should encode ${verdict} with \"${setting}\" ${first} and ${second}",
                &["**base"],
                packed_pair,
            ),
            KeywordDef::native("the published ballot style should use the ${mode} packed layout", &[], check_encoding_mode),
            KeywordDef::native("${voter} marks the ballot as intended", &["intention", "wholly_blank=no"], mark),
            KeywordDef::native("the voting screen should say", &["expected"], check_screen),
            KeywordDef::native("the ballot should be", &["expected"], check_encryption),
            KeywordDef::native("the opened ballot should read", &["**expected"], check_opened),
            KeywordDef::native("${voter} encrypts a challenge ballot", &[], encrypt_challenge),
            KeywordDef::native("the challenge ballot with its ${part} changed should not verify", &[], tampered_fails),
            KeywordDef::native("the challenge ballot should verify with the ballot ID it was given", &[], untampered_verifies),
            KeywordDef::native("the challenge ballot should be in the ${layout} layout", &[], check_layout),
            KeywordDef::native("a different trustee key should not decrypt the challenge ballot", &[], wrong_key),
        ],
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;
    use crate::output::Status;
    use crate::test_support::{in_child, run_suite, Probe};

    /// "the voting screen should say `expected`" after a selection that does or
    /// does not decline.
    fn screen_after(declined: bool, expected: &str) -> (Status, String) {
        let set_up: Probe = Box::new(move |ctx| {
            ctx.with_library::<BallotAudit, _>("BallotAudit", |me, _| {
                me.selection = Some(json!([
                    {"contest_id": "mayor", "is_decline_to_vote": declined},
                    {"contest_id": "council", "is_decline_to_vote": declined},
                ]));
            })
        });
        let outcome = run_suite(
            &format!(
                "*** Settings ***\nLibrary    BallotAudit\nLibrary    Probes\n\n\
                 *** Test Cases ***\nCase\n    Probe set up\n    \
                 The voting screen should say    {expected}\n"
            ),
            vec![("set up", set_up)],
        )
        .remove(0);
        (outcome.status, outcome.message)
    }

    /// "not shown" holds for a decline only, and a decline says nothing else.
    #[test]
    fn only_a_decline_skips_the_voting_screen() {
        assert_eq!(screen_after(true, NOT_SHOWN).0, Status::Pass);
        let (status, message) = screen_after(false, NOT_SHOWN);
        assert_eq!(status, Status::Fail);
        assert_eq!(
            message,
            "Only a decline skips the voting screen, and this ballot is not declined"
        );
        let (status, message) = screen_after(true, "continues");
        assert_eq!(status, Status::Fail);
        assert!(
            message.ends_with("expected it to say 'continues'"),
            "{message}"
        );
    }

    fn rows() -> Json {
        serde_json::from_str(&std::fs::read_to_string(fixture()).unwrap()).unwrap()
    }

    // Ported from test_ballot_audit.py: what the published ballot style must carry.

    /// BallotKey.test_the_town_hall_key_names_its_key_ceremony: OVCS PublicKeyConfig
    /// (sequent-core ballot.rs) serialises four fields, and encryption refuses a real
    /// key without a ceremony (encrypt.rs ballot_configuration_id).
    #[test]
    fn the_town_hall_key_names_its_key_ceremony() {
        let env = [("STEP_E2E_PRODUCT", OsStr::new("ovcs"))];
        if !in_child(
            module_path!(),
            "the_town_hall_key_names_its_key_ceremony",
            &env,
        ) {
            return;
        }
        assert_eq!(
            expected_ballot_key(&rows(), &json!("pk")).unwrap(),
            json!({"public_key": "pk", "is_demo": false,
                   "keys_ceremony_id": "7b1c0000-0000-4000-8000-0000000000e1",
                   "configuration_id": null})
        );
    }

    /// BallotKey.test_the_key_names_the_election_key_ceremony
    #[test]
    fn the_key_names_the_election_key_ceremony() {
        let env = [("STEP_E2E_PRODUCT", OsStr::new("ovcs"))];
        if !in_child(
            module_path!(),
            "the_key_names_the_election_key_ceremony",
            &env,
        ) {
            return;
        }
        let rows = json!({"election": {"id": "e", "keys_ceremony_id": "k"}});
        assert_eq!(
            expected_ballot_key(&rows, &json!("pk")).unwrap()["keys_ceremony_id"],
            json!("k")
        );
    }

    /// ReleaseBallotKey.test_the_town_hall_key_is_the_real_key_alone: the release 10.1
    /// PublicKeyConfig serialises only the key and is_demo.
    #[test]
    fn the_town_hall_key_is_the_real_key_alone() {
        let env = [("STEP_E2E_PRODUCT", OsStr::new("release-10.1"))];
        if !in_child(
            module_path!(),
            "the_town_hall_key_is_the_real_key_alone",
            &env,
        ) {
            return;
        }
        assert_eq!(
            expected_ballot_key(&rows(), &json!("pk")).unwrap(),
            json!({"public_key": "pk", "is_demo": false})
        );
    }

    /// OverVotes.test_every_contest_gets_the_policy
    #[test]
    fn every_contest_gets_the_policy() {
        let mut rows = rows();
        apply_over_votes(&mut rows, "not-allowed-with-msg-and-alert").unwrap();
        let policies: std::collections::BTreeSet<String> = rows["contests"]
            .as_array()
            .unwrap()
            .iter()
            .map(|contest| contest["presentation"]["over_vote_policy"].to_string())
            .collect();
        assert_eq!(
            policies,
            [json!("not-allowed-with-msg-and-alert").to_string()].into()
        );
    }

    /// OverVotes.test_an_unknown_policy_is_refused
    #[test]
    fn an_unknown_policy_is_refused() {
        assert!(apply_over_votes(&mut rows(), "sometimes").is_err());
    }
}
