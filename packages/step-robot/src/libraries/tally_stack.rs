// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `TallyStack`: areas, paper tally sheets, ceremonies and per-area results on
//! the isolated stack. Ported from `scripts/e2e/robot/battery/tally/TallyStack.py`
//! with its helpers `tally_background.py` and `tally_oracles.py`.
//!
//! Extends the shared battery keywords ([`BatteryElection`]) with what the
//! tally cases need: named areas, optionally inside a parent area, a census
//! that places each voter in an area, ranked ballots, tally sheets entered and
//! reviewed through `step-cli step tally-sheet`, the tally session's recorded
//! configuration, and the stored results of each area.
//!
//! The same library serves both product lines ([`super::product`]). It branches
//! on the product where they differ: the key ceremony status (OVCS native
//! trustees record the joint key's hash, release 10.1 Braid trustees the joint
//! public key itself, and publication puts that key in the ballot style instead
//! of naming the ceremony) and the tally session configuration (release 10.1 has
//! no batch anonymity policy).

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

use base64::Engine as _;
use indexmap::IndexMap;
use regex::Regex;
use serde_json::{json, Map, Value as Json};
use sha2::Digest as _;

use super::battery_election::{
    self, tally_failure, timeout_text, Battery, BatteryElection, Outcome, PLAIN_TEXT_REFUSAL,
    TALLY_FAILED,
};
use super::election_stack::described;
use super::journeys::client::{self, wait_until, Error, Hasura, Keycloak, StepCli};
use super::journeys::voting::{self, Portal};
use super::product::is_ovcs;
use super::py::{self, assertion, value_error};
use super::python_random::PythonRandom;
use super::settings::{self, english_name, is_falsy};
use crate::exec::Ctx;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

/// Tally session configuration fields only OVCS records (P5 batch anonymity). Release 10.1
/// has no such policy, so its recorded configuration must carry none of them.
const OVCS_ONLY_CONFIGURATION: [&str; 1] = ["batch_anonymity_policy"];
static ERROR_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^Error!.*$").expect("valid pattern"));

// ----- tally_background.py ----------------------------------------------------------------------

