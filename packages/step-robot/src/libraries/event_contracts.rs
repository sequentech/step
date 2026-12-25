// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `EventContracts`: event, tenant and candidate configuration keywords on top
//! of `BatteryElection`, ported from `scripts/e2e/robot/battery/event/EventContracts.py`.
//!
//! Read-back suites share the configured events in `configured-events.json`:
//! each is imported and published once per run and every case only reads it.
//! Cases that change product state use their own `BatteryElection` event.
//!
//! The same library serves both product lines ([`super::product`]). A configured
//! event's `product:<name>` block holds the settings only that product declares;
//! they are written after the shared ones, and only for that product.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Map, Value as Json};
use sha2::Digest;

use super::battery_election::{equal, refused_by_the_product, BatteryElection, Outcome};
use super::election_stack::tally_results_database_rows;
use super::fixtures;
use super::journeys::client::{self, event_realm, wait_until, Error, Hasura, Keycloak, StepCli};
use super::journeys::voting;
use super::product::{is_ovcs, product, PRODUCTS, TAG_PREFIX};
use super::py::{self, assertion, repr_str, value_error};
use super::settings::{self, english_name, is_falsy, show};
use crate::exec::Ctx;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

/// The action a tried publication records.
const PUBLISHING: &str = "Publishing the ballot";
/// The action a census import records.
const IMPORTING_CENSUS: &str = "Importing the census";
const FIXTURE_EVENT_ID: &str = "bdb79900-a46f-4539-8eb6-09c428b5e9c9";
const IMPORT_TASK_FAILED: &str = "Import election event task failed";
const TENANT_LOGS_EXPORT_ROLE: &str = "tenant-logs-export";

static ERROR_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^Error!").expect("valid pattern"));

thread_local! {
    static IMPORTED: RefCell<HashMap<String, BatteryElection>> = RefCell::new(HashMap::new());
    static FAILED: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
    /// The configured event the running case read, for its evidence (Python keeps it on
    /// the suite's EventContracts instance).
    static USED_EVENT: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Removes the shared configured events' CLI sessions at the end of the run.
pub fn cleanup_imported() {
    IMPORTED.with(|imported| {
        for election in imported.borrow_mut().values_mut() {
            election.cleanup();
        }
    });
}

fn authored_events() -> Result<Json, Failure> {
    let path =
        fixtures::repository_root().join("scripts/e2e/robot/battery/event/configured-events.json");
    let text = std::fs::read_to_string(&path).map_err(|error| {
        client::named("FileNotFoundError", format!("{error}: {}", path.display()))
    })?;
    py::json_loads(&text)
}

/// One setting of a tally results database row: JSON columns parsed, flags read
/// as booleans when a boolean is expected.
///
/// # Errors
/// When the path cannot be read.
pub fn results_database_value(
    row: &Json,
    path: &str,
    expected: Option<&Json>,
) -> Result<Option<Json>, Failure> {
    let column = path.split('.').next().unwrap_or_default();
    let mut row = row.clone();
    if let Some(Json::String(text)) = row.get(column) {
        if text.starts_with('{') || text.starts_with('[') {
            row[column] = py::json_loads(text)?;
        }
    }
    let actual = settings::read(&row, path)?;
    if let Some(Json::Bool(_)) = expected {
        match &actual {
            Some(Json::Number(number)) if number.is_i64() => {
                return Ok(Some(json!(number.as_i64() != Some(0))))
            }
            Some(Json::String(text)) if text == "true" || text == "false" => {
                return Ok(Some(json!(text == "true")))
            }
            _ => {}
        }
    }
    Ok(actual)
}

/// The fixture owners of one configured event for product `name`, without its run
/// markers (`tally`): the shared assignments, then those of the event's
/// `product:<name>` block, in that order. The other product's block is left out.
///
/// # Errors
/// An unknown product.
pub fn owners(authored: &Json, name: &str) -> Result<Map<String, Json>, Failure> {
    if !PRODUCTS.contains(&name) {
        return Err(value_error(format!("Unknown product {}", repr_str(name))));
    }
    let mut merged = Map::new();
    for (owner, assignments) in authored.as_object().into_iter().flatten() {
        if owner != "tally" && !owner.starts_with(TAG_PREFIX) {
            merged.insert(owner.clone(), assignments.clone());
        }
    }
    let block = authored.get(format!("{TAG_PREFIX}{name}").as_str());
    for (owner, assignments) in block.and_then(Json::as_object).into_iter().flatten() {
        let entry = merged
            .entry(owner.clone())
            .or_insert_with(|| Json::Object(Map::new()));
        if let (Json::Object(entry), Json::Object(assignments)) = (entry, assignments) {
            for (path, value) in assignments {
                entry.insert(path.clone(), value.clone());
            }
        }
    }
    Ok(merged)
}

/// Writes each authored setting of one configured event into its fixture.
///
/// # Errors
/// When a setting names an unknown owner, or the product is unknown.
pub fn author(election: &mut BatteryElection, authored: &Json) -> Result<(), Failure> {
    author_for(election, authored, &product()?)
}

/// [`author`] as product `name` authors it.
///
/// # Errors
/// When a setting names an unknown owner, or the product is unknown.
pub fn author_for(
    election: &mut BatteryElection,
    authored: &Json,
    name: &str,
) -> Result<(), Failure> {
    for (owner, assignments) in owners(authored, name)? {
        for (path, value) in assignments.as_object().into_iter().flatten() {
            election.set_fixture_setting(&owner, path, value.clone())?;
        }
    }
    Ok(())
}

/// The lower-case hex SHA-256 of a file, as `import-voters --sha256` takes it.
///
/// # Errors
/// When the file cannot be read.
fn file_sha256(path: &std::path::Path) -> Result<String, Failure> {
    Ok(hex::encode(sha2::Sha256::digest(
        std::fs::read(path).map_err(|error| client::named("OSError", error))?,
    )))
}

/// The manifest a SQL export of an audit log ends with.
///
/// # Errors
/// When the export has none.
pub fn sql_export_manifest(text: &str) -> Result<Json, Failure> {
    static MANIFEST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"INSERT INTO audit_log_export VALUES \('((?:[^']|'')*)'::jsonb\);")
            .expect("valid pattern")
    });
    let found = MANIFEST
        .captures_iter(text)
        .last()
        .ok_or_else(|| assertion("The SQL export has no audit_log_export manifest"))?;
    py::json_loads(&found[1].replace("''", "'"))
}

fn messages(logs: Option<&Json>) -> String {
    logs.and_then(Json::as_array)
        .into_iter()
        .flatten()
        .map(|entry| match entry {
            Json::Object(map) => map.get("log_text").map(py::str).unwrap_or_default(),
            other => py::str(other),
        })
        .collect::<Vec<_>>()
        .join(" ")
        .replace("\\\"", "\"")
}

/// `f"{type(error).__name__}: {str(error)[:300]}"`, the class carried by the failure.
fn described(failure: &Failure) -> String {
    py::described(failure, 300)
}

/// Runs `f` with configured event `name`, importing and preparing it first.
fn with_configured<R>(
    ctx: &mut Ctx<'_>,
    name: &str,
    f: impl FnOnce(&mut BatteryElection, &mut Ctx<'_>) -> Result<R, Failure>,
) -> Result<R, Failure> {
    if let Some(reason) = FAILED.with(|failed| failed.borrow().get(name).cloned()) {
        return Err(assertion(format!(
            "Configured event {name} could not be prepared: {reason}"
        )));
    }
    if !IMPORTED.with(|imported| imported.borrow().contains_key(name)) {
        let authored = authored_events()?;
        let Some(settings_by_owner) = authored.get(name) else {
            return Err(value_error(format!(
                "No configured event {name} in configured-events.json"
            )));
        };
        let mut election = BatteryElection::default();
        election.new_event(1)?;
        author(&mut election, settings_by_owner)?;
        let result = (|| {
            election.import_event(ctx)?;
            if settings_by_owner.get("tally").is_some_and(|t| !is_falsy(t)) {
                election.key_ceremony(ctx)?;
                election.publish(ctx)?;
                election.set_event_voting(ctx, "OPEN")?;
                let outcome = election.cast(ctx, 1, "Alice")?;
                if !outcome.accepted {
                    return Err(assertion(outcome.describe()));
                }
                if election.election_statuses()?.get("voting_status") != Some(&json!("CLOSED")) {
                    election.set_event_voting(ctx, "CLOSED")?;
                }
                election.tally(ctx)?;
            } else {
                let policy = election.document["election_event"]
                    .get("presentation")
                    .and_then(|p| p.get("ceremonies_policy"))
                    .cloned();
                // OVCS rejects a demo key on a manual-ceremonies event; release 10.1
                // publishes it without a key ceremony.
                if is_ovcs()? && policy == Some(json!("manual-ceremonies")) {
                    election.key_ceremony(ctx)?;
                }
                election.publish(ctx)?;
            }
            Ok::<(), Failure>(())
        })();
        if let Err(failure) = result {
            FAILED.with(|failed| {
                failed
                    .borrow_mut()
                    .insert(name.to_string(), described(&failure))
            });
            election.cleanup();
            return Err(failure);
        }
        ctx.info(format!(
            "Configured event {name} was imported as {} and prepared.",
            election.event()?
        ));
        IMPORTED.with(|imported| imported.borrow_mut().insert(name.to_string(), election));
    }
    let mut election = IMPORTED
        .with(|imported| imported.borrow_mut().remove(name))
        .ok_or_else(|| py::key_error(name))?;
    USED_EVENT.with(|used| *used.borrow_mut() = election.event.clone());
    let result = f(&mut election, ctx);
    IMPORTED.with(|imported| imported.borrow_mut().insert(name.to_string(), election));
    result
}

#[derive(Default)]
struct EventContracts {
    original_tenant: Option<Json>,
    export_manifest: Option<Json>,
}

impl Library for EventContracts {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }

    /// A case that read a configured event leaves that event's evidence when the lane
    /// asks for it (super::evidence).
    fn end_test(&mut self, ctx: &mut Ctx<'_>) {
        let event = USED_EVENT.with(|used| used.borrow_mut().take());
        super::evidence::capture_test(ctx, event.as_deref());
    }
}

