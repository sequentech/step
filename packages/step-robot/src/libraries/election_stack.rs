// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `ElectionStack`: election and contest steps on the stack beyond the shared
//! keywords, ported from `scripts/e2e/robot/battery/election/ElectionStack.py`.
//!
//! Works on the case's `BatteryElection` instance: the same fixture document,
//! imported event, step-cli session and outcome the shared keywords use. The
//! same keywords serve OVCS and release 10.1; they branch on the product only
//! where the products differ.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Map, Value as Json};

use super::battery_election::{
    equal, refused_by_the_product, tally_failure, BatteryElection, Outcome, DO_NOT_SEAL,
    TALLY_FAILED,
};
use super::fixtures::repository_root;
use super::journeys::client::{self, wait_until, Error, Hasura, StepCli};
use super::journeys::voting;
use super::product::{is_ovcs, product};
use super::py::{self, assertion, repr_str, value_error};
use super::settings::{self, english_name, is_falsy, show};
use crate::exec::Ctx;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

const SLATES: &str = "sequent.slates";
/// The tables of the tally results database a case may read.
pub const RESULTS_DATABASE_TABLES: [&str; 6] = [
    "election_event",
    "election",
    "contest",
    "candidate",
    "area",
    "area_contest",
];

thread_local! {
    /// Configured events imported once per run, by name.
    static IMPORTED: RefCell<HashMap<String, BatteryElection>> = RefCell::new(HashMap::new());
    /// Configured events already tallied.
    static TALLIED: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
    /// Why a configured event could not be imported or tallied.
    static FAILED: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// Removes the shared configured events' CLI sessions at the end of the run.
pub fn cleanup_imported() {
    IMPORTED.with(|imported| {
        for election in imported.borrow_mut().values_mut() {
            election.cleanup();
        }
    });
}

/// `a, b and c` as a list of names.
pub fn names(text: &str) -> Vec<String> {
    text.replace(" and ", ",")
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

fn newest(rows: &[Json]) -> Result<Json, Failure> {
    let key = |row: &Json| {
        let created = row.get("created_at").map(py::str).unwrap_or_default();
        let created = chrono::DateTime::parse_from_rfc3339(&created)
            .map(|time| time.timestamp_nanos_opt().unwrap_or(0))
            .or_else(|_| {
                chrono::NaiveDateTime::parse_from_str(&created, "%Y-%m-%dT%H:%M:%S%.f")
                    .map(|time| time.and_utc().timestamp_nanos_opt().unwrap_or(0))
            })
            .unwrap_or(i64::MIN);
        let id = row
            .get("id")
            .map(py::str)
            .and_then(|id| uuid::Uuid::parse_str(&id).ok())
            .unwrap_or_default();
        (created, id)
    };
    rows.iter()
        .max_by_key(|row| key(row))
        .cloned()
        .ok_or_else(|| assertion("There is no tally row to choose from"))
}

fn post_tally_settled(session: &Json) -> bool {
    let annotations = session.get("annotations").cloned().unwrap_or(Json::Null);
    session.get("execution_status") == Some(&json!("SUCCESS"))
        && session.get("is_execution_completed") == Some(&json!(true))
        && annotations.get("is_post_task_completed") == Some(&json!(true))
}

fn get_str(row: &Json, key: &str) -> String {
    row.get(key).map_or_else(|| "None".to_string(), py::str)
}

fn execution_facts(execution: Option<&Json>) -> String {
    match execution.filter(|e| !is_falsy(e)) {
        None => "none".into(),
        Some(execution) => ["id", "created_at", "current_message_id", "results_event_id"]
            .iter()
            .map(|key| format!("{key}={}", get_str(execution, key)))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

fn session_facts(session: Option<&Json>) -> String {
    match session.filter(|s| !is_falsy(s)) {
        None => "none".into(),
        Some(session) => {
            let post = session
                .get("annotations")
                .and_then(|a| a.get("is_post_task_completed"))
                .map_or_else(|| "None".into(), py::str);
            format!(
                "id={}, tally_type={}, execution_status={}, is_execution_completed={}, is_post_task_completed={post}",
                get_str(session, "id"),
                get_str(session, "tally_type"),
                get_str(session, "execution_status"),
                get_str(session, "is_execution_completed"),
            )
        }
    }
}

fn redact(text: &str) -> String {
    static TOKEN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"eyJ[\w-]+\.[\w-]+\.[\w-]+").expect("valid pattern"));
    static SECRET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(bearer|password|secret)(\W+)\S+").expect("valid pattern")
    });
    let text = TOKEN.replace_all(text, "<token>");
    SECRET.replace_all(&text, "${1}${2}<redacted>").into_owned()
}

fn resolve(document: &Json, text: &str) -> Result<String, Failure> {
    let contest = py::str(py::at(&document["contests"][0], "id")?);
    let mut text = text.replace("{contest}", &contest);
    for candidate in document["candidates"].as_array().into_iter().flatten() {
        let name = english_name(candidate).map_or_else(|| "None".into(), |n| py::str(&n));
        text = text.replace(&format!("{{{name}}}"), &py::str(py::at(candidate, "id")?));
    }
    Ok(text)
}

/// Authors the election's slate configuration.
///
/// # Errors
/// When the fixture has not exactly one election.
pub fn author_slates(document: &mut Json, text: &str) -> Result<(), Failure> {
    let resolved = resolve(document, text)?;
    let elections = document["elections"]
        .as_array_mut()
        .ok_or_else(|| py::key_error("elections"))?;
    if elections.len() != 1 {
        return Err(value_error(unpack(elections.len())));
    }
    let election = &mut elections[0];
    let mut annotations = election
        .get("annotations")
        .filter(|a| !is_falsy(a))
        .cloned()
        .unwrap_or_else(|| json!({}));
    annotations[SLATES] = json!(resolved);
    election["annotations"] = annotations;
    Ok(())
}

fn unpack(got: usize) -> String {
    if got == 0 {
        "not enough values to unpack (expected 1, got 0)".into()
    } else {
        "too many values to unpack (expected 1)".into()
    }
}

fn sqlite_value(value: rusqlite::types::ValueRef<'_>) -> Json {
    use rusqlite::types::ValueRef;
    match value {
        ValueRef::Null => Json::Null,
        ValueRef::Integer(number) => json!(number),
        ValueRef::Real(number) => json!(number),
        ValueRef::Text(text) => json!(String::from_utf8_lossy(text)),
        ValueRef::Blob(bytes) => json!(format!("b{}", repr_str(&String::from_utf8_lossy(bytes)))),
    }
}

/// The role that may fetch a document's address.
const DOCUMENT_DOWNLOAD_ROLE: &str = "document-download";

/// The bytes of a document of the case's event, fetched as the admin portal does:
/// `fetchDocument` with the event (harvest routes/fetch_document.rs). Release 10.1
/// keys an event's document by its event (sequent-core services/s3.rs
/// `get_document_key`), and `step download-document` asks without one, so it
/// only reaches documents not tied to an event.
///
/// # Errors
/// A refused query or a download that does not answer 200.
pub fn download_event_document(
    election: &BatteryElection,
    document: &str,
) -> Result<Vec<u8>, Failure> {
    let token = voting::admin_token()?;
    let data = Hasura::with_token(&token, Some(DOCUMENT_DOWNLOAD_ROLE)).query(
        "query ($event: String, $document: String!) {
          fetchDocument(election_event_id: $event, document_id: $document) { url }
        }",
        json!({"event": election.event, "document": document}),
    )?;
    let url = py::str(py::at(py::at(&data, "fetchDocument")?, "url")?);
    let response = client::http_get(&url)?;
    if response.status != 200 {
        return Err(assertion(format!(
            "Downloading document {document} answered HTTP {}",
            response.status
        )));
    }
    Ok(response.body)
}

/// Rows of `table` in the newest tally results database of the event.
///
/// # Errors
/// An unknown table, no database, or a failed download.
pub fn tally_results_database_rows(
    election: &mut BatteryElection,
    table: &str,
) -> Result<Vec<Json>, Failure> {
    if !RESULTS_DATABASE_TABLES.contains(&table) {
        return Err(value_error(format!(
            "Unknown tally results database table {}",
            repr_str(table)
        )));
    }
    let executions = Hasura::admin()?.rows(
        "query ($event: uuid!) {
          rows: sequent_backend_tally_session_execution(where: {election_event_id: {_eq: $event},
            results_event_id: {_is_null: false}}, order_by: {created_at: desc}) { documents }
        }",
        json!({"event": election.event}),
    )?;
    let document = executions
        .iter()
        .find_map(|row| {
            row.get("documents")
                .and_then(|d| d.get("sqlite"))
                .filter(|s| !is_falsy(s))
                .map(py::str)
        })
        .ok_or_else(|| assertion("No tally execution of the event has a tally results database"))?;
    let path = election
        .cli()?
        .directory
        .join(format!("results-{document}.db"));
    let bytes = download_event_document(election, &document)?;
    std::fs::write(&path, bytes)
        .map_err(|error| assertion(format!("Cannot write {}: {error}", path.display())))?;
    let database = rusqlite::Connection::open(&path).map_err(sqlite_error)?;
    let mut statement = database
        .prepare(&format!("SELECT * FROM {table}"))
        .map_err(sqlite_error)?;
    let columns: Vec<String> = statement
        .column_names()
        .iter()
        .map(|name| (*name).to_string())
        .collect();
    let mut rows = statement.query([]).map_err(sqlite_error)?;
    let mut result = Vec::new();
    while let Some(row) = rows.next().map_err(sqlite_error)? {
        let mut object = Map::new();
        for (index, column) in columns.iter().enumerate() {
            let value = row.get_ref(index).map_err(sqlite_error)?;
            object.insert(column.clone(), sqlite_value(value));
        }
        result.push(Json::Object(object));
    }
    Ok(result)
}

/// A `sqlite3` exception as Robot shows it: the bare class name, `OperationalError: …`.
fn sqlite_error(error: rusqlite::Error) -> Failure {
    let class = match error.sqlite_error_code() {
        Some(rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt) => {
            "DatabaseError"
        }
        _ => "OperationalError",
    };
    client::named(class, error)
}

fn stack_events() -> Result<Json, Failure> {
    let path = repository_root().join("scripts/e2e/robot/battery/election/stack-events.json");
    let text = std::fs::read_to_string(&path).map_err(|error| {
        client::named("FileNotFoundError", format!("{error}: {}", path.display()))
    })?;
    py::json_loads(&text)
}

/// The named configuration of stack-events.json for the product under test.
///
/// A configuration may hold `products`: per product, owners (`event`, `election`,
/// `contest`, `area`) whose settings are added to the shared ones (a product setting
/// replaces a shared setting of the same path) and any other key, such as `slates`,
/// that replaces the shared value. The other product's entry is ignored.
fn configuration(name: &str) -> Result<Json, Failure> {
    let events = stack_events()?;
    let configured = events.get(name).ok_or_else(|| py::key_error(name))?;
    merge_products(configured, &product()?)
}

/// `stack_configuration`'s merge of `products[product]` over the shared configuration.
fn merge_products(configured: &Json, product: &str) -> Result<Json, Failure> {
    let mut configured = match configured {
        Json::Object(map) => map.clone(),
        other => {
            return Err(Failure::fail(format!(
                "TypeError: '{}' object is not iterable",
                py::type_name(other)
            )))
        }
    };
    let products = configured.shift_remove("products").unwrap_or(Json::Null);
    let overlay = if is_falsy(&products) {
        Json::Null
    } else {
        match &products {
            Json::Object(map) => map.get(product).cloned().unwrap_or(Json::Null),
            other => {
                return Err(Failure::fail(format!(
                    "AttributeError: '{}' object has no attribute 'get'",
                    py::type_name(other)
                )))
            }
        }
    };
    if is_falsy(&overlay) {
        return Ok(Json::Object(configured));
    }
    let Json::Object(overlay) = overlay else {
        return Err(Failure::fail(format!(
            "AttributeError: '{}' object has no attribute 'items'",
            py::type_name(&overlay)
        )));
    };
    for (key, value) in overlay {
        match (value, configured.get_mut(&key)) {
            (Json::Object(extra), Some(Json::Object(shared))) => {
                for (path, setting) in extra {
                    shared.insert(path, setting);
                }
            }
            (value, _) => {
                configured.insert(key, value);
            }
        }
    }
    Ok(Json::Object(configured))
}

/// `f"{type(error).__name__}: {str(error)[:300]}"` for a failure.
pub(crate) fn described(failure: &Failure) -> String {
    py::described(failure, 300)
}

#[derive(Default)]
struct ElectionStack {
    visible_elections: Option<Vec<String>>,
    tally_session: Option<String>,
    results_manifest: Option<Json>,
    scheduled_date: Option<Json>,
}