const DEFAULT_SEED: i64 = 1;
const SEED_VARIABLE: &str = "BACKGROUND_SEED";
/// (area setting path, levels). A level of `None` leaves the setting out of the import.
const BACKGROUND: [(&str, [Option<&str>; 2]); 5] = [
    ("type", [Some("ward"), Some("district")]),
    (
        "description",
        [Some("North and South ward"), Some("Electoral area")],
    ),
    (
        "labels",
        [
            Some(r#"{"district": "north"}"#),
            Some(r#"{"region": "west", "office": "mayor"}"#),
        ],
    ),
    (
        "presentation.allow_early_voting",
        [Some("allow_early_voting"), Some("no_early_voting")],
    ),
    (
        "annotations",
        [None, Some(r#"{"tally_operation": "process-ballots-all"}"#)],
    ),
];
const CASE: &str = "A seeded background of five area settings leaves the mayoral tally unchanged";
const SUITE: &str = "scripts/e2e/robot/battery/tally/background_stack.robot";

type Background = Vec<(&'static str, Option<&'static str>)>;

/// One level of each setting, chosen by `seed` alone (`random.Random(seed).choice`).
fn background(seed: i64) -> Background {
    let mut chooser =
        PythonRandom::from_decimal(&seed.unsigned_abs().to_string()).expect("a decimal seed");
    BACKGROUND
        .iter()
        .map(|(path, levels)| (*path, levels[chooser.below(levels.len() as u32)]))
        .collect()
}

fn describe(chosen: &Background) -> String {
    chosen
        .iter()
        .map(|(path, value)| format!("{path} {}", value.unwrap_or("left out")))
        .collect::<Vec<_>>()
        .join(", ")
}

fn replay_command(seed: i64) -> String {
    format!("step-robot --variable {SEED_VARIABLE}:{seed} --test '{CASE}' {SUITE}")
}

// ----- tally_oracles.py -------------------------------------------------------------------------

const CENSUS_HEADER: [&str; 6] = [
    "username",
    "area_name",
    "email",
    "email_verified",
    "password",
    "authorized-election-ids",
];
const VOTE_WEIGHT_COLUMN: &str = "vote-weight";
const DELEGATE_COLUMN: &str = "delegate-vote-to";
/// RFC 8410 section 4: SEQUENCE { SEQUENCE { OID 1.3.101.112 }, BIT STRING (32 bytes) }.
const ED25519_SPKI_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];
const KEY_ID_BYTES: usize = 8;
const MIN_BATCH_VOTERS: i64 = 5;
const USER_PROFILE_PROVIDER: &str = "org.keycloak.userprofile.UserProfileProvider";
const USER_PROFILE_CONFIG: &str = "kc.user.profile.config";
const IMPORT_CSV_HEADER: &str =
    "channel,area_name,contest_external_id,field,candidate_external_id,value";
const IMPORT_CHANNELS: [&str; 3] = ["PAPER", "POSTAL", "IN_PERSON"];
const PREVIEW_SUCCESS: &str = "Success! Tally sheet import preview:";

type VoterAreas = Vec<(String, Option<Vec<String>>)>;

/// The header and rows of the census CSV that `step-cli step import-voters` takes.
fn census_rows(
    tag: &str,
    voter_areas: &VoterAreas,
    election_external_id: &str,
    weights: &IndexMap<String, i64>,
    delegations: &[(i64, i64)],
) -> Result<(Vec<String>, Vec<Vec<String>>), Failure> {
    for (area, weight) in weights {
        if *weight < 1 {
            return Err(value_error(format!(
                "The vote weight of {area} must be a positive whole number"
            )));
        }
    }
    let count = voter_areas.len() as i64;
    for (delegator, delegate) in delegations {
        if delegator == delegate
            || !((1..=count).contains(delegator) && (1..=count).contains(delegate))
        {
            return Err(value_error(format!(
                "Voter {delegator} cannot delegate to voter {delegate}"
            )));
        }
        if voter_areas[(*delegator - 1) as usize].0 != voter_areas[(*delegate - 1) as usize].0 {
            return Err(value_error(format!(
                "Voter {delegator} and voter {delegate} are in different areas"
            )));
        }
    }
    let mut header: Vec<String> = CENSUS_HEADER.iter().map(|h| (*h).to_string()).collect();
    if !weights.is_empty() {
        header.push(VOTE_WEIGHT_COLUMN.into());
    }
    if !delegations.is_empty() {
        header.push(DELEGATE_COLUMN.into());
    }
    let mut rows = Vec::new();
    for (index, (area, _)) in voter_areas.iter().enumerate() {
        let number = index as i64 + 1;
        let username = format!("e2e-{tag}-a{number}");
        let mut row = vec![
            username.clone(),
            area.clone(),
            format!("{username}@example.invalid"),
            "true".into(),
            username,
            election_external_id.to_string(),
        ];
        if !weights.is_empty() {
            row.push(weights.get(area).copied().unwrap_or(1).to_string());
        }
        if !delegations.is_empty() {
            let delegate = delegations
                .iter()
                .find(|(delegator, _)| *delegator == number);
            row.push(
                delegate
                    .map(|(_, delegate)| format!("e2e-{tag}-a{delegate}"))
                    .unwrap_or_default(),
            );
        }
        rows.push(row);
    }
    Ok((header, rows))
}

/// Declares `name` in the event realm's own user profile, viewable and
/// editable by administrators only.
fn declare_profile_attribute(realm: &mut Json, name: &str) -> Result<(), Failure> {
    let components = realm
        .get_mut("components")
        .filter(|c| !is_falsy(c))
        .and_then(|c| c.get_mut(USER_PROFILE_PROVIDER))
        .filter(|c| !is_falsy(c))
        .and_then(Json::as_array_mut);
    let count = components.as_ref().map_or(0, |c| c.len());
    let Some(components) = components.filter(|_| count == 1) else {
        return Err(assertion(format!(
            "The event realm has {count} user profiles, not one"
        )));
    };
    let config = py::at_mut(
        py::at_mut(&mut components[0], "config")?,
        USER_PROFILE_CONFIG,
    )?;
    let text = py::str(py::index(config, 0)?);
    let mut profile: Json = py::json_loads(&text)?;
    let attributes = py::at_mut(&mut profile, "attributes")?;
    let known = attributes
        .as_array()
        .into_iter()
        .flatten()
        .any(|attribute| attribute.get("name") == Some(&json!(name)));
    if !known {
        if let Some(list) = attributes.as_array_mut() {
            list.push(json!({
                "name": name, "displayName": name, "validations": {}, "annotations": {},
                "permissions": {"view": ["admin"], "edit": ["admin"]}, "multivalued": false,
            }));
        }
    }
    *py::index_mut(config, 0)? = json!(py::dumps(&profile));
    Ok(())
}

/// The key id a ballot box key must carry, from its base64 raw Ed25519 public key.
fn ballot_box_key_id(public_key: &str) -> Result<String, Failure> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(public_key)
        .map_err(|error| Failure::fail(error.to_string()))?;
    if raw.len() != 32 {
        return Err(assertion(format!(
            "A ballot box public key has 32 bytes, not {}",
            raw.len()
        )));
    }
    let mut hasher = sha2::Sha256::new();
    hasher.update(ED25519_SPKI_PREFIX);
    hasher.update(&raw);
    Ok(hex::encode(&hasher.finalize()[..KEY_ID_BYTES]))
}

/// A published ballot box key: present, with the key id its public key gives.
fn check_ballot_box_key(key: Option<&Json>) -> Result<(), Failure> {
    let usable = key.filter(|key| key.is_object()).filter(|key| {
        key.get("public_key").is_some_and(|v| !is_falsy(v))
            && key.get("key_id").is_some_and(|v| !is_falsy(v))
    });
    let Some(key) = usable else {
        return Err(assertion(format!(
            "Expected a ballot box key with key_id and public_key, got {}",
            key.map_or_else(|| "None".into(), py::repr)
        )));
    };
    let expected = ballot_box_key_id(&py::str(&key["public_key"]))?;
    if key["key_id"] != json!(expected) {
        return Err(assertion(format!(
            "Ballot box key id {} does not match its key {}",
            py::repr(&key["key_id"]),
            py::repr_str(&expected)
        )));
    }
    Ok(())
}

/// The texts a refusal of an area whose only batch holds `voters` voters must contain.
fn batch_anonymity_refusal(voters: i64) -> Result<[String; 2], Failure> {
    if !(0 < voters && voters < MIN_BATCH_VOTERS) {
        return Err(value_error(format!(
            "{voters} voters is not below the minimum of {MIN_BATCH_VOTERS}"
        )));
    }
    Ok([
        "under the refuse batch anonymity policy".into(),
        format!(
            "batch offset 0 holds the ballots of {voters} voter(s), fewer than {MIN_BATCH_VOTERS}"
        ),
    ])
}

/// Why a tally sheet review failed: step-cli's first error line, or its exit
/// status when it failed without one. `None` when it succeeded.
fn review_failure(code: i32, output: &str) -> Option<String> {
    ERROR_LINE
        .find(output)
        .map(|found| found.as_str().to_string())
        .or_else(|| {
            (code != 0).then(|| {
                format!(
                    "step-cli exited with status {code}: {}",
                    py::tail(output, 300)
                )
            })
        })
}

/// Whether `message` holds step-cli's report of a refusal harvest answered in
/// plain text: the line `<text>: not a valid json response from webhook`, its
/// whole error. Hasura gives step-cli only that message for such an answer, never
/// harvest's status or body; any other failure (no answer, a refused token, a
/// GraphQL error) reads otherwise.
///
/// Harvest's reason is not read: Hasura keeps the start of the plain-text body
/// in the error's `extensions.internal`, but for these commands step-cli
/// prints only the errors' messages (`tally-sheet create` and `review` in
/// `packages/step-cli/src/commands/tally_sheet.rs`, `start-key-ceremony` in
/// `start_key_ceremony.rs`), so the reason never reaches the harness. What
/// stays stored after the refusal (the sheet still approved at version 1, no
/// sheet or ceremony stored) is what the cases check instead.
fn plain_text_refusal(message: &str, text: &str) -> bool {
    let expected = format!("{text}: {PLAIN_TEXT_REFUSAL}");
    message.lines().any(|line| {
        let line = line.trim();
        line.strip_prefix("Error!").map_or(line, str::trim_start) == expected
    })
}

/// Every log line of the executions' statuses.
fn logs_of(executions: &[Json]) -> Vec<Json> {
    executions
        .iter()
        .flat_map(|row| {
            row.get("status")
                .filter(|s| !is_falsy(s))
                .and_then(|s| s.get("logs"))
                .filter(|l| !is_falsy(l))
                .and_then(Json::as_array)
                .cloned()
                .unwrap_or_default()
        })
        .collect()
}

/// The results events the executions stored.
fn stored_results(executions: &[Json]) -> Vec<Json> {
    executions
        .iter()
        .filter_map(|row| {
            row.get("results_event_id")
                .filter(|id| !is_falsy(id))
                .cloned()
        })
        .collect()
}

/// A tally session's `execution_status` once it ended.
const TALLY_ENDED: [&str; 3] = ["SUCCESS", TALLY_FAILED, "CANCELLED"];
/// How long "the tally stores no results" watches a session that has not ended.
const NO_RESULTS_SETTLE_SECS: u64 = 30;

fn log_text(entry: &Json) -> String {
    entry
        .get("log_text")
        .filter(|t| !is_falsy(t))
        .map(py::str)
        .unwrap_or_default()
}

/// Whether one log line refuses `area_id` with every text of `texts`.
fn log_refuses_area(logs: &[Json], area_id: &str, texts: &[String]) -> bool {
    logs.iter().map(log_text).any(|line| {
        line.contains(&format!("area {area_id} "))
            && texts.iter().all(|t| line.contains(t.as_str()))
    })
}

/// A canonical CSV paper count of `ballots` valid, unblank ballots carrying
/// `candidate_votes` marks (external id -> marks).
fn import_csv(
    channel: &str,
    area_name: &str,
    contest: &str,
    candidate_votes: &[(String, i64)],
    ballots: i64,
) -> Result<String, Failure> {
    if !IMPORT_CHANNELS.contains(&channel) {
        return Err(value_error(format!(
            "{channel} is not a paper count channel"
        )));
    }
    if ballots < 1 {
        return Err(value_error("A paper count needs at least one ballot"));
    }
    let key = format!("{channel},{area_name},{contest}");
    let mut lines = vec![IMPORT_CSV_HEADER.to_string()];
    lines.extend(
        candidate_votes
            .iter()
            .map(|(candidate, votes)| format!("{key},candidate_votes,{candidate},{votes}")),
    );
    lines.extend(
        ["total_blank_votes", "implicit_invalid", "explicit_invalid"]
            .iter()
            .map(|field| format!("{key},{field},,0")),
    );
    lines.extend(
        ["total_valid_votes", "total_votes", "census"]
            .iter()
            .map(|field| format!("{key},{field},,{ballots}")),
    );
    Ok(lines.join("\n") + "\n")
}

/// The JSON step-cli prints after one of its success lines.
fn json_after(output: &str, marker: &str) -> Result<Json, Failure> {
    let Some((_, rest)) = output.split_once(marker) else {
        return Err(assertion(format!(
            "step-cli printed no {}:\n{}",
            py::repr_str(marker),
            py::tail(output, 800)
        )));
    };
    let Some(start) = rest.find('{') else {
        return Err(assertion(format!(
            "step-cli printed no JSON after {}:\n{}",
            py::repr_str(marker),
            py::tail(output, 800)
        )));
    };
    py::json_loads(&rest[start..])
}

// ----- The library ------------------------------------------------------------------------------

/// What a shared event's later cases adopt.
struct Shared {
    election: BatteryElection,
    area_ids: IndexMap<String, Json>,
    area_names: IndexMap<String, String>,
}

thread_local! {
    static SHARED: RefCell<HashMap<String, Shared>> = RefCell::new(HashMap::new());
    static SHARED_FAILURES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

#[derive(Default)]
struct TallyStack {
    base: BatteryElection,
    area_names: IndexMap<String, String>,
    area_ids: IndexMap<String, Json>,
    area_template: Option<Json>,
    voter_areas: VoterAreas,
    vote_weights: IndexMap<String, i64>,
    delegations: Vec<(i64, i64)>,
    sheets: HashMap<String, Json>,
    session: Option<String>,
    background: Option<Background>,
    preview: Option<Json>,
    import_id: Option<Json>,
    ceremony: Option<String>,
}

impl Battery for TallyStack {
    fn battery(&mut self) -> &mut BatteryElection {
        &mut self.base
    }
}

impl Library for TallyStack {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn end_test(&mut self, ctx: &mut Ctx<'_>) {
        super::evidence::capture_test(ctx, self.base.event.as_deref());
        self.base.cleanup();
    }

    fn close(&mut self) {
        self.base.cleanup();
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

/// `_equal` on a settings read, where a missing value is `settings.MISSING`.
fn equal_read(actual: Option<&Json>, expected: &Json, description: &str) -> Result<(), Failure> {
    match actual {
        Some(actual) => equal(actual, expected, description),
        None => Err(assertion(format!(
            "{description}: expected {}, got <object object>",
            py::repr(expected)
        ))),
    }
}

/// `_counts`: `Alice 3, Bob 2` or keyword arguments, as name -> whole number.
fn counts_text(text: &str) -> Result<Json, Failure> {
    let mut found = Map::new();
    for (index, item) in text.split(',').enumerate() {
        let item = item.trim();
        let Some((name, value)) = item.rsplit_once(' ') else {
            return Err(value_error(format!(
                "dictionary update sequence element #{index} has length 1; 2 is required"
            )));
        };
        found.insert(
            name.to_string(),
            json!(py::int(&Value::Str(value.to_string()))?),
        );
    }
    Ok(Json::Object(found))
}

fn counts_kwargs(args: &Args) -> Result<Json, Failure> {
    let mut found = Map::new();
    for (name, value) in &args.kwargs {
        found.insert(name.clone(), json!(py::int(value)?));
    }
    Ok(Json::Object(found))
}

fn kwargs_json(args: &Args) -> Map<String, Json> {
    args.kwargs
        .iter()
        .map(|(name, value)| (name.clone(), py::from_value(value)))
        .collect()
}

fn subset(actual: &Map<String, Json>, expected: &Map<String, Json>) -> Result<Json, Failure> {
    let mut chosen = Map::new();
    for key in expected.keys() {
        chosen.insert(
            key.clone(),
            actual.get(key).cloned().ok_or_else(|| py::key_error(key))?,
        );
    }
    Ok(Json::Object(chosen))
}

fn sorted_strings(mut items: Vec<String>) -> Json {
    items.sort();
    json!(items)
}

fn shown(map: &Map<String, Json>) -> String {
    py::repr(&Json::Object(map.clone()))
}

impl TallyStack {
    fn event(&self) -> Result<String, Failure> {
        self.base.event()
    }

    fn contest(&self) -> Result<String, Failure> {
        self.base
            .contest
            .clone()
            .ok_or_else(|| Failure::fail("TypeError: the event has no single contest"))
    }

    fn admin() -> Result<Hasura, Failure> {
        Hasura::admin()
    }

    fn results(&self) -> Result<&Json, Failure> {
        self.base
            .results
            .as_ref()
            .ok_or_else(|| Failure::fail("TypeError: 'NoneType' object is not subscriptable"))
    }

    fn area_id(&self, area: &str) -> Result<Json, Failure> {
        self.area_ids
            .get(area)
            .cloned()
            .ok_or_else(|| py::key_error(area))
    }

    fn name_of(&self, candidate: &Json) -> Result<Json, Failure> {
        let id = py::str(candidate);
        self.base
            .names
            .get(&id)
            .cloned()
            .ok_or_else(|| py::key_error(&id))
    }

    fn area_name(&self, area_id: &Json) -> Json {
        self.area_ids
            .iter()
            .rev()
            .find(|(_, id)| *id == area_id)
            .map_or_else(|| area_id.clone(), |(name, _)| json!(name))
    }

    fn outcome(&self) -> Result<&Outcome, Failure> {
        self.base.last_outcome.as_ref().ok_or_else(|| {
            Failure::fail("AttributeError: 'NoneType' object has no attribute 'accepted'")
        })
    }

    fn check(&mut self, ctx: &mut Ctx<'_>, args: &[&str]) -> Result<(i32, String), Failure> {
        self.base.step(ctx, args, false)
    }

    fn close_voting(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        if self.base.election_statuses()?.get("voting_status") != Some(&json!("CLOSED")) {
            self.base.set_event_voting(ctx, "CLOSED")?;
        }
        Ok(())
    }

    // ----- Fixture authoring --------------------------------------------------------------------

    fn mayoral_election(&mut self, algorithm: &str) -> Result<(), Failure> {
        self.base.new_event(0)?;
        self.base
            .set_fixture_setting("contest", "counting_algorithm", py::literal(algorithm))?;
        if algorithm == "instant-runoff" {
            self.base
                .set_fixture_setting("contest", "voting_type", py::literal("preferential"))?;
            self.base
                .set_fixture_setting("contest", "max_votes", py::literal("3"))?;
        }
        self.area_template = Some(self.base.document["areas"][0].clone());
        self.base.document["areas"] = json!([]);
        self.base.document["area_contests"] = json!([]);
        Ok(())
    }

    fn add_area(&mut self, name: &str, parent: Option<&str>) -> Result<(), Failure> {
        let mut area = self.area_template.clone().ok_or_else(|| {
            Failure::fail("AttributeError: 'TallyStack' object has no attribute 'area_template'")
        })?;
        let parent_id = match parent {
            Some(parent) => json!(self
                .area_names
                .get(parent)
                .ok_or_else(|| py::key_error(parent))?),
            None => Json::Null,
        };
        let id = py::uuid4();
        area["id"] = json!(id);
        area["name"] = json!(name);
        area["description"] = json!(format!("{name} ward"));
        area["parent_id"] = parent_id;
        let document = &mut self.base.document;
        py::at_mut(document, "areas")?
            .as_array_mut()
            .into_iter()
            .for_each(|areas| areas.push(area.clone()));
        let contest = py::single(document["contests"].as_array().cloned().unwrap_or_default())?;
        let link = json!({"id": py::uuid4(), "area_id": id, "contest_id": contest["id"]});
        py::at_mut(document, "area_contests")?
            .as_array_mut()
            .into_iter()
            .for_each(|links| links.push(link.clone()));
        self.area_names.insert(name.to_string(), id);
        self.base
            .overlay
            .push(("area".into(), "name".into(), Some(json!(name))));
        Ok(())
    }

    fn flat_areas(&mut self) -> Result<(), Failure> {
        self.add_area("North", None)?;
        self.add_area("South", None)
    }

    fn nested_areas(&mut self) -> Result<(), Failure> {
        self.add_area("Region", None)?;
        self.add_area("North", Some("Region"))?;
        self.add_area("South", Some("Region"))
    }

    fn fixture_area(&mut self, name: &str) -> Result<&mut Json, Failure> {
        let areas = py::at_mut(&mut self.base.document, "areas")?
            .as_array_mut()
            .ok_or_else(|| Failure::fail("TypeError: areas"))?;
        let mut found: Vec<&mut Json> = areas
            .iter_mut()
            .filter(|area| area.get("name") == Some(&json!(name)))
            .collect();
        if found.len() != 1 {
            return Err(value_error(py::unpack_message(1, found.len())));
        }
        Ok(found.remove(0))
    }

    fn area_setting(&mut self, name: &str, path: &str, value: &str) -> Result<(), Failure> {
        let value = py::literal(value);
        settings::write(self.fixture_area(name)?, path, Some(&value))?;
        self.base
            .overlay
            .push((format!("area {name}"), path.to_string(), Some(value)));
        Ok(())
    }

    fn area_weight(&mut self, area: &str, weight: i64) -> Result<(), Failure> {
        self.base.set_fixture_setting(
            "event",
            "presentation.weighted_voting_policy",
            py::literal("areas-weighted-voting"),
        )?;
        self.area_setting(area, "annotations", &py::dumps(&json!({"weight": weight})))
    }

    fn seeded_background(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        let seed = match ctx.variable(SEED_VARIABLE) {
            Some(value) => py::int(&value)?,
            None => DEFAULT_SEED,
        };
        let chosen = background(seed);
        if chosen.iter().any(|(path, value)| {
            *path == "presentation.allow_early_voting" && *value == Some("allow_early_voting")
        }) {
            self.base.set_fixture_setting(
                "event",
                "voting_channels.early_voting",
                py::literal("true"),
            )?;
        }
        for area in ["North", "South"] {
            for (path, value) in &chosen {
                if let Some(value) = value {
                    self.area_setting(area, path, value)?;
                }
            }
        }
        ctx.info(format!(
            "Background seed {seed}: {}\nReplay: {}",
            describe(&chosen),
            replay_command(seed)
        ));
        self.background = Some(chosen);
        Ok(())
    }

    fn stored_background(&self) -> Result<(), Failure> {
        let rows = self.base.stored_rows(
            "area",
            "name type description labels annotations presentation",
        )?;
        let chosen = self.background.as_ref().ok_or_else(|| {
            Failure::fail("AttributeError: 'TallyStack' object has no attribute 'background'")
        })?;
        for area in ["North", "South"] {
            let row = py::single(
                rows.iter()
                    .filter(|r| r.get("name") == Some(&json!(area)))
                    .cloned()
                    .collect(),
            )?;
            for (path, value) in chosen {
                let expected = value.map_or(Json::Null, py::literal);
                equal_read(
                    settings::read(&row, path)?.as_ref(),
                    &expected,
                    &format!("Stored {path} of {area}"),
                )?;
            }
        }
        Ok(())
    }

    // ----- Events shared by read-only cases of one suite ----------------------------------------

    fn author_shared(&mut self, name: &str) -> Result<bool, Failure> {
        self.mayoral_election("plurality-at-large")?;
        match name {
            "authored areas" => {
                self.flat_areas()?;
                self.area_setting("North", "type", "ward")?;
                self.area_setting("North", "labels", r#"{"district": "north"}"#)?;
                self.area_setting(
                    "North",
                    "annotations",
                    r#"{"weight": 3, "tally_operation": "process-ballots-all"}"#,
                )?;
                self.area_setting(
                    "South",
                    "annotations",
                    r#"{"tally_operation": "skip-candidate-results"}"#,
                )?;
                self.base.set_fixture_setting(
                    "event",
                    "voting_channels.early_voting",
                    py::literal("true"),
                )?;
                self.area_setting(
                    "North",
                    "presentation.allow_early_voting",
                    "allow_early_voting",
                )?;
                self.area_setting(
                    "South",
                    "presentation.allow_early_voting",
                    "no_early_voting",
                )?;
                self.base.set_fixture_setting(
                    "contest",
                    "presentation.over_vote_policy",
                    py::literal("not-allowed-with-msg-and-disable"),
                )?;
            }
            "nested areas" => self.nested_areas()?,
            "over-votes allowed" => {
                self.flat_areas()?;
                self.base.set_fixture_setting(
                    "contest",
                    "presentation.over_vote_policy",
                    py::literal("allowed"),
                )?;
            }
            "receipts signed by the ballot box" => {
                self.flat_areas()?;
                self.base.set_fixture_setting(
                    "event",
                    "presentation.receipts.policy",
                    py::literal("signed-by-ballot-box"),
                )?;
            }
            _ => {
                return Err(value_error(format!(
                    "No shared event named {}",
                    py::repr_str(name)
                )))
            }
        }
        Ok(name != "nested areas")
    }

    fn shared_event(&mut self, ctx: &mut Ctx<'_>, name: &str) -> Result<(), Failure> {
        if let Some(reason) = SHARED_FAILURES.with(|failures| failures.borrow().get(name).cloned())
        {
            return Err(assertion(format!(
                "The shared {} event could not be prepared: {reason}",
                py::repr_str(name)
            )));
        }
        if SHARED.with(|shared| shared.borrow().contains_key(name)) {
            let (area_ids, area_names) = SHARED.with(|shared| -> Result<_, Failure> {
                let shared = shared.borrow();
                let entry = &shared[name];
                self.base.adopt(&entry.election)?;
                Ok((entry.area_ids.clone(), entry.area_names.clone()))
            })?;
            self.area_ids = area_ids;
            self.area_names = area_names;
            ctx.info(format!(
                "Reusing the shared {} event:\n{}",
                py::repr_str(name),
                self.base.overlay_text()
            ));
            return Ok(());
        }
        let prepared = (|| {
            let publish = self.author_shared(name)?;
            self.import_event(ctx)?;
            if publish {
                self.base.key_ceremony(ctx)?;
                self.base.publish(ctx)?;
            }
            Ok(())
        })();
        if let Err(failure) = prepared {
            SHARED_FAILURES.with(|failures| {
                failures
                    .borrow_mut()
                    .insert(name.to_string(), described(&failure))
            });
            return Err(failure);
        }
        let base = &self.base;
        let election = BatteryElection {
            tag: base.tag.clone(),
            document: base.document.clone(),
            overlay: base.overlay.clone(),
            event: base.event.clone(),
            elections: base.elections.clone(),
            voters: base.voters.clone(),
            electorate: base.electorate,
            contest: base.contest.clone(),
            names: base.names.clone(),
            ..BatteryElection::default()
        };
        let entry = Shared {
            election,
            area_ids: self.area_ids.clone(),
            area_names: self.area_names.clone(),
        };
        SHARED.with(|shared| shared.borrow_mut().insert(name.to_string(), entry));
        ctx.info(format!(
            "Prepared the shared {} event:\n{}",
            py::repr_str(name),
            self.base.overlay_text()
        ));
        Ok(())
    }

    // ----- Import with an area-by-area census ---------------------------------------------------

    fn import_event(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        if !self.delegations.is_empty() {
            declare_profile_attribute(
                py::at_mut(&mut self.base.document, "keycloak_event_realm")?,
                DELEGATE_COLUMN,
            )?;
        }
        if !self.vote_weights.is_empty() {
            declare_profile_attribute(
                py::at_mut(&mut self.base.document, "keycloak_event_realm")?,
                VOTE_WEIGHT_COLUMN,
            )?;
        }
        let (status, output) = self.base.import(ctx)?;
        if status != 0 || ERROR_LINE.is_match(&output) {
            return Err(assertion(format!(
                "The import was refused:\n{}",
                py::tail(&output, 1500)
            )));
        }
        let event = StepCli::last_id(&output)?;
        self.base.portal = Some(Portal::new(&event)?);
        self.base.event = Some(event);
        self.base.elections = self.base.stored_rows("election", "id external_id")?;
        let election = py::single(self.base.elections.clone())?;
        let contest = py::single(self.base.stored_rows("contest", "id")?)?;
        self.base.contest = Some(py::str(py::at(&contest, "id")?));
        let candidates = self.base.stored_rows("candidate", "id presentation")?;
        self.base.names = candidates
            .iter()
            .map(|row| {
                Ok((
                    py::str(py::at(row, "id")?),
                    english_name(row).unwrap_or(Json::Null),
                ))
            })
            .collect::<Result<_, Failure>>()?;
        self.area_ids = IndexMap::new();
        for row in self.base.stored_rows("area", "id name")? {
            self.area_ids
                .insert(py::str(py::at(&row, "name")?), py::at(&row, "id")?.clone());
        }
        equal(
            &sorted_strings(self.area_ids.keys().cloned().collect()),
            &sorted_strings(self.area_names.keys().cloned().collect()),
            "Imported areas",
        )?;
        self.base.voters = Vec::new();
        if !self.voter_areas.is_empty() {
            self.import_census(ctx, &py::str(py::at(&election, "external_id")?))?;
        }
        Ok(())
    }

    fn import_census(
        &mut self,
        ctx: &mut Ctx<'_>,
        election_external_id: &str,
    ) -> Result<(), Failure> {
        let path = self.base.cli()?.directory.join("census.csv");
        let (header, rows) = census_rows(
            &self.base.tag,
            &self.voter_areas,
            election_external_id,
            &self.vote_weights,
            &self.delegations,
        )?;
        let written = (|| -> Result<(), csv::Error> {
            let mut writer = csv::WriterBuilder::new()
                .terminator(csv::Terminator::CRLF)
                .from_path(&path)?;
            writer.write_record(&header)?;
            for row in &rows {
                writer.write_record(row)?;
            }
            writer.flush()?;
            Ok(())
        })();
        written.map_err(|error| client::named("OSError", error))?;
        self.base.voters = rows.iter().map(|row| row[0].clone()).collect();
        let event = self.event()?;
        let path = path.to_string_lossy().into_owned();
        self.base.step(
            ctx,
            &[
                "import-voters",
                "--election-event-id",
                &event,
                "--file-path",
                &path,
                "--is-local",
            ],
            true,
        )?;
        let weights = if self.vote_weights.is_empty() {
            String::new()
        } else {
            let items: Vec<String> = self
                .vote_weights
                .iter()
                .map(|(area, weight)| format!("{}: {weight}", py::repr_str(area)))
                .collect();
            format!(" with vote weights {{{}}}", items.join(", "))
        };
        ctx.info(format!(
            "Imported {} synthetic voters into their areas{weights}.",
            self.base.voters.len()
        ));
        Ok(())
    }

    // ----- Voting -------------------------------------------------------------------------------

    fn cast_preferences(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        let ranked =
            self.base.stored("contest", "counting_algorithm")? == Some(json!("instant-runoff"));
        let voters = self.voter_areas.clone();
        for (index, (_, preference)) in voters.iter().enumerate() {
            let Some(preference) = preference else {
                continue;
            };
            let marks: Vec<String> = if ranked {
                preference.clone()
            } else {
                preference.iter().take(1).cloned().collect()
            };
            let outcome = self.cast_ranked(ctx, index as i64 + 1, &marks)?;
            if !outcome.accepted {
                return Err(assertion(outcome.describe()));
            }
        }
        ctx.info(format!(
            "{} voters cast their ballots.",
            self.voter_areas.len() - self.delegations.len()
        ));
        Ok(())
    }

    fn cast_ranked(
        &mut self,
        ctx: &mut Ctx<'_>,
        number: i64,
        marks: &[String],
    ) -> Result<Outcome, Failure> {
        let (files, _) = self.base.voter_files(ctx, number)?;
        let mine = self.base.of_election(files)?;
        if mine.len() != 1 {
            return Err(assertion(format!(
                "Voter {number} sees {} published ballots",
                mine.len()
            )));
        }
        let (style, _) = Portal::ballot_style(&mine[0])?;
        let contest = py::single(
            py::at(&style, "contests")?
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
            names.push((id, voting::candidate_name(candidate)));
        }
        let choices: Vec<Json> = names
            .iter()
            .map(|(id, name)| {
                let selected = marks
                    .iter()
                    .position(|mark| json!(mark) == *name)
                    .map_or(-1, |index| index as i64);
                json!({"id": id, "selected": selected, "write_in_text": null})
            })
            .collect();
        let selections = json!([{
            "contest_id": py::at(&contest, "id")?, "is_explicit_invalid": false, "is_decline_to_vote": false,
            "is_blank_ballot": false, "invalid_errors": [], "invalid_alerts": [], "choices": choices,
        }]);
        let finished = voting::run_encrypt(ctx, self.base.cli()?, &style, &selections, Some(300))?;
        if finished.code != 0 {
            return Err(assertion(format!(
                "Encrypting voter {number}'s ballot failed:\n{}",
                py::tail(&finished.stderr, 800)
            )));
        }
        let ballot = py::splitlines(finished.stdout.trim())
            .last()
            .and_then(|line| serde_json::from_str::<Json>(line).ok())
            .filter(Json::is_object)
            .ok_or_else(|| {
                assertion(format!(
                    "Encrypting voter {number}'s ballot printed no ballot record"
                ))
            })?;
        let token = self
            .base
            .tokens
            .get(&number)
            .cloned()
            .ok_or_else(|| Failure::fail(format!("KeyError: {number}")))?;
        let (receipt, errors) = Portal::cast(&token, &ballot)?;
        let refused = errors.as_ref().is_some_and(|e| !is_falsy(e));
        let action = format!("Voter {number}'s ballot");
        let Some(receipt) = receipt.filter(|receipt| !refused && !is_falsy(receipt)) else {
            let text = py::dumps(errors.as_ref().unwrap_or(&Json::Null));
            return Ok(Outcome::new(action, false, "", &py::head(&text, 300)));
        };
        equal(
            py::at(&receipt, "ballot_id")?,
            py::at(&ballot, "ballotId")?,
            "Receipt ballot ID",
        )?;
        Ok(Outcome::new(action, true, "", ""))
    }

    // ----- Tally sheets -------------------------------------------------------------------------

    fn sheet_content(&self, area: &str, votes: &Json) -> Result<Json, Failure> {
        let total: i64 = votes
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(_, v)| v.as_i64())
            .sum();
        let mut results = Map::new();
        for (name, count) in votes.as_object().into_iter().flatten() {
            let id = self
                .base
                .names
                .iter()
                .rev()
                .find(|(_, known)| **known == json!(name))
                .map(|(id, _)| id.clone())
                .ok_or_else(|| py::key_error(name))?;
            results.insert(
                id.clone(),
                json!({"candidate_id": id, "total_votes": count}),
            );
        }
        Ok(json!({
            "area_id": self.area_id(area)?, "contest_id": self.contest()?, "total_votes": total,
            "total_valid_votes": total,
            "invalid_votes": {"total_invalid": 0, "implicit_invalid": 0, "explicit_invalid": 0},
            "total_blank_votes": 0, "census": total, "candidate_results": results,
        }))
    }

    fn enter_sheet(
        &mut self,
        ctx: &mut Ctx<'_>,
        label: &str,
        area: &str,
        channel: &str,
        content: &Json,
    ) -> Result<Option<Json>, Failure> {
        let path = self
            .base
            .cli()?
            .directory
            .join(format!("sheet-{label}.json"));
        std::fs::write(&path, py::dumps(content))
            .map_err(|error| client::named("OSError", error))?;
        let before: Vec<Json> = self
            .stored_sheets()?
            .iter()
            .map(|row| row["id"].clone())
            .collect();
        let (event, area_id, contest) = (
            self.event()?,
            py::str(&self.area_id(area)?),
            self.contest()?,
        );
        let path = path.to_string_lossy().into_owned();
        let (status, output) = self.check(
            ctx,
            &[
                "tally-sheet",
                "create",
                "--election-event-id",
                &event,
                "--area-id",
                &area_id,
                "--contest-id",
                &contest,
                "--channel",
                channel,
                "--content-file",
                &path,
            ],
        )?;
        if status != 0 || ERROR_LINE.is_match(&output) {
            self.base.last_outcome = Some(Outcome::new(
                format!("Tally sheet {label}"),
                false,
                "",
                &py::tail(&output, 600),
            ));
            return Ok(None);
        }
        let new = py::single(
            self.stored_sheets()?
                .into_iter()
                .filter(|row| !before.contains(&row["id"]))
                .collect(),
        )?;
        let id = new["id"].clone();
        self.sheets.insert(label.to_string(), id.clone());
        self.base.last_outcome = Some(Outcome::new(format!("Tally sheet {label}"), true, "", ""));
        Ok(Some(id))
    }

    fn stored_sheets(&self) -> Result<Vec<Json>, Failure> {
        Ok(Self::admin()?.rows(
            "query ($event: uuid!) {
              rows: sequent_backend_tally_sheet(where: {election_event_id: {_eq: $event}},
                order_by: {created_at: asc}) {
                id area_id contest_id channel status version content import_id
                reviewed_at reviewed_by_user_id deleted_at
              }
            }",
            json!({"event": self.event()?}),
        )?)
    }

    fn sheet_row(&self, label: &str) -> Result<Json, Failure> {
        let id = self
            .sheets
            .get(label)
            .cloned()
            .ok_or_else(|| py::key_error(label))?;
        py::single(
            self.stored_sheets()?
                .into_iter()
                .filter(|row| row["id"] == id)
                .collect(),
        )
    }

    fn review(&mut self, ctx: &mut Ctx<'_>, label: &str, status: &str) -> Result<(), Failure> {
        let event = self.event()?;
        let sheet = py::str(self.sheets.get(label).ok_or_else(|| py::key_error(label))?);
        let (code, output) = self.check(
            ctx,
            &[
                "tally-sheet",
                "review",
                "--election-event-id",
                &event,
                "--tally-sheet-id",
                &sheet,
                "--status",
                status,
            ],
        )?;
        let failure = review_failure(code, &output);
        self.base.last_outcome = Some(Outcome::new(
            format!("Review of tally sheet {label}"),
            failure.is_none(),
            "",
            failure.as_deref().unwrap_or(""),
        ));
        Ok(())
    }

    fn refused_mentioning(&self, ctx: &mut Ctx<'_>, text: &str) -> Result<(), Failure> {
        match &self.base.last_outcome {
            Some(outcome) if !outcome.accepted && outcome.message.contains(text) => {
                ctx.info(outcome.describe());
                Ok(())
            }
            other => Err(assertion(format!(
                "Expected a refusal mentioning {}; {}",
                py::repr_str(text),
                other
                    .as_ref()
                    .map_or_else(|| "nothing was requested".to_string(), Outcome::describe)
            ))),
        }
    }

    fn preview(&self) -> Result<&Json, Failure> {
        self.preview.as_ref().ok_or_else(|| {
            Failure::fail("AttributeError: 'TallyStack' object has no attribute 'preview'")
        })
    }

    fn import_id(&self) -> Result<&Json, Failure> {
        self.import_id.as_ref().ok_or_else(|| {
            Failure::fail("AttributeError: 'TallyStack' object has no attribute 'import_id'")
        })
    }

    // ----- Tally --------------------------------------------------------------------------------

    fn start_tally(
        &mut self,
        ctx: &mut Ctx<'_>,
        configuration: Option<Map<String, Json>>,
    ) -> Result<Option<String>, Failure> {
        self.base.wait_for_ballot_box_seals(ctx, 600)?;
        let event = self.event()?;
        match configuration {
            None => {
                let (status, output) = self.check(
                    ctx,
                    &[
                        "start-tally",
                        "--election-event-id",
                        &event,
                        "--tally-type",
                        "ELECTORAL_RESULTS",
                    ],
                )?;
                if status != 0 || ERROR_LINE.is_match(&output) {
                    self.base.last_outcome = Some(Outcome::new(
                        "Starting the tally",
                        false,
                        "",
                        &py::tail(&output, 800),
                    ));
                    return Ok(None);
                }
                self.session = Some(StepCli::last_id(&output)?);
            }
            Some(configuration) => {
                let result = admin_user()?.execute(
                    "mutation ($event: uuid!, $elections: [uuid!]!, $configuration: jsonb) {
                  create_tally_ceremony(election_event_id: $event, election_ids: $elections,
                    configuration: $configuration, tally_type: \"ELECTORAL_RESULTS\") { tally_session_id }
                }",
                    json!({"event": event, "elections": [self.base.election()?], "configuration": configuration}),
                )?;
                if let Some(errors) = result.get("errors").filter(|e| !is_falsy(e)) {
                    self.base.last_outcome = Some(Outcome::new(
                        "Starting the tally",
                        false,
                        "",
                        &py::dumps(errors),
                    ));
                    return Ok(None);
                }
                let session = py::at(
                    py::at(py::at(&result, "data")?, "create_tally_ceremony")?,
                    "tally_session_id",
                )?;
                self.session = Some(py::str(session));
            }
        }
        self.base.last_outcome = Some(Outcome::new("Starting the tally", true, "", ""));
        Ok(self.session.clone())
    }

    fn session(&self) -> Result<String, Failure> {
        self.session
            .clone()
            .ok_or_else(|| Failure::fail("No tally session was started in this case"))
    }

    fn start_or_fail(
        &mut self,
        ctx: &mut Ctx<'_>,
        configuration: Option<Map<String, Json>>,
    ) -> Result<(), Failure> {
        self.close_voting(ctx)?;
        if self.start_tally(ctx, configuration)?.is_none() {
            return Err(assertion(self.outcome()?.describe()));
        }
        Ok(())
    }

    fn finish_tally(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        let session = self.session()?;
        self.base.completed(
            ctx,
            "sequent_backend_tally_session",
            &session,
            "Electoral results tally",
            900,
        )?;
        let admin = Self::admin()?;
        let execution = py::single(admin.rows(
            "query ($session: uuid!) {
              rows: sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $session},
                results_event_id: {_is_null: false}}, order_by: {current_message_id: desc}, limit: 1) { results_event_id }
            }",
            json!({"session": session}),
        )?)?;
        self.base.results = Some(admin.query(
            "query ($result: uuid!, $contest: uuid!) {
              contests: sequent_backend_results_contest(where: {results_event_id: {_eq: $result}, contest_id: {_eq: $contest}}) {
                total_votes total_valid_votes counting_algorithm
              }
              candidates: sequent_backend_results_contest_candidate(where: {results_event_id: {_eq: $result}, contest_id: {_eq: $contest}}) {
                candidate_id cast_votes winning_position
              }
              areas: sequent_backend_results_area_contest_candidate(where: {results_event_id: {_eq: $result}, contest_id: {_eq: $contest}}) {
                area_id candidate_id cast_votes
              }
              area_contests: sequent_backend_results_area_contest(where: {results_event_id: {_eq: $result}, contest_id: {_eq: $contest}}) {
                area_id total_valid_votes
              }
            }",
            json!({"result": py::at(&execution, "results_event_id")?, "contest": self.contest()?}),
        )?);
        Ok(())
    }

    fn executions(&self) -> Result<Vec<Json>, Error> {
        let session = self.session()?;
        Self::admin()?.rows(
            "query ($session: uuid!) {
              rows: sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $session}},
                order_by: {current_message_id: desc}) { status results_event_id }
            }",
            json!({"session": session}),
        )
    }

    fn wait_for_log(
        &self,
        ctx: &mut Ctx<'_>,
        description: &str,
        failure: &str,
        matches: impl Fn(&[Json]) -> bool,
    ) -> Result<(), Failure> {
        let waited = wait_until(
            ctx,
            description,
            |_| {
                let session = self.session_row("execution_status")?;
                let executions = self.executions()?;
                if matches(&logs_of(&executions)) {
                    return Ok(Some(()));
                }
                match session.get("execution_status").and_then(Json::as_str) {
                    Some(TALLY_FAILED) => Err(Error::Fail(assertion(format!(
                        "{failure}: the tally failed: {}",
                        tally_failure(executions.first().and_then(|row| row.get("status")))
                    )))),
                    // An ended session logs nothing more.
                    Some(ended) if TALLY_ENDED.contains(&ended) => Err(Error::Fail(assertion(
                        format!("{failure}: the tally ended {ended} without that log"),
                    ))),
                    _ => Ok(None),
                }
            },
            900,
            5.0,
        );
        match waited {
            Ok(()) => Ok(()),
            Err(error) => match timeout_text(&error) {
                Some(text) => Err(assertion(format!("{failure}: {text}"))),
                None => Err(error),
            },
        }
    }

    /// "the tally stores no results": the session must store no results event
    /// until it ends, or for [`NO_RESULTS_SETTLE_SECS`] while it stays held, and
    /// must not end in SUCCESS.
    fn holds_no_results(&self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        let waited = wait_until(
            ctx,
            "the held tally session to end",
            |_| Ok(self.held_without_results()?),
            NO_RESULTS_SETTLE_SECS,
            3.0,
        );
        match waited {
            Ok(status) => {
                ctx.info(format!("The tally session ended {status} without results."));
                Ok(())
            }
            Err(failure) if timeout_text(&failure).is_some() => {
                // A read that failed during the window must not pass for a held session.
                self.held_without_results()?;
                ctx.info(format!(
                    "The tally session stayed held for {NO_RESULTS_SETTLE_SECS} s without results."
                ));
                Ok(())
            }
            Err(failure) => Err(failure),
        }
    }

    /// The session's status once it ended, `None` while it is held; a failure
    /// when it stored results or ended in SUCCESS.
    fn held_without_results(&self) -> Result<Option<String>, Failure> {
        let session = self.session_row("execution_status")?;
        let stored = stored_results(&self.executions()?);
        equal(
            &Json::Array(stored),
            &json!([]),
            "Results events of the tally session",
        )?;
        let status = session
            .get("execution_status")
            .cloned()
            .unwrap_or(Json::Null);
        if status == json!("SUCCESS") {
            return Err(assertion("The held tally session reports SUCCESS"));
        }
        Ok(TALLY_ENDED
            .iter()
            .any(|ended| status == json!(ended))
            .then(|| py::str(&status)))
    }

    fn session_row(&self, fields: &str) -> Result<Json, Failure> {
        py::single(Self::admin()?.rows(
            &format!("query ($id: uuid!) {{ rows: sequent_backend_tally_session(where: {{id: {{_eq: $id}}}}) {{ {fields} }} }}"),
            json!({"id": self.session()?}),
        )?)
    }

    // ----- Stored results -----------------------------------------------------------------------

    fn result_rows(&self, key: &str) -> Result<Vec<Json>, Failure> {
        Ok(py::at(self.results()?, key)?
            .as_array()
            .cloned()
            .unwrap_or_default())
    }

    fn area_rows(
        &self,
        ctx: &mut Ctx<'_>,
        area: &str,
    ) -> Result<IndexMap<String, Vec<Json>>, Failure> {
        let id = self.area_id(area)?;
        let mut found: IndexMap<String, Vec<Json>> = IndexMap::new();
        for row in self
            .result_rows("areas")?
            .iter()
            .filter(|row| row["area_id"] == id)
        {
            let name = py::str(&self.name_of(&row["candidate_id"])?);
            found
                .entry(name)
                .or_default()
                .push(row["cast_votes"].clone());
        }
        ctx.info(format!(
            "Stored result rows for {area}: {}",
            py::repr(&rows_json(&found))
        ));
        Ok(found)
    }

    // ----- Key ceremonies -----------------------------------------------------------------------

    fn ceremony(&self) -> Result<String, Failure> {
        self.ceremony.clone().ok_or_else(|| {
            Failure::fail("AttributeError: 'TallyStack' object has no attribute 'ceremony'")
        })
    }

    fn ceremony_row(&self) -> Result<Json, Failure> {
        py::single(Self::admin()?.rows(
            "query ($id: uuid!) { rows: sequent_backend_keys_ceremony(where: {id: {_eq: $id}}) {
              trustee_ids execution_status status } }",
            json!({"id": self.ceremony()?}),
        )?)
    }

    fn area_style(&self, area: &str) -> Result<Json, Failure> {
        let id = self.area_id(area)?;
        let styles: Vec<Json> = self
            .base
            .published_styles()?
            .into_iter()
            .filter(|style| style.get("area_id") == Some(&id))
            .collect();
        if styles.len() != 1 {
            return Err(assertion(format!(
                "Expected one published style for {area}, found {}",
                styles.len()
            )));
        }
        Ok(styles.into_iter().next().expect("one style"))
    }
}