/// Runs `f` with this library's instance and the case's `BatteryElection`.
fn with(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut EventContracts, &mut BatteryElection, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    ctx.on::<EventContracts>(|me, ctx| {
        ctx.with_library::<BatteryElection, _>("BatteryElection", |election, ctx| {
            f(me, election, ctx)
        })?
        .map(|()| Value::None)
    })
}

fn me(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut EventContracts, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    ctx.on::<EventContracts>(|me, ctx| f(me, ctx).map(|()| Value::None))
}

fn done<R>(result: Result<R, Failure>) -> KwResult {
    result.map(|_| Value::None)
}

fn tenant_admin() -> Result<Hasura, Failure> {
    Ok(Hasura::with_token(&voting::admin_token()?, None))
}

fn tenant_row(hasura: &Hasura) -> Result<Json, Failure> {
    py::single(hasura.rows(
        "query ($id: uuid!) { rows: sequent_backend_tenant(where: {id: {_eq: $id}}) { settings annotations } }",
        json!({"id": client::tenant_id()?}),
    )?)
}

fn failed_tasks(election_event_id: &Json) -> Result<Vec<Json>, Failure> {
    let filter = json!({
        "tenant_id": {"_eq": client::tenant_id()?},
        "execution_status": {"_eq": "FAILED"},
        "election_event_id": {"_eq": election_event_id},
    });
    Ok(Hasura::admin()?.rows(
        "query ($where: sequent_backend_tasks_execution_bool_exp!) {
          rows: sequent_backend_tasks_execution(where: $where, order_by: {created_at: desc}, limit: 200) {
            type logs
          }
        }",
        json!({"where": filter}),
    )?)
}

fn event_json(election: &BatteryElection) -> Json {
    election
        .event
        .as_ref()
        .map_or(Json::Null, |event| json!(event))
}

fn task_texts(election: &BatteryElection) -> Result<Vec<String>, Failure> {
    Ok(failed_tasks(&event_json(election))?
        .iter()
        .map(|row| messages(row.get("logs")))
        .collect())
}

fn first_three(texts: &[String]) -> String {
    py::repr(&json!(texts.iter().take(3).collect::<Vec<_>>()))
}

fn outcome_lines(output: &str) -> String {
    py::splitlines(output)
        .into_iter()
        .filter(|line| line.contains("rror"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn set_outcome(ctx: &mut Ctx<'_>, election: &mut BatteryElection, outcome: Outcome) {
    ctx.info(outcome.describe());
    election.last_outcome = Some(outcome);
}

fn outcome(action: &str, accepted: bool, code: &str, message: &str) -> Outcome {
    Outcome {
        action: action.into(),
        accepted,
        code: code.into(),
        message: message.into(),
    }
}

fn describe_or(outcome: Option<&Outcome>, nothing: &str) -> String {
    outcome.map_or_else(|| nothing.to_string(), Outcome::describe)
}

fn ask_cast_vote_log(
    ctx: &mut Ctx<'_>,
    election: &mut BatteryElection,
    number: i64,
) -> Result<Outcome, Failure> {
    if !election.tokens.contains_key(&number) {
        election.sign_in(ctx, number)?;
    }
    let query = voting::portal_query("listCastVoteMessages")?;
    let token = election
        .tokens
        .get(&number)
        .cloned()
        .ok_or_else(|| Failure::fail(format!("KeyError: {number}")))?;
    let result = Hasura::with_token(&token, None).execute(
        &query,
        json!({"tenantId": client::tenant_id()?, "electionEventId": election.event,
               "electionId": election.election()?, "ballotId": ""}),
    )?;
    let errors = result.get("errors").filter(|e| !is_falsy(e));
    let listing = result
        .get("data")
        .filter(|d| !is_falsy(d))
        .and_then(|d| d.get("list_cast_vote_messages"))
        .filter(|l| !l.is_null());
    let outcome = match (errors, listing) {
        (None, Some(listing)) => {
            ctx.info(format!(
                "The log listed {} cast vote messages.",
                listing.get("total").map_or_else(|| "None".into(), py::str)
            ));
            outcome("The cast vote log request", true, "", "")
        }
        _ => {
            let error = errors
                .and_then(|e| e.get(0))
                .cloned()
                .unwrap_or_else(|| json!({}));
            let code = error
                .get("extensions")
                .filter(|e| !is_falsy(e))
                .and_then(|e| e.get("code"))
                .map(py::str)
                .unwrap_or_default();
            let message = error.get("message").map(py::str).unwrap_or_default();
            refused_by_the_product(
                "The cast vote log request",
                0,
                &format!("{code}: {message}"),
            )?;
            outcome("The cast vote log request", false, &code, &message)
        }
    };
    set_outcome(ctx, election, outcome.clone());
    Ok(outcome)
}

fn voter_realm(ctx: &mut Ctx<'_>, name: &str) -> Result<Json, Failure> {
    let event = with_configured(ctx, name, |election, _| election.event())?;
    Ok(Keycloak::new().admin("GET", &event_realm(&event)?, None, &[200])?)
}

fn language(realm: &Json) -> Json {
    let attributes = realm
        .get("attributes")
        .filter(|a| !is_falsy(a))
        .cloned()
        .unwrap_or_else(|| json!({}));
    json!([
        attributes
            .get("language_detection_policy")
            .cloned()
            .unwrap_or(Json::Null),
        attributes
            .get("forced_language_code")
            .cloned()
            .unwrap_or(Json::Null),
    ])
}

fn seals(election: &BatteryElection) -> Result<Vec<Json>, Error> {
    Hasura::admin()?.rows(
        "query ($election: uuid!) {
          rows: sequent_backend_ballot_box_seal(where: {election_id: {_eq: $election}}) {
            area_id status published_at public_path
          }
        }",
        json!({"election": election.election()?}),
    )
}

fn tenant_change(
    me: &mut EventContracts,
    column: &str,
    path: &str,
    value: Option<&Json>,
) -> Result<Json, Failure> {
    if column != "settings" && column != "annotations" {
        return Err(value_error(
            "The tenant administrator edits settings or annotations",
        ));
    }
    let hasura = tenant_admin()?;
    let row = tenant_row(&hasura)?;
    if me.original_tenant.is_none() {
        me.original_tenant = Some(row.clone());
    }
    let mut changed = row
        .get(column)
        .filter(|v| !is_falsy(v))
        .cloned()
        .unwrap_or_else(|| json!({}));
    settings::write(&mut changed, path, value)?;
    Ok(hasura.query(
        &format!(
            "mutation ($id: uuid!, $value: jsonb!) {{
              update_sequent_backend_tenant(where: {{id: {{_eq: $id}}}}, _set: {{{column}: $value}}) {{ affected_rows }}
            }}"
        ),
        json!({"id": client::tenant_id()?, "value": changed}),
    )?)
}

// ----- Keywords ---------------------------------------------------------------------------------

fn kw_import_configured(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    done(with_configured(ctx, &name, |_, _| Ok(())))
}

fn kw_configured_stored(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (name, owner, path) = (
        args.string("name")?,
        args.string("owner")?,
        args.string("path")?,
    );
    let value = py::literal_value(args.get("value")?);
    done(with_configured(ctx, &name, |election, ctx| {
        election.check_stored(ctx, &owner, &path, &value)
    }))
}

fn kw_configured_absent(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (name, owner, path) = (
        args.string("name")?,
        args.string("owner")?,
        args.string("path")?,
    );
    done(with_configured(ctx, &name, |election, _| {
        election.check_stored_absent(&owner, &path)
    }))
}

fn kw_configured_published(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (name, path) = (args.string("name")?, args.string("path")?);
    let value = py::literal_value(args.get("value")?);
    done(with_configured(ctx, &name, |election, ctx| {
        election.check_published(ctx, &path, &value)
    }))
}

