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

use super::battery_election::{equal, BatteryElection, Outcome, DO_NOT_SEAL};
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
) {
    let refused = status != 0 || output.contains("Error!");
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
        record(ctx, election, "Starting the tally", status, &output);
        Ok(())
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
        );
        Ok(())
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
            id created_at current_message_id results_event_id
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
    let rows = Hasura::admin()?.rows(
        "query ($tenant: uuid!) {
          rows: sequent_backend_tasks_execution(where: {tenant_id: {_eq: $tenant},
            execution_status: {_eq: \"FAILED\"}}, order_by: {created_at: desc}, limit: 1) { annotations }
        }",
        json!({"tenant": client::tenant_id()?}),
    )?;
    let problems = rows
        .first()
        .and_then(|row| row.get("annotations"))
        .filter(|a| !is_falsy(a))
        .and_then(|a| a.get("problems"))
        .and_then(Json::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(problems
        .into_iter()
        .filter(|p| p.get("severity") == Some(&json!("warning")))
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