/// The tenant administrator's own token, as step-cli obtains it.
fn admin_user() -> Result<Hasura, Failure> {
    let tokens = Keycloak::grant(
        &client::tenant_realm()?,
        "api-key-client",
        &client::env("ADMIN_USERNAME")?,
        &client::env("ADMIN_PASSWORD")?,
        Some(&client::env("API_KEY_CLIENT_SECRET")?),
    )?;
    Ok(Hasura::with_token(
        &py::str(py::at(&tokens, "access_token")?),
        None,
    ))
}

// ----- Keywords ---------------------------------------------------------------------------------

fn on(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut TallyStack, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    ctx.on::<TallyStack>(|me, ctx| f(me, ctx).map(|()| Value::None))
}

fn text(args: &Args, name: &str) -> Result<String, Failure> {
    args.string(name)
}

macro_rules! keyword {
    ($name:ident, |$me:ident, $ctx:ident, $args:ident| $body:expr) => {
        fn $name(ctx: &mut Ctx<'_>, $args: &Args) -> KwResult {
            on(ctx, |$me, $ctx| $body)
        }
    };
}

keyword!(kw_mayoral, |me, _c, args| me
    .mayoral_election(&text(args, "algorithm")?));
keyword!(kw_flat, |me, _c, _a| me.flat_areas());
keyword!(kw_nested, |me, _c, _a| me.nested_areas());
keyword!(kw_area_setting, |me, _c, args| me.area_setting(
    &text(args, "name")?,
    &text(args, "path")?,
    &text(args, "value")?
));
keyword!(kw_area_weight, |me, _c, args| me
    .area_weight(&text(args, "area")?, py::int(args.get("weight")?)?));