fn kw_configured_published_absent(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (name, path) = (args.string("name")?, args.string("path")?);
    done(with_configured(
        ctx,
        &name,
        |election, _| match settings::read(&election.published_style()?, &path)? {
            None | Some(Json::Null) => Ok(()),
            actual => Err(assertion(format!(
                "Published ballot style {path} is {}",
                show(actual.as_ref())
            ))),
        },
    ))
}

fn kw_results_database(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (name, owner, path) = (
        args.string("name")?,
        args.string("owner")?,
        args.string("path")?,
    );
    if authored_events()?
        .get(&name)
        .ok_or_else(|| py::key_error(&name))?
        .get("tally")
        .is_none_or(is_falsy)
    {
        return Err(value_error(format!(
            "Configured event {name} is not tallied"
        )));
    }
    done(with_configured(ctx, &name, |election, _| {
        let expected = election.stored(&owner, &path)?.filter(|v| !v.is_null());
        let expected = expected.ok_or_else(|| {
            assertion(format!(
                "Event {name} has no stored {owner} {path} to compare"
            ))
        })?;
        let table = if owner == "event" {
            "election_event".to_string()
        } else {
            owner.split(' ').next().unwrap_or_default().to_string()
        };
        let identifier = if owner == "event" {
            event_json(election)
        } else {
            py::at(&election.stored_item(&owner, "id")?, "id")?.clone()
        };
        let rows: Vec<Json> = tally_results_database_rows(election, &table)?
            .into_iter()
            .filter(|row| row.get("id") == Some(&identifier))
            .collect();
        if rows.len() != 1 {
            return Err(assertion(format!(
                "Expected one {owner} row in the tally results database, found {}",
                rows.len()
            )));
        }
        let actual = results_database_value(&rows[0], &path, Some(&expected))?;
        equal(
            actual.as_ref(),
            &expected,
            &format!("Tally results database {owner} {path}"),
        )
    }))
}

fn kw_audit_event_is_itself(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    done(with_configured(ctx, &name, |election, _| {
        let event = election.event()?;
        equal(
            election
                .stored("event", "audit_election_event_id")?
                .as_ref(),
            &json!(event),
            "Stored audit election event",
        )?;
        if event == FIXTURE_EVENT_ID {
            return Err(assertion("The import kept the exported event's own ID"));
        }
        Ok(())
    }))
}

fn kw_candidate_contest(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (name, candidate, contest) = (
        args.string("name")?,
        args.string("candidate")?,
        args.string("contest")?,
    );
    done(with_configured(ctx, &name, |election, _| {
        let stored = py::at(
            &election.stored_item(&format!("candidate {candidate}"), "contest_id")?,
            "contest_id",
        )?
        .clone();
        let contests: Vec<Json> = election
            .stored_rows("contest", "id presentation")?
            .into_iter()
            .filter(|row| english_name(row) == Some(json!(contest)))
            .map(|row| row.get("id").cloned().unwrap_or(Json::Null))
            .collect();
        equal(
            Some(&json!([stored])),
            &Json::Array(contests),
            &format!("Stored contest of {candidate}"),
        )?;
        let style = election.published_style()?;
        let published = py::single(
            py::at(&style, "contests")?
                .as_array()
                .into_iter()
                .flatten()
                .filter(|c| c.get("id") == Some(&stored))
                .cloned()
                .collect(),
        )?;
        let names: Vec<Json> = published
            .get("candidates")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .map(|c| english_name(c).unwrap_or(Json::Null))
            .collect();
        if !names.contains(&json!(candidate)) {
            return Err(assertion(format!(
                "The published contest {contest} lists {}",
                py::repr(&Json::Array(names))
            )));
        }
        Ok(())
    }))
}

fn kw_import_task_failed(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, ctx| {
        match &election.last_outcome {
            Some(outcome) if outcome.message.contains(IMPORT_TASK_FAILED) => {}
            other => {
                return Err(assertion(format!(
                    "The import was not refused by its task; step-cli said {}",
                    other
                        .as_ref()
                        .map_or_else(|| "nothing".to_string(), |o| py::head(&o.message, 300))
                )));
            }
        }
        ctx.info("step-cli reported that the import task failed.");
        Ok(())
    })
}

fn stored_elections(election: &BatteryElection) -> Result<(String, Vec<Json>), Failure> {
    let external = format!("council-{}", election.tag);
    let rows = Hasura::admin()?.rows(
        "query ($external: String!) {
          rows: sequent_backend_election(where: {external_id: {_eq: $external}}) { election_event_id }
        }",
        json!({"external": external}),
    )?;
    Ok((external, rows))
}

fn kw_no_event_stored(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, _| {
        let (external, rows) = stored_elections(election)?;
        equal(
            Some(&Json::Array(rows)),
            &json!([]),
            &format!("Stored elections of this case's event ({external})"),
        )
    })
}

fn kw_event_stored(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, _| {
        let (external, rows) = stored_elections(election)?;
        let ids: Vec<Json> = rows
            .iter()
            .map(|row| py::at(row, "election_event_id").cloned())
            .collect::<Result<_, _>>()?;
        equal(
            Some(&Json::Array(ids)),
            &json!([event_json(election)]),
            &format!("Stored elections of this case's event ({external})"),
        )
    })
}

fn kw_try_publish(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, ctx| {
        let event = election.event()?;
        let (status, output) =
            election.step(ctx, &["publish", "--election-event-id", &event], false)?;
        let refused = status != 0 || ERROR_LINE.is_match(&output);
        if refused {
            refused_by_the_product(PUBLISHING, status, &output)?;
        }
        let code = if refused { "publication-refused" } else { "" };
        set_outcome(
            ctx,
            election,
            outcome(PUBLISHING, !refused, code, &outcome_lines(&output)),
        );
        Ok(())
    })
}

/// The last outcome, which must be the publication the case tried.
fn publication(election: &BatteryElection) -> Result<&Outcome, Failure> {
    match &election.last_outcome {
        Some(outcome) if outcome.action == PUBLISHING => Ok(outcome),
        other => Err(assertion(format!(
            "The case tried no publication last; {}",
            describe_or(other.as_ref(), "nothing was tried")
        ))),
    }
}

fn kw_publication_refused(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, _| match publication(election)? {
        outcome if !outcome.accepted => Ok(()),
        outcome => Err(assertion(outcome.describe())),
    })
}

fn kw_publication_accepted(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, ctx| {
        match &election.last_outcome {
            Some(outcome) if outcome.accepted => {}
            Some(outcome) => return Err(assertion(outcome.describe())),
            None => {
                return Err(Failure::fail(
                    "AttributeError: 'NoneType' object has no attribute 'describe'",
                ))
            }
        }
        wait_until(
            ctx,
            "the published ballot style",
            |_| Ok(Some(election.published_styles()?).filter(|s| !s.is_empty())),
            300,
            2.0,
        )?;
        Ok(())
    })
}

fn kw_generation_reported(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let reason = args.string("reason")?;
    with(ctx, |_, election, ctx| {
        let texts = task_texts(election)?;
        let Some(found) = texts.iter().find(|text| text.contains(&reason)) else {
            return Err(assertion(format!(
                "No failed task of this event reports {}: {}",
                repr_str(&reason),
                first_three(&texts)
            )));
        };
        ctx.info(format!(
            "The failed ballot generation reported: {}",
            py::head(found, 800)
        ));
        Ok(())
    })
}

fn kw_ask_voting_status(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let action = args.string("action")?;
    with(ctx, |_, election, ctx| {
        let wanted = if action == "open" { "OPEN" } else { "CLOSED" };
        let event = election.event()?;
        let (status, output) = election.step(
            ctx,
            &[
                "update-event-voting-status",
                "--election-event-id",
                &event,
                "--voting-status",
                wanted,
                "--voting-channel",
                "ONLINE",
            ],
            false,
        )?;
        let refused = status != 0 || ERROR_LINE.is_match(&output);
        let action = format!("Setting online voting to {wanted}");
        if refused {
            refused_by_the_product(&action, status, &output)?;
        }
        set_outcome(
            ctx,
            election,
            outcome(&action, !refused, "", &outcome_lines(&output)),
        );
        Ok(())
    })
}

fn kw_require_ceremony_label(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, _| {
        let admin = tenant_admin()?;
        let trustees = Hasura::admin()?.rows(
            "query { rows: sequent_backend_trustee { name } }",
            Json::Null,
        )?;
        let names: Vec<Json> = trustees
            .iter()
            .map(|row| py::at(row, "name").cloned())
            .collect::<Result<_, _>>()?;
        if names.len() != 2 {
            return Err(assertion(format!(
                "Expected the two stack trustees, got {}",
                names.len()
            )));
        }
        let data = admin.query(
            "mutation ($event: String!, $trustees: [String!]) {
              create_keys_ceremony(object: {election_event_id: $event, threshold: 2,
                trustee_names: $trustees, name: \"Harbour keys\", is_automatic_ceremony: true}) {
                keys_ceremony_id error_message
              }
            }",
            json!({"event": election.event, "trustees": names}),
        )?;
        let result = py::at(&data, "create_keys_ceremony")?;
        equal(
            result.get("error_message"),
            &json!("permission-labels"),
            "Reason for refusing the key ceremony",
        )?;
        equal(
            result.get("keys_ceremony_id"),
            &json!(""),
            "Refused key ceremony ID",
        )?;
        let rows = Hasura::admin()?.rows(
            "query ($event: uuid!) {
              rows: sequent_backend_keys_ceremony(where: {election_event_id: {_eq: $event}}) { id }
            }",
            json!({"event": election.event}),
        )?;
        equal(
            Some(&json!(rows.len())),
            &json!(0),
            "Stored key ceremonies after refusal",
        )
    })
}