impl Library for ElectionStack {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// Runs `f` with the case's `BatteryElection` and this library's instance.
fn with(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut ElectionStack, &mut BatteryElection, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    ctx.on::<ElectionStack>(|me, ctx| {
        ctx.with_library::<BatteryElection, _>("BatteryElection", |election, ctx| {
            f(me, election, ctx)
        })?
        .map(|()| Value::None)
    })
}

fn ids(election: &BatteryElection) -> BTreeMap<String, String> {
    election
        .names
        .iter()
        .map(|(id, name)| (py::str(name), id.clone()))
        .collect()
}

fn id_of(ids: &BTreeMap<String, String>, name: &str) -> Result<String, Failure> {
    ids.get(name).cloned().ok_or_else(|| py::key_error(name))
}

fn record(
    ctx: &mut Ctx<'_>,
    election: &mut BatteryElection,
    action: &str,
    status: i32,
    output: &str,
) -> Result<(), Failure> {
    let refused = status != 0 || output.contains("Error!");
    if refused {
        refused_by_the_product(action, status, output)?;
    }
    let outcome = Outcome {
        action: action.into(),
        accepted: !refused,
        code: if refused {
            "refused".into()
        } else {
            String::new()
        },
        message: output.into(),
    };
    ctx.info(outcome.describe());
    election.last_outcome = Some(outcome);
    Ok(())
}

fn results(election: &BatteryElection) -> Result<&Json, Failure> {
    election
        .results
        .as_ref()
        .ok_or_else(|| Failure::fail("TypeError: 'NoneType' object is not subscriptable"))
}

fn contest_id(election: &BatteryElection) -> Json {
    election.contest.as_ref().map_or(Json::Null, |c| json!(c))
}

fn published_slates(election: &BatteryElection) -> Result<Json, Failure> {
    let style = election.published_style()?;
    let text = style
        .get("election_annotations")
        .filter(|a| !is_falsy(a))
        .and_then(|a| a.get(SLATES))
        .filter(|t| !t.is_null())
        .ok_or_else(|| assertion("The published ballot style carries no slate configuration"))?;
    py::json_loads(&py::str(text))
}

fn published_slate(election: &BatteryElection, slate: &str) -> Result<Json, Failure> {
    let slates = published_slates(election)?;
    let matches: Vec<Json> = py::at(&slates, "slates")?
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s.get("id") == Some(&json!(slate)))
        .cloned()
        .collect();
    if matches.len() != 1 {
        return Err(assertion(format!(
            "Expected one published slate {slate}, found {}",
            matches.len()
        )));
    }
    Ok(matches.into_iter().next().expect("one slate"))
}

fn stored_slates_config(election: &BatteryElection) -> Result<(Json, Json), Failure> {
    let annotations = election
        .stored("election", "annotations")?
        .unwrap_or(Json::Null);
    let text = annotations
        .get(SLATES)
        .ok_or_else(|| py::key_error(SLATES))?;
    let config = py::json_loads(&py::str(text))?;
    Ok((annotations, config))
}

fn update(
    election: &BatteryElection,
    kind: &str,
    column: &str,
    value: Json,
) -> Result<(), Failure> {
    // {"election": election.election, "contest": election.contest}[kind]: both are read.
    let (election_id, contest) = (json!(election.election()?), contest_id(election));
    let (identifier, table) = match kind {
        "election" => (election_id, "sequent_backend_election"),
        "contest" => (contest, "sequent_backend_contest"),
        other => return Err(py::key_error(other)),
    };
    Hasura::admin()?.query(
        &format!(
            "mutation ($id: uuid!, $set: {table}_set_input!) {{
              update_{table}(where: {{id: {{_eq: $id}}}}, _set: $set) {{ affected_rows }}
            }}"
        ),
        json!({"id": identifier, "set": {column: value}}),
    )?;
    Ok(())
}

fn configured(
    ctx: &mut Ctx<'_>,
    election: &mut BatteryElection,
    name: &str,
) -> Result<(), Failure> {
    if let Some(reason) = FAILED.with(|failed| failed.borrow().get(name).cloned()) {
        return Err(assertion(format!(
            "The configured event {name} could not be imported: {reason}"
        )));
    }
    if !IMPORTED.with(|imported| imported.borrow().contains_key(name)) {
        let configured = configuration(name)?;
        let mut shared = BatteryElection::default();
        shared.new_event(1)?;
        for owner in ["event", "election", "contest", "area"] {
            if let Some(settings) = configured.get(owner).and_then(Json::as_object) {
                for (path, value) in settings {
                    shared.set_fixture_setting(owner, path, value.clone())?;
                }
            }
        }
        if let Some(slates) = configured.get("slates") {
            author_slates(&mut shared.document, &py::str(slates))?;
        }
        let result = (|| {
            shared.import_event(ctx)?;
            if configured.get("publish").is_some_and(|p| !is_falsy(p)) {
                shared.key_ceremony(ctx)?;
                shared.publish(ctx)?;
            }
            Ok::<(), Failure>(())
        })();
        if let Err(failure) = result {
            FAILED.with(|failed| {
                failed
                    .borrow_mut()
                    .insert(name.to_string(), described(&failure))
            });
            shared.cleanup();
            return Err(failure);
        }
        ctx.info(format!(
            "The configured event {name} was imported as {}.",
            shared.event()?
        ));
        IMPORTED.with(|imported| imported.borrow_mut().insert(name.to_string(), shared));
    }
    IMPORTED.with(|imported| -> Result<(), Failure> {
        let imported = imported.borrow();
        election.adopt(&imported[name])
    })?;
    ctx.info(format!(
        "Reading the configured event {name}: {}.",
        election.event()?
    ));
    Ok(())
}

// ----- Keywords ---------------------------------------------------------------------------------

fn kw_failed_step(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let step = args.string("step")?;
    with(ctx, |_, election, _| {
        let outcome = election
            .last_outcome
            .as_ref()
            .filter(|o| o.code == "import-refused")
            .ok_or_else(|| assertion("No import was refused in this case"))?;
        let pattern = Regex::new(&format!(
            "{}(:|$)",
            regex::escape(&format!("Error processing election event file: {step}"))
        ))
        .map_err(value_error)?;
        if !py::splitlines(&outcome.message)
            .into_iter()
            .any(|line| pattern.is_match(line.trim_end()))
        {
            return Err(assertion(format!(
                "No failed import task names the step {}: {}",
                repr_str(&step),
                py::head(&outcome.message, 800)
            )));
        }
        Ok(())
    })
}

fn kw_import_check_refuses_slates(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, ctx| {
        // harvest checks the bundle before the import task. OVCS answers with the shared
        // sequent-core check's summary; release 10.1 with the slate check's own message.
        let reason = if is_ovcs()? {
            "Error checking import: The election event bundle cannot be imported"
        } else {
            "Error checking import: Invalid slate configuration"
        };
        election.import_refusal_reports(ctx, reason)
    })
}

fn kw_event_without_seals(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, ctx| {
        // OVCS seals the ballot boxes at close unless the event says do-not-seal.
        // Release 10.1 has no ballot box seals, so the import file keeps no such setting.
        if is_ovcs()? {
            return election.set_fixture_setting(
                "event",
                "presentation.ballot_box_seal_policy",
                json!(DO_NOT_SEAL),
            );
        }
        ctx.info("Release 10.1 has no ballot box seals: the event needs no seal policy.");
        Ok(())
    })
}

fn kw_rewritten_reference(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (key, authored) = (args.string("key")?, args.string("authored")?);
    with(ctx, |_, election, _| {
        let reference = election.stored("election", "keys_ceremony_id")?;
        let annotation = election.stored("election", &format!("annotations.{key}"))?;
        if reference != annotation {
            return Err(assertion(format!(
                "Stored keys ceremony reference against annotation {key}: expected {}, got {}",
                show(annotation.as_ref()),
                show(reference.as_ref())
            )));
        }
        if reference == Some(json!(authored)) {
            return Err(assertion(format!(
                "The stored keys ceremony reference is still the authored {authored}"
            )));
        }
        let text = reference.as_ref().map(py::str).unwrap_or_default();
        let parsed = uuid::Uuid::parse_str(&text)
            .map_err(|_| value_error("badly formed hexadecimal UUID string"))?;
        if parsed.get_version_num() != 4 {
            return Err(assertion(
                "The stored keys ceremony reference is not a version 4 UUID",
            ));
        }
        Ok(())
    })
}

fn kw_nothing_stored(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, _| {
        let external: Vec<Json> = election.document["elections"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| py::at(item, "external_id").cloned())
            .collect::<Result<_, _>>()?;
        let rows = Hasura::admin()?.rows(
            "query ($external: [String!]!) {
              rows: sequent_backend_election(where: {external_id: {_in: $external}}) { election_event_id }
            }",
            json!({"external": external}),
        )?;
        if !rows.is_empty() {
            return Err(assertion(format!(
                "Elections with external ids {} were stored: {}",
                py::repr(&Json::Array(external)),
                py::repr(&Json::Array(rows))
            )));
        }
        Ok(())
    })
}

fn kw_author_slates(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let text = args.string("text")?;
    with(ctx, |_, election, _| {
        author_slates(&mut election.document, &text)
    })
}

fn kw_list_as_reader(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (first, second) = (args.string("first")?, args.string("second")?);
    with(ctx, |me, _, _| {
        let token = voting::admin_token()?;
        let reader = Hasura::with_token(&token, Some("election-read"));
        let mut by_id: Vec<(String, String)> = Vec::new();
        for name in [&first, &second] {
            let id = IMPORTED
                .with(|imported| {
                    imported
                        .borrow()
                        .get(name.as_str())
                        .map(BatteryElection::election)
                })
                .ok_or_else(|| py::key_error(name))??;
            by_id.retain(|(known, _)| *known != id);
            by_id.push((id, name.clone()));
        }
        if by_id.len() != 2 {
            return Err(assertion("The reader needs two distinct elections"));
        }
        let ids: Vec<&String> = by_id.iter().map(|(id, _)| id).collect();
        let rows = reader.rows(
            "query ($ids: [uuid!]!) {
              rows: sequent_backend_election(where: {id: {_in: $ids}}) { id }
            }",
            json!({"ids": ids}),
        )?;
        let mut visible = Vec::new();
        for row in rows {
            let id = py::str(py::at(&row, "id")?);
            visible.push(
                by_id
                    .iter()
                    .find(|(known, _)| *known == id)
                    .map(|(_, name)| name.clone())
                    .ok_or_else(|| py::key_error(&id))?,
            );
        }
        me.visible_elections = Some(visible);
        Ok(())
    })
}

fn kw_visible(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    with(ctx, |me, _, _| {
        let visible = me.visible_elections.clone().ok_or_else(|| {
            Failure::fail(
                "AttributeError: 'ElectionStack' object has no attribute 'visible_elections'",
            )
        })?;
        equal(
            Some(&json!(visible)),
            &json!([name]),
            "Elections visible to the reader",
        )
    })
}

fn kw_configured(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    with(ctx, |_, election, ctx| configured(ctx, election, &name))
}

fn kw_configured_published(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    with(ctx, |_, election, ctx| {
        if configuration(&name)?.get("publish").is_none_or(is_falsy) {
            return Err(value_error(format!(
                "The configured event {name} is not marked to be published"
            )));
        }
        configured(ctx, election, &name)
    })
}

fn kw_slate_config(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (field, value) = (args.string("field")?, py::literal_value(args.get("value")?));
    with(ctx, |_, election, _| {
        let slates = published_slates(election)?;
        equal(
            slates.get(&field),
            &value,
            &format!("Published slate configuration {field}"),
        )
    })
}

fn kw_slate(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (slate, path, value) = (
        args.string("slate")?,
        args.string("path")?,
        py::literal_value(args.get("value")?),
    );
    with(ctx, |_, election, _| {
        let found = published_slate(election, &slate)?;
        equal(
            settings::read(&found, &path)?.as_ref(),
            &value,
            &format!("Published slate {slate} {path}"),
        )
    })
}

fn kw_slate_members(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (slate, members) = (args.string("slate")?, args.string("names")?);
    with(ctx, |_, election, _| {
        let ids = ids(election);
        let found = published_slate(election, &slate)?;
        let wanted: Vec<String> = names(&members)
            .iter()
            .map(|name| id_of(&ids, name))
            .collect::<Result<_, _>>()?;
        let mut expected = Map::new();
        expected.insert(
            election.contest.clone().unwrap_or_else(|| "None".into()),
            json!(wanted),
        );
        equal(
            found.get("members"),
            &Json::Object(expected),
            &format!("Published slate {slate} members"),
        )
    })
}

fn elected(election: &BatteryElection) -> Result<Vec<Json>, Failure> {
    let mut rows = Vec::new();
    for row in py::at(results(election)?, "candidates")?
        .as_array()
        .into_iter()
        .flatten()
    {
        if row.get("winning_position").is_some_and(|p| !p.is_null()) {
            rows.push(py::at(row, "candidate_id")?.clone());
        }
    }
    Ok(rows)
}

fn kw_elected_exactly(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let wanted = args.string("names")?;
    with(ctx, |_, election, _| {
        let mut chosen: Vec<String> = elected(election)?
            .iter()
            .map(|id| {
                election
                    .names
                    .get(&py::str(id))
                    .map(py::str)
                    .ok_or_else(|| py::key_error(&py::str(id)))
            })
            .collect::<Result<_, _>>()?;
        chosen.sort();
        let mut expected = names(&wanted);
        expected.sort();
        equal(Some(&json!(chosen)), &json!(expected), "Elected candidates")
    })
}