keyword!(kw_prefer, |me, _c, args| {
    let area = text(args, "area")?;
    for preference in &args.varargs {
        let order = preference
            .to_robot_string()
            .split('>')
            .map(|name| name.trim().to_string())
            .collect();
        me.voter_areas.push((area.clone(), Some(order)));
    }
    me.base.electorate = me.voter_areas.len();
    Ok(())
});
keyword!(kw_voter_weight, |me, _c, args| {
    let (area, weight) = (text(args, "area")?, py::int(args.get("weight")?)?);
    me.base.set_fixture_setting(
        "event",
        "presentation.weighted_voting_policy",
        py::literal("voters-weighted-voting"),
    )?;
    me.vote_weights.insert(area.clone(), weight);
    me.base.overlay.push((
        format!("voters of {area}"),
        "vote-weight".into(),
        Some(json!(weight)),
    ));
    Ok(())
});
keyword!(kw_delegator, |me, _c, args| {
    let (area, number) = (text(args, "area")?, py::int(args.get("number")?)?);
    me.voter_areas.push((area, None));
    me.base.electorate = me.voter_areas.len();
    me.delegations.push((me.base.electorate as i64, number));
    Ok(())
});
keyword!(kw_seeded, |me, ctx, _a| me.seeded_background(ctx));
keyword!(kw_stored_background, |me, _c, _a| me.stored_background());
keyword!(kw_shared, |me, ctx, args| me
    .shared_event(ctx, &text(args, "name")?));
keyword!(kw_import, |me, ctx, _a| me.import_event(ctx));
keyword!(kw_cast_preferences, |me, ctx, _a| me.cast_preferences(ctx));
keyword!(kw_external_ids, |me, _c, _a| {
    let document = &mut me.base.document;
    // (contest,) = self.document["contests"]
    let contests = py::list_mut(py::at_mut(document, "contests")?)?;
    if contests.len() != 1 {
        return Err(value_error(py::unpack_message(1, contests.len())));
    }
    py::set(&mut contests[0], "external_id", json!("mayor"))?;
    for candidate in py::list_mut(py::at_mut(document, "candidates")?)? {
        let name = match english_name(candidate) {
            Some(Json::String(name)) => name.to_lowercase(),
            other => {
                return Err(Failure::fail(format!(
                    "AttributeError: '{}' object has no attribute 'lower'",
                    other.as_ref().map_or("NoneType", py::type_name)
                )))
            }
        };
        py::set(candidate, "external_id", json!(name))?;
    }
    me.base.overlay.push((
        "contest and candidates".into(),
        "external_id".into(),
        Some(json!("mayor; alice, bob, carol")),
    ));
    Ok(())
});
keyword!(kw_preview_import, |me, ctx, args| {
    let (channel, area) = (text(args, "channel")?, text(args, "area")?);
    let ballots = py::int(args.get("ballots")?)?;
    let marks = args
        .kwargs
        .iter()
        .map(|(name, votes)| Ok((name.to_lowercase(), py::int(votes)?)))
        .collect::<Result<Vec<_>, Failure>>()?;
    let path = me.base.cli()?.directory.join("paper-count.csv");
    std::fs::write(
        &path,
        import_csv(&channel, &area, "mayor", &marks, ballots)?,
    )
    .map_err(|error| client::named("OSError", error))?;
    let (event, path) = (me.event()?, path.to_string_lossy().into_owned());
    let (_, output) = me.base.step(
        ctx,
        &[
            "tally-sheet",
            "import-preview",
            "--election-event-id",
            &event,
            "--file-path",
            &path,
            "--source-format",
            "CANONICAL_CSV",
            "--selected-channel",
            &channel,
            "--is-local",
        ],
        true,
    )?;
    let preview = json_after(&output, PREVIEW_SUCCESS)?;
    ctx.info(format!(
        "Import preview: {}",
        py::head(&py::Dumps::SORTED.write(&preview), 3000)
    ));
    me.preview = Some(preview);
    Ok(())
});
keyword!(kw_submit_import, |me, ctx, _a| {
    let path = me.base.cli()?.directory.join("paper-count.csv");
    let (event, path) = (me.event()?, path.to_string_lossy().into_owned());
    let (_, output) = me.base.step(
        ctx,
        &[
            "tally-sheet",
            "import-create",
            "--election-event-id",
            &event,
            "--file-path",
            &path,
            "--source-format",
            "CANONICAL_CSV",
            "--selected-channel",
            "PAPER",
            "--is-local",
        ],
        true,
    )?;
    let created = json_after(&output, "Success! Created tally sheet import:")?;
    let id = py::at(&created, "id")?.clone();
    me.import_id = Some(id.clone());
    if is_falsy(&id) {
        return Err(assertion(
            "Creating a tally sheet import returned no identifier",
        ));
    }
    Ok(())
});
keyword!(kw_approve_import, |me, ctx, _a| {
    let (event, import) = (me.event()?, me.import_id()?.clone());
    let import_text = py::str(&import);
    let (_, output) = me.base.step(
        ctx,
        &[
            "tally-sheet",
            "import-review",
            "--election-event-id",
            &event,
            "--import-id",
            &import_text,
            "--decision",
            "APPROVE",
        ],
        true,
    )?;
    let reviewed = json_after(&output, "Success! Reviewed tally sheet import:")?;
    equal(
        py::at(&reviewed, "id")?,
        &import,
        "Reviewed paper count import",
    )
});
keyword!(kw_approved_import, |me, _c, args| {
    let area = text(args, "area")?;
    let sheet = py::single(me.stored_sheets()?)?;
    equal(
        &sheet["import_id"],
        me.import_id()?,
        "Source of the approved sheet",
    )?;
    equal(
        &sheet["area_id"],
        &me.area_id(&area)?,
        "Approved sheet area",
    )?;
    equal(
        &sheet["contest_id"],
        &json!(me.contest()?),
        "Approved sheet contest",
    )?;
    equal(&sheet["channel"], &json!("PAPER"), "Approved sheet channel")?;
    equal(
        &sheet["status"],
        &json!("APPROVED"),
        "Approving the import approves its sheet",
    )
});
keyword!(kw_preview_accepts, |me, _c, args| {
    let area = text(args, "area")?;
    let preview = me.preview()?;
    equal(
        preview.get("validation_errors").unwrap_or(&Json::Null),
        &json!([]),
        "Import preview validation errors",
    )?;
    let found: Vec<Json> = preview
        .get("items")
        .filter(|i| !is_falsy(i))
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .map(|item| {
            Ok(json!([
                py::at(item, "area_id")?,
                py::at(item, "area_name")?,
                py::at(item, "contest_id")?
            ]))
        })
        .collect::<Result<_, Failure>>()?;
    let expected = json!([[me.area_id(&area)?, area, me.contest()?]]);
    if !py::eq(&Json::Array(found.clone()), &expected) {
        return Err(assertion(format!(
            "Import preview items: expected {}, got {}",
            tuples(&expected),
            tuples(&Json::Array(found))
        )));
    }
    Ok(())
});
keyword!(kw_preview_refuses, |me, ctx, args| {
    let (code, wanted) = (text(args, "code")?, text(args, "text")?);
    let preview = me.preview()?;
    let errors = preview
        .get("validation_errors")
        .filter(|e| !is_falsy(e))
        .cloned()
        .unwrap_or_else(|| json!([]));
    let matching = errors.as_array().into_iter().flatten().find(|error| {
        error.get("code") == Some(&json!(code))
            && error
                .get("message")
                .filter(|m| !is_falsy(m))
                .map(py::str)
                .unwrap_or_default()
                .contains(&wanted)
    });
    let Some(matching) = matching else {
        return Err(assertion(format!(
            "Expected a {code} error mentioning {}; got {}",
            py::repr_str(&wanted),
            py::repr(&errors)
        )));
    };
    ctx.info(format!(
        "Import preview refused: {}",
        py::str(py::at(matching, "message")?)
    ));
    Ok(())
});
keyword!(kw_enter_sheet, |me, ctx, args| {
    let (label, channel, area) = (
        text(args, "label")?,
        text(args, "channel")?,
        text(args, "area")?,
    );
    let content = me.sheet_content(&area, &counts_kwargs(args)?)?;
    if me
        .enter_sheet(ctx, &label, &area, &channel, &content)?
        .is_none()
    {
        return Err(assertion(me.outcome()?.describe()));
    }
    Ok(())
});
keyword!(kw_enter_inconsistent, |me, ctx, args| {
    let (channel, area) = (text(args, "channel")?, text(args, "area")?);
    let (total, census) = (py::int(args.get("total")?)?, py::int(args.get("census")?)?);
    let mut content = me.sheet_content(&area, &json!({"Alice": total}))?;
    content["census"] = json!(census);
    me.enter_sheet(ctx, "inconsistent", &area, &channel, &content)
        .map(|_| ())
});
keyword!(kw_review, |me, ctx, args| {
    let (decision, label) = (text(args, "decision")?, text(args, "label")?);
    let status = match decision.as_str() {
        "approves" => "APPROVED",
        "disapproves" => "DISAPPROVED",
        other => return Err(py::key_error(other)),
    };
    me.review(ctx, &label, status)?;
    if !me.outcome()?.accepted {
        return Err(assertion(me.outcome()?.describe()));
    }
    Ok(())
});
keyword!(kw_review_again, |me, ctx, args| me.review(
    ctx,
    &text(args, "label")?,
    "APPROVED"
));
keyword!(kw_stored_sheet, |me, ctx, args| {
    let label = text(args, "label")?;
    let row = me.sheet_row(&label)?;
    let present = |key: &str| json!(py::str(&json!(!row[key].is_null())));
    let mut actual = Map::new();
    actual.insert("status".into(), row["status"].clone());
    actual.insert("version".into(), json!(py::str(&row["version"])));
    actual.insert("channel".into(), row["channel"].clone());
    actual.insert("area".into(), me.area_name(&row["area_id"]));
    actual.insert(
        "contest is the mayoral contest".into(),
        json!(py::str(&json!(row["contest_id"] == json!(me.contest()?)))),
    );
    actual.insert("reviewed".into(), present("reviewed_at"));
    actual.insert("withdrawn".into(), present("deleted_at"));
    actual.insert("import".into(), json!(py::str(&row["import_id"])));
    let expected = kwargs_json(args);
    equal(
        &subset(&actual, &expected)?,
        &Json::Object(expected),
        &format!("Stored tally sheet {label}"),
    )?;
    ctx.info(format!("Stored tally sheet {label}: {}", shown(&actual)));
    Ok(())
});
keyword!(kw_stored_sheet_content, |me, _c, args| {
    let label = text(args, "label")?;
    let row = me.sheet_row(&label)?;
    let mut stored = Map::new();
    for result in py::at(py::at(&row, "content")?, "candidate_results")?
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, v)| v)
    {
        stored.insert(
            py::str(&me.name_of(py::at(result, "candidate_id")?)?),
            py::at(result, "total_votes")?.clone(),
        );
    }
    equal(
        &Json::Object(stored),
        &counts_kwargs(args)?,
        &format!("Stored content of tally sheet {label}"),
    )
});
keyword!(kw_refused_mentioning, |me, ctx, args| me
    .refused_mentioning(ctx, &text(args, "text")?));
keyword!(kw_refused_plain, |me, ctx, args| {
    let wanted = text(args, "text")?;
    me.refused_mentioning(ctx, &wanted)?;
    match &me.base.last_outcome {
        Some(outcome) if plain_text_refusal(&outcome.message, &wanted) => {
            ctx.info(
                "Answered in plain text; step-cli prints no more of harvest's answer, so its \
                 reason is not read (the stored state is checked next).",
            );
            Ok(())
        }
        other => Err(assertion(format!(
            "Expected step-cli to report {} from a refusal answered in plain text; {}",
            py::repr_str(&format!("{wanted}: {PLAIN_TEXT_REFUSAL}")),
            other
                .as_ref()
                .map_or_else(|| "nothing was requested".to_string(), Outcome::describe)
        ))),
    }
});
keyword!(kw_no_sheets, |me, _c, _a| equal(
    &json!(me.stored_sheets()?.len()),
    &json!(0),
    "Stored tally sheets"
));
keyword!(kw_close_and_tally, |me, ctx, _a| {
    me.start_or_fail(ctx, None)?;
    me.finish_tally(ctx)
});
keyword!(kw_close_and_start, |me, ctx, _a| me
    .start_or_fail(ctx, None));