fn kw_archive_event(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, _| {
        let result = tenant_admin()?.query(
            "mutation ($id: uuid!) {
              update_sequent_backend_election_event(where: {id: {_eq: $id}}, _set: {is_archived: true}) { affected_rows }
            }",
            json!({"id": election.event}),
        )?;
        equal(
            py::at(&result, "update_sequent_backend_election_event")?.get("affected_rows"),
            &json!(1),
            "Archived events",
        )
    })
}

fn kw_refusal_exactly(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let text = args.string("text")?;
    with(ctx, |_, election, _| match &election.last_outcome {
        Some(outcome) if !outcome.accepted && outcome.message == text => Ok(()),
        other => Err(assertion(format!(
            "Expected a refusal reading exactly {}; {}",
            repr_str(&text),
            describe_or(other.as_ref(), "nothing happened")
        ))),
    })
}

fn kw_no_publication(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, _| {
        let rows = Hasura::admin()?.rows(
            "query ($event: uuid!) {
              rows: sequent_backend_ballot_publication(where: {election_event_id: {_eq: $event}}) { id }
            }",
            json!({"event": election.event}),
        )?;
        equal(
            Some(&Json::Array(rows)),
            &json!([]),
            "Ballot publications of the event",
        )
    })
}

fn kw_event_voting(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let status = args.string("status")?;
    with(ctx, |_, election, _| {
        let row = py::single(election.stored_rows("event", "status")?)?;
        let actual = row
            .get("status")
            .filter(|s| !is_falsy(s))
            .and_then(|s| s.get("voting_status"))
            .cloned();
        equal(
            Some(&actual.unwrap_or(Json::Null)),
            &json!(status.to_uppercase()),
            "Event online status",
        )
    })
}

fn kw_ask_log(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let number = py::int(args.get("number")?)?;
    with(ctx, |_, election, ctx| {
        ask_cast_vote_log(ctx, election, number).map(|_| ())
    })
}

fn kw_ask_configured_log(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (name, number) = (args.string("name")?, py::int(args.get("number")?)?);
    with(ctx, |_, election, ctx| {
        let outcome = with_configured(ctx, &name, |configured, ctx| {
            ask_cast_vote_log(ctx, configured, number)
        })?;
        election.last_outcome = Some(outcome);
        Ok(())
    })
}

fn kw_request(accepted: bool) -> impl Fn(&mut Ctx<'_>) -> KwResult {
    move |ctx| {
        with(ctx, |_, election, _| match &election.last_outcome {
            Some(outcome) if outcome.accepted == accepted => Ok(()),
            other => Err(assertion(describe_or(other.as_ref(), "No request"))),
        })
    }
}

fn kw_request_accepted(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    kw_request(true)(ctx)
}

fn kw_request_refused(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    kw_request(false)(ctx)
}

fn kw_realm_locale(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (name, locale) = (args.string("name")?, args.string("locale")?);
    let realm = voter_realm(ctx, &name)?;
    done(equal(
        Some(realm.get("defaultLocale").unwrap_or(&Json::Null)),
        &json!(locale),
        "Voter realm default locale",
    ))
}

fn kw_realm_forced(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (name, code) = (args.string("name")?, args.string("code")?);
    let realm = voter_realm(ctx, &name)?;
    done(equal(
        Some(&language(&realm)),
        &json!(["force-default", code]),
        "Voter realm language attributes",
    ))
}

fn kw_realm_not_forced(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    let realm = voter_realm(ctx, &name)?;
    done(equal(
        Some(&language(&realm)),
        &json!([null, null]),
        "Voter realm language attributes",
    ))
}

fn kw_results_index(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let status = args.string("status")?;
    with(ctx, |_, election, _| {
        // The action takes the event id as a uuid on OVCS and as a String on release 10.1.
        let admin = tenant_admin()?;
        let event_type = if is_ovcs()? { "uuid!" } else { "String!" };
        let data = admin.query(
            &format!(
                "mutation ($event: {event_type}) {{
              refreshResultsPublicationIndex(election_event_id: $event) {{
                election_event_id results_enabled
              }}
            }}"
            ),
            json!({"event": election.event}),
        )?;
        let result = py::at(&data, "refreshResultsPublicationIndex")?;
        equal(
            result.get("election_event_id"),
            &event_json(election),
            "Results index owner",
        )?;
        equal(
            result.get("results_enabled"),
            &json!(status == "enabled"),
            "Public results index enabled",
        )
    })
}

fn configure_website(
    ctx: &mut Ctx<'_>,
    election: &mut BatteryElection,
    args: &Args,
    check: bool,
) -> Result<(i32, String), Failure> {
    let (status, access, scope) = (
        args.string("status")?,
        args.string("access")?,
        args.string("scope")?,
    );
    let event = election.event()?;
    election.step(
        ctx,
        &[
            "configure-results-website",
            "--election-event-id",
            &event,
            "--status",
            &status,
            "--access",
            &access,
            "--visibility-scope",
            &scope,
        ],
        check,
    )
}

fn kw_configure_website(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    with(ctx, |_, election, ctx| {
        configure_website(ctx, election, args, true).map(|_| ())
    })
}

fn kw_try_configure_website(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    with(ctx, |_, election, ctx| {
        let (code, output) = configure_website(ctx, election, args, false)?;
        let refused = code != 0 || ERROR_LINE.is_match(&output);
        if refused {
            refused_by_the_product("Configuring the results website", code, &output)?;
        }
        let reason = if refused { "configuration-refused" } else { "" };
        set_outcome(
            ctx,
            election,
            outcome(
                "Configuring the results website",
                !refused,
                reason,
                &py::tail(&output, 600),
            ),
        );
        Ok(())
    })
}

fn kw_configuration_accepted(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, _| match &election.last_outcome {
        Some(outcome) if outcome.accepted => Ok(()),
        other => Err(assertion(describe_or(
            other.as_ref(),
            "Nothing was configured",
        ))),
    })
}

fn kw_configuration_refused(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let reason = args.string("reason")?;
    with(ctx, |_, election, _| match &election.last_outcome {
        Some(outcome) if !outcome.accepted && outcome.message.contains(&reason) => Ok(()),
        other => Err(assertion(format!(
            "Expected a refusal because {}; {}",
            repr_str(&reason),
            describe_or(other.as_ref(), "nothing happened")
        ))),
    })
}

fn kw_save_tenant(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (column, path, value) = (
        args.string("column")?,
        args.string("path")?,
        py::literal_value(args.get("value")?),
    );
    me(ctx, |me, _| {
        let result = tenant_change(me, &column, &path, Some(&value))?;
        equal(
            py::at(&result, "update_sequent_backend_tenant")?.get("affected_rows"),
            &json!(1),
            "Updated tenant rows",
        )
    })
}

fn kw_check_tenant(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (column, path, value) = (
        args.string("column")?,
        args.string("path")?,
        py::literal_value(args.get("value")?),
    );
    me(ctx, |_, ctx| {
        let row = tenant_row(&tenant_admin()?)?;
        let actual = settings::read(
            row.get(&column).ok_or_else(|| py::key_error(&column))?,
            &path,
        )?;
        equal(
            actual.as_ref(),
            &value,
            &format!("Stored tenant {column} {path}"),
        )?;
        ctx.info(format!(
            "The tenant row holds {column} {path} = {}.",
            show(actual.as_ref())
        ));
        Ok(())
    })
}

fn kw_remember_tenant(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    me(ctx, |me, _| {
        let hasura = tenant_admin()?;
        if me.original_tenant.is_none() {
            me.original_tenant = Some(tenant_row(&hasura)?);
        }
        Ok(())
    })
}

fn kw_restore_tenant(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    me(ctx, |me, _| {
        let Some(original) = me.original_tenant.clone() else {
            return Ok(());
        };
        tenant_admin()?.query(
            "mutation ($id: uuid!, $settings: jsonb, $annotations: jsonb) {
              update_sequent_backend_tenant(where: {id: {_eq: $id}}, _set: {settings: $settings, annotations: $annotations}) { affected_rows }
            }",
            json!({
                "id": client::tenant_id()?,
                "settings": original.get("settings").cloned().unwrap_or(Json::Null),
                "annotations": original.get("annotations").cloned().unwrap_or(Json::Null),
            }),
        )?;
        me.original_tenant = None;
        Ok(())
    })
}