fn kw_participation(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (eligible, votes) = (
        py::int(args.get("eligible")?)?,
        py::int(args.get("votes")?)?,
    );
    with(ctx, |_, election, _| {
        let contests = py::at(results(election)?, "contests")?
            .as_array()
            .cloned()
            .unwrap_or_default();
        if contests.len() != 1 {
            return Err(value_error(unpack(contests.len())));
        }
        let actual = json!({"eligible": py::at(&contests[0], "eligible")?, "total_votes": py::at(&contests[0], "total_votes")?});
        equal(
            Some(&actual),
            &json!({"eligible": eligible, "total_votes": votes}),
            "Persisted contest participation",
        )
    })
}

fn kw_published_missing(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let path = args.string("path")?;
    with(ctx, |_, election, _| {
        match settings::read(&election.published_style()?, &path)? {
            None => Ok(()),
            actual => Err(assertion(format!(
                "The published ballot style carries {path} = {}",
                show(actual.as_ref())
            ))),
        }
    })
}

fn kw_close_and_start(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |me, election, ctx| {
        if election.election_statuses()?.get("voting_status") != Some(&json!("CLOSED")) {
            election.set_event_voting(ctx, "CLOSED")?;
        }
        election.wait_for_ballot_box_seals(ctx, 600)?;
        let event = election.event()?;
        let (_, output) = election.step(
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
        me.tally_session = Some(StepCli::last_id(&output)?);
        Ok(())
    })
}

fn kw_awaits_tie_break(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let tied_names = args.string("names")?;
    with(ctx, |me, election, ctx| {
        let ids = ids(election);
        let mut expected: Vec<String> = names(&tied_names)
            .iter()
            .map(|name| id_of(&ids, name))
            .collect::<Result<_, _>>()?;
        expected.sort();
        let query = "query ($session: uuid!) {
          sessions: sequent_backend_tally_session(where: {id: {_eq: $session}}) { execution_status }
          executions: sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $session}},
            order_by: {created_at: desc}, limit: 1) { status }
          resolutions: sequent_backend_tally_session_resolution(where: {tally_session_id: {_eq: $session}}) {
            resolution_type status resolution_data
          }
        }";
        let admin = Hasura::admin()?;
        let session = me.tally_session.clone().unwrap_or_default();
        let mut seen = Map::new();
        let result = wait_until(
            ctx,
            "Tally awaiting a tie-break",
            |_| {
                let data = admin.query(query, json!({"session": session}))?;
                if let Some(object) = data.as_object() {
                    seen.extend(object.clone());
                }
                let sessions = seen
                    .get("sessions")
                    .and_then(Json::as_array)
                    .cloned()
                    .unwrap_or_default();
                if sessions.len() != 1 {
                    return Err(Error::Fail(value_error(unpack(sessions.len()))));
                }
                let status = sessions[0]
                    .get("execution_status")
                    .cloned()
                    .unwrap_or(Json::Null);
                if status == json!(TALLY_FAILED) {
                    let execution = seen
                        .get("executions")
                        .and_then(Json::as_array)
                        .and_then(|rows| rows.first())
                        .and_then(|row| row.get("status"));
                    return Err(Error::Fail(assertion(format!(
                        "The tally failed without waiting for a tie-break: {}",
                        tally_failure(execution)
                    ))));
                }
                if status == json!("SUCCESS") || status == json!("CANCELLED") {
                    return Err(Error::Fail(assertion(format!(
                        "The tally ended in {} without waiting",
                        py::str(&status)
                    ))));
                }
                let resolutions = seen.get("resolutions").filter(|r| !is_falsy(r)).cloned();
                Ok(resolutions.filter(|_| status == json!("AWAITING_INPUT")))
            },
            900,
            3.0,
        );
        let resolutions = match result {
            Ok(resolutions) => resolutions,
            Err(failure) => match failure.message.strip_prefix("TimeoutError: ") {
                Some(text) => {
                    return Err(assertion(format!(
                        "{text}. Last observed: {}",
                        py::repr(&Json::Object(seen))
                    )));
                }
                None => return Err(failure),
            },
        };
        let resolution = py::single(resolutions.as_array().cloned().unwrap_or_default())?;
        equal(
            resolution.get("resolution_type"),
            &json!("irv_tie_break"),
            "Resolution type",
        )?;
        equal(
            resolution.get("status"),
            &json!("pending"),
            "Resolution status",
        )?;
        let mut tied: Vec<String> = py::at(
            py::at(&resolution, "resolution_data")?,
            "tied_candidate_ids",
        )?
        .as_array()
        .into_iter()
        .flatten()
        .map(py::str)
        .collect();
        tied.sort();
        equal(Some(&json!(tied)), &json!(expected), "Tied candidates")
    })
}

fn kw_one_elected(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let allowed_names = args.string("names")?;
    with(ctx, |_, election, _| {
        let ids = ids(election);
        let allowed: Vec<String> = names(&allowed_names)
            .iter()
            .map(|name| id_of(&ids, name))
            .collect::<Result<_, _>>()?;
        let chosen = elected(election)?;
        if chosen.len() != 1 || !allowed.contains(&py::str(&chosen[0])) {
            let mut sorted = names(&allowed_names);
            sorted.sort();
            return Err(assertion(format!(
                "Expected exactly one of {} elected, got {}",
                py::repr(&json!(sorted)),
                py::repr(&Json::Array(chosen))
            )));
        }
        Ok(())
    })
}

fn kw_try_tally(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, ctx| {
        if election.election_statuses()?.get("voting_status") == Some(&json!("CLOSED")) {
            election.wait_for_ballot_box_seals(ctx, 600)?;
        }
        let event = election.event()?;
        let (status, output) = election.step(
            ctx,
            &[
                "start-tally",
                "--election-event-id",
                &event,
                "--tally-type",
                "ELECTORAL_RESULTS",
            ],
            false,
        )?;
        record(ctx, election, "Starting the tally", status, &output)
    })
}

fn kw_try_publish(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, ctx| {
        let event = election.event()?;
        let (status, output) =
            election.step(ctx, &["publish", "--election-event-id", &event], false)?;
        record(
            ctx,
            election,
            "Publishing the ballot again",
            status,
            &output,
        )
    })
}

fn kw_store_contest_column(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (value, column) = (
        py::literal_value(args.get("value")?),
        args.string("column")?,
    );
    with(ctx, |_, election, _| {
        update(election, "contest", &column, value)
    })
}

fn kw_store_slate(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (slate, name) = (args.string("slate")?, args.string("name")?);
    with(ctx, |_, election, _| {
        let (mut annotations, mut config) = stored_slates_config(election)?;
        let member = id_of(&ids(election), &name)?;
        let slates = py::at_mut(&mut config, "slates")?
            .as_array_mut()
            .ok_or_else(|| py::key_error("slates"))?;
        let indexes: Vec<usize> = slates
            .iter()
            .enumerate()
            .filter(|(_, s)| s.get("id") == Some(&json!(slate)))
            .map(|(i, _)| i)
            .collect();
        let index = py::single(indexes)?;
        let mut members = Map::new();
        members.insert(
            election.contest.clone().unwrap_or_else(|| "None".into()),
            json!([member]),
        );
        slates[index]["members"] = Json::Object(members);
        annotations[SLATES] = json!(py::dumps(&config));
        update(election, "election", "annotations", annotations)
    })
}

fn current_execution(admin: &Hasura, session: &str) -> Result<Json, Failure> {
    let executions = admin.rows(
        "query ($session: uuid!) {
          rows: sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $session}}) {
            id created_at current_message_id results_event_id status
          }
        }",
        json!({"session": session}),
    )?;
    newest(&executions)
}

fn tally_source(ctx: &mut Ctx<'_>, election: &BatteryElection) -> Result<(Json, Json), Failure> {
    let admin = Hasura::admin()?;
    let query = "query ($event: uuid!) {
      sessions: sequent_backend_tally_session(where: {election_event_id: {_eq: $event}}) {
        id created_at tally_type execution_status is_execution_completed annotations
      }
    }";
    let mut seen: Option<Json> = None;
    let result = wait_until(
        ctx,
        "the tally's post-tally task",
        |_| {
            let data = admin.query(query, json!({"event": election.event}))?;
            let sessions: Vec<Json> = py::at(&data, "sessions")?
                .as_array()
                .into_iter()
                .flatten()
                .filter(|s| {
                    matches!(s.get("tally_type"), None | Some(Json::Null))
                        || s.get("tally_type") == Some(&json!("ELECTORAL_RESULTS"))
                })
                .cloned()
                .collect();
            if sessions.is_empty() {
                return Ok(None);
            }
            let session = newest(&sessions)?;
            if session.get("execution_status") == Some(&json!(TALLY_FAILED)) {
                let execution = current_execution(&admin, &py::str(py::at(&session, "id")?))?;
                return Err(Error::Fail(assertion(format!(
                    "The tally failed before its post-tally task: {}",
                    tally_failure(execution.get("status"))
                ))));
            }
            let settled = post_tally_settled(&session);
            seen = Some(session);
            Ok(settled.then_some(()))
        },
        600,
        3.0,
    );
    if let Err(failure) = result {
        return Err(match failure.message.strip_prefix("TimeoutError: ") {
            Some(text) => assertion(format!(
                "{text}. Last observed session: {}",
                session_facts(seen.as_ref())
            )),
            None => failure,
        });
    }
    let session = seen.unwrap_or(Json::Null);
    let execution = current_execution(&admin, &py::str(py::at(&session, "id")?))?;
    Ok((session, execution))
}

fn kw_publish_results(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    static PUBLICATION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"Publication ID:\S*\s+\S*?([0-9a-f]{8}-[0-9a-f-]{27})").expect("valid pattern")
    });
    with(ctx, |me, election, ctx| {
        let event = election.event()?;
        election.step(
            ctx,
            &["configure-results-website", "--election-event-id", &event],
            true,
        )?;
        let (session, execution) = tally_source(ctx, election)?;
        let results_event = execution
            .get("results_event_id")
            .cloned()
            .unwrap_or(Json::Null);
        if results_event.is_null() {
            return Err(assertion(format!(
                "The current tally execution has no results: {}",
                execution_facts(Some(&execution))
            )));
        }
        let admin = Hasura::admin()?;
        let session_id = py::str(py::at(&session, "id")?);
        let refused = |reason: String| -> Failure {
            let current = current_execution(&admin, &session_id).ok();
            assertion(format!(
                "{reason}\nOffered execution: {}\nCurrent execution now: {}\nSession: {}",
                execution_facts(Some(&execution)),
                execution_facts(current.as_ref()),
                session_facts(Some(&session))
            ))
        };
        let (execution_id, results_id, election_id) = (
            py::str(py::at(&execution, "id")?),
            py::str(&results_event),
            election.election()?,
        );
        let contest = election.contest.clone().unwrap_or_else(|| "None".into());
        let (status, output) = election.step(
            ctx,
            &[
                "publish-results",
                "--election-event-id",
                &event,
                "--tally-session-id",
                &session_id,
                "--tally-session-execution-id",
                &execution_id,
                "--results-event-id",
                &results_id,
                "--election-id",
                &election_id,
                "--contest-id",
                &contest,
            ],
            false,
        )?;
        let publication = PUBLICATION
            .captures(&output)
            .map(|captures| captures[1].to_string());
        let Some(publication) = publication.filter(|_| status == 0) else {
            return Err(refused(format!(
                "The results publication was refused: {}",
                redact(&py::tail(&output, 600))
            )));
        };
        let query = "query ($id: uuid!) {
          rows: sequent_backend_tally_results_publication(where: {id: {_eq: $id}}) {
            publication_status error_message manifest
          }
        }";
        let mut seen = Map::new();
        let result = wait_until(
            ctx,
            "the published results",
            |_| {
                let row = py::single(admin.rows(query, json!({"id": publication}))?)?;
                if let Some(object) = row.as_object() {
                    seen.extend(object.clone());
                }
                let status = row.get("publication_status").cloned().unwrap_or(Json::Null);
                if status == json!("Failed") {
                    let message = row
                        .get("error_message")
                        .filter(|m| !is_falsy(m))
                        .map(py::str)
                        .unwrap_or_default();
                    return Err(Error::Fail(refused(format!(
                        "The results publication failed: {}",
                        redact(&message)
                    ))));
                }
                Ok((status == json!("Published")).then_some(()))
            },
            600,
            3.0,
        );
        if let Err(failure) = result {
            return Err(match failure.message.strip_prefix("TimeoutError: ") {
                Some(text) => assertion(format!(
                    "{text}. Last observed: {}",
                    seen.get("publication_status")
                        .map_or_else(|| "None".into(), py::repr)
                )),
                None => failure,
            });
        }
        me.results_manifest = Some(seen.get("manifest").cloned().unwrap_or(Json::Null));
        Ok(())
    })
}

fn manifest_css(me: &ElectionStack, election: &BatteryElection) -> Result<Option<Json>, Failure> {
    let manifest = me.results_manifest.as_ref().ok_or_else(|| {
        Failure::fail("AttributeError: 'ElectionStack' object has no attribute 'results_manifest'")
    })?;
    let elections = py::at(py::at(manifest, "custom_css")?, "elections")?;
    Ok(elections.get(election.election()?).cloned())
}