keyword!(kw_tally_held, |me, ctx, args| {
    let area = text(args, "area")?;
    let texts = batch_anonymity_refusal(py::int(args.get("voters")?)?)?;
    let area_id = py::str(&me.area_id(&area)?);
    me.wait_for_log(
        ctx,
        &format!("the refusal of {area}'s ballots"),
        &format!("No execution log refused {area}'s ballots"),
        |logs| log_refuses_area(logs, &area_id, &texts),
    )?;
    ctx.info(format!(
        "The tally session logged the refusal of {area}'s ballots: {}.",
        texts[1]
    ));
    Ok(())
});
keyword!(kw_tally_held_mentioning, |me, ctx, args| {
    let wanted = text(args, "text")?;
    me.wait_for_log(
        ctx,
        &format!("a tally log mentioning {}", py::repr_str(&wanted)),
        &format!("No execution log mentions {}", py::repr_str(&wanted)),
        |logs| logs.iter().any(|line| log_text(line).contains(&wanted)),
    )?;
    ctx.info(format!("The tally session logged: {wanted}"));
    Ok(())
});
keyword!(kw_no_results, |me, ctx, _a| me.holds_no_results(ctx));
keyword!(kw_try_start, |me, ctx, _a| {
    me.close_voting(ctx)?;
    me.start_tally(ctx, None).map(|_| ())
});
keyword!(kw_start_with_configuration, |me, ctx, args| me
    .start_or_fail(ctx, Some(kwargs_json(args))));
keyword!(kw_tally_refused, |me, ctx, args| me
    .refused_mentioning(ctx, &text(args, "text")?));
keyword!(kw_recorded_configuration, |me, ctx, args| {
    let row = me.session_row("configuration")?;
    let configuration = row
        .get("configuration")
        .filter(|c| !is_falsy(c))
        .cloned()
        .unwrap_or_else(|| json!({}));
    ctx.info(format!(
        "Recorded tally configuration: {}",
        py::Dumps::SORTED.write(&configuration)
    ));
    let mut actual = Map::new();
    let mut expected = Map::new();
    for (key, value) in kwargs_json(args) {
        actual.insert(
            key.clone(),
            configuration.get(&key).cloned().unwrap_or(Json::Null),
        );
        expected.insert(
            key,
            match value {
                Json::String(text) => py::literal(&text),
                other => other,
            },
        );
    }
    if !is_ovcs()? {
        let mut absent: Vec<String> = expected
            .keys()
            .filter(|key| OVCS_ONLY_CONFIGURATION.contains(&key.as_str()))
            .cloned()
            .collect();
        absent.sort();
        for key in &absent {
            expected.insert(key.clone(), Json::Null);
        }
        if !absent.is_empty() {
            ctx.info(format!(
                "Release 10.1 has no {}: the configuration must carry none.",
                absent.join(", ")
            ));
        }
    }
    equal(
        &Json::Object(actual),
        &Json::Object(expected),
        "Recorded tally configuration",
    )
});
keyword!(kw_contest_totals, |me, _c, args| {
    let mut totals = Map::new();
    for row in me.result_rows("candidates")? {
        totals.insert(
            py::str(&me.name_of(&row["candidate_id"])?),
            row["cast_votes"].clone(),
        );
    }
    equal(
        &Json::Object(totals),
        &counts_text(&text(args, "text")?)?,
        "Stored contest totals",
    )
});
keyword!(kw_winner, |me, _c, args| {
    let mut first = Vec::new();
    for row in me.result_rows("candidates")? {
        if py::eq(&row["winning_position"], &json!(1)) {
            first.push(me.name_of(&row["candidate_id"])?);
        }
    }
    equal(
        &Json::Array(first),
        &json!([text(args, "name")?]),
        "Stored winner",
    )
});
keyword!(kw_area_totals, |me, ctx, args| {
    let area = text(args, "area")?;
    let found = me.area_rows(ctx, &area)?;
    let actual = if found.values().all(|v| v.len() == 1) {
        Json::Object(
            found
                .into_iter()
                .map(|(name, mut votes)| (name, votes.remove(0)))
                .collect(),
        )
    } else {
        rows_json(&found)
    };
    equal(
        &actual,
        &counts_text(&text(args, "text")?)?,
        &format!("Stored results of {area}"),
    )
});
keyword!(kw_area_without_totals, |me, ctx, args| {
    let area = text(args, "area")?;
    equal(
        &rows_json(&me.area_rows(ctx, &area)?),
        &json!({}),
        &format!("Stored candidate results of {area}"),
    )?;
    let id = me.area_id(&area)?;
    let stored: Vec<Json> = me
        .result_rows("area_contests")?
        .into_iter()
        .filter(|row| row["area_id"] == id)
        .map(|row| row["total_valid_votes"].clone())
        .collect();
    equal(
        &Json::Array(stored),
        &json!([py::int(args.get("count")?)?]),
        &format!("Valid ballots in the stored area result of {area}"),
    )
});
keyword!(kw_no_candidate_totals, |me, ctx, args| {
    let area = text(args, "area")?;
    equal(
        &rows_json(&me.area_rows(ctx, &area)?),
        &json!({}),
        &format!("Stored candidate results of {area}"),
    )
});
keyword!(kw_only_leaves, |me, _c, _a| {
    let mut stored = BTreeSet::new();
    for row in me.result_rows("areas")? {
        stored.insert(py::str(&me.area_name(&row["area_id"])));
    }
    let others: Vec<String> = stored
        .into_iter()
        .filter(|name| name != "North" && name != "South")
        .collect();
    equal(
        &json!(others),
        &json!([]),
        "Areas other than North and South with stored results",
    )
});
keyword!(kw_start_ceremony, |me, ctx, args| {
    let (kind, name, threshold) = (
        text(args, "kind")?,
        text(args, "name")?,
        text(args, "threshold")?,
    );
    let event = me.event()?;
    let mut all: Vec<String> = [
        "start-key-ceremony",
        "--election-event-id",
        &event,
        "--threshold",
        &threshold,
        "--name",
        &name,
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    if kind.contains("automatic") {
        all.push("--automatic".into());
    }
    if kind.contains("election") {
        all.push("--election-id".into());
        all.push(me.base.election()?);
    }
    let refs: Vec<&str> = all.iter().map(String::as_str).collect();
    let (status, output) = me.check(ctx, &refs)?;
    if status != 0 || ERROR_LINE.is_match(&output) {
        me.base.last_outcome = Some(Outcome::new(
            "Starting the key ceremony",
            false,
            "",
            &py::tail(&output, 800),
        ));
        return Ok(());
    }
    me.ceremony = Some(StepCli::last_id(&output)?);
    me.base.last_outcome = Some(Outcome::new("Starting the key ceremony", true, "", ""));
    Ok(())
});
keyword!(kw_ceremony_count, |me, _c, args| {
    let rows = TallyStack::admin()?.rows(
        "query ($event: uuid!) { rows: sequent_backend_keys_ceremony(where: {election_event_id: {_eq: $event}}) { id } }",
        json!({"event": me.event()?}),
    )?;
    equal(
        &json!(rows.len()),
        &json!(py::int(args.get("count")?)?),
        "Stored key ceremonies",
    )
});
keyword!(kw_ceremony_started, |me, _c, _a| {
    let outcome = me.outcome()?;
    if !outcome.accepted {
        return Err(assertion(outcome.describe()));
    }
    Ok(())
});
keyword!(kw_stored_ceremony, |me, ctx, args| {
    let row = py::single(TallyStack::admin()?.rows(
        "query ($id: uuid!) { rows: sequent_backend_keys_ceremony(where: {id: {_eq: $id}}) {
              name threshold trustee_ids settings is_default permission_label } }",
        json!({"id": me.ceremony()?}),
    )?)?;
    let trustees: BTreeSet<String> = row["trustee_ids"]
        .as_array()
        .into_iter()
        .flatten()
        .map(py::str)
        .collect();
    let labels = row
        .get("permission_label")
        .filter(|l| !is_falsy(l))
        .cloned()
        .unwrap_or_else(|| json!([]));
    let mut actual = Map::new();
    actual.insert("name".into(), row["name"].clone());
    actual.insert("threshold".into(), json!(py::str(&row["threshold"])));
    actual.insert("trustees".into(), json!(trustees.len().to_string()));
    actual.insert(
        "policy".into(),
        row.get("settings")
            .filter(|s| !is_falsy(s))
            .and_then(|s| s.get("policy"))
            .cloned()
            .unwrap_or(Json::Null),
    );
    actual.insert("event-wide".into(), json!(py::str(&row["is_default"])));
    actual.insert("permission labels".into(), json!(py::dumps(&labels)));
    let expected = kwargs_json(args);
    equal(
        &subset(&actual, &expected)?,
        &Json::Object(expected),
        "Stored key ceremony",
    )?;
    ctx.info(format!("Stored key ceremony: {}", shown(&actual)));
    Ok(())
});
keyword!(kw_ceremony_completes, |me, ctx, _a| {
    let ceremony = me.ceremony()?;
    me.base.completed(
        ctx,
        "sequent_backend_keys_ceremony",
        &ceremony,
        "Key ceremony",
        600,
    )
});
keyword!(kw_trustees_derived, |me, ctx, _a| {
    let row = me.ceremony_row()?;
    let names: BTreeSet<String> = TallyStack::admin()?
        .rows(
            "query ($ids: [uuid!]!) { rows: sequent_backend_trustee(where: {id: {_in: $ids}}) { name } }",
            json!({"ids": row["trustee_ids"]}),
        )?
        .iter()
        .map(|r| py::str(&r["name"]))
        .collect();
    let status = row
        .get("status")
        .filter(|s| !is_falsy(s))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let mut reached = Map::new();
    for trustee in status
        .get("trustees")
        .filter(|t| !is_falsy(t))
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
    {
        reached.insert(
            py::str(py::at(trustee, "name")?),
            py::at(trustee, "status")?.clone(),
        );
    }
    equal(
        &sorted_strings(reached.keys().cloned().collect()),
        &json!(names),
        "Trustees in the ceremony status",
    )?;
    let early: Map<String, Json> = reached
        .iter()
        .filter(|(_, s)| {
            ["WAITING", "SHARES_POSTED", "HALTED"]
                .iter()
                .any(|state| **s == json!(state))
        })
        .map(|(n, s)| (n.clone(), s.clone()))
        .collect();
    equal(
        &Json::Object(early),
        &json!({}),
        "Trustees that did not derive the joint public key",
    )?;
    let key = if is_ovcs()? {
        "public_key_hash"
    } else {
        "public_key"
    };
    if status.get(key).is_none_or(is_falsy) {
        return Err(assertion("The key ceremony holds no joint public key"));
    }
    ctx.info(format!("Trustees of the ceremony: {}", shown(&reached)));
    Ok(())
});
keyword!(kw_manual_generated, |me, ctx, _a| {
    let stack: &TallyStack = me;
    wait_until(
        ctx,
        "the manual ceremony's joint public key",
        |_| {
            let row = stack.ceremony_row()?;
            let status = row.get("execution_status").cloned().unwrap_or(Json::Null);
            if status == json!("FAILED") || status == json!("CANCELLED") {
                return Err(assertion(format!(
                    "The manual key ceremony ended {}",
                    py::str(&status)
                ))
                .into());
            }
            Ok(row
                .get("status")
                .filter(|s| !is_falsy(s))
                .and_then(|s| s.get("public_key_hash"))
                .filter(|h| !is_falsy(h))
                .map(|_| ()))
        },
        600,
        3.0,
    )
});
keyword!(kw_manual_waits, |me, _c, _a| {
    let row = me.ceremony_row()?;
    equal(
        &row["execution_status"],
        &json!("IN_PROGRESS"),
        "Execution status of the manual key ceremony",
    )
});
keyword!(kw_style_uses_ceremony, |me, _c, args| {
    let area = text(args, "area")?;
    let id = me.area_id(&area)?;
    let style = py::single(
        me.base
            .published_styles()?
            .into_iter()
            .filter(|s| s.get("area_id") == Some(&id))
            .collect(),
    )?;
    if !is_ovcs()? {
        // The release 10.1 PublicKeyConfig has no ceremony id: publication copies the
        // joint public key from the status of the election's ceremony.
        let row = me.ceremony_row()?;
        let key = py::at(&row, "status")?
            .get("public_key")
            .filter(|k| !is_falsy(k))
            .cloned()
            .ok_or_else(|| assertion("The started key ceremony holds no joint public key"))?;
        let actual = style
            .get("public_key")
            .filter(|k| !is_falsy(k))
            .and_then(|k| k.get("public_key"))
            .cloned()
            .unwrap_or(Json::Null);
        return equal(
            &actual,
            &key,
            &format!("Public key of the ballot published for {area}"),
        );
    }
    let actual = style
        .get("public_key")
        .filter(|k| !is_falsy(k))
        .and_then(|k| k.get("keys_ceremony_id"))
        .cloned()
        .unwrap_or(Json::Null);
    let expected = me.ceremony.as_ref().map_or(Json::Null, |c| json!(c));
    equal(
        &actual,
        &expected,
        &format!("Key ceremony of the ballot published for {area}"),
    )
});
keyword!(kw_try_publish, |me, ctx, _a| {
    let event = me.event()?;
    let (status, output) = me.check(ctx, &["publish", "--election-event-id", &event])?;
    let accepted = status == 0 && !ERROR_LINE.is_match(&output);
    if !accepted {
        battery_election::refused_by_the_product("Publishing the ballot", status, &output)?;
    }
    me.base.last_outcome = Some(Outcome::new(
        "Publishing the ballot",
        accepted,
        "",
        &py::tail(&output, 800),
    ));
    Ok(())
});
keyword!(kw_nothing_published, |me, _c, _a| equal(
    &Json::Array(me.base.published_styles()?),
    &json!([]),
    "Published ballot styles"
));
keyword!(kw_area_style, |me, ctx, args| {
    let (area, path) = (text(args, "area")?, text(args, "path")?);
    let style = me.area_style(&area)?;
    let actual = settings::read(&style, &path)?;
    equal_read(
        actual.as_ref(),
        &py::literal_value(args.get("value")?),
        &format!("Published {path} for {area}"),
    )?;
    ctx.info(format!(
        "The ballot style published for {area} carries {path} = {}.",
        settings::show(actual.as_ref())
    ));
    Ok(())
});
keyword!(kw_area_style_absent, |me, ctx, args| {
    let (area, path) = (text(args, "area")?, text(args, "path")?);
    let actual = settings::read(&me.area_style(&area)?, &path)?;
    if actual.as_ref().is_some_and(|value| !value.is_null()) {
        return Err(assertion(format!(
            "Published {path} for {area}: expected none, got {}",
            settings::show(actual.as_ref())
        )));
    }
    ctx.info(format!(
        "The ballot style published for {area} carries no {path}."
    ));
    Ok(())
});
keyword!(kw_same_key, |me, ctx, args| {
    let (first, second) = (text(args, "first")?, text(args, "second")?);
    let keys = [
        me.area_style(&first)?.get("ballot_box_key").cloned(),
        me.area_style(&second)?.get("ballot_box_key").cloned(),
    ];
    for key in &keys {
        check_ballot_box_key(key.as_ref())?;
    }
    equal(
        keys[1].as_ref().unwrap_or(&Json::Null),
        keys[0].as_ref().unwrap_or(&Json::Null),
        &format!("Ballot box key published for {second} and {first}"),
    )?;
    let key_id = keys[0]
        .as_ref()
        .map(|k| py::str(&k["key_id"]))
        .unwrap_or_default();
    ctx.info(format!("Both ballot styles carry ballot box key {key_id}."));
    Ok(())
});

fn kw_contest_id(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    ctx.on::<TallyStack>(|me, _| Ok(me.base.contest.clone().map_or(Value::None, Value::Str)))
}

keyword!(kw_stored_area, |me, _c, args| {
    let area = text(args, "area")?;
    let rows = me.base.stored_rows(
        "area",
        "id name description type labels parent_id annotations presentation",
    )?;
    let row = py::single(
        rows.into_iter()
            .filter(|r| r.get("name") == Some(&json!(area)))
            .collect(),
    )?;
    let mut actual = row.as_object().cloned().unwrap_or_default();
    let parent = row
        .get("parent_id")
        .filter(|p| !is_falsy(p))
        .map_or(Json::Null, |p| me.area_name(p));
    actual.insert("parent".into(), parent);
    let expected: Map<String, Json> = kwargs_json(args)
        .into_iter()
        .map(|(key, value)| {
            let value = match value {
                Json::String(text) => py::literal(&text),
                other => other,
            };
            (key, value)
        })
        .collect();
    equal(
        &subset(&actual, &expected)?,
        &Json::Object(expected),
        &format!("Stored area {area}"),
    )
});
keyword!(kw_linked_areas, |me, _c, args| {
    let rows = TallyStack::admin()?.rows(
        "query ($event: uuid!) { rows: sequent_backend_area_contest(where: {election_event_id: {_eq: $event}}) {
              area_id contest_id } }",
        json!({"event": me.event()?}),
    )?;
    let contest = json!(me.contest()?);
    let linked: Vec<String> = rows
        .iter()
        .filter(|r| r["contest_id"] == contest)
        .map(|r| py::str(&me.area_name(&r["area_id"])))
        .collect();
    let names: Vec<String> = args.varargs.iter().map(Value::to_robot_string).collect();
    equal(
        &sorted_strings(linked),
        &sorted_strings(names),
        "Areas linked to the contest",
    )
});