fn kw_remove_tenant(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (column, path) = (args.string("column")?, args.string("path")?);
    me(ctx, |me, _| {
        tenant_change(me, &column, &path, None).map(|_| ())
    })
}

fn kw_export_log(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |me, election, ctx| {
        let token = voting::admin_token()?;
        let data = Hasura::with_token(&token, Some(TENANT_LOGS_EXPORT_ROLE)).query(
            "mutation { export: export_tenant_logs(format: \"SQL\", scope: \"TENANT_LOG\") {
                document_id task_execution { id } } }",
            Json::Null,
        )?;
        let result = py::at(&data, "export")?;
        let task = py::str(py::at(py::at(result, "task_execution")?, "id")?);
        election.completed(
            ctx,
            "sequent_backend_tasks_execution",
            &task,
            "The tenant log export",
            300,
        )?;
        let path = election.cli()?.directory.join("tenant-log.sql");
        let (document, output) = (
            py::str(py::at(result, "document_id")?),
            path.to_string_lossy().into_owned(),
        );
        election.step(
            ctx,
            &[
                "download-document",
                "--document-id",
                &document,
                "--output",
                &output,
            ],
            true,
        )?;
        let text =
            std::fs::read_to_string(&path).map_err(|error| client::named("OSError", error))?;
        let manifest = sql_export_manifest(&text)?;
        ctx.info(format!(
            "The export manifest names the time zone {}.",
            manifest
                .get("time_zone")
                .map_or_else(|| "None".into(), py::repr)
        ));
        me.export_manifest = Some(manifest);
        Ok(())
    })
}

fn kw_export_zone(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let zone = args.string("zone")?;
    me(ctx, |me, _| {
        let manifest = me.export_manifest.clone().ok_or_else(|| {
            Failure::fail(
                "AttributeError: 'EventContracts' object has no attribute 'export_manifest'",
            )
        })?;
        equal(
            Some(manifest.get("time_zone").unwrap_or(&Json::Null)),
            &json!(zone),
            "Time zone of the exported tenant log",
        )
    })
}

fn kw_published_present(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let path = args.string("path")?;
    with(ctx, |_, election, ctx| {
        match settings::read(&election.published_style()?, &path)? {
            None | Some(Json::Null) => Err(assertion(format!(
                "The published ballot style carries no {path}"
            ))),
            Some(_) => {
                ctx.info(format!("The published ballot style carries {path}."));
                Ok(())
            }
        }
    })
}

fn kw_published_absent(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let path = args.string("path")?;
    with(ctx, |_, election, _| {
        match settings::read(&election.published_style()?, &path)? {
            None | Some(Json::Null) => Ok(()),
            actual => Err(assertion(format!(
                "The published ballot style carries {path} = {}",
                show(actual.as_ref())
            ))),
        }
    })
}

fn kw_seal_count(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let count = py::int(args.get("count")?)?;
    with(ctx, |_, election, _| {
        equal(
            Some(&json!(seals(election)?.len())),
            &json!(count),
            "Ballot box seals of the election",
        )
    })
}

fn kw_seals_published(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let how = args.string("how")?;
    with(ctx, |_, election, ctx| {
        let mut seen: Option<Vec<Json>> = None;
        let result = wait_until(
            ctx,
            "the published ballot box seals",
            |_| {
                let rows = seals(election)?;
                let published = !rows.is_empty()
                    && rows
                        .iter()
                        .all(|row| row.get("published_at").is_some_and(|p| !is_falsy(p)));
                seen = Some(rows);
                Ok(published.then_some(()))
            },
            600,
            5.0,
        );
        if let Err(failure) = result {
            return Err(match failure.message.strip_prefix("TimeoutError: ") {
                Some(text) => assertion(format!(
                    "{text}. Last observed seals: {}",
                    seen.as_ref()
                        .map_or_else(|| "None".into(), |rows| py::repr(&json!(rows)))
                )),
                None => failure,
            });
        }
        let paths: Vec<Json> = seen
            .unwrap_or_default()
            .iter()
            .map(|row| row.get("public_path").cloned().unwrap_or(Json::Null))
            .collect();
        if how == "with" && paths.iter().any(is_falsy) {
            return Err(assertion(format!(
                "A published seal has no public record path: {}",
                py::repr(&json!(paths))
            )));
        }
        if how == "without" && paths.iter().any(|p| !is_falsy(p)) {
            return Err(assertion(format!(
                "A published seal has a public record path: {}",
                py::repr(&json!(paths))
            )));
        }
        Ok(())
    })
}

fn kw_publication_failed(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let reason = args.string("reason")?;
    with(ctx, |_, election, ctx| {
        let tried = publication(election)?;
        if !tried.accepted && tried.message.contains(&reason) {
            return Ok(());
        }
        let mut texts: Vec<String> = Vec::new();
        let result = wait_until(
            ctx,
            &format!("a failed task reporting {}", repr_str(&reason)),
            |_| {
                texts = task_texts(election)?;
                Ok(texts
                    .iter()
                    .any(|text| text.contains(&reason))
                    .then_some(()))
            },
            300,
            3.0,
        );
        if let Err(failure) = result {
            return Err(match failure.message.strip_prefix("TimeoutError: ") {
                Some(text) => assertion(format!("{text}. Failed tasks: {}", first_three(&texts))),
                None => failure,
            });
        }
        Ok(())
    })
}

fn kw_failed_task_reported(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let reason = args.string("reason")?;
    with(ctx, |_, election, _| {
        let texts = task_texts(election)?;
        if !texts.iter().any(|text| text.contains(&reason)) {
            return Err(assertion(format!(
                "No failed task of this event reports {}: {}",
                repr_str(&reason),
                first_three(&texts)
            )));
        }
        Ok(())
    })
}

fn kw_import_without_census(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, ctx| {
        let (status, output) = election.import(ctx)?;
        if status != 0 || ERROR_LINE.is_match(&output) {
            return Err(assertion(format!(
                "The import was refused: {}",
                py::tail(&output, 600)
            )));
        }
        election.event = Some(StepCli::last_id(&output)?);
        election.elections = election.stored_rows("election", "id external_id")?;
        Ok(())
    })
}

fn kw_import_census(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let how = args.string("how")?;
    with(ctx, |_, election, ctx| {
        let census = election.cli()?.directory.join("census.csv");
        let mut authorized: Vec<String> = election
            .elections
            .iter()
            .map(|row| {
                row.get("external_id")
                    .map_or_else(|| "None".into(), py::str)
            })
            .collect();
        authorized.sort();
        fixtures::write_council_census(
            &census,
            &election.tag,
            election.electorate,
            &authorized.join("|"),
        )?;
        let (event, path) = (election.event()?, census.to_string_lossy().into_owned());
        let mut arguments = vec![
            "import-voters",
            "--election-event-id",
            &event,
            "--file-path",
            &path,
            "--is-local",
        ];
        let digest;
        if how == "with its SHA-256" {
            digest = file_sha256(&census)?;
            arguments.extend(["--sha256", digest.as_str()]);
        }
        let (status, output) = election.step(ctx, &arguments, false)?;
        let refused = status != 0 || ERROR_LINE.is_match(&output);
        if refused {
            refused_by_the_product(IMPORTING_CENSUS, status, &output)?;
        }
        let code = if refused { "census-refused" } else { "" };
        set_outcome(
            ctx,
            election,
            outcome(IMPORTING_CENSUS, !refused, code, &outcome_lines(&output)),
        );
        Ok(())
    })
}

fn kw_census_outcome(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let state = args.string("state")?;
    with(ctx, |_, election, _| match &election.last_outcome {
        Some(outcome)
            if outcome.action == IMPORTING_CENSUS && outcome.accepted == (state == "accepted") =>
        {
            Ok(())
        }
        other => Err(assertion(describe_or(
            other.as_ref(),
            "No census was imported",
        ))),
    })
}

fn kw_realm_voters(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let count = py::int(args.get("count")?)?;
    with(ctx, |_, election, _| {
        let realm = event_realm(&election.event()?)?;
        let prefix = format!("e2e-{}-", election.tag);
        let users = Keycloak::new().admin(
            "GET",
            &format!("{realm}/users?briefRepresentation=true&max=1000&search={prefix}"),
            None,
            &[200],
        )?;
        let names = users
            .as_array()
            .into_iter()
            .flatten()
            .filter(|user| {
                user.get("username")
                    .map(py::str)
                    .is_some_and(|name| name.starts_with(&prefix))
            })
            .count();
        equal(
            Some(&json!(names)),
            &json!(count),
            "Voters of this case in the event's realm",
        )
    })
}

/// Release 10.1's permission label of the event, set on the stored record.
fn kw_label_event(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let label = args.string("label")?;
    with(ctx, |_, election, _| {
        let data = Hasura::admin()?.query(
            "mutation ($id: uuid!, $label: String!) {
              update: update_sequent_backend_election_event(where: {id: {_eq: $id}},
                _set: {permission_label: $label}) { affected_rows }
            }",
            json!({"id": election.event()?, "label": label}),
        )?;
        equal(
            py::at(&data, "update")?.get("affected_rows"),
            &json!(1),
            "Events given the permission label",
        )
    })
}