fn kw_results_css(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let css = py::literal_value(args.get("css")?);
    with(ctx, |me, election, _| {
        equal(
            manifest_css(me, election)?.as_ref(),
            &css,
            "Style sheet the published results give the election",
        )
    })
}

fn kw_results_without_css(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let marker = args.string("marker")?;
    with(ctx, |me, election, _| {
        if let Some(actual) = manifest_css(me, election)? {
            return Err(assertion(format!(
                "Style sheet the published results give the election: expected absent, got {}",
                show(Some(&actual))
            )));
        }
        if py::dumps(me.results_manifest.as_ref().unwrap_or(&Json::Null)).contains(&marker) {
            return Err(assertion(format!(
                "The published results manifest contains {marker}"
            )));
        }
        Ok(())
    })
}

fn kw_schedule_start(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let local = args.string("local")?;
    with(ctx, |me, election, ctx| {
        let token = voting::admin_token()?;
        let data = Hasura::with_token(&token, None).query(
            "mutation ($event: uuid!, $election: uuid, $local: String, $processor: String!,
                         $channels: [VotingStatusChannel!]) {
              manage_election_dates(election_event_id: $event, election_id: $election,
                                    local_date_time: $local, event_processor: $processor,
                                    voting_channels: $channels) {
                error_msg scheduled_date
              }
            }",
            json!({"event": election.event, "election": election.election()?, "local": local,
                   "processor": "START_VOTING_PERIOD", "channels": ["ONLINE"]}),
        )?;
        let answer = py::at(&data, "manage_election_dates")?;
        if let Some(error) = answer.get("error_msg").filter(|e| !is_falsy(e)) {
            return Err(assertion(format!(
                "The schedule was refused: {}",
                py::str(error)
            )));
        }
        let scheduled = py::at(answer, "scheduled_date")?.clone();
        ctx.info(format!(
            "The voting start was saved as {}.",
            py::str(&scheduled)
        ));
        me.scheduled_date = Some(scheduled);
        Ok(())
    })
}

fn kw_stored_start(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (instant, zone) = (args.string("instant")?, args.string("zone")?);
    with(ctx, |me, election, _| {
        let scheduled = me.scheduled_date.clone().ok_or_else(|| {
            Failure::fail(
                "AttributeError: 'ElectionStack' object has no attribute 'scheduled_date'",
            )
        })?;
        equal(Some(&scheduled), &json!(instant), "Saved voting start")?;
        let rows = Hasura::admin()?.rows(
            "query ($event: uuid!) {
              rows: sequent_backend_scheduled_event(where: {election_event_id: {_eq: $event}}) {
                event_processor event_payload cron_config
              }
            }",
            json!({"event": election.event}),
        )?;
        let id = json!(election.election()?);
        let mine: Vec<&Json> = rows
            .iter()
            .filter(|row| {
                row.get("event_processor") == Some(&json!("START_VOTING_PERIOD"))
                    && row.get("event_payload").and_then(|p| p.get("election_id")) == Some(&id)
            })
            .collect();
        if mine.len() != 1 {
            return Err(assertion(format!(
                "Expected one stored voting start for the election, found {}",
                mine.len()
            )));
        }
        let cron = mine[0].get("cron_config").cloned().unwrap_or(Json::Null);
        let actual = json!({
            "scheduled_date": cron.get("scheduled_date").cloned().unwrap_or(Json::Null),
            "timezone": cron.get("timezone").cloned().unwrap_or(Json::Null),
        });
        equal(
            Some(&actual),
            &json!({"scheduled_date": instant, "timezone": zone}),
            "Stored voting start",
        )
    })
}

fn kw_ceremony_key(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, _| {
        let ceremony = election
            .stored("election", "keys_ceremony_id")?
            .filter(|c| !is_falsy(c));
        let ceremony =
            ceremony.ok_or_else(|| assertion("The stored election names no keys ceremony"))?;
        let row = py::single(Hasura::admin()?.rows(
            "query ($ceremony: uuid!) {
              rows: sequent_backend_keys_ceremony(where: {id: {_eq: $ceremony}}) { id status }
            }",
            json!({"ceremony": ceremony}),
        )?)?;
        let key = row
            .get("status")
            .and_then(|s| s.get("public_key"))
            .filter(|k| !is_falsy(k))
            .cloned();
        let key = key.ok_or_else(|| {
            assertion(format!(
                "Keys ceremony {} has no public key",
                py::str(&ceremony)
            ))
        })?;
        let published = election
            .published_style()?
            .get("public_key")
            .filter(|k| !is_falsy(k))
            .cloned()
            .unwrap_or(json!({}));
        let field = |name: &str| published.get(name).cloned().unwrap_or(Json::Null);
        if !is_ovcs()? {
            // The release 10.1 PublicKeyConfig has only public_key and is_demo.
            return equal(
                Some(&json!({"public_key": field("public_key"), "is_demo": field("is_demo")})),
                &json!({"public_key": key, "is_demo": false}),
                "Published ballot style key",
            );
        }
        equal(
            Some(
                &json!({"public_key": field("public_key"), "is_demo": field("is_demo"), "keys_ceremony_id": field("keys_ceremony_id")}),
            ),
            &json!({"public_key": key, "is_demo": false, "keys_ceremony_id": ceremony}),
            "Published ballot style key",
        )
    })
}

fn kw_initialization_report(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, ctx| {
        let event = election.event()?;
        let (_, output) = election.step(
            ctx,
            &[
                "start-tally",
                "--election-event-id",
                &event,
                "--tally-type",
                "INITIALIZATION_REPORT",
            ],
            true,
        )?;
        let session = StepCli::last_id(&output)?;
        election.completed(
            ctx,
            "sequent_backend_tally_session",
            &session,
            "Initialization report",
            900,
        )
    })
}

fn kw_null_label(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with(ctx, |_, election, _| {
        equal(
            election.stored("election", "permission_label")?.as_ref(),
            &Json::Null,
            "Imported permission label",
        )?;
        let rows = tally_results_database_rows(election, "election")?;
        // [item for item in rows if item["id"] == election.election]
        let mut mine = Vec::new();
        for item in rows {
            if py::eq(py::at(&item, "id")?, &json!(election.election()?)) {
                mine.push(item);
            }
        }
        let row = py::single(mine)?;
        equal(
            Some(py::at(&row, "permission_label")?),
            &Json::Null,
            "Exported permission label",
        )
    })
}

fn kw_database_carries(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (owner, path) = (args.string("owner")?, args.string("path")?);
    with(ctx, |_, election, _| {
        let expected = election
            .stored(&owner, &path)?
            .filter(|value| !value.is_null());
        let expected = expected.ok_or_else(|| {
            assertion(format!("The case has no stored {owner} {path} to compare"))
        })?;
        // {"election": election.election, "contest": election.contest}[owner]: both are read.
        let (election_id, contest) = (json!(election.election()?), contest_id(election));
        let identifier = match owner.as_str() {
            "election" => election_id,
            "contest" => contest,
            other => return Err(py::key_error(other)),
        };
        let rows: Vec<Json> = tally_results_database_rows(election, &owner)?
            .into_iter()
            .filter(|row| row.get("id") == Some(&identifier))
            .collect();
        if rows.len() != 1 {
            return Err(assertion(format!(
                "Expected one {owner} row in the tally results database, found {}",
                rows.len()
            )));
        }
        let column = path.split('.').next().unwrap_or_default();
        let mut row = rows.into_iter().next().expect("one row");
        if let Some(Json::String(text)) = row.get(column) {
            if text.starts_with('{') || text.starts_with('[') {
                let parsed = py::json_loads(text)?;
                row[column] = parsed;
            }
        }
        let mut actual = settings::read(&row, &path)?;
        if let (Json::Bool(_), Some(Json::Number(number))) = (&expected, &actual) {
            if let Some(integer) = number.as_i64() {
                actual = Some(json!(integer != 0));
            }
        }
        equal(
            actual.as_ref(),
            &expected,
            &format!("Tally results database {owner} {path}"),
        )
    })
}

fn kw_configured_tallied(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    with(ctx, |_, election, ctx| {
        if configuration(&name)?.get("tally").is_none_or(is_falsy) {
            return Err(value_error(format!(
                "The configured event {name} is not marked to be tallied"
            )));
        }
        let key = format!("{name} tallied");
        if let Some(reason) = FAILED.with(|failed| failed.borrow().get(&key).cloned()) {
            return Err(assertion(format!(
                "The configured event {name} could not be tallied: {reason}"
            )));
        }
        configured(ctx, election, &name)?;
        if !TALLIED.with(|tallied| tallied.borrow().contains(&key)) {
            let result = (|| {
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
                election.tally(ctx)
            })();
            if let Err(failure) = result {
                FAILED.with(|failed| failed.borrow_mut().insert(key, described(&failure)));
                return Err(failure);
            }
            TALLIED.with(|tallied| tallied.borrow_mut().insert(key));
        }
        Ok(())
    })
}

fn refusal_warnings(election: &BatteryElection) -> Result<Vec<Json>, Failure> {
    election
        .last_outcome
        .as_ref()
        .filter(|o| o.code == "import-refused")
        .ok_or_else(|| assertion("No import was refused in this case"))?;
    let task = election.refused_import_task.as_ref().ok_or_else(|| {
        assertion("The refused import left no failed import task of its own to read")
    })?;
    check_report_warnings(task)
}

/// The warnings of the import check report a failed import task stores in its
/// annotations' `problems` (windmill services/tasks_execution.rs failure_annotations).
fn check_report_warnings(task: &Json) -> Result<Vec<Json>, Failure> {
    let annotations = task.get("annotations").filter(|a| !is_falsy(a));
    let problems = annotations
        .and_then(|a| a.get("problems"))
        .and_then(Json::as_array)
        .ok_or_else(|| {
            assertion(format!(
                "The failed import task {} stores no import check report: annotations {}",
                task.get("id").map(py::str).unwrap_or_default(),
                py::repr(annotations.unwrap_or(&Json::Null))
            ))
        })?;
    Ok(problems
        .iter()
        .filter(|p| p.get("severity") == Some(&json!("warning")))
        .cloned()
        .collect())
}

fn kw_warns(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (identifier, path) = (args.string("identifier")?, args.string("path")?);
    with(ctx, |_, election, _| {
        let warnings = refusal_warnings(election)?;
        if !warnings
            .iter()
            .any(|w| w.get("id") == Some(&json!(identifier)) && w.get("path") == Some(&json!(path)))
        {
            return Err(assertion(format!(
                "No warning {identifier} at {path}: {}",
                py::repr(&Json::Array(warnings))
            )));
        }
        Ok(())
    })
}

fn kw_no_warning(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let identifier = args.string("identifier")?;
    with(ctx, |_, election, _| {
        let warnings: Vec<Json> = refusal_warnings(election)?
            .into_iter()
            .filter(|w| w.get("id") == Some(&json!(identifier)))
            .collect();
        if !warnings.is_empty() {
            return Err(assertion(format!(
                "Unexpected warning {identifier}: {}",
                py::repr(&Json::Array(warnings))
            )));
        }
        Ok(())
    })
}

fn kw_stored_slates(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let wanted = args.string("ids")?;
    with(ctx, |_, election, _| {
        let (_, config) = stored_slates_config(election)?;
        let actual: Vec<Json> = py::at(&config, "slates")?
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| py::at(s, "id").cloned())
            .collect::<Result<_, _>>()?;
        let expected: Vec<Json> = wanted
            .replace(" and ", ",")
            .split(',')
            .map(|part| json!(part.trim()))
            .collect();
        if actual != expected {
            return Err(assertion(format!(
                "Stored slates: expected {}, got {}",
                py::repr(&Json::Array(expected)),
                py::repr(&Json::Array(actual))
            )));
        }
        Ok(())
    })
}