fn rows_json(found: &IndexMap<String, Vec<Json>>) -> Json {
    Json::Object(
        found
            .iter()
            .map(|(name, votes)| (name.clone(), Json::Array(votes.clone())))
            .collect(),
    )
}

/// `repr` of a list of tuples, held as a JSON list of lists.
fn tuples(items: &Json) -> String {
    let shown: Vec<String> = items
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| {
            let parts: Vec<String> = item
                .as_array()
                .into_iter()
                .flatten()
                .map(py::repr)
                .collect();
            format!("({})", parts.join(", "))
        })
        .collect();
    format!("[{}]", shown.join(", "))
}

/// The library definition.
pub fn library() -> LibraryDef {
    const OVERRIDDEN: [&str; 2] = [
        "the administrator imports the election event",
        "the administrator closes voting and completes the tally",
    ];
    let mut keywords: Vec<KeywordDef> = battery_election::keywords::<TallyStack>()
        .into_iter()
        .filter(|keyword| !OVERRIDDEN.contains(&keyword.name.as_str()))
        .collect();
    keywords.extend([
        KeywordDef::native("a synthetic mayoral election counted by ${algorithm}", &[], kw_mayoral),
        KeywordDef::native("the areas North and South stand side by side", &[], kw_flat),
        KeywordDef::native("the areas North and South are children of Region", &[], kw_nested),
        KeywordDef::native("the area ${name} setting \"${path}\" is ${value}", &[], kw_area_setting),
        KeywordDef::native("${area} carries the area weight ${weight}", &[], kw_area_weight),
        KeywordDef::native("the voters of ${area} prefer", &["*preferences"], kw_prefer),
        KeywordDef::native("the voters of ${area} carry the vote weight ${weight}", &[], kw_voter_weight),
        KeywordDef::native("one additional voter in ${area} delegates to voter ${number} and does not vote", &[], kw_delegator),
        KeywordDef::native("North and South carry the seeded background", &[], kw_seeded),
        KeywordDef::native("the stored areas keep the seeded background", &[], kw_stored_background),
        KeywordDef::native("the shared \"${name}\" event", &[], kw_shared),
        KeywordDef::native("the administrator imports the election event", &[], kw_import),
        KeywordDef::native("every voter casts their preference", &[], kw_cast_preferences),
        KeywordDef::native("the contest and its candidates carry external ids for paper count imports", &[], kw_external_ids),
        KeywordDef::native(
            "a clerk previews a ${channel} paper count import for ${area} of ${ballots} ballots marking",
            &["**marks"],
            kw_preview_import,
        ),
        KeywordDef::native("a clerk submits that PAPER count as a new import", &[], kw_submit_import),
        KeywordDef::native("a supervisor approves the imported count", &[], kw_approve_import),
        KeywordDef::native("the approved sheet for ${area} should belong to that import", &[], kw_approved_import),
        KeywordDef::native("the import preview accepts the count for ${area}", &[], kw_preview_accepts),
        KeywordDef::native("the import preview refuses the count with ${code} mentioning \"${text}\"", &[], kw_preview_refuses),
        KeywordDef::native("a clerk enters the ${label} ${channel} tally sheet for ${area} counting", &["**votes"], kw_enter_sheet),
        KeywordDef::native(
            "a clerk tries to enter a ${channel} tally sheet for ${area} with ${total} votes and a census of ${census}",
            &[],
            kw_enter_inconsistent,
        ),
        KeywordDef::native("a supervisor ${decision} the ${label} tally sheet", &[], kw_review),
        KeywordDef::native("a supervisor tries to approve the ${label} tally sheet again", &[], kw_review_again),
        KeywordDef::native("the stored ${label} tally sheet has", &["**expected"], kw_stored_sheet),
        KeywordDef::native("the stored ${label} tally sheet content counts", &["**votes"], kw_stored_sheet_content),
        KeywordDef::native("the last request should be refused mentioning \"${text}\"", &[], kw_refused_mentioning),
        KeywordDef::native("step-cli should report \"${text}\" from a refusal answered in plain text", &[], kw_refused_plain),
        KeywordDef::native("no tally sheet is stored for the event", &[], kw_no_sheets),
        KeywordDef::native("the administrator closes voting and completes the tally", &[], kw_close_and_tally),
        KeywordDef::native("the administrator closes voting and starts the tally", &[], kw_close_and_start),
        KeywordDef::native("the tally is held refusing the ballots of ${area} from ${voters} voters", &[], kw_tally_held),
        KeywordDef::native("the tally is held with a log mentioning \"${text}\"", &[], kw_tally_held_mentioning),
        KeywordDef::native("the tally stores no results", &[], kw_no_results),
        KeywordDef::native("the administrator tries to start the tally", &[], kw_try_start),
        KeywordDef::native("the administrator starts the tally with the configuration", &["**configuration"], kw_start_with_configuration),
        KeywordDef::native("the tally should be refused mentioning \"${text}\"", &[], kw_tally_refused),
        KeywordDef::native("the recorded tally configuration has", &["**expected"], kw_recorded_configuration),
        KeywordDef::native("the stored contest totals read ${text}", &[], kw_contest_totals),
        KeywordDef::native("the stored winner is ${name}", &[], kw_winner),
        KeywordDef::native("the stored results of ${area} alone read ${text}", &[], kw_area_totals),
        KeywordDef::native(
            "the stored results of ${area} list no candidate totals and count ${count} valid ballots",
            &[],
            kw_area_without_totals,
        ),
        KeywordDef::native("the stored results of ${area} list no candidate totals", &[], kw_no_candidate_totals),
        KeywordDef::native("the stored area results come only from North and South", &[], kw_only_leaves),
        KeywordDef::native(
            "the administrator starts ${kind} key ceremony named \"${name}\" with threshold ${threshold}",
            &[],
            kw_start_ceremony,
        ),
        KeywordDef::native("the event has ${count} stored key ceremonies", &[], kw_ceremony_count),
        KeywordDef::native("the key ceremony should be started", &[], kw_ceremony_started),
        KeywordDef::native("the stored key ceremony has", &["**expected"], kw_stored_ceremony),
        KeywordDef::native("the key ceremony completes", &[], kw_ceremony_completes),
        KeywordDef::native("every trustee of the key ceremony derived the joint public key", &[], kw_trustees_derived),
        KeywordDef::native("the trustees derive the joint public key of the manual key ceremony", &[], kw_manual_generated),
        KeywordDef::native("the manual key ceremony waits for the trustees' custody proofs", &[], kw_manual_waits),
        KeywordDef::native("the ballot style published for ${area} encrypts to the started key ceremony", &[], kw_style_uses_ceremony),
        KeywordDef::native("the administrator tries to publish the ballot", &[], kw_try_publish),
        KeywordDef::native("no ballot style is published", &[], kw_nothing_published),
        KeywordDef::native("the ballot style published for ${area} has \"${path}\" ${value}", &[], kw_area_style),
        KeywordDef::native("the ballot style published for ${area} carries no \"${path}\"", &[], kw_area_style_absent),
        KeywordDef::native(
            "the ballot styles published for ${first} and ${second} carry the same ballot box key",
            &[],
            kw_same_key,
        ),
        KeywordDef::native("get the stored mayoral contest id", &[], kw_contest_id),
        KeywordDef::native("the stored area ${area} has", &["**expected"], kw_stored_area),
        KeywordDef::native("the stored contest links to the areas", &["*names"], kw_linked_areas),
    ]);
    LibraryDef {
        name: "TallyStack".into(),
        scope: Scope::Test,
        create: || Box::new(TallyStack::default()),
        keywords,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backgrounds_follow_python_random() {
        // python3 -c 'import random; r = random.Random(SEED); print([r.choice((0, 1)) for _ in range(5)])'
        for (seed, levels) in [
            (1, [0, 0, 1, 0, 1]),
            (2, [0, 0, 0, 1, 0]),
            (7, [1, 0, 1, 0, 0]),
            (4711, [0, 1, 0, 1, 1]),
        ] {
            let chosen = background(seed);
            for ((path, value), (level, (known, levels_of))) in
                chosen.iter().zip(levels.iter().zip(BACKGROUND.iter()))
            {
                assert_eq!(path, known);
                assert_eq!(*value, levels_of[*level], "seed {seed} {path}");
            }
        }
    }

    #[test]
    fn census_rows_place_weights_and_delegates() {
        let areas: VoterAreas = vec![
            ("North".into(), Some(vec!["Alice".into()])),
            ("North".into(), None),
            ("South".into(), Some(vec!["Bob".into()])),
        ];
        let weights: IndexMap<String, i64> = [("South".to_string(), 3)].into_iter().collect();
        let (header, rows) = census_rows("t", &areas, "mayor", &weights, &[(2, 1)]).unwrap();
        assert_eq!(header.last().map(String::as_str), Some(DELEGATE_COLUMN));
        assert_eq!(rows[1][6..], ["1".to_string(), "e2e-t-a1".to_string()]);
        assert_eq!(rows[2][6..], ["3".to_string(), String::new()]);
        assert!(census_rows("t", &areas, "mayor", &weights, &[(3, 1)]).is_err());
    }

    #[test]
    fn ballot_box_key_ids_follow_rfc_8410() {
        let key = base64::engine::general_purpose::STANDARD.encode([7u8; 32]);
        let id = ballot_box_key_id(&key).unwrap();
        assert_eq!(id.len(), 16);
        assert!(check_ballot_box_key(Some(&json!({"public_key": key, "key_id": id}))).is_ok());
        assert!(check_ballot_box_key(Some(&json!({"public_key": key, "key_id": "00"}))).is_err());
    }

    #[test]
    fn paper_counts_and_markers() {
        let csv = import_csv("PAPER", "North", "mayor", &[("alice".into(), 2)], 2).unwrap();
        assert!(csv.starts_with(IMPORT_CSV_HEADER));
        assert!(csv.contains("PAPER,North,mayor,candidate_votes,alice,2\n"));
        assert!(csv.ends_with("PAPER,North,mayor,census,,2\n"));
        assert_eq!(
            json_after("x\nSuccess! done: {\"id\": 1}\n", "Success! done:").unwrap(),
            json!({"id": 1})
        );
        assert!(json_after("nothing", "Success!").is_err());
        assert_eq!(
            counts_text("Alice 3, Bob 2").unwrap(),
            json!({"Alice": 3, "Bob": 2})
        );
        let texts = batch_anonymity_refusal(2).unwrap();
        assert!(log_refuses_area(
            &[json!({"log_text": format!("area a1 {} {}", texts[0], texts[1])})],
            "a1",
            &texts
        ));
        assert!(batch_anonymity_refusal(5).is_err());
    }

    // Ported from test_tally_background.py.

    fn suite_text() -> String {
        std::fs::read_to_string(super::super::fixtures::repository_root().join(SUITE)).unwrap()
    }

    /// BackgroundTests.test_the_same_seed_always_gives_the_same_background
    #[test]
    fn the_same_seed_always_gives_the_same_background() {
        for seed in [1, 2, 4711] {
            assert_eq!(background(seed), background(seed));
        }
    }

    /// BackgroundTests.test_each_setting_takes_one_of_its_declared_levels
    #[test]
    fn each_setting_takes_one_of_its_declared_levels() {
        let paths: Vec<&str> = BACKGROUND.iter().map(|(path, _)| *path).collect();
        for seed in 0..50 {
            let chosen = background(seed);
            assert_eq!(
                chosen.iter().map(|(path, _)| *path).collect::<Vec<_>>(),
                paths
            );
            for ((_, value), (_, levels)) in chosen.iter().zip(BACKGROUND.iter()) {
                assert!(levels.contains(value), "{seed}: {value:?}");
            }
        }
    }

    /// BackgroundTests.test_seeds_reach_both_levels_of_every_setting
    #[test]
    fn seeds_reach_both_levels_of_every_setting() {
        let mut seen: Vec<BTreeSet<Option<&str>>> = vec![BTreeSet::new(); BACKGROUND.len()];
        for seed in 0..50 {
            for (index, (_, value)) in background(seed).into_iter().enumerate() {
                seen[index].insert(value);
            }
        }
        assert_eq!(
            seen.iter().map(BTreeSet::len).collect::<Vec<_>>(),
            vec![2; BACKGROUND.len()]
        );
    }

    /// BackgroundTests.test_five_area_settings_none_of_them_a_vote_weight_or_count_setting
    #[test]
    fn five_area_settings_none_of_them_a_vote_weight_or_count_setting() {
        let paths: BTreeSet<&str> = BACKGROUND.iter().map(|(path, _)| *path).collect();
        assert_eq!(paths.len(), 5);
        let counting = Regex::new("weight|counting|parent|tally_sheet|max_votes").unwrap();
        for path in paths {
            assert!(!counting.is_match(path), "{path}");
        }
        for (_, levels) in BACKGROUND {
            for level in levels {
                assert!(!level.unwrap_or_default().contains("weight"), "{level:?}");
            }
        }
    }

    /// BackgroundTests.test_the_expected_tally_is_written_in_the_suite_and_never_derived_from_the_seed
    #[test]
    fn the_expected_tally_is_written_in_the_suite_and_never_derived_from_the_seed() {
        let text = suite_text();
        for line in [
            "Then the stored contest totals read Alice 4, Bob 3, Carol 2",
            "And the stored winner is Alice",
            "And the stored results of North alone read Alice 3, Bob 1, Carol 0",
            "And the stored results of South alone read Alice 1, Bob 2, Carol 2",
        ] {
            assert!(text.contains(line), "{line}");
        }
        let expected = Regex::new(r"Alice \d").unwrap();
        for line in text.lines().filter(|line| expected.is_match(line)) {
            assert!(!line.contains("${"), "{line}");
        }
    }

    /// BackgroundTests.test_the_replay_command_names_the_seed_and_the_case
    #[test]
    fn the_replay_command_names_the_seed_and_the_case() {
        let command = replay_command(4711);
        assert!(
            command.contains("--variable BACKGROUND_SEED:4711"),
            "{command}"
        );
        assert!(command.contains(&format!("--test '{CASE}'")), "{command}");
        assert!(suite_text().contains(CASE));
    }

    // Ported from test_tally_oracles.py.

    fn voters(areas: &[(&str, Option<&[&str]>)]) -> VoterAreas {
        areas
            .iter()
            .map(|(area, preference)| {
                (
                    (*area).to_string(),
                    preference.map(|names| names.iter().map(|n| (*n).to_string()).collect()),
                )
            })
            .collect()
    }

    /// CensusRowsTests.VOTERS
    fn three_voters() -> VoterAreas {
        voters(&[
            ("North", Some(&["Alice"])),
            ("North", Some(&["Bob"])),
            ("South", Some(&["Carol", "Bob"])),
        ])
    }

    /// DelegationTests.VOTERS
    fn four_voters() -> VoterAreas {
        voters(&[
            ("North", Some(&["Alice"])),
            ("North", Some(&["Bob"])),
            ("North", None),
            ("South", Some(&["Carol"])),
        ])
    }

    fn weights(items: &[(&str, i64)]) -> IndexMap<String, i64> {
        items
            .iter()
            .map(|(area, weight)| ((*area).to_string(), *weight))
            .collect()
    }

    fn column(rows: &[Vec<String>], index: usize) -> Vec<&str> {
        rows.iter().map(|row| row[index].as_str()).collect()
    }

    fn last(rows: &[Vec<String>]) -> Vec<&str> {
        rows.iter()
            .map(|row| row.last().unwrap().as_str())
            .collect()
    }

    /// CensusRowsTests.test_rows_place_each_voter_in_their_area_without_a_weight_column
    #[test]
    fn rows_place_each_voter_in_their_area_without_a_weight_column() {
        let (header, rows) =
            census_rows("t1", &three_voters(), "mayor", &IndexMap::new(), &[]).unwrap();
        assert_eq!(
            header,
            [
                "username",
                "area_name",
                "email",
                "email_verified",
                "password",
                "authorized-election-ids"
            ]
        );
        assert_eq!(column(&rows, 0), ["e2e-t1-a1", "e2e-t1-a2", "e2e-t1-a3"]);
        assert_eq!(column(&rows, 1), ["North", "North", "South"]);
        assert_eq!(rows[0][2], "e2e-t1-a1@example.invalid");
        assert_eq!(
            column(&rows, 5).into_iter().collect::<BTreeSet<_>>(),
            ["mayor"].into()
        );
    }

    /// CensusRowsTests.test_vote_weights_add_the_vote_weight_column_with_one_for_unweighted_areas
    #[test]
    fn vote_weights_add_the_vote_weight_column_with_one_for_unweighted_areas() {
        let (header, rows) = census_rows(
            "t1",
            &three_voters(),
            "mayor",
            &weights(&[("North", 3)]),
            &[],
        )
        .unwrap();
        assert_eq!(header.last().map(String::as_str), Some("vote-weight"));
        assert_eq!(last(&rows), ["3", "3", "1"]);
    }

    /// CensusRowsTests.test_a_weight_below_one_is_refused_before_import
    #[test]
    fn a_weight_below_one_is_refused_before_import() {
        let refused = census_rows(
            "t1",
            &three_voters(),
            "mayor",
            &weights(&[("North", 0)]),
            &[],
        );
        assert!(refused.unwrap_err().message.starts_with("ValueError: "));
    }

    const RAW: [u8; 32] = {
        let mut raw = [0u8; 32];
        let mut index = 0;
        while index < 32 {
            raw[index] = index as u8;
            index += 1;
        }
        raw
    };

    fn raw_key() -> String {
        base64::engine::general_purpose::STANDARD.encode(RAW)
    }

    /// BallotBoxKeyTests.test_key_id_is_the_first_eight_bytes_of_the_sha256_of_the_ed25519_spki
    #[test]
    fn key_id_is_the_first_eight_bytes_of_the_sha256_of_the_ed25519_spki() {
        let mut spki = hex::decode("302a300506032b6570032100").unwrap();
        spki.extend(RAW);
        assert_eq!(spki.len(), 44);
        let digest = sha2::Sha256::digest(&spki);
        assert_eq!(
            ballot_box_key_id(&raw_key()).unwrap(),
            hex::encode(&digest[..8])
        );
    }

    /// BallotBoxKeyTests.test_a_public_key_that_is_not_32_bytes_is_rejected
    #[test]
    fn a_public_key_that_is_not_32_bytes_is_rejected() {
        let short = base64::engine::general_purpose::STANDARD.encode(b"short");
        assert!(ballot_box_key_id(&short).is_err());
    }

    /// BallotBoxKeyTests.test_a_published_key_whose_id_does_not_match_is_rejected
    #[test]
    fn a_published_key_whose_id_does_not_match_is_rejected() {
        let good = ballot_box_key_id(&raw_key()).unwrap();
        check_ballot_box_key(Some(&json!({"key_id": good, "public_key": raw_key()}))).unwrap();
        assert!(check_ballot_box_key(Some(
            &json!({"key_id": "00".repeat(8), "public_key": raw_key()})
        ))
        .is_err());
        assert!(check_ballot_box_key(None).is_err());
    }

    /// BatchAnonymityTests.test_an_area_below_five_voters_is_refused_with_its_own_count
    #[test]
    fn an_area_below_five_voters_is_refused_with_its_own_count() {
        assert_eq!(MIN_BATCH_VOTERS, 5);
        let expected = batch_anonymity_refusal(4).unwrap();
        assert!(expected[0].contains("under the refuse batch anonymity policy"));
        assert_eq!(
            expected[1],
            "batch offset 0 holds the ballots of 4 voter(s), fewer than 5"
        );
    }

    /// BatchAnonymityTests.test_five_voters_or_none_are_never_a_refusal
    #[test]
    fn five_voters_or_none_are_never_a_refusal() {
        for voters in [0, 5, 9] {
            assert!(batch_anonymity_refusal(voters)
                .unwrap_err()
                .message
                .starts_with("ValueError: "));
        }
    }

    /// BatchAnonymityTests.test_refusal_found_only_in_a_log_naming_the_area
    #[test]
    fn refusal_found_only_in_a_log_naming_the_area() {
        let texts = batch_anonymity_refusal(4).unwrap();
        let log =
            "Refusing to extract the ballots of election E area NORTH under the refuse batch \
                   anonymity policy: batch offset 0 holds the ballots of 4 voter(s), fewer than 5";
        assert!(log_refuses_area(
            &[json!({"log_text": log})],
            "NORTH",
            &texts
        ));
        assert!(!log_refuses_area(
            &[json!({"log_text": log})],
            "SOUTH",
            &texts
        ));
        assert!(!log_refuses_area(
            &[json!({"log_text": "Tally started"})],
            "NORTH",
            &texts
        ));
    }

    /// ImportCsvTests.test_a_count_of_unblank_valid_ballots_writes_every_required_field
    #[test]
    fn a_count_of_unblank_valid_ballots_writes_every_required_field() {
        let text = import_csv(
            "PAPER",
            "North",
            "mayor",
            &[("alice".into(), 4), ("bob".into(), 2)],
            2,
        )
        .unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[0],
            "channel,area_name,contest_external_id,field,candidate_external_id,value"
        );
        let mut rest = lines[1..].to_vec();
        rest.sort_unstable();
        let mut expected = vec![
            "PAPER,North,mayor,candidate_votes,alice,4",
            "PAPER,North,mayor,candidate_votes,bob,2",
            "PAPER,North,mayor,total_blank_votes,,0",
            "PAPER,North,mayor,implicit_invalid,,0",
            "PAPER,North,mayor,explicit_invalid,,0",
            "PAPER,North,mayor,total_valid_votes,,2",
            "PAPER,North,mayor,total_votes,,2",
            "PAPER,North,mayor,census,,2",
        ];
        expected.sort_unstable();
        assert_eq!(rest, expected);
    }

    /// ImportCsvTests.test_a_count_without_ballots_or_with_an_unknown_channel_is_refused
    #[test]
    fn a_count_without_ballots_or_with_an_unknown_channel_is_refused() {
        let alice = [("alice".to_string(), 1)];
        assert!(import_csv("PAPER", "North", "mayor", &alice, 0).is_err());
        assert!(import_csv("ONLINE", "North", "mayor", &alice, 1).is_err());
    }

    /// ImportCsvTests.test_the_preview_json_is_read_after_step_cli_success_line
    #[test]
    fn the_preview_json_is_read_after_step_cli_success_line() {
        let output =
            "noise\n\x1b[32mSuccess! Tally sheet import preview:\x1b[0m\n{\n  \"items\": []\n}\n";
        assert_eq!(
            json_after(output, PREVIEW_SUCCESS).unwrap(),
            json!({"items": []})
        );
        assert!(json_after(
            "Error! Failed to preview tally sheet import: x\n",
            PREVIEW_SUCCESS
        )
        .is_err());
    }

    /// DelegationTests.test_a_delegator_names_its_delegate_and_other_rows_leave_the_column_empty
    #[test]
    fn a_delegator_names_its_delegate_and_other_rows_leave_the_column_empty() {
        let (header, rows) =
            census_rows("t1", &four_voters(), "mayor", &IndexMap::new(), &[(3, 2)]).unwrap();
        assert_eq!(header.last().map(String::as_str), Some("delegate-vote-to"));
        assert_eq!(last(&rows), ["", "", "e2e-t1-a2", ""]);
    }

    /// DelegationTests.test_a_delegation_to_oneself_across_areas_or_beyond_the_census_is_refused
    #[test]
    fn a_delegation_to_oneself_across_areas_or_beyond_the_census_is_refused() {
        for delegation in [(3, 3), (3, 4), (3, 9)] {
            let refused = census_rows(
                "t1",
                &four_voters(),
                "mayor",
                &IndexMap::new(),
                &[delegation],
            );
            assert!(
                refused.unwrap_err().message.starts_with("ValueError: "),
                "{delegation:?}"
            );
        }
    }

    /// DelegationTests.test_weights_and_delegations_give_both_columns_in_that_order
    #[test]
    fn weights_and_delegations_give_both_columns_in_that_order() {
        let (header, rows) = census_rows(
            "t1",
            &four_voters(),
            "mayor",
            &weights(&[("North", 2)]),
            &[(3, 1)],
        )
        .unwrap();
        assert_eq!(
            header[header.len() - 2..],
            ["vote-weight", "delegate-vote-to"]
        );
        assert_eq!(rows[2][rows[2].len() - 2..], ["2", "e2e-t1-a1"]);
    }

    /// DelegationTests.test_the_realm_profile_declares_an_attribute_once_for_administrators_only
    #[test]
    fn the_realm_profile_declares_an_attribute_once_for_administrators_only() {
        let profile = json!({"attributes": [{"name": "area-id"}]});
        let mut realm = json!({"components": {USER_PROFILE_PROVIDER: [
            {"config": {USER_PROFILE_CONFIG: [profile.to_string()]}}]}});
        declare_profile_attribute(&mut realm, "delegate-vote-to").unwrap();
        declare_profile_attribute(&mut realm, "delegate-vote-to").unwrap();
        let components = realm["components"][USER_PROFILE_PROVIDER]
            .as_array()
            .unwrap();
        assert_eq!(components.len(), 1);
        let stored: Json = serde_json::from_str(
            components[0]["config"][USER_PROFILE_CONFIG][0]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        let names: Vec<&Json> = stored["attributes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|attribute| &attribute["name"])
            .collect();
        assert_eq!(names, [&json!("area-id"), &json!("delegate-vote-to")]);
        assert_eq!(
            stored["attributes"][1]["permissions"],
            json!({"view": ["admin"], "edit": ["admin"]})
        );
    }

    /// DelegationTests.test_a_realm_without_a_user_profile_is_refused
    #[test]
    fn a_realm_without_a_user_profile_is_refused() {
        let mut realm = json!({"components": {}});
        assert!(declare_profile_attribute(&mut realm, "delegate-vote-to").is_err());
    }

    /// StepCliJsonTests.test_the_json_after_a_named_success_line_is_read
    #[test]
    fn the_json_after_a_named_success_line_is_read() {
        let output = "Success! Created tally sheet import:\n{\"id\": \"i1\"}\n";
        assert_eq!(
            json_after(output, "Success! Created tally sheet import:").unwrap(),
            json!({"id": "i1"})
        );
        assert!(json_after(output, "Success! Tally sheet import preview:").is_err());
    }
}

/// Ported from election/tally/test_tally_stack.py: the keywords whose check
/// differs by product, against a fake Hasura answering with fixed rows. Each
/// runs in a child process as the product named.
#[cfg(test)]
mod product_checks {
    use super::*;
    use crate::output::Status;
    use crate::test_support::{in_child, run_suite, Answer, FakeHttp, Outcome, Probe};

    const OVCS: &str = "ovcs";
    const RELEASE: &str = "release-10.1";

    /// Answers the tally session and key ceremony queries with fixed rows.
    #[derive(Clone, Default)]
    struct Admin {
        configuration: Json,
        ceremony_status: Json,
        styles: Vec<Json>,
    }

    impl Admin {
        fn configuration(configuration: Json) -> Self {
            Self {
                configuration,
                ..Self::default()
            }
        }

        fn ceremony_status(status: Json) -> Self {
            Self {
                ceremony_status: status,
                ..Self::default()
            }
        }

        fn answer(self) -> Answer {
            Box::new(move |request| {
                let query = request.query();
                let rows = if query.contains("sequent_backend_tally_session(") {
                    json!([{"configuration": self.configuration}])
                } else if query.contains("sequent_backend_keys_ceremony(") {
                    json!([{"trustee_ids": ["i1", "i2"], "execution_status": "SUCCESS",
                            "status": self.ceremony_status}])
                } else if query.contains("sequent_backend_trustee(") {
                    json!([{"name": "t1"}, {"name": "t2"}])
                } else if query.contains("sequent_backend_ballot_publication(") {
                    json!([{"id": "p1"}])
                } else if query.contains("sequent_backend_ballot_style(") {
                    Json::Array(
                        self.styles
                            .iter()
                            .map(|style| json!({"ballot_eml": style.to_string()}))
                            .collect(),
                    )
                } else {
                    return (200, json!({"errors": [{"message": query}]}).to_string());
                };
                (200, json!({"data": {"rows": rows}}).to_string())
            })
        }
    }

    /// Whether this is the child running as `product`.
    fn as_product(test: &str, product: &str) -> bool {
        in_child(
            module_path!(),
            test,
            &[("STEP_E2E_PRODUCT", std::ffi::OsStr::new(product))],
        )
    }

    /// Runs `keyword` against `admin`, with session s1, ceremony k1 and area North.
    fn run(admin: Admin, keyword: &str) -> Outcome {
        let http = FakeHttp::serve(admin.answer());
        http.point_the_stack_here();
        let set_up: Probe = Box::new(|ctx| {
            ctx.with_library::<TallyStack, _>("TallyStack", |me, _| {
                me.base.event = Some("ev".into());
                me.session = Some("s1".into());
                me.ceremony = Some("k1".into());
                me.area_ids.insert("North".into(), json!("a-north"));
            })
        });
        run_suite(
            &format!(
                "*** Settings ***\nLibrary    TallyStack\nLibrary    Probes\n\n\
                 *** Test Cases ***\nCase\n    Probe set up\n    {keyword}\n"
            ),
            vec![("set up", set_up)],
        )
        .remove(0)
    }

    fn passes(admin: Admin, keyword: &str) {
        let outcome = run(admin, keyword);
        assert_eq!(
            outcome.status,
            Status::Pass,
            "{keyword}: {}",
            outcome.message
        );
    }

    /// An assertion fails the keyword, its message starting with `start`.
    fn fails(admin: Admin, keyword: &str, start: &str) {
        let outcome = run(admin, keyword);
        assert_eq!(outcome.status, Status::Fail, "{keyword} passed");
        assert!(
            outcome.message.starts_with(start),
            "{keyword}: {}",
            outcome.message
        );
    }

    fn recorded() -> Json {
        json!({"weighted_voting_policy": "disabled-weighted-voting", "batch_anonymity_policy": "warn"})
    }

    const CONFIGURATION: &str = "The recorded tally configuration has";

    /// From `RecordedConfiguration.test_ovcs_compares_the_batch_anonymity_policy`.
    #[test]
    fn ovcs_compares_the_batch_anonymity_policy() {
        if !as_product("ovcs_compares_the_batch_anonymity_policy", OVCS) {
            return;
        }
        passes(
            Admin::configuration(recorded()),
            &format!("{CONFIGURATION}    batch_anonymity_policy=warn"),
        );
        fails(
            Admin::configuration(recorded()),
            &format!("{CONFIGURATION}    batch_anonymity_policy=refuse"),
            "Recorded tally configuration: expected",
        );
    }

    /// From `RecordedConfiguration.test_release_requires_no_batch_anonymity_policy`.
    #[test]
    fn release_requires_no_batch_anonymity_policy() {
        if !as_product("release_requires_no_batch_anonymity_policy", RELEASE) {
            return;
        }
        passes(
            Admin::configuration(json!({"weighted_voting_policy": "disabled-weighted-voting"})),
            &format!(
                "{CONFIGURATION}    weighted_voting_policy=disabled-weighted-voting    \
                 batch_anonymity_policy=warn"
            ),
        );
        fails(
            Admin::configuration(recorded()),
            &format!("{CONFIGURATION}    batch_anonymity_policy=warn"),
            "Recorded tally configuration: expected",
        );
    }

    /// From `RecordedConfiguration.test_release_still_compares_the_other_fields`.
    #[test]
    fn release_still_compares_the_other_fields() {
        if !as_product("release_still_compares_the_other_fields", RELEASE) {
            return;
        }
        fails(
            Admin::configuration(recorded()),
            &format!("{CONFIGURATION}    weighted_voting_policy=voters-weighted-voting"),
            "Recorded tally configuration: expected",
        );
    }

    fn trustees() -> Json {
        json!([{"name": "t1", "status": "KEY_GENERATED"}, {"name": "t2", "status": "KEY_CHECKED"}])
    }

    const DERIVED: &str = "Every trustee of the key ceremony derived the joint public key";

    /// From `CeremonyKey.test_ovcs_needs_the_joint_key_hash`.
    #[test]
    fn ovcs_needs_the_joint_key_hash() {
        if !as_product("ovcs_needs_the_joint_key_hash", OVCS) {
            return;
        }
        passes(
            Admin::ceremony_status(json!({"trustees": trustees(), "public_key_hash": "h"})),
            DERIVED,
        );
        fails(
            Admin::ceremony_status(json!({"trustees": trustees(), "public_key": "pk"})),
            DERIVED,
            "The key ceremony holds no joint public key",
        );
    }

    /// From `CeremonyKey.test_release_needs_the_joint_public_key`.
    #[test]
    fn release_needs_the_joint_public_key() {
        if !as_product("release_needs_the_joint_public_key", RELEASE) {
            return;
        }
        passes(
            Admin::ceremony_status(json!({"trustees": trustees(), "public_key": "pk"})),
            DERIVED,
        );
        let waiting = json!([{"name": "t1", "status": "WAITING"}, trustees()[1]]);
        fails(
            Admin::ceremony_status(json!({"trustees": waiting, "public_key": "pk"})),
            DERIVED,
            "Trustees that did not derive the joint public key: expected",
        );
    }

    const STYLE: &str = "The ballot style published for North encrypts to the started key ceremony";

    /// From `CeremonyKey.test_ovcs_style_names_the_ceremony`.
    #[test]
    fn ovcs_style_names_the_ceremony() {
        if !as_product("ovcs_style_names_the_ceremony", OVCS) {
            return;
        }
        let style = |ceremony: &str| Admin {
            styles: vec![
                json!({"area_id": "a-north", "public_key": {"public_key": "pk", "keys_ceremony_id": ceremony}}),
            ],
            ..Admin::default()
        };
        passes(style("k1"), STYLE);
        fails(
            style("k2"),
            STYLE,
            "Key ceremony of the ballot published for North: expected",
        );
    }

    /// From `CeremonyKey.test_release_style_carries_the_ceremony_key`.
    #[test]
    fn release_style_carries_the_ceremony_key() {
        if !as_product("release_style_carries_the_ceremony_key", RELEASE) {
            return;
        }
        let admin = |status: Json| Admin {
            ceremony_status: status,
            styles: vec![
                json!({"area_id": "a-north", "public_key": {"public_key": "pk", "is_demo": false}}),
            ],
            ..Admin::default()
        };
        passes(admin(json!({"public_key": "pk"})), STYLE);
        fails(
            admin(json!({"public_key": "other"})),
            STYLE,
            "Public key of the ballot published for North: expected",
        );
        fails(
            admin(json!({})),
            STYLE,
            "The started key ceremony holds no joint public key",
        );
    }
}

/// Ported from `DelegationTests.test_a_delegator_is_in_the_census_and_does_not_cast_a_second_vote`
/// in tally/test_tally_oracles.py: the voters cast through a fake Hasura and
/// portal and a shell-script step-cli, which keeps every selection it encrypts.
#[cfg(test)]
mod delegation {
    use super::*;
    use crate::output::Status;
    use crate::test_support::{fake_step_cli, run_suite, step_cli_lane, FakeHttp, Probe};
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn a_delegator_is_in_the_census_and_does_not_cast_a_second_vote() {
        let Some(directory) = step_cli_lane(
            module_path!(),
            "a_delegator_is_in_the_census_and_does_not_cast_a_second_vote",
            &[],
        ) else {
            return;
        };
        let encrypted = directory.join("encrypted");
        fake_step_cli(
            &directory.join("bin").join("step-cli"),
            &directory.join("step-cli-calls"),
            &format!(
                "encrypt) cat \"$4\" >> '{}'; echo >> '{}'\n  \
                 echo '{{\"ballotId\": \"x\", \"electionId\": \"e1\", \"content\": \"c\"}}' ;;",
                encrypted.display(),
                encrypted.display()
            ),
        );
        let style = json!({"contests": [{"id": "mayor", "candidates": [
            {"id": "ca", "name": "Alice"}, {"id": "cb", "name": "Bob"}]}]});
        let http = FakeHttp::serve(Box::new(move |request: &crate::test_support::Request| {
            let query = request.query();
            if request.path.ends_with("/style.json") {
                return (200, json!({"ballot_eml": style.to_string()}).to_string());
            }
            if request.path.ends_with("/event.json") {
                return (200, "{}".into());
            }
            let host = request.header("Host").unwrap_or_default().to_string();
            let data = if query.contains("sequent_backend_contest(") {
                json!({"rows": [{"id": "c1", "counting_algorithm": "plurality-at-large",
                                 "presentation": {}}]})
            } else if query.contains("get_ballot_files_urls") {
                json!({
                    "get_ballot_files_urls": {"files": [{"election_id": "e1", "urls": {
                        "event_url": format!("http://{host}/event.json"),
                        "style_url": format!("http://{host}/style.json"),
                    }}]},
                    "cast_votes": [],
                })
            } else if query.contains("insert_cast_vote") {
                json!({"insert_cast_vote": {"ballot_id": "x"}})
            } else {
                return (200, json!({"errors": [{"message": query}]}).to_string());
            };
            (200, json!({"data": data}).to_string())
        }));
        http.point_the_stack_here();
        let seen = Rc::new(RefCell::new((0, Vec::new())));
        let kept = seen.clone();
        let set_up: Probe = Box::new(|ctx| {
            ctx.with_library::<TallyStack, _>("TallyStack", |me, _| {
                let base = &mut me.base;
                base.event = Some("ev".into());
                base.elections = vec![json!({"id": "e1"})];
                base.voters = (1..=3).map(|n| format!("voter{n}")).collect();
                base.tokens = (1..=3).map(|n| (n, format!("t{n}"))).collect();
                base.portal = Some(Portal::new("ev")?);
                Ok::<(), Failure>(())
            })?
        });
        let keep: Probe = Box::new(move |ctx| {
            let state = ctx.with_library::<TallyStack, _>("TallyStack", |me, _| {
                (me.base.electorate, me.delegations.clone())
            })?;
            *kept.borrow_mut() = state;
            Ok(())
        });
        let outcomes = run_suite(
            "*** Settings ***\nLibrary    TallyStack\nLibrary    Probes\n\n\
             *** Test Cases ***\nCase\n    Probe set up\n    \
             The voters of North prefer    Alice\n    \
             One additional voter in North delegates to voter 1 and does not vote\n    \
             The voters of South prefer    Bob\n    \
             Every voter casts their preference\n    Probe keep\n",
            vec![("set up", set_up), ("keep", keep)],
        );
        assert_eq!(outcomes[0].status, Status::Pass, "{}", outcomes[0].message);
        assert_eq!(*seen.borrow(), (3, vec![(2, 1)]));
        // Who cast: the voters whose token sent a ballot, in order.
        let casters: Vec<String> = http
            .requests()
            .iter()
            .filter(|request| request.query().contains("insert_cast_vote"))
            .filter_map(|request| request.header("Authorization").map(str::to_string))
            .collect();
        assert_eq!(casters, ["Bearer t1", "Bearer t3"]);
        // What each marked: the candidates selected in each encrypted selection.
        let names = [("ca", "Alice"), ("cb", "Bob")];
        let marks: Vec<Vec<&str>> = std::fs::read_to_string(&encrypted)
            .unwrap()
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                let selection: Json = serde_json::from_str(line).unwrap();
                selection[0]["choices"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|choice| choice["selected"] == json!(0))
                    .filter_map(|choice| {
                        names
                            .iter()
                            .find(|(id, _)| choice["id"] == json!(id))
                            .map(|(_, name)| *name)
                    })
                    .collect()
            })
            .collect();
        assert_eq!(marks, [vec!["Alice"], vec!["Bob"]]);
    }

    /// A ballot the box answers with another ballot's receipt is not taken as cast.
    #[test]
    fn a_receipt_for_another_ballot_fails_the_cast() {
        let Some(directory) = step_cli_lane(
            module_path!(),
            "a_receipt_for_another_ballot_fails_the_cast",
            &[],
        ) else {
            return;
        };
        fake_step_cli(
            &directory.join("bin").join("step-cli"),
            &directory.join("step-cli-calls"),
            "encrypt) echo '{\"ballotId\": \"mine\", \"electionId\": \"e1\", \"content\": \"c\"}' ;;",
        );
        let style =
            json!({"contests": [{"id": "mayor", "candidates": [{"id": "ca", "name": "Alice"}]}]});
        let http = FakeHttp::serve(Box::new(move |request: &crate::test_support::Request| {
            let query = request.query();
            if request.path.ends_with("/style.json") {
                return (200, json!({"ballot_eml": style.to_string()}).to_string());
            }
            if request.path.ends_with("/event.json") {
                return (200, "{}".into());
            }
            let host = request.header("Host").unwrap_or_default().to_string();
            let data = if query.contains("sequent_backend_contest(") {
                json!({"rows": [{"id": "c1", "counting_algorithm": "plurality-at-large",
                                 "presentation": {}}]})
            } else if query.contains("get_ballot_files_urls") {
                json!({
                    "get_ballot_files_urls": {"files": [{"election_id": "e1", "urls": {
                        "event_url": format!("http://{host}/event.json"),
                        "style_url": format!("http://{host}/style.json"),
                    }}]},
                    "cast_votes": [],
                })
            } else if query.contains("insert_cast_vote") {
                json!({"insert_cast_vote": {"ballot_id": "another"}})
            } else {
                return (200, json!({"errors": [{"message": query}]}).to_string());
            };
            (200, json!({"data": data}).to_string())
        }));
        http.point_the_stack_here();
        let set_up: Probe = Box::new(|ctx| {
            ctx.with_library::<TallyStack, _>("TallyStack", |me, _| {
                let base = &mut me.base;
                base.event = Some("ev".into());
                base.elections = vec![json!({"id": "e1"})];
                base.voters = vec!["voter1".into()];
                base.tokens = [(1, "t1".to_string())].into_iter().collect();
                base.portal = Some(Portal::new("ev")?);
                Ok::<(), Failure>(())
            })?
        });
        let outcomes = run_suite(
            "*** Settings ***\nLibrary    TallyStack\nLibrary    Probes\n\n\
             *** Test Cases ***\nCase\n    Probe set up\n    \
             The voters of North prefer    Alice\n    \
             Every voter casts their preference\n",
            vec![("set up", set_up)],
        );
        assert_eq!(outcomes[0].status, Status::Fail, "{}", outcomes[0].message);
        assert!(
            outcomes[0].message.contains("Receipt ballot ID"),
            "{}",
            outcomes[0].message
        );
    }
}