/// Whether the administrator, reading as an event reader, gets the event's row.
fn kw_event_reader_sees(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = args.string("outcome")? == "see";
    with(ctx, |_, election, _| {
        let reader = Hasura::with_token(&voting::admin_token()?, Some("election-event-read"));
        let rows = reader.rows(
            "query ($id: uuid!) {
              rows: sequent_backend_election_event(where: {id: {_eq: $id}}) { id }
            }",
            json!({"id": election.event()?}),
        )?;
        equal(
            Some(&json!(rows.len())),
            &json!(usize::from(expected)),
            "Events the event reader sees",
        )
    })
}

/// The library definition.
pub fn library() -> LibraryDef {
    LibraryDef {
        name: "EventContracts".into(),
        scope: Scope::Suite,
        create: || Box::new(EventContracts::default()),
        keywords: vec![
            KeywordDef::native("configured event ${name} is imported and published", &[], kw_import_configured),
            KeywordDef::native("in event ${name} the stored ${owner} setting \"${path}\" should be ${value}", &[], kw_configured_stored),
            KeywordDef::native("in event ${name} the stored ${owner} has no \"${path}\" setting", &[], kw_configured_absent),
            KeywordDef::native(
                "in event ${name} the published ballot style setting \"${path}\" should be ${value}",
                &[],
                kw_configured_published,
            ),
            KeywordDef::native(
                "in event ${name} the published ballot style has no \"${path}\" setting",
                &[],
                kw_configured_published_absent,
            ),
            KeywordDef::native(
                "in event ${name} the tally results database should carry the stored ${owner} setting \"${path}\"",
                &[],
                kw_results_database,
            ),
            KeywordDef::native("in event ${name} the stored audit event should be the event itself", &[], kw_audit_event_is_itself),
            KeywordDef::native(
                "in event ${name} candidate ${candidate} should belong to contest \"${contest}\"",
                &[],
                kw_candidate_contest,
            ),
            KeywordDef::native("the import task should have failed", &[], kw_import_task_failed),
            KeywordDef::native("no election event from this case should be stored", &[], kw_no_event_stored),
            KeywordDef::native("an election event from this case should be stored", &[], kw_event_stored),
            KeywordDef::native("the stored event's permission label becomes \"${label}\"", &[], kw_label_event),
            KeywordDef::native("an event reader should ${outcome:see|not see} the event", &[], kw_event_reader_sees),
            KeywordDef::native("the administrator tries to publish the ballot", &[], kw_try_publish),
            KeywordDef::native("the publication should be refused", &[], kw_publication_refused),
            KeywordDef::native("the publication should be accepted", &[], kw_publication_accepted),
            KeywordDef::native("the failed ballot generation should report \"${reason}\"", &[], kw_generation_reported),
            KeywordDef::native(
                "the administrator asks to ${action:open|close} online voting for the whole event",
                &[],
                kw_ask_voting_status,
            ),
            KeywordDef::native(
                "the administrator without the election label should be refused a key ceremony",
                &[],
                kw_require_ceremony_label,
            ),
            KeywordDef::native("the administrator archives the election event", &[], kw_archive_event),
            KeywordDef::native("the refusal message should be exactly \"${text}\"", &[], kw_refusal_exactly),
            KeywordDef::native("no ballot publication should exist for the event", &[], kw_no_publication),
            KeywordDef::native("the stored online voting status of the event should be ${status}", &[], kw_event_voting),
            KeywordDef::native("voter ${number:\\d+} asks for the cast vote log of the election", &[], kw_ask_log),
            KeywordDef::native(
                "in event ${name} voter ${number:\\d+} asks for the cast vote log of the election",
                &[],
                kw_ask_configured_log,
            ),
            KeywordDef::native("the request should be accepted", &[], kw_request_accepted),
            KeywordDef::native("the request should be refused", &[], kw_request_refused),
            KeywordDef::native(
                "in event ${name} the voter sign-in realm should default to the language \"${locale}\"",
                &[],
                kw_realm_locale,
            ),
            KeywordDef::native("in event ${name} the voter sign-in realm should force the language \"${code}\"", &[], kw_realm_forced),
            KeywordDef::native("in event ${name} the voter sign-in realm should not force a language", &[], kw_realm_not_forced),
            KeywordDef::native(
                "refreshing the public results index should report the website is ${status:enabled|disabled}",
                &[],
                kw_results_index,
            ),
            KeywordDef::native(
                "the administrator configures the results website as ${status}, ${access}, ${scope}",
                &[],
                kw_configure_website,
            ),
            KeywordDef::native(
                "the administrator tries to configure the results website as ${status}, ${access}, ${scope}",
                &[],
                kw_try_configure_website,
            ),
            KeywordDef::native("the configuration should be accepted", &[], kw_configuration_accepted),
            KeywordDef::native("the configuration should be refused because \"${reason}\"", &[], kw_configuration_refused),
            KeywordDef::native(
                "the tenant administrator saves the tenant ${column} setting \"${path}\" as ${value}",
                &[],
                kw_save_tenant,
            ),
            KeywordDef::native("the stored tenant ${column} setting \"${path}\" should be ${value}", &[], kw_check_tenant),
            KeywordDef::native("the current tenant settings are kept to be restored", &[], kw_remember_tenant),
            KeywordDef::native("restore the tenant settings", &[], kw_restore_tenant),
            KeywordDef::native("the tenant administrator removes the tenant ${column} setting \"${path}\"", &[], kw_remove_tenant),
            KeywordDef::native("the tenant administrator exports the tenant log as SQL", &[], kw_export_log),
            KeywordDef::native("the exported tenant log should show its times in \"${zone}\"", &[], kw_export_zone),
            KeywordDef::native("the published ballot style should carry a \"${path}\" setting", &[], kw_published_present),
            KeywordDef::native("the published ballot style carries no \"${path}\" setting", &[], kw_published_absent),
            KeywordDef::native("the election should have ${count:\\d+} ballot box seals", &[], kw_seal_count),
            KeywordDef::native(
                "every ballot box seal of the election should be published ${how:with|without} a public record",
                &[],
                kw_seals_published,
            ),
            KeywordDef::native("the publication should fail because \"${reason}\"", &[], kw_publication_failed),
            KeywordDef::native("a failed task of the event should report \"${reason}\"", &[], kw_failed_task_reported),
            KeywordDef::native("the administrator imports the election event without its census", &[], kw_import_without_census),
            KeywordDef::native(
                "the administrator imports the census ${how:with its SHA-256|without a SHA-256}",
                &[],
                kw_import_census,
            ),
            KeywordDef::native("the census import should be ${state:accepted|refused}", &[], kw_census_outcome),
            KeywordDef::native(
                "the event's voter realm should hold ${count:\\d+} of this case's voters",
                &[],
                kw_realm_voters,
            ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::Status;
    use crate::test_support::{run_suite, Probe};

    /// Runs each of `lines` after the last outcome was `last`.
    fn after(last: Outcome, lines: &[&str]) -> Vec<(Status, String)> {
        let set_up: Probe = Box::new(move |ctx| {
            ctx.with_library::<BatteryElection, _>("BatteryElection", |election, _| {
                election.last_outcome = Some(last.clone());
            })
        });
        let cases: String = lines
            .iter()
            .enumerate()
            .map(|(index, line)| format!("Case {index}\n    Probe set up\n    {line}\n"))
            .collect();
        run_suite(
            &format!(
                "*** Settings ***\nLibrary    BatteryElection\nLibrary    EventContracts\n\
                 Library    Probes\n\n*** Test Cases ***\n{cases}"
            ),
            vec![("set up", set_up)],
        )
        .into_iter()
        .map(|outcome| (outcome.status, outcome.message))
        .collect()
    }

    const LOCKED: &str = "Error! Failed to publish: Election event is locked down";
    const PUBLICATION_CHECKS: [&str; 3] = [
        "The publication should be refused",
        "The publication should fail because \"locked down\"",
        "The census import should be refused",
    ];

    /// A refusal of another request is no refused publication or census import.
    #[test]
    fn a_publication_or_census_check_reads_only_its_own_request() {
        let stale = Outcome::new("Setting online voting to OPEN", false, "", LOCKED);
        for (status, message) in after(stale, &PUBLICATION_CHECKS) {
            assert_eq!(status, Status::Fail, "{message}");
        }
        let refused = Outcome::new(PUBLISHING, false, "publication-refused", LOCKED);
        let read = after(refused, &PUBLICATION_CHECKS);
        assert_eq!(read[0].0, Status::Pass, "{}", read[0].1);
        assert_eq!(read[1].0, Status::Pass, "{}", read[1].1);
        assert_eq!(read[2].0, Status::Fail, "{}", read[2].1);
        let census = Outcome::new(IMPORTING_CENSUS, false, "census-refused", "Error! x");
        assert_eq!(after(census, &PUBLICATION_CHECKS[2..])[0].0, Status::Pass);
    }

    #[test]
    fn owners_write_the_shared_settings_then_the_product_block() {
        let authored = json!({
            "event": {"a": 1, "b": 2},
            "tally": true,
            "product:ovcs": {"event": {"b": 3, "c": 4}, "area": {"d": 5}},
            "product:release-10.1": {"contest": {"e": 6}},
        });
        let ovcs = owners(&authored, "ovcs").unwrap();
        assert_eq!(
            Json::Object(ovcs),
            json!({"event": {"a": 1, "b": 3, "c": 4}, "area": {"d": 5}})
        );
        let order: Vec<String> = owners(&authored, "ovcs").unwrap()["event"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        assert_eq!(order, ["a", "b", "c"]);
        assert_eq!(
            Json::Object(owners(&authored, "release-10.1").unwrap()),
            json!({"event": {"a": 1, "b": 2}, "contest": {"e": 6}})
        );
        assert_eq!(
            owners(&authored, "robot-product").unwrap_err().message,
            "ValueError: Unknown product 'robot-product'"
        );
    }

    #[test]
    fn each_product_authors_only_its_own_block() {
        let events = authored_events().unwrap();
        for name in ["D", "E"] {
            let ovcs = owners(&events[name], "ovcs").unwrap();
            let release = owners(&events[name], "release-10.1").unwrap();
            let keys = |owners: &Map<String, Json>| -> Vec<String> {
                let mut keys: Vec<String> = owners["event"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .cloned()
                    .collect();
                keys.sort();
                keys
            };
            assert!(
                !keys(&ovcs)
                    .iter()
                    .any(|k| k.contains("number_format_policy")),
                "{name}"
            );
            assert!(
                keys(&release)
                    .iter()
                    .any(|k| k.contains("number_format_policy")),
                "{name}"
            );
        }
        for (name, authored) in events.as_object().unwrap() {
            for product in PRODUCTS {
                for owner in owners(authored, product).unwrap().keys() {
                    assert!(
                        owner != "tally" && !owner.starts_with(TAG_PREFIX),
                        "{name}: {owner}"
                    );
                }
            }
        }
    }

    #[test]
    fn reads_the_last_sql_manifest() {
        let text = "INSERT INTO audit_log_export VALUES ('{\"a\": 1}'::jsonb);\n\
                    INSERT INTO audit_log_export VALUES ('{\"time_zone\": \"it''s\"}'::jsonb);";
        assert_eq!(
            sql_export_manifest(text).expect("manifest"),
            json!({"time_zone": "it's"})
        );
    }

    /// `TenantLogExportTests.FOOTER`: the manifest a SQL export of the tenant log
    /// ends with (windmill services/audit_log_export.rs `sql_footer`).
    const FOOTER: &str = "CREATE TABLE audit_log_export (manifest JSONB NOT NULL);\n\
        INSERT INTO audit_log_export VALUES ('{\"format\":\"SQL\",\"time_zone\":\"Asia/Manila\",\
        \"username\":\"o''brien\",\"entries\":0}'::jsonb);\nCOMMIT;\n";

    /// From `TenantLogExportTests.test_the_manifest_is_read_from_the_last_statement`.
    #[test]
    fn the_manifest_is_read_from_the_last_statement() {
        let manifest = sql_export_manifest(&format!("BEGIN;\n{FOOTER}")).unwrap();
        assert_eq!(manifest["time_zone"], json!("Asia/Manila"));
        assert_eq!(manifest["username"], json!("o'brien"));
    }

    /// From `TenantLogExportTests.test_an_export_without_a_manifest_is_refused`.
    #[test]
    fn an_export_without_a_manifest_is_refused() {
        let failure = sql_export_manifest("BEGIN;\nCOMMIT;\n").unwrap_err();
        assert_eq!(
            failure.message,
            "The SQL export has no audit_log_export manifest"
        );
    }

    /// From `CensusDigestTests.test_the_digest_is_the_lower_case_sha256_of_the_file`.
    #[test]
    fn the_digest_is_the_lower_case_sha256_of_the_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("census.csv");
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(
            file_sha256(&path).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    /// From `TallyResultsDatabaseTests.test_json_text_columns_are_read_as_json`.
    #[test]
    fn json_text_columns_are_read_as_json() {
        let row = json!({"labels": "{\"team\": \"north\"}",
                         "presentation": "{\"urls\": [{\"url\": \"u\", \"is_image\": true}]}"});
        assert_eq!(
            results_database_value(&row, "labels", None).unwrap(),
            Some(json!({"team": "north"}))
        );
        assert_eq!(
            results_database_value(&row, "presentation.urls", None).unwrap(),
            Some(json!([{"url": "u", "is_image": true}]))
        );
    }

    /// From `TallyResultsDatabaseTests.test_flags_stored_as_numbers_or_text_compare_as_booleans`.
    #[test]
    fn flags_stored_as_numbers_or_text_compare_as_booleans() {
        assert_eq!(
            results_database_value(&json!({"is_audit": 0}), "is_audit", Some(&json!(false)))
                .unwrap(),
            Some(json!(false))
        );
        assert_eq!(
            results_database_value(
                &json!({"is_public": "true"}),
                "is_public",
                Some(&json!(true))
            )
            .unwrap(),
            Some(json!(true))
        );
    }

    /// From `TallyResultsDatabaseTests.test_plain_text_stays_text`.
    #[test]
    fn plain_text_stays_text() {
        assert_eq!(
            results_database_value(&json!({"description": "Robot"}), "description", None).unwrap(),
            Some(json!("Robot"))
        );
    }

    #[test]
    fn database_flags_read_as_booleans() {
        let row = json!({"is_x": 1, "label": "true", "presentation": "{\"a\": 2}"});
        assert_eq!(
            results_database_value(&row, "is_x", Some(&json!(true))).expect("value"),
            Some(json!(true))
        );
        assert_eq!(
            results_database_value(&row, "label", Some(&json!(false))).expect("value"),
            Some(json!(true))
        );
        assert_eq!(
            results_database_value(&row, "presentation.a", None).expect("value"),
            Some(json!(2))
        );
    }

    // Ported from test_event_contracts.py: the configured events apply cleanly to
    // the exported fixture of each product.

    /// Configured event `name` as `product` authors it.
    fn authored_document(name: &str, product: &str) -> BatteryElection {
        let mut election = BatteryElection::default();
        election.new_event(1).unwrap();
        author_for(&mut election, &authored_events().unwrap()[name], product).unwrap();
        election
    }

    /// Configured event `name` as the product under test authors it.
    fn authored(name: &str) -> BatteryElection {
        let product = super::super::product::product_of(&fixtures::repository_root()).unwrap();
        authored_document(name, &product)
    }

    fn event_names() -> Vec<String> {
        authored_events()
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect()
    }

    fn sorted_keys(value: &Json) -> Vec<String> {
        let mut keys: Vec<String> = value
            .as_object()
            .map(|object| object.keys().cloned().collect())
            .unwrap_or_default();
        keys.sort();
        keys
    }

    fn presentation(election: &BatteryElection) -> &Json {
        &election.document["election_event"]["presentation"]
    }

    /// ConfiguredEventTests.test_every_configured_event_applies_to_the_fixture: each
    /// assignment holds in the authored fixture, but for the parts a later assignment
    /// of the same owner (a product's `presentation.<key>`) replaces.
    #[test]
    fn every_configured_event_applies_to_the_fixture() {
        let events = authored_events().unwrap();
        for product in PRODUCTS {
            for (name, authored) in events.as_object().unwrap() {
                let mut election = authored_document(name, product);
                for (owner, assignments) in owners(authored, product).unwrap() {
                    let item = election.fixture_item(&owner).unwrap().clone();
                    let assignments = assignments.as_object().unwrap();
                    for (path, value) in assignments {
                        let prefix = format!("{path}.");
                        let later: Vec<&str> = assignments
                            .keys()
                            .filter_map(|other| other.strip_prefix(prefix.as_str()))
                            .collect();
                        let actual = settings::read(&item, path).unwrap().unwrap_or(Json::Null);
                        let (actual, value) = if later.is_empty() {
                            (actual, value.clone())
                        } else {
                            let value: Map<String, Json> = value
                                .as_object()
                                .unwrap()
                                .iter()
                                .filter(|(key, _)| !later.contains(&key.as_str()))
                                .map(|(key, value)| (key.clone(), value.clone()))
                                .collect();
                            let actual: Map<String, Json> = value
                                .keys()
                                .map(|key| (key.clone(), actual[key.as_str()].clone()))
                                .collect();
                            (Json::Object(actual), Json::Object(value))
                        };
                        assert!(
                            py::eq(&actual, &value),
                            "{product} {name}: {owner} {path}: {actual} != {value}"
                        );
                    }
                }
            }
        }
    }

    /// ConfiguredEventTests.test_the_event_presentation_is_replaced_not_merged
    #[test]
    fn the_event_presentation_is_replaced_not_merged() {
        assert_eq!(
            sorted_keys(presentation(&authored_document("D", "ovcs"))),
            ["i18n", "voting_portal_datetime_format"]
        );
    }

    /// ConfiguredEventTests.test_each_product_authors_only_its_own_block
    #[test]
    fn each_product_authors_only_its_own_presentation_block() {
        for name in ["D", "E"] {
            assert_eq!(
                sorted_keys(presentation(&authored_document(name, "ovcs"))),
                ["i18n", "voting_portal_datetime_format"],
                "{name}"
            );
            assert_eq!(
                sorted_keys(presentation(&authored_document(name, "release-10.1"))),
                [
                    "i18n",
                    "number_format_policy",
                    "voting_portal_datetime_format"
                ],
                "{name}"
            );
        }
    }

    /// ConfiguredEventTests.test_product_blocks_name_known_products_and_fixture_owners
    #[test]
    fn product_blocks_name_known_products_and_fixture_owners() {
        for (name, authored) in authored_events().unwrap().as_object().unwrap() {
            for (key, block) in authored.as_object().unwrap() {
                let Some(product) = key.strip_prefix(TAG_PREFIX) else {
                    continue;
                };
                assert!(PRODUCTS.contains(&product), "{name}: {key}");
                assert!(block.get("tally").is_none(), "{name}: {key}");
                for owner in block.as_object().unwrap().keys() {
                    assert!(!owner.starts_with(TAG_PREFIX), "{name}: {key}: {owner}");
                }
            }
        }
    }

    /// ConfiguredEventTests.test_candidate_names_survive_a_replaced_presentation
    #[test]
    fn candidate_names_survive_a_replaced_presentation() {
        let election = authored("A");
        let names: Vec<Option<Json>> = election.document["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .map(settings::english_name)
            .collect();
        assert_eq!(
            names,
            ["Alice", "Bob", "Carol"].map(|name| Some(json!(name)))
        );
    }

    /// ConfiguredEventTests.test_the_audit_link_names_the_exported_event
    #[test]
    fn the_audit_link_names_the_exported_event() {
        let election = authored("B");
        let event = &election.document["election_event"];
        assert_eq!(event["audit_election_event_id"], event["id"]);
        assert_eq!(event["id"], json!(FIXTURE_EVENT_ID));
    }

    /// ConfiguredEventTests.test_the_import_schema_keeps_its_required_event_fields
    #[test]
    fn the_import_schema_keeps_its_required_event_fields() {
        for name in event_names() {
            let election = authored(&name);
            let event = &election.document["election_event"];
            assert!(event["encryption_protocol"].is_string(), "{name}");
            assert!(event["is_archived"].is_boolean(), "{name}");
        }
    }

    // OvcsBundleCheckTests: the configured events pass OVCS's own check of an import
    // file (sequent-core election_config/validate.rs).

    /// Presentation fields only release 10.1 declares; OVCS has no reader for them
    /// (sequent-core ballot.rs ElectionEventPresentation).
    const RELEASE_ONLY: [&str; 4] = [
        "favicon_url",
        "number_format_policy",
        "page_title",
        "platform_branding_policy",
    ];
    /// validate.rs VOTING_CHANNELS.
    const CHANNELS: [&str; 4] = ["online", "kiosk", "telephone", "early_voting"];

    fn ovcs_documents() -> Vec<(String, Json)> {
        event_names()
            .into_iter()
            .map(|name| {
                let document = authored_document(&name, "ovcs").document;
                (name, document)
            })
            .collect()
    }

    /// OvcsBundleCheckTests.test_forensic_storage_uses_a_pseudonymous_event_with_signed_receipts
    #[test]
    fn forensic_storage_uses_a_pseudonymous_event_with_signed_receipts() {
        for (name, document) in ovcs_documents() {
            let presentation = &document["election_event"]["presentation"];
            if presentation.get("network_data_policy") == Some(&json!("forensic-store")) {
                assert_eq!(
                    presentation.get("ballot_identity"),
                    Some(&json!("pseudonym")),
                    "{name}"
                );
                assert_eq!(
                    presentation["receipts"]["policy"],
                    json!("signed-by-ballot-box"),
                    "{name}"
                );
                assert!(
                    ["with-credential", "with-signature"]
                        .map(|policy| json!(policy))
                        .contains(&presentation["voter_signing_policy"]),
                    "{name}"
                );
            }
        }
    }

    /// OvcsBundleCheckTests.test_every_configured_event_opens_a_way_of_voting
    #[test]
    fn every_configured_event_opens_a_way_of_voting() {
        for (name, document) in ovcs_documents() {
            let channels = &document["election_event"]["voting_channels"];
            assert!(
                CHANNELS
                    .iter()
                    .any(|channel| channels.get(*channel) == Some(&json!(true))),
                "{name}: {channels}"
            );
        }
    }

    /// OvcsBundleCheckTests.test_early_voting_is_open_only_with_an_area_that_allows_it
    #[test]
    fn early_voting_is_open_only_with_an_area_that_allows_it() {
        for (name, document) in ovcs_documents() {
            let early = document["election_event"]["voting_channels"].get("early_voting")
                == Some(&json!(true));
            let allowing = document["areas"].as_array().unwrap().iter().any(|area| {
                area.get("presentation")
                    .and_then(|p| p.get("allow_early_voting"))
                    == Some(&json!("allow_early_voting"))
            });
            assert_eq!(early, allowing, "{name}");
        }
    }

    /// OvcsBundleCheckTests.test_a_candidate_picture_names_its_image_document
    #[test]
    fn a_candidate_picture_names_its_image_document() {
        for (name, document) in ovcs_documents() {
            for candidate in document["candidates"].as_array().unwrap() {
                let image = candidate
                    .get("image_document_id")
                    .filter(|id| !settings::is_falsy(id));
                let images: Vec<&str> = candidate
                    .get("presentation")
                    .and_then(|p| p.get("urls"))
                    .and_then(Json::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|url| url.get("is_image") == Some(&json!(true)))
                    .map(|url| url["url"].as_str().unwrap())
                    .collect();
                if let (Some(image), Some(first)) = (image, images.first()) {
                    assert!(
                        first.contains(image.as_str().unwrap()),
                        "{name}: {:?}",
                        settings::english_name(candidate)
                    );
                }
            }
        }
    }

    /// OvcsBundleCheckTests.test_no_configured_event_authors_a_release_only_setting
    #[test]
    fn no_configured_event_authors_a_release_only_setting() {
        for (name, document) in ovcs_documents() {
            let event = &document["election_event"];
            let keys = sorted_keys(&event["presentation"]);
            let authored: Vec<&str> = RELEASE_ONLY
                .into_iter()
                .filter(|key| keys.iter().any(|known| known == key))
                .collect();
            assert!(authored.is_empty(), "{name}: {authored:?}");
            assert!(event.get("permission_label").is_none(), "{name}");
        }
    }

    // ReleaseViewTests: release 10.1 imports the same configured events without the
    // OVCS-only settings.

    /// OVCS-only event presentation settings (sequent-core ballot.rs on OVCS; none on 10.1).
    const OVCS_ONLY: [&str; 12] = [
        "ballot_identity",
        "network_data_policy",
        "receipts",
        "voter_accessibility_settings_policy",
        "audio_instructions_policy",
        "screen_capture_policy",
        "timezones",
        "lifecycle_policies",
        "ballot_tracker_policy",
        "electoral_log_signer_policy",
        "batch_anonymity_policy",
        "file_integrity_policy",
    ];
    /// Configured events only product:ovcs cases read.
    const OVCS_EVENTS: [&str; 1] = ["P"];

    /// ReleaseViewTests.test_no_release_event_authors_an_ovcs_only_setting
    #[test]
    fn no_release_event_authors_an_ovcs_only_setting() {
        for name in event_names() {
            if OVCS_EVENTS.contains(&name.as_str()) {
                continue;
            }
            let keys = sorted_keys(presentation(&authored_document(&name, "release-10.1")));
            let authored: Vec<&str> = OVCS_ONLY
                .into_iter()
                .filter(|key| keys.iter().any(|known| known == key))
                .collect();
            assert!(authored.is_empty(), "{name}: {authored:?}");
        }
    }

    /// ReleaseViewTests.test_the_release_keeps_its_own_settings
    #[test]
    fn the_release_keeps_its_own_settings() {
        let election = authored_document("A", "release-10.1");
        let presentation = presentation(&election);
        assert_eq!(presentation["number_format_policy"], json!("comma-period"));
        assert_eq!(presentation["page_title"], json!("Robot contract event A"));
        assert_eq!(
            presentation["voting_portal_datetime_format"],
            json!("legacy-gb-24h")
        );
    }

    /// TallyResultsDatabaseTests.test_the_tallied_configured_event_is_marked_and_not_an_owner
    #[test]
    fn the_tallied_configured_event_is_marked_and_not_an_owner() {
        let authored = &authored_events().unwrap()["T"];
        assert_eq!(authored.get("tally"), Some(&json!(true)));
        let product = super::super::product::product_of(&fixtures::repository_root()).unwrap();
        assert!(!owners(authored, &product).unwrap().contains_key("tally"));
    }
}