/// The library definition.
pub fn library() -> LibraryDef {
    LibraryDef {
        name: "ElectionStack".into(),
        scope: Scope::Test,
        create: || Box::new(ElectionStack::default()),
        keywords: vec![
            KeywordDef::native("the failed import task should name the step \"${step}\"", &[], kw_failed_step),
            KeywordDef::native("the import check should refuse the slate configuration", &[], kw_import_check_refuses_slates),
            KeywordDef::native("the event does not seal its ballot boxes", &[], kw_event_without_seals),
            KeywordDef::native(
                "the stored keys ceremony reference should be the stored annotation \"${key}\", rewritten from ${authored} as a new UUID",
                &[],
                kw_rewritten_reference,
            ),
            KeywordDef::native("no election from this case's import file should be stored", &[], kw_nothing_stored),
            KeywordDef::native("the election slate configuration is", &["text"], kw_author_slates),
            KeywordDef::native("the election reader lists ${first} and ${second}", &[], kw_list_as_reader),
            KeywordDef::native("the reader should see only ${name}", &[], kw_visible),
            KeywordDef::native("the configured election event ${name} is imported", &[], kw_configured),
            KeywordDef::native("the configured election event ${name} is imported and published", &[], kw_configured_published),
            KeywordDef::native("the published slate configuration should have ${field} ${value}", &[], kw_slate_config),
            KeywordDef::native("the published slate ${slate} should have ${path} ${value}", &[], kw_slate),
            KeywordDef::native("the published slate ${slate} should list exactly ${names} in the contest", &[], kw_slate_members),
            KeywordDef::native("the elected candidates should be exactly ${names}", &[], kw_elected_exactly),
            KeywordDef::native(
                "the contest should report ${eligible:\\d+} eligible voters and ${votes:\\d+} votes",
                &[],
                kw_participation,
            ),
            KeywordDef::native("the published ballot style should have no \"${path}\" setting", &[], kw_published_missing),
            KeywordDef::native("the administrator closes voting and starts the tally", &[], kw_close_and_start),
            KeywordDef::native("the tally should wait for an administrator tie-break between ${names}", &[], kw_awaits_tie_break),
            KeywordDef::native("exactly one of ${names} should be elected", &[], kw_one_elected),
            KeywordDef::native("the administrator tries to start the tally", &[], kw_try_tally),
            KeywordDef::native("the administrator tries to publish the ballot again", &[], kw_try_publish),
            KeywordDef::native("the administrator stores ${value} as the contest's ${column}", &[], kw_store_contest_column),
            KeywordDef::native("the administrator stores a slate ${slate} with only ${name}", &[], kw_store_slate),
            KeywordDef::native("the administrator publishes the tally results on the results website", &[], kw_publish_results),
            KeywordDef::native("the published results should style the election with ${css}", &[], kw_results_css),
            KeywordDef::native(
                "the published results should give the election no style sheet and no \"${marker}\"",
                &[],
                kw_results_without_css,
            ),
            KeywordDef::native(
                "the administrator schedules the election's voting start at ${local} local time without naming a zone",
                &[],
                kw_schedule_start,
            ),
            KeywordDef::native("the stored voting start of the election should be ${instant} in ${zone}", &[], kw_stored_start),
            KeywordDef::native(
                "the published ballot style should encrypt with the key of the election's keys ceremony",
                &[],
                kw_ceremony_key,
            ),
            KeywordDef::native("the administrator completes an initialization report", &[], kw_initialization_report),
            KeywordDef::native("the election should have a null permission label in both stores", &[], kw_null_label),
            KeywordDef::native(
                "the tally results database should carry the stored ${owner} setting \"${path}\"",
                &[],
                kw_database_carries,
            ),
            KeywordDef::native("the configured election event ${name} is imported and tallied", &[], kw_configured_tallied),
            KeywordDef::native("the refused import should warn \"${identifier}\" at ${path}", &[], kw_warns),
            KeywordDef::native("the refused import should not warn \"${identifier}\"", &[], kw_no_warning),
            KeywordDef::native("the stored slate configuration should list slates ${ids}", &[], kw_stored_slates),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_product_setting_replaces_the_shared_one() {
        let configured = json!({"election": {"a": 1, "b": 2}, "slates": "shared",
            "products": {"ovcs": {"election": {"b": 3}, "slates": "mine"},
                         "release-10.1": {"election": {"c": 4}}}});
        assert_eq!(
            merge_products(&configured, "ovcs").unwrap(),
            json!({"election": {"a": 1, "b": 3}, "slates": "mine"})
        );
        assert_eq!(
            merge_products(&configured, "release-10.1").unwrap(),
            json!({"election": {"a": 1, "b": 2, "c": 4}, "slates": "shared"})
        );
    }

    #[test]
    fn each_product_reads_its_own_stack_configuration() {
        let events = stack_events().unwrap();
        let north = merge_products(&events["published-north"], "ovcs").unwrap();
        assert!(north.get("products").is_none());
        assert_eq!(
            north["event"]["presentation.timezones"]["primary"],
            json!("UTC")
        );
        assert_eq!(
            north["election"]["presentation.timezone"],
            json!("Asia/Dubai")
        );
        assert_eq!(
            north["election"]["presentation.tally"],
            json!("always-allow")
        );
        assert_eq!(
            north["contest"]["presentation.candidates_layout"],
            json!("paper-grid")
        );
        let release = merge_products(&events["published-north"], "release-10.1").unwrap();
        assert!(release.get("products").is_none() && release.get("event").is_none());
        assert!(release["election"].get("presentation.timezone").is_none());
        assert!(release["contest"]
            .get("presentation.candidates_layout")
            .is_none());
        let slates = py::json_loads(release["slates"].as_str().unwrap()).unwrap();
        assert_eq!(slates["slates"][0]["alias"], json!("Blue"));
        for (name, configured) in events.as_object().unwrap() {
            for product in ["ovcs", "release-10.1"] {
                let merged = merge_products(configured, product).unwrap();
                for key in merged.as_object().unwrap().keys() {
                    assert!(
                        ["publish", "tally", "event", "election", "contest", "area", "slates"]
                            .contains(&key.as_str()),
                        "{name} {product}: {key}"
                    );
                }
            }
        }
    }

    #[test]
    fn newest_orders_by_time_then_id() {
        let rows = [
            json!({"id": "00000000-0000-4000-8000-000000000002", "created_at": "2026-01-01T00:00:00+00:00"}),
            json!({"id": "00000000-0000-4000-8000-000000000003", "created_at": "2026-01-01T00:00:00+00:00"}),
            json!({"id": "00000000-0000-4000-8000-000000000009", "created_at": "2025-12-31T23:59:59+00:00"}),
        ];
        assert_eq!(
            newest(&rows).expect("row")["id"],
            json!("00000000-0000-4000-8000-000000000003")
        );
    }

    #[test]
    fn names_split_on_commas_and_and() {
        assert_eq!(names("Alice, Bob and Carol"), ["Alice", "Bob", "Carol"]);
    }

    #[test]
    fn failures_carry_their_class() {
        assert_eq!(
            described(&Failure::fail("TimeoutError: late")),
            "TimeoutError: late"
        );
        assert_eq!(
            described(&Failure::fail("refused: x")),
            "AssertionError: refused: x"
        );
        assert_eq!(
            described(&Failure {
                message: "Test timeout 1 minute exceeded.".into(),
                kind: crate::library::FailureKind::Timeout,
            }),
            "TimeoutExceeded: Test timeout 1 minute exceeded."
        );
        assert_eq!(
            described(&Failure::fail("SomeError: an assertion that names one")),
            "AssertionError: SomeError: an assertion that names one"
        );
    }

    // Ported from StackConfigurationTests in test_election_stack.py: stack-events.json
    // holds shared settings plus each product's own under `products`.

    #[test]
    fn ovcs_adds_its_time_zones_and_layouts() {
        let env = [("STEP_E2E_PRODUCT", std::ffi::OsStr::new("ovcs"))];
        if !crate::test_support::in_child(
            module_path!(),
            "ovcs_adds_its_time_zones_and_layouts",
            &env,
        ) {
            return;
        }
        let north = configuration("published-north").unwrap();
        assert!(north.get("products").is_none());
        assert_eq!(
            north["event"]["presentation.timezones"]["primary"],
            json!("UTC")
        );
        assert_eq!(
            north["election"]["presentation.timezone"],
            json!("Asia/Dubai")
        );
        assert_eq!(
            north["election"]["presentation.tally"],
            json!("always-allow")
        );
        assert_eq!(
            north["contest"]["presentation.candidates_layout"],
            json!("paper-grid")
        );
        assert_eq!(north["contest"]["external_id"], json!("north-seat-2026"));
        assert!(!north["slates"].as_str().unwrap().contains("alias"));
        let south = configuration("published-south").unwrap();
        assert_eq!(
            south["contest"]["presentation.candidates_layout"],
            json!("list")
        );
    }

    #[test]
    fn release_adds_its_slate_fields_and_no_ovcs_policy() {
        let env = [("STEP_E2E_PRODUCT", std::ffi::OsStr::new("release-10.1"))];
        if !crate::test_support::in_child(
            module_path!(),
            "release_adds_its_slate_fields_and_no_ovcs_policy",
            &env,
        ) {
            return;
        }
        let north = configuration("published-north").unwrap();
        assert!(north.get("products").is_none());
        assert!(north.get("event").is_none());
        assert!(north["election"].get("presentation.timezone").is_none());
        assert!(north["election"]
            .get("presentation.planned_voting_close")
            .is_none());
        assert!(north["contest"]
            .get("presentation.candidates_layout")
            .is_none());
        assert_eq!(
            north["election"]["presentation.tally"],
            json!("always-allow")
        );
        let slates = py::json_loads(north["slates"].as_str().unwrap()).unwrap();
        let slate = &slates["slates"][0];
        assert_eq!(
            (&slate["alias"], &slate["external_id"]),
            (&json!("Blue"), &json!("blue-2026"))
        );
        assert!(!is_falsy(&north["publish"]));
    }

    #[test]
    fn every_configuration_is_known_to_both_products() {
        let names = stack_events().unwrap();
        assert!(names.get("tallied-north").is_some());
        for product in crate::libraries::product::PRODUCTS {
            for (name, configured) in names.as_object().unwrap() {
                let configured = merge_products(configured, product).unwrap();
                assert!(configured.get("products").is_none(), "{name} {product}");
                for key in configured.as_object().unwrap().keys() {
                    assert!(
                        ["publish", "tally", "event", "election", "contest", "area", "slates"]
                            .contains(&key.as_str()),
                        "{name} {product}: {key}"
                    );
                }
            }
        }
    }
}

/// Ported from the keyword-logic tests of election/test_election_stack.py. The
/// stack is a fake Hasura, Keycloak and storage, and step-cli a shell script;
/// tests that read the product run in a child process as that product.
#[cfg(test)]
mod logic {
    use std::collections::VecDeque;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::libraries::battery_election::Outcome as Refusal;
    use crate::output::Status;
    use crate::test_support::{
        fake_step_cli, in_child, run_suite, run_with_ctx, step_cli_lane, FakeHttp, Outcome, Probe,
        Request,
    };

    const OVCS: &str = "ovcs";
    const RELEASE: &str = "release-10.1";

    fn as_product(test: &str, product: &str) -> bool {
        in_child(
            module_path!(),
            test,
            &[("STEP_E2E_PRODUCT", std::ffi::OsStr::new(product))],
        )
    }

    /// Serves `data(request)` as GraphQL data (`null`: an error), and a token
    /// to every password grant.
    fn serve(data: impl Fn(&Request) -> Json + Send + Sync + 'static) -> FakeHttp {
        let http = FakeHttp::serve(Box::new(move |request: &crate::test_support::Request| {
            if request.path.contains("/protocol/openid-connect/token") {
                return (200, json!({"access_token": "admin-token"}).to_string());
            }
            match data(request) {
                Json::Null => (
                    200,
                    json!({"errors": [{"message": request.query()}]}).to_string(),
                ),
                data => (200, json!({"data": data}).to_string()),
            }
        }));
        http.point_the_stack_here();
        http
    }

    /// One case with `BatteryElection`, `ElectionStack` and the probes; `set up`
    /// gives the case's `BatteryElection` its state.
    fn case(set_up: impl Fn(&mut BatteryElection) + 'static, lines: &str) -> Outcome {
        let probe: Probe = Box::new(move |ctx| {
            ctx.with_library::<BatteryElection, _>("BatteryElection", |election, _| {
                set_up(election);
            })
        });
        run_suite(
            &format!(
                "*** Settings ***\nLibrary    BatteryElection\nLibrary    ElectionStack\n\
                 Library    Probes\n\n*** Test Cases ***\nCase\n    Probe set up\n{lines}"
            ),
            vec![("set up", probe)],
        )
        .remove(0)
    }

    fn passes(outcome: &Outcome) {
        assert_eq!(outcome.status, Status::Pass, "{}", outcome.message);
    }

    fn fails(outcome: &Outcome, text: &str) {
        assert_eq!(outcome.status, Status::Fail, "passed: {text}");
        assert!(outcome.message.contains(text), "{}", outcome.message);
    }

    fn event_and_election(election: &mut BatteryElection) {
        election.event = Some("event-id".into());
        election.elections = vec![json!({"id": "election-id"})];
    }

    // ----- CurrentExecutionTests, SettledTests, RedactionTests -------------------------------

    const SESSION: &str = "0d6c1b5e-2f3a-4c1d-9e8f-7a6b5c4d3e2f";
    const RESULTS: &str = "5b4a3c2d-1e0f-4a9b-8c7d-6e5f4a3b2c1d";

    fn first() -> Json {
        json!({"id": "9a000000-0000-4000-8000-000000000001", "created_at": "2026-12-11T17:27:58.4+00:00",
               "current_message_id": 12, "results_event_id": RESULTS})
    }

    fn post_tally() -> Json {
        json!({"id": "1b000000-0000-4000-8000-000000000002", "created_at": "2026-12-11T17:28:03.051234+00:00",
               "current_message_id": 12, "results_event_id": RESULTS})
    }

    fn session(status: &str, completed: bool, post_task: bool) -> Json {
        json!({"id": SESSION, "created_at": "2026-12-11T17:20:00+00:00", "tally_type": "ELECTORAL_RESULTS",
               "execution_status": status, "is_execution_completed": completed,
               "annotations": {"is_post_task_completed": post_task}})
    }

    fn settled_session() -> Json {
        session("SUCCESS", true, true)
    }

    fn with(mut row: Json, key: &str, value: Json) -> Json {
        row[key] = value;
        row
    }

    /// From `test_the_post_tally_execution_sharing_the_message_id_is_current`.
    #[test]
    fn the_post_tally_execution_sharing_the_message_id_is_current() {
        assert_eq!(
            newest(&[first(), post_tally()]).unwrap()["id"],
            post_tally()["id"]
        );
        assert_eq!(
            newest(&[post_tally(), first()]).unwrap()["id"],
            post_tally()["id"]
        );
    }

    /// From `test_fractional_seconds_of_different_length_compare_as_times`.
    #[test]
    fn fractional_seconds_of_different_length_compare_as_times() {
        let earlier = with(first(), "created_at", json!("2026-12-11T17:28:03.9+00:00"));
        let later = with(
            post_tally(),
            "created_at",
            json!("2026-12-11T17:28:03.95+00:00"),
        );
        assert_eq!(newest(&[later, earlier]).unwrap()["id"], post_tally()["id"]);
    }

    /// From `test_equal_creation_times_fall_back_to_the_larger_id`.
    #[test]
    fn equal_creation_times_fall_back_to_the_larger_id() {
        let same = json!("2026-12-11T17:28:03+00:00");
        let small = with(post_tally(), "created_at", same.clone());
        let large = with(first(), "created_at", same);
        assert_eq!(newest(&[small, large]).unwrap()["id"], first()["id"]);
    }

    /// From `test_no_execution_is_an_error`.
    #[test]
    fn no_execution_is_an_error() {
        assert!(newest(&[]).is_err());
    }

    /// From the four SettledTests.
    #[test]
    fn only_a_success_with_its_post_tally_task_done_is_settled() {
        assert!(!post_tally_settled(&session("SUCCESS", true, false)));
        assert!(!post_tally_settled(&session("IN_PROGRESS", false, false)));
        assert!(!post_tally_settled(&with(
            settled_session(),
            "annotations",
            json!({})
        )));
        assert!(post_tally_settled(&settled_session()));
    }

    /// From `RedactionTests.test_tokens_and_secrets_are_not_reported`.
    #[test]
    fn tokens_and_secrets_are_not_reported() {
        let redacted =
            redact("Error! Bearer eyJhbGciOi.eyJzdWIiOi.c2lnbmF0dXJl password: hunter2 refused");
        assert!(!redacted.contains("eyJ"), "{redacted}");
        assert!(!redacted.contains("hunter2"), "{redacted}");
        assert!(redacted.contains("refused"), "{redacted}");
    }

    // ----- SourceTests -----------------------------------------------------------------------

    /// Hasura answering `reads` in turn; the source chosen and the number of reads.
    fn source(test: &str, reads: Vec<Json>) -> Option<((Json, Json), usize)> {
        if !in_child(module_path!(), test, &[]) {
            return None;
        }
        let reads = Arc::new(Mutex::new(VecDeque::from(reads)));
        let http = serve(move |_| reads.lock().unwrap().pop_front().unwrap_or(Json::Null));
        let chosen = Arc::new(Mutex::new(None));
        let kept = chosen.clone();
        let outcome = run_with_ctx(move |ctx| {
            let election = BatteryElection {
                event: Some("event".into()),
                ..BatteryElection::default()
            };
            *kept.lock().unwrap() = Some(tally_source(ctx, &election)?);
            Ok(())
        });
        passes(&outcome);
        let chosen = chosen.lock().unwrap().take().unwrap();
        Some((chosen, http.requests().len()))
    }

    /// From `test_the_source_waits_for_the_post_tally_task_and_then_offers_its_execution`.
    #[test]
    fn the_source_waits_for_the_post_tally_task_and_then_offers_its_execution() {
        let pending = json!({"sessions": [session("SUCCESS", true, false)]});
        let Some(((chosen, execution), reads)) = source(
            "the_source_waits_for_the_post_tally_task_and_then_offers_its_execution",
            vec![
                pending.clone(),
                pending,
                json!({"sessions": [settled_session()]}),
                json!({"rows": [first(), post_tally()]}),
            ],
        ) else {
            return;
        };
        assert_eq!(chosen["id"], json!(SESSION));
        assert_eq!(execution["id"], post_tally()["id"]);
        assert_eq!(reads, 4);
    }

    /// A failed tally session never settles: the source fails at once with the
    /// failure the session's execution records.
    #[test]
    fn a_failed_tally_is_no_source_and_fails_at_once() {
        if !in_child(
            module_path!(),
            "a_failed_tally_is_no_source_and_fails_at_once",
            &[],
        ) {
            return;
        }
        let failed = with(
            first(),
            "status",
            json!({"failure": {"reason": "TRUSTEE_HALTED",
                                                                 "detail": "trustee-1 halted"}}),
        );
        let reads = Arc::new(Mutex::new(VecDeque::from(vec![
            json!({"sessions": [session(TALLY_FAILED, true, false)]}),
            json!({"rows": [failed]}),
        ])));
        let http = serve(move |_| reads.lock().unwrap().pop_front().unwrap_or(Json::Null));
        let outcome = run_with_ctx(|ctx| {
            let election = BatteryElection {
                event: Some("event".into()),
                ..BatteryElection::default()
            };
            tally_source(ctx, &election).map(|_| ())
        });
        fails(
            &outcome,
            "The tally failed before its post-tally task: TRUSTEE_HALTED: trustee-1 halted",
        );
        assert_eq!(http.requests().len(), 2);
    }

    /// A tally that failed will never wait for a tie-break: the wait fails at once
    /// with the failure the session's execution records.
    #[test]
    fn a_failed_tally_fails_the_tie_break_wait_at_once() {
        if !in_child(
            module_path!(),
            "a_failed_tally_fails_the_tie_break_wait_at_once",
            &[],
        ) {
            return;
        }
        let http = serve(|request| {
            if request.query().contains("sequent_backend_tally_session(") {
                json!({"sessions": [{"execution_status": TALLY_FAILED}],
                       "executions": [{"status": {"failure": {"reason": "INVALID_BOARD_CONTENT",
                                                              "detail": "braid refused"}}}],
                       "resolutions": []})
            } else {
                Json::Null
            }
        });
        fails(
            &case(
                |election| {
                    election.names = [("ca".to_string(), json!("Alice")), ("cb".to_string(), json!("Bob"))]
                        .into_iter()
                        .collect();
                },
                "    The tally should wait for an administrator tie-break between Alice and Bob\n",
            ),
            "The tally failed without waiting for a tie-break: INVALID_BOARD_CONTENT: braid refused",
        );
        assert_eq!(http.requests().len(), 1);
    }

    /// From `test_an_initialization_report_session_is_not_a_source`.
    #[test]
    fn an_initialization_report_session_is_not_a_source() {
        let mut report = settled_session();
        report["id"] = json!("2c000000-0000-4000-8000-000000000003");
        report["tally_type"] = json!("INITIALIZATION_REPORT");
        report["created_at"] = json!("2026-12-11T17:30:00+00:00");
        let Some(((chosen, _), _)) = source(
            "an_initialization_report_session_is_not_a_source",
            vec![
                json!({"sessions": [report, settled_session()]}),
                json!({"rows": [first()]}),
            ],
        ) else {
            return;
        };
        assert_eq!(chosen["id"], json!(SESSION));
    }

    // ----- FailedImportStepTests -------------------------------------------------------------

    const CHAIN: &str =
        "Error processing election event document: Error processing election event file: \
                         Error inserting election: unknown variant `sometimes`";

    fn failed_step(message: &'static str, code: &'static str, step: &str) -> Outcome {
        case(
            move |election| {
                election.last_outcome = Some(Refusal::new("Import", false, code, message));
            },
            &format!("    The failed import task should name the step \"{step}\"\n"),
        )
    }

    /// From `FailedImportStepTests`: windmill keeps the cause under the failed step
    /// (services/import/import_election_event.rs:2994).
    #[test]
    fn the_failed_step_is_found_only_as_a_whole_step_of_a_refused_import() {
        passes(&failed_step(
            CHAIN,
            "import-refused",
            "Error inserting election",
        ));
        fails(
            &failed_step(CHAIN, "import-refused", "Error inserting contest"),
            "No failed import task names the step 'Error inserting contest'",
        );
        fails(
            &failed_step(CHAIN, "import-refused", "Error inserting elect"),
            "No failed import task names the step 'Error inserting elect'",
        );
        passes(&failed_step(
            "Error processing election event file: Error inserting contest",
            "import-refused",
            "Error inserting contest",
        ));
        fails(
            &failed_step(CHAIN, "", "Error inserting election"),
            "No import was refused in this case",
        );
    }

    // ----- ScheduleTests ---------------------------------------------------------------------

    const SCHEDULE: &str = "    The administrator schedules the election's voting start at \
                            2027-06-15T09:00 local time without naming a zone\n";

    fn schedule(answer: Json, scheduled: Json) -> FakeHttp {
        serve(move |request| {
            let query = request.query();
            if query.contains("manage_election_dates") {
                json!({"manage_election_dates": answer})
            } else if query.contains("sequent_backend_scheduled_event(") {
                json!({"rows": scheduled})
            } else {
                Json::Null
            }
        })
    }

    /// From `ScheduleTests.test_the_wall_time_is_sent_without_a_zone_for_the_election`.
    #[test]
    fn the_wall_time_is_sent_without_a_zone_for_the_election() {
        if !in_child(
            module_path!(),
            "the_wall_time_is_sent_without_a_zone_for_the_election",
            &[],
        ) {
            return;
        }
        let http = schedule(
            json!({"error_msg": null, "scheduled_date": "2027-06-15T05:00:00Z"}),
            json!([{"event_processor": "START_VOTING_PERIOD",
                    "event_payload": {"election_id": "election-id"},
                    "cron_config": {"timezone": "UTC", "scheduled_date": "2027-06-15T05:00:00Z"}}]),
        );
        passes(&case(
            event_and_election,
            &format!(
                "{SCHEDULE}    The stored voting start of the election should be 2027-06-15T05:00:00Z in UTC\n"
            ),
        ));
        let requests = http.requests();
        let mutation = requests
            .iter()
            .find(|r| r.query().contains("manage_election_dates"))
            .unwrap();
        assert_eq!(mutation.header("Authorization"), Some("Bearer admin-token"));
        assert_eq!(
            mutation.json()["variables"],
            json!({"event": "event-id", "election": "election-id", "local": "2027-06-15T09:00",
                   "processor": "START_VOTING_PERIOD", "channels": ["ONLINE"]})
        );
        assert!(!mutation.query().contains("time_zone"));
    }

    /// From `ScheduleTests.test_a_refused_date_fails_with_the_reason`.
    #[test]
    fn a_refused_date_fails_with_the_reason() {
        if !in_child(module_path!(), "a_refused_date_fails_with_the_reason", &[]) {
            return;
        }
        let _http = schedule(
            json!({"error_msg": "Unknown timezone: Mars/Base", "scheduled_date": null}),
            json!([]),
        );
        fails(
            &case(event_and_election, SCHEDULE),
            "The schedule was refused: Unknown timezone: Mars/Base",
        );
    }

    /// From `ScheduleTests.test_the_stored_instant_and_zone_are_compared_exactly`.
    #[test]
    fn the_stored_instant_and_zone_are_compared_exactly() {
        if !in_child(
            module_path!(),
            "the_stored_instant_and_zone_are_compared_exactly",
            &[],
        ) {
            return;
        }
        let _http = schedule(
            json!({"error_msg": null, "scheduled_date": "2027-06-15T05:00:00Z"}),
            json!([
                {"event_processor": "START_VOTING_PERIOD", "event_payload": {"election_id": "other"},
                 "cron_config": {"timezone": "UTC", "scheduled_date": "2027-06-15T09:00:00Z"}},
                {"event_processor": "START_VOTING_PERIOD", "event_payload": {"election_id": "election-id"},
                 "cron_config": {"timezone": "Asia/Dubai", "scheduled_date": "2027-06-15T05:00:00Z",
                                 "local": "2027-06-15T09:00"}},
            ]),
        );
        let stored = |instant: &str, zone: &str| {
            case(
                event_and_election,
                &format!(
                    "{SCHEDULE}    The stored voting start of the election should be {instant} in {zone}\n"
                ),
            )
        };
        passes(&stored("2027-06-15T05:00:00Z", "Asia/Dubai"));
        fails(
            &stored("2027-06-15T05:00:00Z", "Asia/Kolkata"),
            "Stored voting start: expected",
        );
        fails(
            &stored("2027-06-15T03:30:00Z", "Asia/Dubai"),
            "Saved voting start: expected",
        );
    }

    // ----- KeysCeremonyKeyTests and ReleaseKeysCeremonyKeyTests ------------------------------

    const CEREMONY_KEY: &str =
        "    The published ballot style should encrypt with the key of the election's keys ceremony\n";

    /// The OVCS style carries the ceremony id; release 10.1 none unless given.
    fn key_style(key: &str, ceremony: Option<&str>, demo: bool, ovcs: bool) -> Json {
        let mut public_key = json!({"public_key": key, "is_demo": demo});
        if ovcs || ceremony.is_some() {
            public_key["keys_ceremony_id"] = json!(ceremony);
        }
        json!({"election_id": "election-id", "area_id": "area", "public_key": public_key})
    }

    /// Runs the keyword with the stored election's ceremony, the ceremony's key
    /// KEY and the published `style`; the requests the fake answered.
    fn ceremony_key(stored: Option<&str>, style: Json) -> (Outcome, Vec<Request>) {
        let stored = json!(stored);
        let http = serve(move |request| {
            let query = request.query();
            if query.contains("sequent_backend_election(") {
                json!({"rows": [{"id": "election-id", "keys_ceremony_id": stored, "presentation": {}}]})
            } else if query.contains("sequent_backend_keys_ceremony(") {
                json!({"rows": [{"id": "ceremony-id", "status": {"public_key": "KEY"}}]})
            } else if query.contains("sequent_backend_ballot_publication(") {
                json!({"rows": [{"id": "p1"}]})
            } else if query.contains("sequent_backend_ballot_style(") {
                json!({"rows": [{"ballot_eml": style.to_string()}]})
            } else {
                Json::Null
            }
        });
        let outcome = case(event_and_election, CEREMONY_KEY);
        (outcome, http.requests())
    }

    fn the_ceremony_key_checks(ovcs: bool) {
        let style =
            |key: &str, ceremony: Option<&str>, demo: bool| key_style(key, ceremony, demo, ovcs);
        let (outcome, requests) = ceremony_key(
            Some("ceremony-id"),
            style("KEY", Some("ceremony-id"), false),
        );
        passes(&outcome);
        assert!(requests
            .iter()
            .any(|r| r.query().contains("sequent_backend_election(")
                && r.query().contains("keys_ceremony_id")));
        let ceremony = requests
            .iter()
            .find(|r| r.query().contains("sequent_backend_keys_ceremony("))
            .unwrap();
        assert_eq!(
            ceremony.json()["variables"],
            json!({"ceremony": "ceremony-id"})
        );
        let key = "Published ballot style key: expected";
        fails(
            &ceremony_key(
                Some("ceremony-id"),
                style("OTHER", Some("ceremony-id"), false),
            )
            .0,
            key,
        );
        fails(
            &ceremony_key(Some("ceremony-id"), style("KEY", Some("ceremony-id"), true)).0,
            key,
        );
        fails(
            &ceremony_key(None, style("KEY", None, false)).0,
            "The stored election names no keys ceremony",
        );
    }

    /// From KeysCeremonyKeyTests: the published style takes its key and id from the
    /// election's keys ceremony (windmill services/ballot_styles/ballot_style.rs:135-147).
    #[test]
    fn ovcs_publishes_the_ceremony_key_and_id() {
        if !as_product("ovcs_publishes_the_ceremony_key_and_id", OVCS) {
            return;
        }
        the_ceremony_key_checks(true);
        fails(
            &ceremony_key(
                Some("ceremony-id"),
                key_style("KEY", Some("other-ceremony"), false, true),
            )
            .0,
            "Published ballot style key: expected",
        );
    }

    /// From ReleaseKeysCeremonyKeyTests: release 10.1 publishes the ceremony key
    /// without the ceremony id (sequent-core ballot.rs:82-85), so none is compared.
    #[test]
    fn release_publishes_the_ceremony_key_without_its_id() {
        if !as_product("release_publishes_the_ceremony_key_without_its_id", RELEASE) {
            return;
        }
        the_ceremony_key_checks(false);
        passes(&ceremony_key(Some("ceremony-id"), key_style("KEY", None, false, false)).0);
        passes(
            &ceremony_key(
                Some("ceremony-id"),
                key_style("KEY", Some("other-ceremony"), false, false),
            )
            .0,
        );
    }

    // ----- TallyResultsDatabaseTests ---------------------------------------------------------

    /// An SQLite database whose `election` table holds `rows`.
    fn database(statements: &str) -> Vec<u8> {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("source.db");
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch(statements)
            .unwrap();
        std::fs::read(path).unwrap()
    }

    /// Serves the tally executions and, at /storage/DOCUMENT, `bytes` with `status`.
    fn results_database(executions: Json, bytes: Vec<u8>, status: u16) -> FakeHttp {
        let base = Arc::new(Mutex::new(String::new()));
        let host = base.clone();
        let http = FakeHttp::serve(Box::new(move |request: &crate::test_support::Request| {
            if request.path.contains("/protocol/openid-connect/token") {
                return (
                    200,
                    json!({"access_token": "admin-token"})
                        .to_string()
                        .into_bytes(),
                );
            }
            if request.path.starts_with("/storage/") {
                return (status, bytes.clone());
            }
            let query = request.query();
            let data = if query.contains("sequent_backend_tally_session_execution(") {
                json!({"rows": executions})
            } else if query.contains("fetchDocument") {
                let document = request.json()["variables"]["document"].clone();
                json!({"fetchDocument": {"url": format!("{}/storage/{}", host.lock().unwrap(), py::str(&document))}})
            } else {
                json!({"errors": [{"message": query}]})
            };
            let body = if data.get("errors").is_some() {
                data
            } else {
                json!({"data": data})
            };
            (200, body.to_string().into_bytes())
        }));
        *base.lock().unwrap() = http.base.clone();
        http.point_the_stack_here();
        http
    }

    fn lane(test: &str) -> Option<PathBuf> {
        step_cli_lane(module_path!(), test, &[])
    }

    fn database_rows(table: &str) -> Result<Vec<Json>, Failure> {
        let table = table.to_string();
        let rows = Arc::new(Mutex::new(None));
        let kept = rows.clone();
        let outcome = run_with_ctx(move |_| {
            let mut election = BatteryElection {
                event: Some("event-id".into()),
                ..BatteryElection::default()
            };
            *kept.lock().unwrap() = Some(tally_results_database_rows(&mut election, &table));
            Ok(())
        });
        passes(&outcome);
        let rows = rows.lock().unwrap().take();
        rows.unwrap()
    }

    const ELECTION_TABLE: &str =
        "CREATE TABLE election (id TEXT, is_kiosk BOOLEAN, presentation TEXT);";

    /// From `test_the_latest_execution_database_rows_are_returned_as_dicts` (windmill
    /// tasks/post_tally.rs:393-435).
    #[test]
    fn the_latest_execution_database_rows_are_returned_as_dicts() {
        if lane("the_latest_execution_database_rows_are_returned_as_dicts").is_none() {
            return;
        }
        let http = results_database(
            json!([{"documents": {"sqlite": "doc-new"}}, {"documents": {"sqlite": "doc-old"}}]),
            database(&format!(
                "{ELECTION_TABLE} INSERT INTO election VALUES ('e1', 1, '{{\"tally\": \"always-allow\"}}');"
            )),
            200,
        );
        assert_eq!(
            database_rows("election").unwrap(),
            [json!({"id": "e1", "is_kiosk": 1, "presentation": "{\"tally\": \"always-allow\"}"})]
        );
        let requests = http.requests();
        let fetch = requests
            .iter()
            .find(|r| r.query().contains("fetchDocument"))
            .unwrap();
        assert_eq!(fetch.json()["variables"]["event"], json!("event-id"));
        assert_eq!(fetch.json()["variables"]["document"], json!("doc-new"));
        assert_eq!(fetch.header("x-hasura-role"), Some("document-download"));
        let downloads: Vec<&str> = requests
            .iter()
            .filter(|r| r.path.starts_with("/storage/"))
            .map(|r| r.path.as_str())
            .collect();
        assert_eq!(downloads, ["/storage/doc-new"]);
        let executions = requests
            .iter()
            .find(|r| {
                r.query()
                    .contains("sequent_backend_tally_session_execution(")
            })
            .unwrap();
        assert_eq!(executions.json()["variables"], json!({"event": "event-id"}));
    }

    /// From `test_a_failed_download_fails`.
    #[test]
    fn a_failed_download_fails() {
        if lane("a_failed_download_fails").is_none() {
            return;
        }
        let _http = results_database(json!([{"documents": {"sqlite": "doc"}}]), Vec::new(), 404);
        let failure = database_rows("election").unwrap_err();
        assert!(failure.message.contains("HTTP 404"), "{}", failure.message);
    }

    /// From `test_executions_without_a_database_are_skipped`.
    #[test]
    fn executions_without_a_database_are_skipped() {
        if lane("executions_without_a_database_are_skipped").is_none() {
            return;
        }
        let http = results_database(
            json!([{"documents": null}, {"documents": {"xlsx": "x"}}, {"documents": {"sqlite": "doc"}}]),
            database(&format!(
                "{ELECTION_TABLE} INSERT INTO election VALUES ('e1', 0, NULL);"
            )),
            200,
        );
        database_rows("election").unwrap();
        let fetch = http
            .requests()
            .into_iter()
            .find(|r| r.query().contains("fetchDocument"))
            .unwrap();
        assert_eq!(fetch.json()["variables"]["document"], json!("doc"));
    }

    /// From `test_no_database_fails`.
    #[test]
    fn no_database_fails() {
        if lane("no_database_fails").is_none() {
            return;
        }
        let _http = results_database(json!([{"documents": {"xlsx": "x"}}]), Vec::new(), 200);
        let failure = database_rows("election").unwrap_err();
        assert!(
            failure.message.contains("tally results database"),
            "{}",
            failure.message
        );
    }

    /// From `test_an_unknown_table_is_refused`.
    #[test]
    fn an_unknown_table_is_refused() {
        if lane("an_unknown_table_is_refused").is_none() {
            return;
        }
        let _http = results_database(json!([{"documents": {"sqlite": "doc"}}]), Vec::new(), 200);
        let failure = database_rows("election; DROP TABLE election").unwrap_err();
        assert!(
            failure.message.starts_with("ValueError: "),
            "{}",
            failure.message
        );
    }

    // ----- InitializationReportTests ---------------------------------------------------------

    /// From `InitializationReportTests.test_the_report_tally_is_started_and_awaited`.
    #[test]
    fn the_report_tally_is_started_and_awaited() {
        let Some(directory) = lane("the_report_tally_is_started_and_awaited") else {
            return;
        };
        let calls = directory.join("step-cli-calls");
        fake_step_cli(
            &directory.join("bin").join("step-cli"),
            &calls,
            "start-tally) echo 'Tally session created: 0b1c0000-0000-4000-8000-0000000000a1' ;;",
        );
        let http = serve(|request| {
            if request.query().contains("sequent_backend_tally_session(") {
                json!({"rows": [{"execution_status": "SUCCESS"}]})
            } else {
                Json::Null
            }
        });
        passes(&case(
            event_and_election,
            "    The administrator completes an initialization report\n",
        ));
        let steps: Vec<String> = std::fs::read_to_string(&calls)
            .unwrap()
            .lines()
            .filter(|line| !line.starts_with("step config"))
            .map(str::to_string)
            .collect();
        assert_eq!(
            steps,
            ["step start-tally --election-event-id event-id --tally-type INITIALIZATION_REPORT"]
        );
        let requests = http.requests();
        assert_eq!(requests.len(), 1, "{:?}", http.queries());
        assert!(requests[0]
            .query()
            .contains("sequent_backend_tally_session("));
        assert_eq!(
            requests[0].json()["variables"],
            json!({"id": "0b1c0000-0000-4000-8000-0000000000a1"})
        );
    }

    // ----- TallyResultsDatabaseCarryTests ----------------------------------------------------

    /// The case's stored `election` and `contest` rows, and the tally results
    /// database `statements`.
    fn carries(test: &str, stored: Json, statements: &str, lines: &str) -> Option<Outcome> {
        lane(test)?;
        let _http = serve_carry(stored, statements);
        Some(case(
            |election| {
                event_and_election(election);
                election.contest = Some("contest-id".into());
            },
            lines,
        ))
    }

    /// One server for the stored rows, the tally executions and the database.
    fn serve_carry(stored: Json, statements: &str) -> FakeHttp {
        let bytes = database(statements);
        let base = Arc::new(Mutex::new(String::new()));
        let host = base.clone();
        let http = FakeHttp::serve(Box::new(move |request: &crate::test_support::Request| {
            if request.path.contains("/protocol/openid-connect/token") {
                return (
                    200,
                    json!({"access_token": "admin-token"})
                        .to_string()
                        .into_bytes(),
                );
            }
            if request.path.starts_with("/storage/") {
                return (200, bytes.clone());
            }
            let query = request.query();
            let body = if query.contains("sequent_backend_tally_session_execution(") {
                json!({"data": {"rows": [{"documents": {"sqlite": "doc"}}]}})
            } else if query.contains("fetchDocument") {
                json!({"data": {"fetchDocument": {"url": format!("{}/storage/doc", host.lock().unwrap())}}})
            } else if query.contains("sequent_backend_election(") {
                json!({"data": {"rows": stored["election"]}})
            } else if query.contains("sequent_backend_contest(") {
                json!({"data": {"rows": stored["contest"]}})
            } else {
                json!({"errors": [{"message": query}]})
            };
            (200, body.to_string().into_bytes())
        }));
        *base.lock().unwrap() = http.base.clone();
        http.point_the_stack_here();
        http
    }

    const CARRIES: &str = "    The tally results database should carry the stored";

    /// From `test_a_nested_json_key_and_a_boolean_match`.
    #[test]
    fn a_nested_json_key_and_a_boolean_match() {
        let Some(outcome) = carries(
            "a_nested_json_key_and_a_boolean_match",
            json!({"election": [{"id": "election-id", "presentation": {"tally": "always-allow"},
                                 "is_kiosk": true}]}),
            "CREATE TABLE election (id TEXT, presentation TEXT, is_kiosk BOOLEAN);
             INSERT INTO election VALUES ('other', '{}', 0);
             INSERT INTO election VALUES ('election-id', '{\"tally\": \"always-allow\"}', 1);",
            &format!(
                "{CARRIES} election setting \"presentation.tally\"\n{CARRIES} election setting \"is_kiosk\"\n"
            ),
        ) else {
            return;
        };
        passes(&outcome);
    }

    /// From `test_a_different_value_fails`.
    #[test]
    fn a_different_value_fails() {
        let Some(outcome) = carries(
            "a_different_value_fails",
            json!({"contest": [{"id": "contest-id", "is_active": false, "presentation": {}}]}),
            "CREATE TABLE contest (id TEXT, is_active BOOLEAN);
             INSERT INTO contest VALUES ('contest-id', 1);",
            &format!("{CARRIES} contest setting \"is_active\"\n"),
        ) else {
            return;
        };
        fails(
            &outcome,
            "Tally results database contest is_active: expected",
        );
    }

    /// From `test_an_absent_stored_value_fails`.
    #[test]
    fn an_absent_stored_value_fails() {
        let Some(outcome) = carries(
            "an_absent_stored_value_fails",
            json!({"election": [{"id": "election-id", "eml": null, "presentation": {}}]}),
            "CREATE TABLE election (id TEXT, eml TEXT);
             INSERT INTO election VALUES ('election-id', NULL);",
            &format!("{CARRIES} election setting \"eml\"\n"),
        ) else {
            return;
        };
        fails(&outcome, "no stored election eml");
    }

    /// From `test_a_missing_row_fails`.
    #[test]
    fn a_missing_row_fails() {
        let Some(outcome) = carries(
            "a_missing_row_fails",
            json!({"election": [{"id": "election-id", "eml": "x", "presentation": {}}]}),
            "CREATE TABLE election (id TEXT, eml TEXT);
             INSERT INTO election VALUES ('other', 'x');",
            &format!("{CARRIES} election setting \"eml\"\n"),
        ) else {
            return;
        };
        fails(
            &outcome,
            "Expected one election row in the tally results database, found 0",
        );
    }

    // ----- RefusedImportProblemTests ---------------------------------------------------------

    fn warning(severity: &str) -> Json {
        json!({"severity": severity, "code": "invalid_value", "path": "elections[0].spoil_ballot_option",
               "message": "m", "id": "election.spoil-without-revote"})
    }

    const WARNS: &str =
        "    The refused import should warn \"election.spoil-without-revote\" at elections[0].spoil_ballot_option\n";
    const NO_WARNING: &str =
        "    The refused import should not warn \"election.spoil-without-revote\"\n";

    /// A case whose import was refused (or not), leaving `task` as its failed import task.
    fn refused_with_task(task: Option<Json>, refused: bool, lines: &str) -> Outcome {
        case(
            move |election| {
                election.last_outcome =
                    refused.then(|| Refusal::new("Import", false, "import-refused", ""));
                election.refused_import_task.clone_from(&task);
            },
            lines,
        )
    }

    fn refused_with(problems: Json, refused: bool, lines: &str) -> Outcome {
        refused_with_task(
            Some(json!({"id": "task", "annotations": {"problems": problems}})),
            refused,
            lines,
        )
    }

    /// From RefusedImportProblemTests: a refused import check stores its whole report,
    /// warnings included, in the failed task's annotations
    /// (windmill services/tasks_execution.rs:633-658).
    #[test]
    fn a_refused_import_lists_its_warnings() {
        if !in_child(module_path!(), "a_refused_import_lists_its_warnings", &[]) {
            return;
        }
        // test_a_listed_warning_passes_and_its_absence_fails
        passes(&refused_with(json!([warning("warning")]), true, WARNS));
        fails(
            &refused_with(json!([warning("warning")]), true, NO_WARNING),
            "Unexpected warning election.spoil-without-revote",
        );
        // test_an_error_with_the_same_id_is_not_a_warning
        fails(
            &refused_with(json!([warning("error")]), true, WARNS),
            "No warning election.spoil-without-revote at elections[0].spoil_ballot_option",
        );
        passes(&refused_with(json!([warning("error")]), true, NO_WARNING));
        // test_another_path_fails
        fails(
            &refused_with(
                json!([warning("warning")]),
                true,
                "    The refused import should warn \"election.spoil-without-revote\" at elections[1].spoil_ballot_option\n",
            ),
            "No warning election.spoil-without-revote at elections[1].spoil_ballot_option",
        );
        // test_it_needs_a_refused_import
        fails(
            &refused_with(json!([warning("warning")]), false, WARNS),
            "No import was refused in this case",
        );
    }

    /// The check report is read from the refused import's own failed task, so a
    /// case whose import left no such task, or a task without a report, cannot
    /// pass "does not warn" by reading nothing.
    #[test]
    fn no_warning_needs_the_refused_import_s_own_check_report() {
        if !in_child(
            module_path!(),
            "no_warning_needs_the_refused_import_s_own_check_report",
            &[],
        ) {
            return;
        }
        for lines in [WARNS, NO_WARNING] {
            fails(
                &refused_with_task(None, true, lines),
                "left no failed import task of its own",
            );
            for annotations in [Json::Null, json!({}), json!({"problems": null})] {
                fails(
                    &refused_with_task(
                        Some(json!({"id": "task", "annotations": annotations})),
                        true,
                        lines,
                    ),
                    "The failed import task task stores no import check report",
                );
            }
        }
        passes(&refused_with(json!([]), true, NO_WARNING));
    }

    /// A refused import remembers the one failed event import task created after it
    /// began, so another operation's failed task neither adds its reasons to the
    /// refusal nor stands in for the import's check report.
    #[test]
    fn a_refused_import_reads_only_its_own_failed_import_task() {
        let Some(directory) = step_cli_lane(
            module_path!(),
            "a_refused_import_reads_only_its_own_failed_import_task",
            &[("STEP_E2E_PRODUCT", std::ffi::OsStr::new(OVCS))],
        ) else {
            return;
        };
        fake_step_cli(
            &directory.join("bin").join("step-cli"),
            &directory.join("step-cli-calls"),
            "import-election) echo 'Error! Failed to create election event: refused' ; exit 1 ;;",
        );
        let http = serve(|request| {
            let filter = &request.json()["variables"]["where"];
            if !request.query().contains("sequent_backend_tasks_execution(") {
                return Json::Null;
            }
            let own = filter["type"] == json!({"_eq": "IMPORT_ELECTION_EVENT"});
            let failed = filter.get("execution_status").is_some();
            let after = filter["created_at"] == json!({"_gt": "2026-01-01T00:00:01Z"});
            let rows = match (own, failed, after) {
                (true, false, _) => {
                    json!([{"id": "earlier", "created_at": "2026-01-01T00:00:01Z"}])
                }
                (true, true, true) => json!([{
                    "id": "own", "created_at": "2026-01-01T00:00:02Z",
                    "annotations": {"problems": [warning("warning")]},
                    "logs": [{"log_text": "Error checking import: the import's own reason"}],
                }]),
                _ => json!([{
                    "id": "other", "created_at": "2026-01-01T00:00:03Z",
                    "annotations": null,
                    "logs": [{"log_text": "Error exporting: another operation's reason"}],
                }]),
            };
            json!({"rows": rows})
        });
        let refused = "    Importing the election event should be refused\n";
        let set_up = |election: &mut BatteryElection| {
            election.document =
                json!({"keycloak_event_realm": {"clients": [{"clientId": "voting-portal"}]}});
        };
        passes(&case(
            set_up,
            &format!(
                "{refused}{WARNS}    The import refusal should report \"the import's own reason\"\n"
            ),
        ));
        fails(
            &case(
                set_up,
                &format!("{refused}    The import refusal should report \"another operation's reason\"\n"),
            ),
            "The refusal does not report",
        );
        let filters: Vec<Json> = http
            .requests()
            .iter()
            .filter(|r| r.query().contains("sequent_backend_tasks_execution("))
            .map(|r| r.json()["variables"]["where"].clone())
            .collect();
        assert_eq!(
            filters[..2],
            [
                json!({"tenant_id": {"_eq": "tenant"}, "type": {"_eq": "IMPORT_ELECTION_EVENT"}}),
                json!({"tenant_id": {"_eq": "tenant"}, "type": {"_eq": "IMPORT_ELECTION_EVENT"},
                       "execution_status": {"_eq": "FAILED"},
                       "created_at": {"_gt": "2026-01-01T00:00:01Z"}}),
            ]
        );
    }

    /// An import the API never answered is no refusal: the attempt fails, naming why.
    #[test]
    fn an_import_that_got_no_answer_is_no_refusal() {
        let Some(directory) = step_cli_lane(
            module_path!(),
            "an_import_that_got_no_answer_is_no_refusal",
            &[("STEP_E2E_PRODUCT", std::ffi::OsStr::new(OVCS))],
        ) else {
            return;
        };
        fake_step_cli(
            &directory.join("bin").join("step-cli"),
            &directory.join("step-cli-calls"),
            "import-election) echo 'Error! Failed: HTTP Status: 502 Bad Gateway' ; exit 1 ;;",
        );
        let _http = serve(|request| {
            if request.query().contains("sequent_backend_tasks_execution(") {
                json!({"rows": []})
            } else {
                Json::Null
            }
        });
        fails(
            &case(
                |election| {
                    election.document = json!({"keycloak_event_realm": {"clients": [{"clientId": "voting-portal"}]}});
                },
                "    Importing the election event should be refused\n",
            ),
            "The import got no answer from the product: the request failed before the product \
             answered it (HTTP Status: 502)",
        );
    }

    // ----- ProductRefusalTests and SealPolicyTests -------------------------------------------

    const OVCS_SLATES: &str = "Error checking import: The election event bundle cannot be imported";
    const RELEASE_SLATES: &str = "Error checking import: Invalid slate configuration";
    const SLATES_REFUSED: &str = "    The import check should refuse the slate configuration\n";

    fn slate_refusal(message: &'static str) -> Outcome {
        case(
            move |election| {
                election.last_outcome =
                    Some(Refusal::new("Import", false, "import-refused", message));
            },
            SLATES_REFUSED,
        )
    }

    /// From `test_the_slate_import_check_message_follows_the_product`, as OVCS
    /// (windmill import_election_event.rs:2087).
    #[test]
    fn ovcs_slate_import_check_message() {
        if !as_product("ovcs_slate_import_check_message", OVCS) {
            return;
        }
        passes(&slate_refusal(OVCS_SLATES));
        fails(&slate_refusal(RELEASE_SLATES), "does not report");
    }

    /// From `test_the_slate_import_check_message_follows_the_product`, as release 10.1.
    #[test]
    fn release_slate_import_check_message() {
        if !as_product("release_slate_import_check_message", RELEASE) {
            return;
        }
        passes(&slate_refusal(RELEASE_SLATES));
        fails(&slate_refusal(OVCS_SLATES), "does not report");
    }

    /// The event's seal policy and overlay after `the event does not seal its ballot boxes`.
    fn without_seals() -> (Json, Vec<(String, String, Option<Json>)>) {
        let seen = Arc::new(Mutex::new(None));
        let kept = seen.clone();
        let outcome = run_suite(
            "*** Settings ***\nLibrary    BatteryElection\nLibrary    ElectionStack\n\
             Library    Probes\n\n*** Test Cases ***\nCase\n    Probe new event\n    \
             The event does not seal its ballot boxes\n    Probe keep\n",
            vec![
                (
                    "new event",
                    Box::new(|ctx| {
                        ctx.with_library::<BatteryElection, _>("BatteryElection", |election, _| {
                            election.new_event(1)
                        })?
                    }),
                ),
                (
                    "keep",
                    Box::new(move |ctx| {
                        let state = ctx.with_library::<BatteryElection, _>(
                            "BatteryElection",
                            |election, _| {
                                (
                                    election.document["election_event"]["presentation"]
                                        ["ballot_box_seal_policy"]
                                        .clone(),
                                    election.overlay.clone(),
                                )
                            },
                        )?;
                        *kept.lock().unwrap() = Some(state);
                        Ok(())
                    }),
                ),
            ],
        )
        .remove(0);
        passes(&outcome);
        let state = seen.lock().unwrap().take();
        state.unwrap()
    }

    /// From `SealPolicyTests.test_ovcs_sets_do_not_seal`.
    #[test]
    fn ovcs_sets_do_not_seal() {
        if !as_product("ovcs_sets_do_not_seal", OVCS) {
            return;
        }
        let (policy, overlay) = without_seals();
        assert_eq!(policy, json!(DO_NOT_SEAL));
        assert!(overlay.iter().any(|(owner, path, value)| owner == "event"
            && path == "presentation.ballot_box_seal_policy"
            && value.as_ref() == Some(&json!(DO_NOT_SEAL))));
    }

    /// From `SealPolicyTests.test_release_sets_nothing`.
    #[test]
    fn release_sets_nothing() {
        if !as_product("release_sets_nothing", RELEASE) {
            return;
        }
        let (policy, overlay) = without_seals();
        assert_eq!(policy, Json::Null);
        assert!(!overlay
            .iter()
            .any(|(_, path, _)| path.contains("ballot_box_seal_policy")));
    }
}