/// The tally session checks that watch the session over time: a held tally's
/// results and a log awaited from a session that failed.
#[cfg(test)]
mod session_watch {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use super::*;
    use crate::output::Status;
    use crate::test_support::{in_child, run_suite, FakeHttp, Outcome, Probe};

    /// Serves the session's status and its executions, the `read`th time each is read.
    fn serve(session: fn(usize) -> Json, executions: fn(usize) -> Json) -> FakeHttp {
        let reads = Arc::new(AtomicUsize::new(0));
        let http = FakeHttp::serve(Box::new(move |request: &crate::test_support::Request| {
            let query = request.query();
            let rows = if query.contains("sequent_backend_tally_session(") {
                json!([{"execution_status": session(reads.fetch_add(1, Ordering::SeqCst))}])
            } else if query.contains("sequent_backend_tally_session_execution(") {
                executions(reads.load(Ordering::SeqCst))
            } else {
                return (200, json!({"errors": [{"message": query}]}).to_string());
            };
            (200, json!({"data": {"rows": rows}}).to_string())
        }));
        http.point_the_stack_here();
        http
    }

    fn run(line: &str) -> Outcome {
        let set_up: Probe = Box::new(|ctx| {
            ctx.with_library::<TallyStack, _>("TallyStack", |me, _| {
                me.base.event = Some("ev".into());
                me.session = Some("s1".into());
            })
        });
        run_suite(
            &format!(
                "*** Settings ***\nLibrary    TallyStack\nLibrary    Probes\n\n\
                 *** Test Cases ***\nCase\n    Probe set up\n    {line}\n"
            ),
            vec![("set up", set_up)],
        )
        .remove(0)
    }

    /// A held session that stores results after the first read fails the check.
    #[test]
    fn results_stored_after_the_first_read_fail_a_held_tally() {
        if !in_child(
            module_path!(),
            "results_stored_after_the_first_read_fail_a_held_tally",
            &[],
        ) {
            return;
        }
        let _http = serve(
            |_| json!("IN_PROGRESS"),
            |read| {
                if read < 2 {
                    json!([{"status": {}, "results_event_id": null}])
                } else {
                    json!([{"status": {}, "results_event_id": "r1"}])
                }
            },
        );
        let outcome = run("The tally stores no results");
        assert_eq!(outcome.status, Status::Fail, "{}", outcome.message);
        assert!(
            outcome
                .message
                .contains("Results events of the tally session"),
            "{}",
            outcome.message
        );
    }

    /// A session that ended without results passes at once.
    #[test]
    fn a_tally_that_ended_without_results_holds_none() {
        if !in_child(
            module_path!(),
            "a_tally_that_ended_without_results_holds_none",
            &[],
        ) {
            return;
        }
        let _http = serve(
            |_| json!(TALLY_FAILED),
            |_| json!([{"status": {}, "results_event_id": null}]),
        );
        let outcome = run("The tally stores no results");
        assert_eq!(outcome.status, Status::Pass, "{}", outcome.message);
    }

    /// A failed session never logs what the case waits for: the wait fails at once.
    #[test]
    fn a_failed_tally_ends_the_wait_for_its_log() {
        if !in_child(
            module_path!(),
            "a_failed_tally_ends_the_wait_for_its_log",
            &[],
        ) {
            return;
        }
        let _http = serve(
            |_| json!(TALLY_FAILED),
            |_| {
                json!([{"status": {"logs": [{"log_text": "other"}],
                                   "failure": {"reason": "TRUSTEE_HALTED", "detail": "t1 halted"}}}])
            },
        );
        let outcome = run("The tally is held with a log mentioning \"never logged\"");
        assert_eq!(outcome.status, Status::Fail, "{}", outcome.message);
        assert!(
            outcome
                .message
                .contains("the tally failed: TRUSTEE_HALTED: t1 halted"),
            "{}",
            outcome.message
        );
    }

    /// Review F13: a session that ended in SUCCESS without the log was waited
    /// on for 900 seconds.
    #[test]
    fn a_tally_that_succeeded_ends_the_wait_for_its_log() {
        if !in_child(
            module_path!(),
            "a_tally_that_succeeded_ends_the_wait_for_its_log",
            &[],
        ) {
            return;
        }
        let _http = serve(
            |_| json!("SUCCESS"),
            |_| json!([{"status": {"logs": [{"log_text": "other"}]}}]),
        );
        let outcome = run("The tally is held with a log mentioning \"never logged\"");
        assert_eq!(outcome.status, Status::Fail, "{}", outcome.message);
        assert!(
            outcome
                .message
                .contains("the tally ended SUCCESS without that log"),
            "{}",
            outcome.message
        );
    }

    #[test]
    fn a_review_that_exits_non_zero_without_an_error_line_failed() {
        assert_eq!(review_failure(0, "Success!"), None);
        assert_eq!(
            review_failure(0, "x\nError! Failed to review tally sheet: no").as_deref(),
            Some("Error! Failed to review tally sheet: no")
        );
        let crashed = review_failure(101, "thread 'main' panicked").expect("failed");
        assert!(
            crashed.starts_with("step-cli exited with status 101"),
            "{crashed}"
        );
    }

    #[test]
    fn only_the_plain_text_marker_as_the_whole_error_is_a_plain_text_refusal() {
        let text = "Failed to review tally sheet";
        assert!(plain_text_refusal(
            "Error! Failed to review tally sheet: not a valid json response from webhook",
            text
        ));
        for other in [
            "Error! Failed to review tally sheet: HTTP Status: 502 Bad Gateway\nnot a valid json response from webhook",
            "Error! Failed to review tally sheet: error sending request for url",
            "Error! Failed to create tally sheet: not a valid json response from webhook",
        ] {
            assert!(!plain_text_refusal(other, text), "{other}");
        }
    }
}
