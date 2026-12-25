// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `BatteryElection`: one synthetic election event per case on the isolated
//! product stack, ported from `scripts/e2e/robot/battery/common/BatteryElection.py`.
//!
//! Each case authors one event, imports it through step-cli, reads the stored
//! and published configuration back from the product and drives voters and
//! the administrator through the interfaces the voting portal and step-cli
//! use. Tokens, passwords and ballot plaintexts are never logged.
//!
//! The same library serves both product lines ([`super::product`]). Where they
//! differ it branches on the product: how the stored ballots and their channels
//! are read (OVCS: each voter's own ballot-box view and the election statistics;
//! release 10.1: the administrator's `sequent_backend_cast_vote` rows), the
//! ballot box seals the tally waits for (OVCS only) and the second area early
//! voting needs (OVCS only).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Map, Value as Json};
use sha2::Digest;

use super::fixtures;
use super::journeys::client::{self, wait_until, Error, Hasura, StepCli};
use super::journeys::diagnostics;
use super::journeys::voting::{self, Portal};
use super::product::is_ovcs;
use super::py::{self, assertion, repr_str, value_error};
use super::settings::{self, english_name, is_falsy, show};
use crate::exec::Ctx;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

/// Setting owners: fixture key and stored table.
pub(crate) const KINDS: [(&str, &str, &str); 5] = [
    ("event", "election_event", "sequent_backend_election_event"),
    ("election", "elections", "sequent_backend_election"),
    ("contest", "contests", "sequent_backend_contest"),
    ("area", "areas", "sequent_backend_area"),
    ("candidate", "candidates", "sequent_backend_candidate"),
];
const STATUSES: [&str; 4] = ["NOT_STARTED", "OPEN", "PAUSED", "CLOSED"];
/// Refusal phrase: (GraphQL error code, text the message holds, text it must not hold).
const REFUSALS: [(&str, &str, &str, &str); 5] = [
    ("refused", "", "", ""),
    (
        "refused for the revote limit",
        "InsertFailedExceedsAllowedRevotes",
        "",
        "",
    ),
    (
        "refused, online channel disabled",
        "CheckStatusFailed",
        "CheckStatusFailed",
        "Voting Status",
    ),
    (
        "refused, voting not started",
        "CheckStatusFailed",
        "is NOT_STARTED",
        "",
    ),
    (
        "refused, voting closed",
        "CheckStatusFailed",
        "is CLOSED",
        "",
    ),
];
/// OVCS: the voter's own view of the event's ballot box. OVCS dropped
/// `sequent_backend_cast_vote` and offers administrators no list of stored ballots.
const VOTER_BALLOTS: &str = "query ($event: String!) {
  get_voter_cast_votes(election_event_id: $event) { id election_id area_id ballot_id status }
}";
/// OVCS: the administrator dashboard's statistics.
const ELECTION_STATS: &str = "query ($object: ElectionStatsInput!) {
  getElectionStats(object: $object) { voters_by_channel { channel count } }
}";
/// OVCS only: `do-not-seal` alone leaves the boxes unsealed.
pub(crate) const DO_NOT_SEAL: &str = "do-not-seal";

pub(crate) static ERROR_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^Error!").expect("valid pattern"));
/// What step-cli prints when a request never got the product's answer or was not
/// let in: its own line for an HTTP failure of the API (401, 403 or a 5xx), the
/// HTTP client's transport errors, Hasura's token errors, and a panic.
static NOT_A_REFUSAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)HTTP Status: (?:401|403|5\d\d)\b|error sending request|connection refused|connection reset|operation timed out|dns error|invalid-jwt|JWTExpired|Could not verify JWT|panicked at",
    )
    .expect("valid pattern")
});
/// What Hasura and the product's services answer when a request failed on its
/// way rather than being decided: Hasura could not reach the action's webhook,
/// or harvest could not get or keep its database or
/// Keycloak connection, or record the task (the `Status::InternalServerError`
/// answers of `packages/harvest/src/routes`). Release 10.1's harvest answers
/// these in plain text, which Hasura keeps letters and digits only, so each is
/// also matched in that form ([`plain_text_service_failure`]). Hasura's
/// database errors are left out: a trigger's refusal is one.
const SERVICE_FAILURES: [&str; 12] = [
    "http exception when calling webhook",
    "Error getting hasura db pool",
    "Error getting hasura client",
    "Error starting hasura transaction",
    "Error committing hasura transaction",
    "Error getting keycloak client",
    "Error starting keycloak transaction",
    "Failed to get client from the db pool",
    "Failed to get database client",
    "Failed to start transaction",
    "Failed to commit the transaction",
    "Failed to insert task execution record",
];

/// The service failure a plain-text answer starts with, as Hasura keeps it.
fn plain_text_service_failure(output: &str) -> Option<&'static str> {
    let kept = squeezed(&PLAIN_TEXT_BODY.captures(output)?[1]).to_lowercase();
    SERVICE_FAILURES
        .iter()
        .find(|failure| kept.starts_with(&squeezed(failure).to_lowercase()))
        .copied()
}

/// The exit code of a Rust program that panicked.
const PANIC_EXIT: i32 = 101;
/// Hasura's message for an action whose webhook answered in plain text.
pub(crate) const PLAIN_TEXT_REFUSAL: &str = "not a valid json response from webhook";
/// The start of a plain-text answer, as Hasura's internal error keeps it.
static PLAIN_TEXT_BODY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"not a valid json value at '([^']*)").expect("valid pattern"));
/// The code a refused status change records.
const STATUS_CHANGE_REFUSED: &str = "status-change-refused";
static COLUMN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z_][a-z0-9_]*$").expect("valid pattern"));

/// What the product answered to one voter or administrator request.
#[derive(Clone, Debug)]
pub struct Outcome {
    /// What was asked.
    pub action: String,
    /// Whether it was accepted.
    pub accepted: bool,
    /// The refusal code.
    pub code: String,
    /// The refusal message.
    pub message: String,
}

impl Outcome {
    pub(crate) fn new(
        action: impl Into<String>,
        accepted: bool,
        code: &str,
        message: &str,
    ) -> Self {
        Self {
            action: action.into(),
            accepted,
            code: code.into(),
            message: message.into(),
        }
    }

    /// One line for the log or a failure.
    pub fn describe(&self) -> String {
        if self.accepted {
            return format!("{} was accepted", self.action);
        }
        let code = if self.code.is_empty() {
            "an error"
        } else {
            &self.code
        };
        format!(
            "{} was refused with {code}: {}",
            self.action,
            py::head(&self.message, 300)
        )
    }
}

fn target(text: &str) -> Result<(&'static str, Option<String>), Failure> {
    let text = text.trim();
    let (kind, name) = text.split_once(' ').unwrap_or((text, ""));
    let Some((kind, _, _)) = KINDS.iter().find(|(known, _, _)| *known == kind) else {
        return Err(value_error(format!(
            "Unknown setting owner {}; use one of {}, optionally followed by an English name",
            repr_str(text),
            KINDS
                .iter()
                .map(|(kind, _, _)| *kind)
                .collect::<Vec<_>>()
                .join(", ")
        )));
    };
    let name = name.trim();
    Ok((kind, (!name.is_empty()).then(|| name.to_string())))
}

fn kind(kind: &str) -> (&'static str, &'static str) {
    KINDS
        .iter()
        .find(|(known, _, _)| *known == kind)
        .map_or(("", ""), |(_, key, table)| (*key, *table))
}

/// Python's `!=` check with the battery's message.
///
/// # Errors
/// When the values differ.
pub fn equal(actual: Option<&Json>, expected: &Json, description: &str) -> Result<(), Failure> {
    if actual.is_some_and(|actual| py::eq(actual, expected)) {
        return Ok(());
    }
    Err(assertion(format!(
        "{description}: expected {}, got {}",
        show(Some(expected)),
        show(actual)
    )))
}

fn hasura() -> Result<Hasura, Failure> {
    Hasura::admin()
}

pub(crate) fn timeout_text(failure: &Failure) -> Option<&str> {
    failure.message.strip_prefix("TimeoutError: ")
}

/// The case's election event and everything the keywords learned about it.
#[derive(Default)]
pub struct BatteryElection {
    /// The fixture being authored.
    pub tag: String,
    /// The authored event document.
    pub document: Json,
    /// Authored settings: owner, path and value (`None` when left out).
    pub overlay: Vec<(String, String, Option<Json>)>,
    /// The imported event's id.
    pub event: Option<String>,
    /// Voter tokens by census number.
    pub tokens: BTreeMap<i64, String>,
    /// The last voter or administrator request.
    pub last_outcome: Option<Outcome>,
    /// The failed event import task the last refused import left (`id`,
    /// `annotations`, ...), when it left exactly one.
    pub(crate) refused_import_task: Option<Json>,
    /// The tally's persisted results.
    pub results: Option<Json>,
    /// The step-cli session.
    pub cli: Option<StepCli>,
    /// Stored elections (`id`, `external_id`).
    pub elections: Vec<Json>,
    /// Census usernames.
    pub voters: Vec<String>,
    /// Receipt ballot IDs by voter.
    pub receipts: BTreeMap<i64, Vec<String>>,
    /// Eligible voters.
    pub electorate: usize,
    /// The only contest, when there is one.
    pub contest: Option<String>,
    /// Candidate names by id.
    pub names: BTreeMap<String, Json>,
    /// Whether the shared event being built opens its kiosk channel with online
    /// voting (`BallotBehaviour`'s `opens_kiosk` attribute of the builder).
    pub opens_kiosk: bool,
    pub(crate) portal: Option<Portal>,
}

impl Library for BatteryElection {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn end_test(&mut self, ctx: &mut Ctx<'_>) {
        // The case's evidence for the Election Test Explorer, when the lane asks for it
        // (super::evidence); it never changes the result.
        super::evidence::capture_test(ctx, self.event.as_deref());
        self.cleanup();
    }

    fn close(&mut self) {
        self.cleanup();
    }
}

impl BatteryElection {
    /// The id of the event's only election.
    ///
    /// # Errors
    /// When the event has another number of elections.
    pub fn election(&self) -> Result<String, Failure> {
        if self.elections.len() != 1 {
            return Err(assertion(format!(
                "The event has {} elections; this keyword needs exactly one",
                self.elections.len()
            )));
        }
        Ok(py::str(py::at(&self.elections[0], "id")?))
    }

    /// `[item for item in items if item["election_id"] == self.election]`: the
    /// election is asked for once per item, after the item's own key, so an
    /// empty list never needs exactly one election.
    ///
    /// # Errors
    /// When an item has no `election_id`, or there is not exactly one election.
    pub fn of_election(&self, items: Vec<Json>) -> Result<Vec<Json>, Failure> {
        let mut mine = Vec::new();
        for item in items {
            let id = py::at(&item, "election_id")?;
            if py::eq(id, &json!(self.election()?)) {
                mine.push(item);
            }
        }
        Ok(mine)
    }

    /// The imported event's id.
    ///
    /// # Errors
    /// Before the import.
    pub fn event(&self) -> Result<String, Failure> {
        self.event
            .clone()
            .ok_or_else(|| Failure::fail("No election event has been imported in this case"))
    }

    pub(crate) fn new_event(&mut self, count: usize) -> Result<(), Failure> {
        self.tag = py::uuid_hex(12);
        self.receipts.clear();
        self.document = fixtures::council_event("http://127.0.0.1:3000", &self.tag)?;
        self.electorate = count;
        let channels =
            json!({"online": true, "kiosk": false, "telephone": false, "early_voting": false});
        self.document["election_event"]["voting_channels"] = channels.clone();
        for election in self.document["elections"]
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            election["voting_channels"] = channels.clone();
        }
        self.overlay = vec![
            (
                "event".into(),
                "voting_channels".into(),
                Some(channels.clone()),
            ),
            ("election".into(), "voting_channels".into(), Some(channels)),
            (
                "election".into(),
                "presentation.grace_period_policy".into(),
                Some(json!("no-grace-period")),
            ),
            (
                "election".into(),
                "presentation.grace_period_secs".into(),
                Some(json!(0)),
            ),
        ];
        Ok(())
    }

    /// Keeps the census in Council district. OVCS requires an eligible area for an
    /// open channel; release 10.1 opens the channel without one, so the event keeps
    /// its one area there.
    fn add_early_voting_area(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        if !is_ovcs()? {
            ctx.info(
                "Release 10.1 opens early voting without an eligible area: the event keeps one area.",
            );
            return Ok(());
        }
        let mut area = self.fixture_item("area")?.clone();
        let id = py::uuid4();
        area["id"] = json!(id);
        area["name"] = json!("Early district");
        area["external_id"] = json!("early-district");
        settings::write(
            &mut area,
            "presentation.allow_early_voting",
            Some(&json!("allow_early_voting")),
        )?;
        py::at_mut(&mut self.document, "areas")?
            .as_array_mut()
            .ok_or_else(|| py::key_error("areas"))?
            .push(area);
        let links = py::at_mut(&mut self.document, "area_contests")?
            .as_array_mut()
            .ok_or_else(|| py::key_error("area_contests"))?;
        let mut link = py::single(links.clone())?;
        link["id"] = json!(py::uuid4());
        link["area_id"] = json!(id);
        links.push(link);
        Ok(())
    }

    /// The fixture item an owner names.
    ///
    /// # Errors
    /// An unknown owner, or not exactly one match.
    pub fn fixture_item(&mut self, owner: &str) -> Result<&mut Json, Failure> {
        let (kind_name, name) = target(owner)?;
        let key = kind(kind_name).0;
        let items = py::at_mut(&mut self.document, key)?;
        if items.is_object() {
            return Ok(items);
        }
        let list = items.as_array_mut().ok_or_else(|| py::key_error(key))?;
        let index = match name {
            None => {
                if list.len() != 1 {
                    return Err(assertion(format!(
                        "The fixture has {} {key}; name one",
                        list.len()
                    )));
                }
                0
            }
            Some(name) => py::single(
                list.iter()
                    .enumerate()
                    .filter(|(_, item)| english_name(item) == Some(json!(name)))
                    .map(|(i, _)| i)
                    .collect(),
            )?,
        };
        Ok(&mut list[index])
    }

    /// Sets an authored setting and records it in the overlay.
    ///
    /// # Errors
    /// See [`BatteryElection::fixture_item`].
    pub fn set_fixture_setting(
        &mut self,
        owner: &str,
        path: &str,
        value: Json,
    ) -> Result<(), Failure> {
        settings::write(self.fixture_item(owner)?, path, Some(&value))?;
        self.overlay
            .push((owner.to_string(), path.to_string(), Some(value)));
        Ok(())
    }

    pub(crate) fn remove_fixture_setting(
        &mut self,
        owner: &str,
        path: &str,
    ) -> Result<(), Failure> {
        settings::write(self.fixture_item(owner)?, path, None)?;
        self.overlay
            .push((owner.to_string(), path.to_string(), None));
        Ok(())
    }

    /// The authored settings, one per line.
    pub fn overlay_text(&self) -> String {
        self.overlay
            .iter()
            .map(|(owner, path, value)| format!("{owner}: {path} = {}", show(value.as_ref())))
            .collect::<Vec<_>>()
            .join("\n")
    }

    // ----- Import -------------------------------------------------------------------------------

    /// The step-cli session, opened on first use.
    ///
    /// # Errors
    /// When the session cannot be made.
    pub fn cli(&mut self) -> Result<&StepCli, Failure> {
        if self.cli.is_none() {
            self.cli = Some(StepCli::new()?);
        }
        Ok(self.cli.as_ref().expect("just set"))
    }

    /// `step-cli step ARGS`, configured as the administrator: exit code and output.
    ///
    /// # Errors
    /// A failure when `check`, or step-cli not running.
    pub fn step(
        &mut self,
        ctx: &mut Ctx<'_>,
        args: &[&str],
        check: bool,
    ) -> Result<(i32, String), Failure> {
        let cli = self.cli()?;
        voting::configure_step_cli(ctx, cli)?;
        let mut all = vec!["step".to_string()];
        all.extend(args.iter().map(|arg| (*arg).to_string()));
        cli.run(ctx, &all, check)
    }

    pub(crate) fn import(&mut self, ctx: &mut Ctx<'_>) -> Result<(i32, String), Failure> {
        hasura()?;
        self.cli()?;
        ctx.info(format!(
            "Authored settings applied to the fixture:\n{}",
            self.overlay_text()
        ));
        let origin = client::env("VOTING_PORTAL_URL")?
            .trim_end_matches('/')
            .to_string();
        let clients = py::at_mut(
            py::at_mut(&mut self.document, "keycloak_event_realm")?,
            "clients",
        )?;
        let portal = py::single(
            clients
                .as_array_mut()
                .into_iter()
                .flatten()
                .filter(|client| client.get("clientId") == Some(&json!("voting-portal")))
                .collect(),
        )?;
        portal["rootUrl"] = json!(origin);
        portal["baseUrl"] = json!(origin);
        portal["redirectUris"] = json!([format!("{origin}/*")]);
        portal["webOrigins"] = json!([origin]);
        let path = self.cli()?.directory.join("event.json");
        std::fs::write(&path, py::dumps(&self.document))
            .map_err(|error| client::named("OSError", error))?;
        let path = path.to_string_lossy().into_owned();
        self.step(
            ctx,
            &["import-election", "--file-path", &path, "--is-local"],
            false,
        )
    }

    pub(crate) fn import_event(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        let (status, output) = self.import(ctx)?;
        if status != 0 || ERROR_LINE.is_match(&output) {
            return Err(assertion(format!(
                "The import was refused:\n{}",
                diagnostics::summary(&output)
            )));
        }
        let event = StepCli::last_id(&output)?;
        // As Python: the event is known before the portal is set up, so a portal
        // that cannot be set up still leaves the event for the teardown to archive.
        self.event = Some(event.clone());
        self.portal = Some(Portal::new(&event)?);
        self.elections = self.stored_rows("election", "id external_id")?;
        let contests = self.stored_rows("contest", "id")?;
        self.contest = if contests.len() == 1 {
            Some(py::str(py::at(&contests[0], "id")?))
        } else {
            None
        };
        let candidates = self.stored_rows("candidate", "id presentation")?;
        self.names = candidates
            .iter()
            .map(|row| {
                Ok((
                    py::str(py::at(row, "id")?),
                    english_name(row).unwrap_or(Json::Null),
                ))
            })
            .collect::<Result<_, Failure>>()?;
        let census = self.cli()?.directory.join("census.csv");
        let mut authorized: Vec<String> = self
            .elections
            .iter()
            .map(|row| {
                row.get("external_id")
                    .map(py::str)
                    .unwrap_or_else(|| "None".into())
            })
            .collect();
        authorized.sort();
        self.voters = fixtures::write_council_census(
            &census,
            &self.tag,
            self.electorate,
            &authorized.join("|"),
        )?;
        let presentation = self.document["election_event"]
            .get("presentation")
            .cloned()
            .unwrap_or(Json::Null);
        let census_path = census.to_string_lossy().into_owned();
        let mut args = vec![
            "import-voters",
            "--election-event-id",
            &event,
            "--file-path",
            &census_path,
            "--is-local",
        ];
        let digest;
        if presentation.get("file_integrity_policy") == Some(&json!("REQUIRED_SHA256")) {
            let bytes = std::fs::read(&census).map_err(|error| client::named("OSError", error))?;
            digest = hex::encode(sha2::Sha256::digest(bytes));
            args.extend(["--sha256", digest.as_str()]);
        }
        self.step(ctx, &args, true)?;
        ctx.info(format!(
            "Imported the event with {} contest(s), {} candidates and {} synthetic voters.",
            contests.len(),
            self.names.len(),
            self.electorate
        ));
        Ok(())
    }

    fn tasks(&self, filter: Json, limit: i64) -> Result<Vec<Json>, Failure> {
        Ok(hasura()?.rows(
            "query ($where: sequent_backend_tasks_execution_bool_exp!, $limit: Int!) {
              rows: sequent_backend_tasks_execution(
                where: $where, order_by: {created_at: desc}, limit: $limit
              ) { id created_at execution_status annotations logs }
            }",
            json!({"where": filter, "limit": limit}),
        )?)
    }

    /// Imports the event and records its refusal. An import release 10.1 failed at
    /// the b3 board step, whose cause it drops, is retried once, with a warning.
    pub(crate) fn import_refused(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        self.import_refused_once(ctx)?;
        let message = self
            .last_outcome
            .as_ref()
            .map(|outcome| outcome.message.as_str());
        if retries_b3_failure(message.unwrap_or_default(), is_ovcs()?) {
            ctx.warn(format!(
                "The import failed at the b3 board step ('{B3_UPSERT_FAILURE}'). Retrying once; \
                 if this repeats, the import may have accepted the authored value."
            ));
            self.import_refused_once(ctx)?;
        }
        Ok(())
    }

    fn import_refused_once(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        let tenant = client::tenant_id()?;
        let before = self.tasks(import_tasks(&tenant, ImportTasks::Any, None)?, 1)?;
        self.refused_import_task = None;
        let (status, output) = self.import(ctx)?;
        if status == 0 && !ERROR_LINE.is_match(&output) {
            return Err(assertion("The import was accepted"));
        }
        refused_by_the_product("The import", status, &output)?;
        let filter = import_tasks(&tenant, ImportTasks::Any, before.first())?;
        let began = self.tasks(filter, 5)?;
        let task = this_import(&began);
        if began.len() > 1 {
            ctx.warn(format!(
                "{} import tasks began during this import: another client imported at the same \
                 time, so no task's log is read as this refusal's.",
                began.len()
            ));
        }
        let failed: Vec<Json> = task.into_iter().collect();
        let message = refusal_message(&output, &failed);
        self.last_outcome = Some(Outcome::new("Import", false, "import-refused", &message));
        ctx.info(match failed.first() {
            Some(row) => format!(
                "The import was refused; its import task {} failed.",
                row.get("id").map(py::str).unwrap_or_default()
            ),
            None => "The import was refused; no failed import task is its own.".to_string(),
        });
        self.refused_import_task = failed.into_iter().next();
        Ok(())
    }

    pub(crate) fn import_refusal_reports(
        &self,
        ctx: &mut Ctx<'_>,
        reason: &str,
    ) -> Result<(), Failure> {
        let outcome = self
            .last_outcome
            .as_ref()
            .filter(|outcome| outcome.code == "import-refused")
            .ok_or_else(|| assertion("No import was refused in this case"))?;
        let message = &outcome.message;
        if !message.contains(reason) && !message.replace("\\\"", "\"").contains(reason) {
            return Err(assertion(format!(
                "The refusal does not report {}: {}",
                repr_str(reason),
                shorten(message, 500)
            )));
        }
        ctx.info(format!("Matched the import refusal: {reason}"));
        Ok(())
    }

    /// The cause of a refused import's failed task: serde's or the step's own reason.
    ///
    /// OVCS keeps the cause in the task log, so the refusal must report it, as
    /// `the import refusal should report` checks. Release 10.1 re-wraps the failed
    /// step with Display, which drops the cause: only the refusal itself is checked.
    fn failed_import_task_cause(&self, ctx: &mut Ctx<'_>, reason: &str) -> Result<(), Failure> {
        if is_ovcs()? {
            return self.import_refusal_reports(ctx, reason);
        }
        if self
            .last_outcome
            .as_ref()
            .is_none_or(|outcome| outcome.code != "import-refused")
        {
            return Err(assertion("No import was refused in this case"));
        }
        ctx.info(format!(
            "Release 10.1 drops the cause of a failed import step; not checking {}.",
            repr_str(reason)
        ));
        Ok(())
    }

    // ----- Read-back from the product -----------------------------------------------------------

    /// Rows of the event's `kind` table with `fields`.
    ///
    /// # Errors
    /// When Hasura refuses.
    pub fn stored_rows(&self, kind_name: &str, fields: &str) -> Result<Vec<Json>, Failure> {
        let table = kind(kind_name).1;
        let column = if kind_name == "event" {
            "id"
        } else {
            "election_event_id"
        };
        let query = format!("query ($event: uuid!) {{ rows: {table}(where: {{{column}: {{_eq: $event}}}}) {{ {fields} }} }}");
        Ok(hasura()?.rows(&query, json!({"event": self.event}))?)
    }

    /// The one stored item an owner names, with `column`.
    ///
    /// # Errors
    /// An unreadable column, or not exactly one item.
    pub fn stored_item(&self, owner: &str, column: &str) -> Result<Json, Failure> {
        let (kind_name, name) = target(owner)?;
        if !COLUMN.is_match(column) {
            return Err(value_error(format!(
                "Unreadable column {}",
                repr_str(column)
            )));
        }
        let extra = match kind_name {
            "candidate" | "election" | "contest" => Some("presentation"),
            "area" => Some("name"),
            _ => None,
        };
        let mut fields: Vec<&str> = vec![column, "id"];
        fields.extend(extra);
        fields.sort_unstable();
        fields.dedup();
        let mut rows = self.stored_rows(kind_name, &fields.join(" "))?;
        if let Some(name) = name {
            rows.retain(|row| english_name(row) == Some(json!(name)));
        }
        if rows.len() != 1 {
            return Err(assertion(format!(
                "Expected one stored {owner}, found {}",
                rows.len()
            )));
        }
        Ok(rows.remove(0))
    }

    /// The stored value at `path`, `None` when absent.
    ///
    /// # Errors
    /// See [`BatteryElection::stored_item`].
    pub fn stored(&self, owner: &str, path: &str) -> Result<Option<Json>, Failure> {
        let column = path
            .split('.')
            .next()
            .unwrap_or_default()
            .split('[')
            .next()
            .unwrap_or_default();
        settings::read(&self.stored_item(owner, column)?, path)
    }

    /// Checks one stored setting.
    ///
    /// # Errors
    /// When it differs.
    pub fn check_stored(
        &self,
        ctx: &mut Ctx<'_>,
        owner: &str,
        path: &str,
        value: &Json,
    ) -> Result<(), Failure> {
        let actual = self.stored(owner, path)?;
        equal(actual.as_ref(), value, &format!("Stored {owner} {path}"))?;
        ctx.info(format!(
            "The product stored {owner} {path} = {}.",
            show(actual.as_ref())
        ));
        Ok(())
    }

    /// Fails unless the stored setting is absent or null.
    ///
    /// # Errors
    /// When it holds a value.
    pub(crate) fn check_stored_absent(&self, owner: &str, path: &str) -> Result<(), Failure> {
        match self.stored(owner, path)? {
            None | Some(Json::Null) => Ok(()),
            actual => Err(assertion(format!(
                "Stored {owner} {path} is {}",
                show(actual.as_ref())
            ))),
        }
    }

    fn record_configuration(&self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        let fields = [
            ("event", "presentation voting_channels is_archived is_audit status annotations"),
            (
                "election",
                "presentation voting_channels num_allowed_revotes status is_consolidated_ballot_encoding spoil_ballot_option is_kiosk external_id",
            ),
            (
                "contest",
                "min_votes max_votes winning_candidates_num counting_algorithm voting_type is_encrypted is_acclaimed tally_configuration presentation",
            ),
            ("area", "name type parent_id presentation annotations"),
        ];
        for (kind_name, columns) in fields {
            for row in self.stored_rows(kind_name, columns)? {
                let text = py::Dumps {
                    indent: Some(2),
                    ..py::Dumps::SORTED
                }
                .write(&row);
                ctx.info(format!("Effective stored {kind_name}:\n{text}"));
            }
        }
        Ok(())
    }

    /// The event's published ballot styles.
    ///
    /// # Errors
    /// When Hasura refuses or a style is not JSON.
    pub fn published_styles(&self) -> Result<Vec<Json>, Error> {
        let admin = hasura()?;
        let publications = admin.rows(
            "query ($event: uuid!) {
              rows: sequent_backend_ballot_publication(where: {election_event_id: {_eq: $event},
                is_generated: {_eq: true}, published_at: {_is_null: false}, deleted_at: {_is_null: true}}) { id }
            }",
            json!({"event": self.event}),
        )?;
        let ids: Vec<Json> = publications
            .iter()
            .map(|row| row.get("id").cloned().unwrap_or(Json::Null))
            .collect();
        let rows = admin.rows(
            "query ($event: uuid!, $publications: [uuid!]!) {
              rows: sequent_backend_ballot_style(where: {election_event_id: {_eq: $event},
                ballot_publication_id: {_in: $publications}, deleted_at: {_is_null: true}}) {
                election_id area_id ballot_eml
              }
            }",
            json!({"event": self.event, "publications": ids}),
        )?;
        rows.iter()
            .map(|row| py::json_loads(&py::str(py::at(row, "ballot_eml")?)).map_err(Error::Fail))
            .collect()
    }

    /// The election's only published ballot style.
    ///
    /// # Errors
    /// When there is not exactly one.
    pub fn published_style(&self) -> Result<Json, Failure> {
        let styles = self.of_election(self.published_styles()?)?;
        if styles.len() != 1 {
            return Err(assertion(format!(
                "Expected one published ballot style, found {}",
                styles.len()
            )));
        }
        Ok(styles.into_iter().next().expect("one style"))
    }

    pub(crate) fn check_published(
        &self,
        ctx: &mut Ctx<'_>,
        path: &str,
        value: &Json,
    ) -> Result<(), Failure> {
        let actual = settings::read(&self.published_style()?, path)?;
        equal(
            actual.as_ref(),
            value,
            &format!("Published ballot style {path}"),
        )?;
        ctx.info(format!(
            "The published ballot style carries {path} = {}.",
            show(actual.as_ref())
        ));
        Ok(())
    }

    // ----- Election lifecycle -------------------------------------------------------------------

    /// Waits for a task row to reach `SUCCESS`, failing on `FAILED` or `CANCELLED`.
    ///
    /// # Errors
    /// A failed task or the timeout.
    pub fn completed(
        &self,
        ctx: &mut Ctx<'_>,
        table: &str,
        identifier: &str,
        description: &str,
        timeout: u64,
    ) -> Result<(), Failure> {
        let query = format!("query ($id: uuid!) {{ rows: {table}(where: {{id: {{_eq: $id}}}}) {{ execution_status }} }}");
        let admin = hasura()?;
        let mut last = Json::Null;
        let result = wait_until(
            ctx,
            description,
            |ctx| {
                let row = py::single(admin.rows(&query, json!({"id": identifier}))?)?;
                let status = row.get("execution_status").cloned().unwrap_or(Json::Null);
                if status != last {
                    last = status.clone();
                    ctx.info(format!("{description} reached {}.", py::str(&last)));
                }
                if last == json!("FAILED") || last == json!("CANCELLED") {
                    return Err(Error::Fail(assertion(format!(
                        "{description} ended in {}",
                        py::str(&last)
                    ))));
                }
                Ok((last == json!("SUCCESS")).then_some(()))
            },
            timeout,
            3.0,
        );
        match result {
            Err(failure) if timeout_text(&failure).is_some() => Err(assertion(format!(
                "{}. Last observed status was {}.",
                timeout_text(&failure).unwrap_or_default(),
                py::repr(&last)
            ))),
            other => other,
        }
    }

    pub(crate) fn key_ceremony(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        let event = self.event()?;
        let (_, output) = self.step(
            ctx,
            &[
                "start-key-ceremony",
                "--election-event-id",
                &event,
                "--threshold",
                "2",
                "--automatic",
            ],
            true,
        )?;
        let ceremony = StepCli::last_id(&output)?;
        self.completed(
            ctx,
            "sequent_backend_keys_ceremony",
            &ceremony,
            "Automatic key ceremony",
            600,
        )
    }

    pub(crate) fn publish(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        let event = self.event()?;
        self.step(ctx, &["publish", "--election-event-id", &event], true)?;
        wait_until(
            ctx,
            "the published ballot style",
            |_| Ok(Some(self.published_styles()?).filter(|styles| !styles.is_empty())),
            300,
            2.0,
        )?;
        Ok(())
    }

    /// The election's stored `status` object.
    ///
    /// # Errors
    /// When there is not exactly one election.
    pub fn election_statuses(&self) -> Result<Json, Failure> {
        let row = py::single(self.stored_rows("election", "status")?)?;
        Ok(row
            .get("status")
            .filter(|status| !is_falsy(status))
            .cloned()
            .unwrap_or_else(|| json!({})))
    }

    /// `self.election_statuses().get(key)`: `None` (JSON null) when the key is missing.
    pub(crate) fn status_of(&self, key: &str) -> Result<Json, Failure> {
        Ok(self
            .election_statuses()?
            .get(key)
            .cloned()
            .unwrap_or(Json::Null))
    }

    pub(crate) fn set_event_voting(
        &mut self,
        ctx: &mut Ctx<'_>,
        status: &str,
    ) -> Result<(), Failure> {
        let status = status.to_uppercase();
        if !STATUSES.contains(&status.as_str()) {
            return Err(value_error(format!("Unknown voting status {status}")));
        }
        let event = self.event()?;
        self.step(
            ctx,
            &[
                "update-event-voting-status",
                "--election-event-id",
                &event,
                "--voting-status",
                &status,
                "--voting-channel",
                "ONLINE",
            ],
            true,
        )?;
        equal(
            Some(&self.status_of("voting_status")?),
            &json!(status),
            "Election online status",
        )
    }

    pub(crate) fn election_voting(
        &mut self,
        ctx: &mut Ctx<'_>,
        status: &str,
        channel: &str,
    ) -> Result<Outcome, Failure> {
        let status = status.to_uppercase();
        if !STATUSES.contains(&status.as_str()) {
            return Err(value_error(format!("Unknown voting status {status}")));
        }
        let (event, election) = (self.event()?, self.election()?);
        let (code, output) = self.step(
            ctx,
            &[
                "update-election-voting-status",
                "--election-event-id",
                &event,
                "--election-id",
                &election,
                "--voting-status",
                &status,
                "--voting-channel",
                channel,
            ],
            false,
        )?;
        let refused = code != 0 || ERROR_LINE.is_match(&output);
        let message = py::splitlines(&output)
            .into_iter()
            .filter(|line| line.contains("rror"))
            .collect::<Vec<_>>()
            .join("\n");
        let channel_name = if channel == "ONLINE" {
            "online"
        } else {
            "early"
        };
        if refused {
            refused_by_the_product(
                &format!("Setting {channel_name} voting of the election to {status}"),
                code,
                &output,
            )?;
        }
        let outcome = Outcome::new(
            format!("Setting {channel_name} voting of the election to {status}"),
            !refused,
            if refused { STATUS_CHANGE_REFUSED } else { "" },
            &message,
        );
        ctx.info(outcome.describe());
        self.last_outcome = Some(outcome.clone());
        Ok(outcome)
    }

    /// `{channel: voters}` counted from the channel each voter's latest accepted
    /// ballot carries, keyed as Python's `json.dumps` writes a dict key (a ballot
    /// without a channel counts under `null`). See [`Self::channel_counts`].
    ///
    /// # Errors
    /// When the ballots cannot be read.
    pub fn voters_by_channel(&self, election: &str) -> Result<Json, Failure> {
        let mut counts = Map::new();
        for (channel, count) in self.channel_counts(election)? {
            counts.insert(json_key(&channel), count);
        }
        Ok(Json::Object(counts))
    }

    /// `(channel, voters)` in Python's dict order. OVCS: the administrator's election
    /// statistics. Release 10.1 has none by channel; it stores the channel in each cast
    /// vote's annotations, read from the administrator's `sequent_backend_cast_vote`
    /// rows (the latest valid row of each voter). Channels without voters are absent.
    ///
    /// # Errors
    /// When the ballots cannot be read.
    pub fn channel_counts(&self, election: &str) -> Result<Vec<(Json, Json)>, Failure> {
        if !is_ovcs()? {
            let mut latest: Vec<(Json, Json)> = Vec::new();
            for row in self.admin_cast_votes(Some(election))? {
                if py::at(&row, "status")? != "valid" {
                    continue;
                }
                let key = py::at(&row, "voter_id_string")?.clone();
                match latest.iter_mut().find(|(known, _)| py::eq(known, &key)) {
                    None => latest.push((key, row)),
                    Some((_, kept)) => {
                        if py::str(py::at(&row, "created_at")?)
                            >= py::str(py::at(kept, "created_at")?)
                        {
                            *kept = row;
                        }
                    }
                }
            }
            let mut counts: Vec<(Json, Json)> = Vec::new();
            for (_, row) in latest {
                let channel = annotated_channel(&row)?;
                match counts.iter_mut().find(|(known, _)| py::eq(known, &channel)) {
                    Some((_, count)) => *count = json!(count.as_i64().unwrap_or(0) + 1),
                    None => counts.push((channel, json!(1))),
                }
            }
            return Ok(counts);
        }
        let today = chrono::Local::now().date_naive();
        let token = voting::admin_token()?;
        let stats = Hasura::with_token(&token, Some("admin-dashboard-view")).query(
            ELECTION_STATS,
            json!({"object": {
                "election_event_id": self.event,
                "election_id": election,
                "start_date": (today - chrono::Days::new(1)).to_string(),
                "end_date": (today + chrono::Days::new(1)).to_string(),
                "user_timezone": "UTC",
            }}),
        )?;
        let mut counts: Vec<(Json, Json)> = Vec::new();
        for row in py::at(py::at(&stats, "getElectionStats")?, "voters_by_channel")?
            .as_array()
            .into_iter()
            .flatten()
        {
            let count = py::at(row, "count")?;
            if !is_falsy(count) {
                let channel = py::at(row, "channel")?.clone();
                match counts.iter_mut().find(|(known, _)| py::eq(known, &channel)) {
                    Some((_, kept)) => *kept = count.clone(),
                    None => counts.push((channel, count.clone())),
                }
            }
        }
        Ok(counts)
    }

    fn check_stored_channels(&mut self, ctx: &mut Ctx<'_>, channel: &str) -> Result<(), Failure> {
        if !is_ovcs()? {
            // Release 10.1: every cast vote row of the election carries `channel`.
            let election = self.election()?;
            let channels = self
                .admin_cast_votes(Some(&election))?
                .iter()
                .map(annotated_channel)
                .collect::<Result<Vec<_>, _>>()?;
            if channels.is_empty() {
                return Err(assertion("The election has no stored ballot"));
            }
            let mut distinct: Vec<Json> = Vec::new();
            for item in &channels {
                if !distinct.iter().any(|known| py::eq(known, item)) {
                    distinct.push(item.clone());
                }
            }
            distinct.sort_by_key(py::str);
            equal(
                Some(&Json::Array(distinct)),
                &json!([channel]),
                "Voting channel of the stored ballots",
            )?;
            ctx.info(format!(
                "{} stored ballot(s), each recorded on the {channel} channel.",
                channels.len()
            ));
            return Ok(());
        }
        let election = self.election()?;
        let mut voters: Vec<Json> = self
            .ballot_box_ballots(ctx, &election)?
            .iter()
            .map(|row| row.get("voter").cloned().unwrap_or(Json::Null))
            .collect();
        voters.sort_by_key(py::str);
        voters.dedup();
        if voters.is_empty() {
            return Err(assertion("The election has no stored ballot"));
        }
        equal(
            Some(&self.voters_by_channel(&election)?),
            &json!({channel: voters.len()}),
            "Voters per voting channel of the stored ballots",
        )?;
        ctx.info(format!(
            "{} voter(s) with stored ballots, each on the {channel} channel.",
            voters.len()
        ));
        Ok(())
    }

    /// The last outcome, which must be a refused status change.
    fn status_refusal(&self) -> Result<&Outcome, Failure> {
        match &self.last_outcome {
            Some(outcome) if !outcome.accepted && outcome.code == STATUS_CHANGE_REFUSED => {
                Ok(outcome)
            }
            Some(outcome) => Err(assertion(format!(
                "Expected a refused status change; {}",
                outcome.describe()
            ))),
            None => Err(assertion("No status change")),
        }
    }

    fn outcome_is(&self, accepted: bool, nothing: &str) -> Result<(), Failure> {
        match &self.last_outcome {
            Some(outcome) if outcome.accepted == accepted => Ok(()),
            Some(outcome) => Err(assertion(outcome.describe())),
            None => Err(assertion(nothing)),
        }
    }

    // ----- Voters -------------------------------------------------------------------------------

    /// A voter's census username.
    ///
    /// # Errors
    /// A number outside the census.
    pub fn voter(&self, number: i64) -> Result<String, Failure> {
        if number < 1 || number as usize > self.voters.len() {
            return Err(value_error(format!(
                "There are {} synthetic voters",
                self.voters.len()
            )));
        }
        Ok(self.voters[number as usize - 1].clone())
    }

    /// Signs a voter in to the voting portal.
    ///
    /// # Errors
    /// When the login fails.
    pub fn sign_in(&mut self, ctx: &mut Ctx<'_>, number: i64) -> Result<(), Failure> {
        let username = self.voter(number)?;
        let portal = self
            .portal
            .as_ref()
            .ok_or_else(|| Failure::fail("No election event has been imported in this case"))?;
        let token = portal.login(ctx, &username)?;
        self.tokens.insert(number, token);
        ctx.info(format!(
            "Voter {number} signed in to the voting portal realm."
        ));
        Ok(())
    }

    /// A voter's ballot files and their cast votes, signing them in first if needed.
    ///
    /// # Errors
    /// When the status cannot be read.
    pub fn voter_files(
        &mut self,
        ctx: &mut Ctx<'_>,
        number: i64,
    ) -> Result<(Vec<Json>, Vec<Json>), Failure> {
        if !self.tokens.contains_key(&number) {
            self.sign_in(ctx, number)?;
        }
        let portal = self
            .portal
            .as_ref()
            .ok_or_else(|| Failure::fail("No election event has been imported in this case"))?;
        let token = self
            .tokens
            .get(&number)
            .ok_or_else(|| Failure::fail(format!("KeyError: {number}")))?;
        let status = portal.status(token)?;
        let files = py::at(py::at(&status, "get_ballot_files_urls")?, "files")?
            .as_array()
            .cloned()
            .unwrap_or_default();
        let votes = py::at(&status, "cast_votes")?
            .as_array()
            .cloned()
            .unwrap_or_default();
        Ok((files, votes))
    }

    pub(crate) fn cast(
        &mut self,
        ctx: &mut Ctx<'_>,
        number: i64,
        choices: &str,
    ) -> Result<Outcome, Failure> {
        let (files, _) = self.voter_files(ctx, number)?;
        let mine = self.of_election(files)?;
        if mine.len() != 1 {
            return Err(assertion(format!(
                "Voter {number} sees {} published ballots",
                mine.len()
            )));
        }
        let (style, _) = Portal::ballot_style(&mine[0])?;
        let contests = py::at(&style, "contests")?
            .as_array()
            .cloned()
            .unwrap_or_default();
        if contests.len() != 1 {
            return Err(value_error(py::unpack_message(1, contests.len())));
        }
        let names: Vec<String> = choices
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect();
        let contest = py::str(py::at(&contests[0], "id")?);
        let cli = self.cli()?;
        let ballot = Portal::encrypt(ctx, cli, &style, &[(contest, names)])?;
        self.submit_ballot(ctx, number, &ballot)
    }

    /// Sends an encrypted ballot as the voter and records the outcome.
    ///
    /// # Errors
    /// When the receipt does not match the ballot.
    pub fn submit_ballot(
        &mut self,
        ctx: &mut Ctx<'_>,
        number: i64,
        ballot: &Json,
    ) -> Result<Outcome, Failure> {
        let token = self
            .tokens
            .get(&number)
            .cloned()
            .ok_or_else(|| Failure::fail(format!("KeyError: {number}")))?;
        let (receipt, errors) = Portal::cast(&token, ballot)?;
        let action = format!("Voter {number}'s ballot");
        let outcome = match receipt {
            Some(receipt) if errors.as_ref().is_none_or(is_falsy) && !is_falsy(&receipt) => {
                let ballot_id = py::at(&receipt, "ballot_id")?.clone();
                equal(
                    Some(&ballot_id),
                    py::at(ballot, "ballotId")?,
                    "Receipt ballot ID",
                )?;
                self.receipts
                    .entry(number)
                    .or_default()
                    .push(py::str(&ballot_id));
                Outcome::new(action, true, "", "")
            }
            _ => {
                let error = errors
                    .as_ref()
                    .and_then(|errors| errors.get(0))
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let code = error
                    .get("extensions")
                    .filter(|e| !is_falsy(e))
                    .and_then(|e| e.get("code"))
                    .map(py::str)
                    .unwrap_or_default();
                let message = error.get("message").map(py::str).unwrap_or_default();
                Outcome::new(action, false, &code, &message)
            }
        };
        ctx.info(outcome.describe());
        self.last_outcome = Some(outcome.clone());
        Ok(outcome)
    }

    pub(crate) fn check_outcome(&self, outcome: &str, what: &str) -> Result<(), Failure> {
        let actual = self
            .last_outcome
            .as_ref()
            .ok_or_else(|| assertion(format!("No {what} was attempted")))?;
        if outcome == "accepted" {
            return if actual.accepted {
                Ok(())
            } else {
                Err(assertion(actual.describe()))
            };
        }
        let Some((_, code, mentions, avoids)) = REFUSALS.iter().find(|(name, ..)| *name == outcome)
        else {
            return Err(value_error(format!(
                "Unknown outcome {}; use accepted or {}",
                repr_str(outcome),
                REFUSALS
                    .iter()
                    .map(|(name, ..)| *name)
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        };
        if actual.accepted
            || (!code.is_empty() && actual.code != *code)
            || (!mentions.is_empty() && !actual.message.contains(mentions))
            || (!avoids.is_empty() && actual.message.contains(avoids))
        {
            return Err(assertion(format!(
                "Expected {what} {outcome}; {}",
                actual.describe()
            )));
        }
        Ok(())
    }

    /// Every accepted ballot of the event's box, as each synthetic voter sees their own.
    ///
    /// Release 10.1 keeps `sequent_backend_cast_vote`: the rows are the administrator's
    /// accepted cast votes of the event, each matched to its census voter by the voter's
    /// account ID (the `sub` of the voter's token), with `ballot_id_source` "box".
    ///
    /// # Errors
    /// When a voter cannot sign in or read their ballots.
    pub fn stored_ballots(&mut self, ctx: &mut Ctx<'_>) -> Result<Vec<Json>, Failure> {
        if !is_ovcs()? {
            return self.release_stored_ballots(ctx);
        }
        let mut rows = Vec::new();
        for number in 1..=self.voters.len() as i64 {
            if !self.tokens.contains_key(&number) {
                self.sign_in(ctx, number)?;
            }
            let token = self
                .tokens
                .get(&number)
                .ok_or_else(|| Failure::fail(format!("KeyError: {number}")))?;
            let data = Hasura::with_token(token, None)
                .query(VOTER_BALLOTS, json!({"event": self.event}))?;
            let votes = py::at(&data, "get_voter_cast_votes")?
                .as_array()
                .cloned()
                .unwrap_or_default();
            rows.extend(stored_rows(
                number,
                &votes,
                self.receipts.get(&number).map_or(&[][..], Vec::as_slice),
            )?);
        }
        Ok(rows)
    }

    /// Release 10.1 only: the administrator's `sequent_backend_cast_vote` rows of the
    /// event (or of one election), every status. OVCS dropped the table.
    ///
    /// # Errors
    /// On OVCS, or when Hasura refuses.
    pub fn admin_cast_votes(&self, election: Option<&str>) -> Result<Vec<Json>, Failure> {
        if is_ovcs()? {
            return Err(assertion(
                "OVCS has no sequent_backend_cast_vote; read stored_ballots() instead",
            ));
        }
        let mut filter = "{election_event_id: {_eq: $event}}";
        let mut variables = json!({"event": self.event});
        let mut declared = "$event: uuid!".to_string();
        if let Some(election) = election {
            filter = "{election_event_id: {_eq: $event}, election_id: {_eq: $election}}";
            variables["election"] = json!(election);
            declared.push_str(", $election: uuid!");
        }
        Ok(hasura()?.rows(
            &format!(
                "query ({declared}) {{
              rows: sequent_backend_cast_vote(where: {filter}, order_by: {{created_at: asc}}) {{
                ballot_id status election_id area_id voter_id_string annotations created_at
              }}
            }}"
            ),
            variables,
        )?)
    }

    /// The account ID (token `sub`) of census voter `number`, who signs in when needed.
    fn voter_account(&mut self, ctx: &mut Ctx<'_>, number: i64) -> Result<Json, Failure> {
        if !self.tokens.contains_key(&number) {
            self.sign_in(ctx, number)?;
        }
        let token = self
            .tokens
            .get(&number)
            .ok_or_else(|| Failure::fail(format!("KeyError: {number}")))?;
        Ok(py::at(&client::jwt_claims(token), "sub")?.clone())
    }

    fn release_stored_ballots(&mut self, ctx: &mut Ctx<'_>) -> Result<Vec<Json>, Failure> {
        let mut accounts: Vec<(Json, i64)> = Vec::new();
        for number in 1..=self.voters.len() as i64 {
            let account = self.voter_account(ctx, number)?;
            match accounts
                .iter_mut()
                .find(|(known, _)| py::eq(known, &account))
            {
                Some((_, kept)) => *kept = number,
                None => accounts.push((account, number)),
            }
        }
        let mut rows = Vec::new();
        for row in self.admin_cast_votes(None)? {
            if py::at(&row, "status")? != "valid" {
                continue;
            }
            let account = py::at(&row, "voter_id_string")?;
            let Some((_, voter)) = accounts.iter().find(|(known, _)| py::eq(known, account)) else {
                continue;
            };
            rows.push(json!({
                "ballot_id": py::at(&row, "ballot_id")?,
                "ballot_id_source": "box",
                "status": py::at(&row, "status")?,
                "election_id": py::at(&row, "election_id")?,
                "area_id": row.get("area_id").cloned().unwrap_or(Json::Null),
                "voter": voter,
            }));
        }
        Ok(rows)
    }

    /// `stored_ballots` of one election.
    ///
    /// # Errors
    /// See [`BatteryElection::stored_ballots`].
    pub fn ballot_box_ballots(
        &mut self,
        ctx: &mut Ctx<'_>,
        election: &str,
    ) -> Result<Vec<Json>, Failure> {
        let election = json!(election);
        Ok(self
            .stored_ballots(ctx)?
            .into_iter()
            .filter(|row| row.get("election_id") == Some(&election))
            .collect())
    }

    // ----- Tally --------------------------------------------------------------------------------

    /// OVCS only; release 10.1 has no ballot box seals.
    fn seal_policy(&self) -> Result<String, Failure> {
        let row = py::single(self.stored_rows("event", "presentation")?)?;
        Ok(row
            .get("presentation")
            .and_then(|p| p.get("ballot_box_seal_policy"))
            .filter(|policy| !is_falsy(policy))
            .map_or_else(|| "seal-at-close".to_string(), py::str))
    }

    /// Waits for every votable box to be sealed on the board. Release 10.1 has no
    /// ballot box seals: the tally starts at once.
    ///
    /// Each box's state is its latest seal row. An event without a published ballot
    /// style fails at once: every step that publishes waits until a style is readable,
    /// and OVCS opens voting only with a published ballot, so such an event lost its
    /// publication, and waiting would only pass without checking any seal.
    ///
    /// # Errors
    /// No published style, a failed seal or the timeout.
    pub fn wait_for_ballot_box_seals(
        &self,
        ctx: &mut Ctx<'_>,
        timeout: u64,
    ) -> Result<(), Failure> {
        if !is_ovcs()? || self.seal_policy()? == DO_NOT_SEAL {
            return Ok(());
        }
        let styles = self.published_styles()?;
        if styles.is_empty() {
            return Err(assertion(
                "No ballot style is published, so no ballot box can be sealed for the tally",
            ));
        }
        let mut boxes: Vec<(Json, Json)> = Vec::new();
        for style in styles {
            let votable = style
                .get("contests")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .any(|contest| contest.get("is_acclaimed") != Some(&Json::Bool(true)));
            let key = (
                style.get("election_id").cloned().unwrap_or(Json::Null),
                style.get("area_id").cloned().unwrap_or(Json::Null),
            );
            if votable && !boxes.contains(&key) {
                boxes.push(key);
            }
        }
        let admin = hasura()?;
        let mut last: Option<Vec<String>> = None;
        let result = wait_until(
            ctx,
            "the ballot box seals on the board",
            |ctx| {
                let rows = admin.rows(
                    "query ($event: uuid!) {
                      rows: sequent_backend_ballot_box_seal(where: {election_event_id: {_eq: $event}},
                        order_by: {created_at: asc}) {
                        election_id area_id status failure_reason
                      }
                    }",
                    json!({"event": self.event}),
                )?;
                let latest = latest_seals(&rows);
                if let Some(failed) = latest
                    .iter()
                    .find(|row| row.get("status") == Some(&json!("failed")))
                {
                    let reason = failed
                        .get("failure_reason")
                        .filter(|r| !is_falsy(r))
                        .map_or_else(|| "no reason given".to_string(), py::str);
                    return Err(Error::Fail(assertion(format!(
                        "A ballot box seal failed: {reason}"
                    ))));
                }
                let mut states: Vec<String> = boxes
                    .iter()
                    .map(|(election, area)| {
                        latest
                            .iter()
                            .find(|row| {
                                row.get("election_id") == Some(election)
                                    && row.get("area_id") == Some(area)
                            })
                            .and_then(|row| row.get("status"))
                            .filter(|status| !is_falsy(status))
                            .map_or_else(|| "absent".to_string(), py::str)
                    })
                    .collect();
                states.sort();
                if last.as_ref() != Some(&states) {
                    let shown = if states.is_empty() {
                        "no votable box".to_string()
                    } else {
                        states.join(", ")
                    };
                    ctx.info(format!("Ballot box seals: {shown}."));
                    last = Some(states.clone());
                }
                Ok(states
                    .iter()
                    .all(|state| state == "published")
                    .then_some(()))
            },
            timeout,
            3.0,
        );
        match result {
            Err(failure) if timeout_text(&failure).is_some() => Err(assertion(format!(
                "{}. Last observed seals were {}.",
                timeout_text(&failure).unwrap_or_default(),
                last.map_or_else(|| "None".to_string(), |states| py::repr(&json!(states)))
            ))),
            other => other,
        }
    }

    pub(crate) fn tally(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        self.wait_for_ballot_box_seals(ctx, 600)?;
        let event = self.event()?;
        let (_, output) = self.step(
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
        self.completed(
            ctx,
            "sequent_backend_tally_session",
            &session,
            "Electoral results tally",
            900,
        )?;
        let admin = hasura()?;
        let execution = py::single(admin.rows(
            "query ($session: uuid!) {
              rows: sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $session},
                results_event_id: {_is_null: false}}, order_by: {current_message_id: desc}, limit: 1) { results_event_id }
            }",
            json!({"session": session}),
        )?)?;
        self.results = Some(admin.query(
            "query ($result: uuid!, $contest: uuid!) {
              contests: sequent_backend_results_contest(where: {results_event_id: {_eq: $result}, contest_id: {_eq: $contest}}) {
                eligible: elegible_census total_votes total_valid_votes total_blank_votes total_invalid_votes
              }
              candidates: sequent_backend_results_contest_candidate(where: {results_event_id: {_eq: $result}, contest_id: {_eq: $contest}}) {
                candidate_id cast_votes winning_position
              }
            }",
            json!({"result": py::at(&execution, "results_event_id")?, "contest": self.contest}),
        )?);
        Ok(())
    }

    fn results(&self) -> Result<&Json, Failure> {
        self.results
            .as_ref()
            .ok_or_else(|| Failure::fail("TypeError: 'NoneType' object is not subscriptable"))
    }

    fn name_of(&self, candidate: &Json) -> Result<Json, Failure> {
        let id = py::str(candidate);
        self.names
            .get(&id)
            .cloned()
            .ok_or_else(|| py::key_error(&id))
    }

    pub(crate) fn archive_and_cleanup(&mut self, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
        let result = (|| -> Result<(), Failure> {
            if let Some(event) = &self.event {
                hasura()?.query(
                    "mutation ($event: uuid!) {
                      update_sequent_backend_election_event(
                        where: {id: {_eq: $event}}, _set: {is_archived: true}
                      ) { affected_rows }
                    }",
                    json!({"event": event}),
                )?;
                ctx.info("Archived the case's election event.");
            }
            Ok(())
        })();
        self.cleanup();
        result
    }

    /// Takes over another instance's imported event, as the shared configured
    /// events do: the case reads it like one it imported itself.
    ///
    /// # Errors
    /// When the portal cannot be set up.
    pub(crate) fn adopt(&mut self, shared: &BatteryElection) -> Result<(), Failure> {
        self.event.clone_from(&shared.event);
        self.elections.clone_from(&shared.elections);
        self.contest.clone_from(&shared.contest);
        self.names.clone_from(&shared.names);
        self.document.clone_from(&shared.document);
        self.tag.clone_from(&shared.tag);
        self.electorate = shared.electorate;
        self.voters.clone_from(&shared.voters);
        self.overlay.clone_from(&shared.overlay);
        self.cli()?;
        self.portal = Some(Portal::new(&self.event()?)?);
        Ok(())
    }

    /// Removes the CLI session and forgets the voter tokens.
    pub fn cleanup(&mut self) {
        if let Some(cli) = self.cli.take() {
            cli.close();
        }
        self.tokens.clear();
    }
}

/// Why a request step-cli failed is not the product's refusal: a transport,
/// authentication or server failure, a crash or a kill. `None` for a refusal.
pub(crate) fn not_a_refusal(code: i32, output: &str) -> Option<String> {
    if let Some(found) = NOT_A_REFUSAL.find(output) {
        return Some(format!(
            "the request failed before the product answered it ({})",
            found.as_str()
        ));
    }
    let lower = output.to_lowercase();
    if let Some(failure) = SERVICE_FAILURES
        .iter()
        .find(|failure| lower.contains(&failure.to_lowercase()))
        .or(plain_text_service_failure(output).as_ref())
    {
        return Some(format!(
            "a service failed before the product decided the request ({failure})"
        ));
    }
    (code < 0 || code == PANIC_EXIT)
        .then(|| format!("step-cli did not finish cleanly (exit {code})"))
}

/// Fails `action` when its failure is no product refusal ([`not_a_refusal`]).
///
/// # Errors
/// That failure, naming the action.
pub(crate) fn refused_by_the_product(action: &str, code: i32, output: &str) -> Result<(), Failure> {
    match not_a_refusal(code, output) {
        Some(reason) => Err(assertion(format!(
            "{action} got no answer from the product: {reason}"
        ))),
        None => Ok(()),
    }
}

/// A tally session's `execution_status` once it failed for good (OVCS; release
/// 10.1 has no such status). A failed session is never resumed.
pub(crate) const TALLY_FAILED: &str = "FAILED";

/// Why a failed tally session failed, from an execution's `status`: the
/// recorded failure's reason and detail, else the last log line.
pub(crate) fn tally_failure(status: Option<&Json>) -> String {
    let status = status.filter(|status| !is_falsy(status));
    if let Some(failure) = status
        .and_then(|status| status.get("failure"))
        .filter(|failure| !is_falsy(failure))
    {
        return format!(
            "{}: {}",
            failure.get("reason").map(py::str).unwrap_or_default(),
            failure.get("detail").map(py::str).unwrap_or_default()
        );
    }
    status
        .and_then(|status| status.get("logs"))
        .and_then(Json::as_array)
        .and_then(|logs| logs.last())
        .and_then(|log| log.get("log_text"))
        .map_or_else(|| "no failure recorded".to_string(), py::str)
}

/// The latest seal row of each box (election and area), from rows oldest first.
fn latest_seals(rows: &[Json]) -> Vec<&Json> {
    let mut latest: Vec<&Json> = Vec::new();
    for row in rows {
        let same_box = |kept: &&Json| {
            kept.get("election_id") == row.get("election_id")
                && kept.get("area_id") == row.get("area_id")
        };
        match latest.iter().position(same_box) {
            Some(index) => latest[index] = row,
            None => latest.push(row),
        }
    }
    latest
}

/// The task type harvest records for an election event import, on both lines
/// (harvest routes/insert_election_event.rs).
pub(crate) const IMPORT_TASK_TYPE: &str = "IMPORT_ELECTION_EVENT";
/// A task's `execution_status` once it failed.
pub(crate) const TASK_FAILED: &str = "FAILED";

/// Which of the tenant's event import tasks to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ImportTasks {
    Any,
    Failed,
}

/// The `where` of the tenant's event import tasks, created after `after`'s when given.
fn import_tasks(tenant: &str, tasks: ImportTasks, after: Option<&Json>) -> Result<Json, Failure> {
    let mut filter = json!({
        "tenant_id": {"_eq": tenant},
        "type": {"_eq": IMPORT_TASK_TYPE},
    });
    if tasks == ImportTasks::Failed {
        filter["execution_status"] = json!({"_eq": TASK_FAILED});
    }
    if let Some(row) = after {
        filter["created_at"] = json!({"_gt": py::at(row, "created_at")?});
    }
    Ok(filter)
}

/// The import task of the one import made since the snapshot `began` was
/// read after (newest first), when it failed. step-cli prints no task ID for
/// a refused import and the task records no event before the import makes
/// one, so the task is this import's only when it is the only import task
/// that began meanwhile; with another, no task is taken as this import's.
fn this_import(began: &[Json]) -> Option<Json> {
    match began {
        [only] if only.get("execution_status") == Some(&json!(TASK_FAILED)) => Some(only.clone()),
        _ => None,
    }
}

/// The failure release 10.1 sometimes reports for the b3 board step of an import.
const B3_UPSERT_FAILURE: &str = "Error upserting b3 board";

/// Whether a refused import failed at release 10.1's intermittent b3 board step
/// and is worth one more import.
fn retries_b3_failure(message: &str, ovcs: bool) -> bool {
    !ovcs && message.contains(B3_UPSERT_FAILURE)
}

/// A refused import's reasons: step-cli's error lines, then the "Error" entries
/// of the failed import tasks' logs, every one redacted.
fn refusal_message(output: &str, failed: &[Json]) -> String {
    let lines = diagnostics::error_head(&diagnostics::redact(output));
    let mut reasons = Vec::new();
    for row in failed {
        for entry in row
            .get("logs")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            let text = match entry {
                Json::String(text) => text.clone(),
                other => py::str(other),
            };
            if text.contains("Error") {
                let message = match entry {
                    Json::Object(map) => map.get("log_text").map(py::str).unwrap_or_default(),
                    other => py::str(other),
                };
                reasons.push(diagnostics::redact(&message));
            }
        }
    }
    lines
        .into_iter()
        .chain(reasons)
        .collect::<Vec<_>>()
        .join("\n")
}

/// `textwrap.shorten(text, width)`: whitespace collapsed, then one line of
/// `TextWrapper(width, max_lines=1, placeholder=" [...]")`, which breaks words
/// after hyphens as `break_on_hyphens` does.
pub fn shorten(text: &str, width: usize) -> String {
    const PLACEHOLDER: &str = " [...]";
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let length = |chunk: &str| chunk.chars().count();
    // TextWrapper._wrap_chunks for the first (and only) line.
    let mut chunks: Vec<String> = wrap_chunks(&joined);
    chunks.reverse();
    let mut line: Vec<String> = Vec::new();
    let mut used = 0;
    while let Some(chunk) = chunks.last() {
        if used + length(chunk) > width {
            break;
        }
        used += length(chunk);
        line.extend(chunks.pop());
    }
    if let Some(chunk) = chunks.last_mut() {
        if length(chunk) > width {
            // _handle_long_word, break_long_words and break_on_hyphens both on.
            let room = if width < 1 { 1 } else { width - used };
            let characters: Vec<char> = chunk.chars().collect();
            let mut end = room;
            if characters.len() > room {
                if let Some(hyphen) = characters[..room].iter().rposition(|c| *c == '-') {
                    if hyphen > 0 && characters[..hyphen].iter().any(|c| *c != '-') {
                        end = hyphen + 1;
                    }
                }
            }
            let end = end.min(characters.len());
            line.push(characters[..end].iter().collect());
            *chunk = characters[end..].iter().collect();
            used = line.iter().map(|chunk| length(chunk)).sum();
        }
    }
    if line.last().is_some_and(|chunk| chunk.trim().is_empty()) {
        used -= line.last().map_or(0, |chunk| length(chunk));
        line.pop();
    }
    if line.is_empty() {
        return String::new();
    }
    let rest_is_blank = chunks.is_empty() || (chunks.len() == 1 && chunks[0].trim().is_empty());
    if rest_is_blank && used <= width {
        return line.concat();
    }
    while let Some(last) = line.last() {
        if !last.trim().is_empty() && used + length(PLACEHOLDER) <= width {
            return line.concat() + PLACEHOLDER;
        }
        used -= length(last);
        line.pop();
    }
    PLACEHOLDER.trim_start().to_string()
}

/// `TextWrapper._split` with `break_on_hyphens`: spaces, em-dashes, and words
/// cut after a hyphen between letters (`wordsep_re`).
fn wrap_chunks(text: &str) -> Vec<String> {
    let c: Vec<char> = text.chars().collect();
    let at = |i: usize| c.get(i).copied();
    let word = |ch: Option<char>| ch.is_some_and(|ch| ch.is_alphanumeric() || ch == '_');
    let letter = |ch: Option<char>| word(ch) && !ch.is_some_and(char::is_numeric);
    let punct = |ch: Option<char>| word(ch) || ch.is_some_and(|ch| "!\"'&.,?".contains(ch));
    let space = |ch: Option<char>| ch.is_some_and(|ch| "\t\n\u{b}\u{c}\r ".contains(ch));
    // -{2,} followed by a word character, from `i`: where the dashes end.
    let dashes = |i: usize| {
        let mut j = i;
        while at(j) == Some('-') {
            j += 1;
        }
        (j >= i + 2 && word(at(j))).then_some(j)
    };
    let mut chunks = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let start = i;
        if space(at(i)) {
            while space(at(i)) {
                i += 1;
            }
        } else if let Some(end) = (i > 0 && punct(at(i - 1))).then(|| dashes(i)).flatten() {
            i = end;
        } else {
            // The shortest run of non-space characters one of the endings accepts.
            let mut end = i + 1;
            loop {
                let hyphenated = at(end) == Some('-')
                    && ((end >= 2 && letter(at(end - 2)) && letter(at(end - 1)))
                        || (end >= 3
                            && letter(at(end - 3))
                            && at(end - 2) == Some('-')
                            && letter(at(end - 1))))
                    && letter(at(end + 1))
                    && (letter(at(end + 2)) || (at(end + 2) == Some('-') && letter(at(end + 3))));
                if hyphenated {
                    end += 1;
                    break;
                }
                if end >= c.len() || space(at(end)) {
                    break;
                }
                if punct(at(end - 1)) && dashes(end).is_some() {
                    break;
                }
                end += 1;
            }
            i = end;
        }
        chunks.push(c[start..i].iter().collect());
    }
    chunks
}

/// `(row["annotations"] or {}).get("voting_channel")` of a release 10.1 cast vote.
///
/// # Errors
/// When the row has no `annotations`, or they are not a dict.
fn annotated_channel(row: &Json) -> Result<Json, Failure> {
    let annotations = py::at(row, "annotations")?;
    if is_falsy(annotations) {
        return Ok(Json::Null);
    }
    match annotations {
        Json::Object(map) => Ok(map.get("voting_channel").cloned().unwrap_or(Json::Null)),
        other => Err(Failure::fail(format!(
            "AttributeError: '{}' object has no attribute 'get'",
            py::type_name(other)
        ))),
    }
}

/// A dict key as Python's `json.dumps` writes it: `None` as `null`, `True` as `true`.
fn json_key(key: &Json) -> String {
    match key {
        Json::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// A voter's accepted ballots as `stored_ballots` rows.
///
/// # Errors
/// When a vote has no status.
pub fn stored_rows(number: i64, votes: &[Json], receipts: &[String]) -> Result<Vec<Json>, Failure> {
    let mut rows = Vec::new();
    let accepted: Vec<&Json> = votes
        .iter()
        .filter(|vote| vote.get("status") == Some(&json!("valid")))
        .collect();
    for (index, vote) in accepted.into_iter().enumerate() {
        let ballot_id = vote.get("ballot_id").filter(|id| !is_falsy(id)).cloned();
        let from_receipt = ballot_id.is_none() && index < receipts.len();
        let source = if ballot_id.is_some() {
            "box"
        } else if from_receipt {
            "receipt"
        } else {
            "hidden"
        };
        rows.push(json!({
            "ballot_id": if from_receipt { json!(receipts[index]) } else { vote.get("ballot_id").cloned().unwrap_or(Json::Null) },
            "ballot_id_source": source,
            "status": py::at(vote, "status")?,
            "election_id": py::at(vote, "election_id")?,
            "area_id": vote.get("area_id").cloned().unwrap_or(Json::Null),
            "voter": number,
        }));
    }
    Ok(rows)
}

// ----- Keywords ---------------------------------------------------------------------------------

/// A library whose keywords include BatteryElection's, as a Python subclass
/// of `BatteryElection` inherits them.
pub trait Battery: 'static {
    /// The shared battery state.
    fn battery(&mut self) -> &mut BatteryElection;
}

impl Battery for BatteryElection {
    fn battery(&mut self) -> &mut BatteryElection {
        self
    }
}

fn on<T: Battery>(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut BatteryElection, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    ctx.on::<T>(|me, ctx| f(me.battery(), ctx).map(|()| Value::None))
}

fn text(args: &Args, name: &str) -> Result<String, Failure> {
    args.string(name)
}

fn number(args: &Args, name: &str) -> Result<i64, Failure> {
    py::int(args.get(name)?)
}

fn literal(args: &Args, name: &str) -> Result<Json, Failure> {
    Ok(py::literal_value(args.get(name)?))
}

fn kw_new_event<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let count = number(args, "count")?;
    on::<T>(ctx, |me, _| {
        me.new_event(usize::try_from(count).unwrap_or(0))
    })
}

fn kw_early_area<T: Battery>(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on::<T>(ctx, BatteryElection::add_early_voting_area)
}

fn kw_set_setting<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (owner, path, value) = (
        text(args, "owner")?,
        text(args, "path")?,
        literal(args, "value")?,
    );
    on::<T>(ctx, |me, _| me.set_fixture_setting(&owner, &path, value))
}

fn kw_leave_out<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (owner, path) = (text(args, "owner")?, text(args, "path")?);
    on::<T>(ctx, |me, _| me.remove_fixture_setting(&owner, &path))
}

fn kw_apply<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let assignments: Vec<(String, Json)> = args
        .kwargs
        .iter()
        .map(|(name, value)| (name.clone(), py::literal_value(value)))
        .collect();
    on::<T>(ctx, |me, _| {
        for (name, value) in assignments {
            let (owner, path) = name.split_once('.').unwrap_or((name.as_str(), ""));
            me.set_fixture_setting(&owner.replace(':', " "), path, value)?;
        }
        Ok(())
    })
}

fn kw_import<T: Battery>(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on::<T>(ctx, BatteryElection::import_event)
}

fn kw_import_refused<T: Battery>(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on::<T>(ctx, BatteryElection::import_refused)
}

fn kw_refusal_reports<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let reason = text(args, "reason")?;
    on::<T>(ctx, |me, ctx| me.import_refusal_reports(ctx, &reason))
}

fn kw_failed_task_cause<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let reason = text(args, "reason")?;
    on::<T>(ctx, |me, ctx| me.failed_import_task_cause(ctx, &reason))
}

fn kw_check_stored<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (owner, path, value) = (
        text(args, "owner")?,
        text(args, "path")?,
        literal(args, "value")?,
    );
    on::<T>(ctx, |me, ctx| me.check_stored(ctx, &owner, &path, &value))
}

fn kw_stored_absent<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (owner, path) = (text(args, "owner")?, text(args, "path")?);
    on::<T>(ctx, |me, _| me.check_stored_absent(&owner, &path))
}

fn kw_check_stored_many<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let owner = text(args, "owner")?;
    let expected: Vec<(String, Json)> = args
        .kwargs
        .iter()
        .map(|(k, v)| (k.clone(), py::literal_value(v)))
        .collect();
    on::<T>(ctx, |me, ctx| {
        for (path, value) in expected {
            me.check_stored(ctx, &owner, &path, &value)?;
        }
        Ok(())
    })
}

fn kw_record<T: Battery>(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on::<T>(ctx, |me, ctx| me.record_configuration(ctx))
}

fn kw_check_published<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (path, value) = (text(args, "path")?, literal(args, "value")?);
    on::<T>(ctx, |me, ctx| me.check_published(ctx, &path, &value))
}

fn kw_check_published_many<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected: Vec<(String, Json)> = args
        .kwargs
        .iter()
        .map(|(k, v)| (k.clone(), py::literal_value(v)))
        .collect();
    on::<T>(ctx, |me, ctx| {
        for (path, value) in expected {
            me.check_published(ctx, &path, &value)?;
        }
        Ok(())
    })
}

fn kw_key_ceremony<T: Battery>(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on::<T>(ctx, BatteryElection::key_ceremony)
}

fn kw_publish<T: Battery>(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on::<T>(ctx, BatteryElection::publish)
}

fn kw_set_event_voting<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let status = text(args, "status")?;
    on::<T>(ctx, |me, ctx| me.set_event_voting(ctx, &status))
}

fn kw_prepare_and_open<T: Battery>(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on::<T>(ctx, |me, ctx| {
        me.key_ceremony(ctx)?;
        me.publish(ctx)?;
        me.set_event_voting(ctx, "OPEN")
    })
}

fn kw_set_election_voting<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let status = text(args, "status")?;
    on::<T>(ctx, |me, ctx| {
        let outcome = me.election_voting(ctx, &status, "ONLINE")?;
        if !outcome.accepted {
            return Err(assertion(outcome.describe()));
        }
        equal(
            Some(&me.status_of("voting_status")?),
            &json!(status.to_uppercase()),
            "Election online status",
        )
    })
}

fn kw_try_election_voting<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let status = text(args, "status")?;
    on::<T>(ctx, |me, ctx| {
        me.election_voting(ctx, &status, "ONLINE").map(|_| ())
    })
}

fn kw_check_election_voting<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let status = text(args, "status")?;
    on::<T>(ctx, |me, _| {
        equal(
            Some(&me.status_of("voting_status")?),
            &json!(status.to_uppercase()),
            "Election online status",
        )
    })
}

fn kw_set_early_voting<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let status = text(args, "status")?;
    on::<T>(ctx, |me, ctx| {
        let outcome = me.election_voting(ctx, &status, "EARLY_VOTING")?;
        if !outcome.accepted {
            return Err(assertion(outcome.describe()));
        }
        equal(
            Some(&me.status_of("early_voting_status")?),
            &json!(status.to_uppercase()),
            "Election early voting status",
        )
    })
}

fn kw_check_early_voting<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let status = text(args, "status")?;
    on::<T>(ctx, |me, _| {
        equal(
            Some(&me.status_of("early_voting_status")?),
            &json!(status.to_uppercase()),
            "Election early voting status",
        )
    })
}

fn kw_stored_channels<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let channel = text(args, "channel")?;
    on::<T>(ctx, |me, ctx| me.check_stored_channels(ctx, &channel))
}

fn kw_status_accepted<T: Battery>(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on::<T>(ctx, |me, _| me.outcome_is(true, "No status change"))
}

fn kw_status_refused<T: Battery>(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on::<T>(ctx, |me, _| me.status_refusal().map(|_| ()))
}

fn kw_status_refused_because<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let reason = text(args, "reason")?;
    on::<T>(ctx, |me, ctx| {
        let message = me.status_refusal()?.message.clone();
        let read = status_refusal_reason(&message, &me.election()?, &reason, is_ovcs()?)
            .map_err(assertion)?;
        ctx.info(read);
        Ok(())
    })
}

/// Letters and digits only: what Hasura keeps of a plain-text answer.
fn squeezed(text: &str) -> String {
    text.chars().filter(char::is_ascii_alphanumeric).collect()
}

/// Whether the refused status change of `election` gives `reason`. OVCS answers
/// it as a GraphQL error whose message is the reason. Release 10.1's harvest
/// answers it in plain text, which Hasura reports as [`PLAIN_TEXT_REFUSAL`]
/// with the start of the body, letters and digits only, in its internal error:
/// that start must spell `election "<id>" <reason>` past the election ID.
fn status_refusal_reason(
    message: &str,
    election: &str,
    reason: &str,
    ovcs: bool,
) -> Result<String, String> {
    if ovcs {
        return if message.contains(reason) {
            Ok(format!("The refusal gives the reason {}", repr_str(reason)))
        } else {
            Err(format!(
                "The status change was refused without the reason {}: {}",
                repr_str(reason),
                py::head(message, 600)
            ))
        };
    }
    let kept = (message.contains(PLAIN_TEXT_REFUSAL))
        .then(|| PLAIN_TEXT_BODY.captures(message))
        .flatten()
        .map(|found| squeezed(&found[1]));
    let Some(kept) = kept else {
        return Err(format!(
            "The status change was not refused in plain text: {}",
            py::head(message, 600)
        ));
    };
    let subject = squeezed(&format!("election {election}"));
    let expected = squeezed(&format!("election {election} {reason}"));
    let covered = kept.len().min(expected.len());
    if covered <= subject.len() || kept[..covered] != expected[..covered] {
        return Err(format!(
            "The plain-text refusal starts {}, not with election {} and the reason {}",
            repr_str(&kept),
            repr_str(election),
            repr_str(reason)
        ));
    }
    Ok(format!(
        "The plain-text refusal spells the reason {} for {} of its {} letters and digits",
        repr_str(reason),
        covered - subject.len(),
        expected.len() - subject.len()
    ))
}

fn kw_sign_in<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let voter = number(args, "number")?;
    on::<T>(ctx, |me, ctx| me.sign_in(ctx, voter))
}

fn kw_cast<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (voter, choices) = (number(args, "number")?, text(args, "choices")?);
    on::<T>(ctx, |me, ctx| {
        let outcome = me.cast(ctx, voter, &choices)?;
        if outcome.accepted {
            Ok(())
        } else {
            Err(assertion(outcome.describe()))
        }
    })
}

fn kw_try_cast<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (voter, choices) = (number(args, "number")?, text(args, "choices")?);
    on::<T>(ctx, |me, ctx| me.cast(ctx, voter, &choices).map(|_| ()))
}

fn kw_ballot_accepted<T: Battery>(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on::<T>(ctx, |me, _| match &me.last_outcome {
        Some(outcome) if outcome.accepted => Ok(()),
        Some(outcome) => Err(assertion(outcome.describe())),
        None => Err(assertion("No ballot")),
    })
}

fn kw_ballot_refused<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let code = text(args, "code")?;
    on::<T>(ctx, |me, _| match &me.last_outcome {
        Some(outcome) if !outcome.accepted && outcome.code == code => Ok(()),
        other => Err(assertion(format!(
            "Expected a refusal with {code}; {}",
            other
                .as_ref()
                .map_or_else(|| "no ballot".to_string(), Outcome::describe)
        ))),
    })
}

fn kw_refusal_mentions<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let mention = text(args, "text")?;
    on::<T>(ctx, |me, _| match &me.last_outcome {
        Some(outcome) if !outcome.accepted && outcome.message.contains(&mention) => Ok(()),
        other => Err(assertion(format!(
            "Expected a refusal mentioning {}; {}",
            repr_str(&mention),
            other
                .as_ref()
                .map_or_else(|| "nothing was refused".to_string(), Outcome::describe)
        ))),
    })
}

fn kw_ballot_outcome<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let outcome = text(args, "outcome")?;
    on::<T>(ctx, |me, _| me.check_outcome(&outcome, "ballot"))
}

fn kw_status_outcome<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let outcome = text(args, "outcome")?;
    on::<T>(ctx, |me, _| me.check_outcome(&outcome, "status change"))
}

fn kw_voter_file<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (voter, path, value) = (
        number(args, "number")?,
        text(args, "path")?,
        literal(args, "value")?,
    );
    on::<T>(ctx, |me, ctx| {
        let (files, _) = me.voter_files(ctx, voter)?;
        let mine = py::single(me.of_election(files)?)?;
        let actual = settings::read(&mine, &path)?;
        equal(
            actual.as_ref(),
            &value,
            &format!("Voter {voter}'s ballot file {path}"),
        )
    })
}

fn kw_voter_ballots<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (voter, count) = (number(args, "number")?, number(args, "count")?);
    on::<T>(ctx, |me, ctx| {
        let (_, votes) = me.voter_files(ctx, voter)?;
        let mine = me.of_election(votes)?.len();
        equal(
            Some(&json!(mine)),
            &json!(count),
            &format!("Ballots voter {voter} sees as stored"),
        )
    })
}

/// harvest's public "Locate your ballot" route (release 10.1's
/// `harvest/src/routes/public_ballot_lookup.rs`), which takes no credentials.
const PUBLIC_LOOKUP_PATH: &str = "/api/public/locate-ballot";
/// A Ballot ID no ballot has: the route answers `not-found` for it.
const UNKNOWN_BALLOT_ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// harvest's address inside the stack: `HARVEST_URL`, else its Compose service.
fn harvest_url() -> String {
    std::env::var("HARVEST_URL")
        .ok()
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| "http://harvest:8400".to_string())
        .trim_end_matches('/')
        .to_string()
}

/// Asks harvest's public lookup, without credentials, whether `ballot_id` is
/// recorded in the ballot box of `election`: its `status` (`found` or
/// `not-found`).
///
/// # Errors
/// When harvest cannot be reached or answers other than 200 with a status.
pub fn public_ballot_lookup(
    base: &str,
    tenant: &str,
    event: &str,
    election: &str,
    ballot_id: &str,
) -> Result<String, Failure> {
    let url = format!("{base}{PUBLIC_LOOKUP_PATH}");
    let body = json!({
        "tenant_id": tenant,
        "election_event_id": event,
        "election_id": election,
        "ballot_id": ballot_id,
    });
    let response = client::Http::new()
        .request("POST", &url, client::Body::Json(&body), &[])
        .map_err(|error| match error {
            Error::Transport(text) => Failure::fail(format!("{text} ({url})")),
            Error::GraphQl(errors) => Failure::fail(errors.to_string()),
            Error::Fail(failure) => failure,
        })?;
    let answer = response.json().unwrap_or(Json::Null);
    match answer.get("status").and_then(Json::as_str) {
        Some(status) if response.status == 200 => Ok(status.to_string()),
        _ => Err(assertion(format!(
            "The public ballot lookup answered {} {}",
            response.status,
            response.text()
        ))),
    }
}

fn kw_public_lookup<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (voter, expected) = (number(args, "number")?, text(args, "status")?);
    on::<T>(ctx, |me, ctx| {
        let ballot = me
            .receipts
            .get(&voter)
            .and_then(|receipts| receipts.last())
            .cloned()
            .ok_or_else(|| assertion(format!("Voter {voter} has no receipt to look up")))?;
        let status = public_ballot_lookup(
            &harvest_url(),
            &client::tenant_id()?,
            &me.event()?,
            &me.election()?,
            &ballot,
        )?;
        ctx.info(format!(
            "The public lookup of voter {voter}'s Ballot ID answered {status}"
        ));
        equal(Some(&json!(status)), &json!(expected), "Public lookup")
    })
}

fn kw_public_lookup_unknown<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = text(args, "status")?;
    on::<T>(ctx, |me, _| {
        let status = public_ballot_lookup(
            &harvest_url(),
            &client::tenant_id()?,
            &me.event()?,
            &me.election()?,
            UNKNOWN_BALLOT_ID,
        )?;
        equal(Some(&json!(status)), &json!(expected), "Public lookup")
    })
}

fn kw_ballot_box<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let count = number(args, "count")?;
    on::<T>(ctx, |me, ctx| {
        let election = me.election()?;
        let rows = me.ballot_box_ballots(ctx, &election)?;
        equal(
            Some(&json!(rows.len())),
            &json!(count),
            "Valid ballots stored for the election",
        )
    })
}

fn kw_tally<T: Battery>(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on::<T>(ctx, BatteryElection::tally)
}

fn kw_close_and_tally<T: Battery>(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on::<T>(ctx, |me, ctx| {
        if me.status_of("voting_status")? != json!("CLOSED") {
            me.set_event_voting(ctx, "CLOSED")?;
        }
        me.tally(ctx)
    })
}

fn kw_turnout<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (valid, blank, invalid) = (
        number(args, "valid")?,
        number(args, "blank")?,
        number(args, "invalid")?,
    );
    on::<T>(ctx, |me, _| {
        let contests = py::at(me.results()?, "contests")?
            .as_array()
            .cloned()
            .unwrap_or_default();
        if contests.len() != 1 {
            return Err(value_error(py::unpack_message(1, contests.len())));
        }
        let expected = json!({
            "eligible": me.electorate,
            "total_votes": valid + invalid,
            "total_valid_votes": valid,
            "total_blank_votes": blank,
            "total_invalid_votes": invalid,
        });
        equal(Some(&contests[0]), &expected, "Persisted ballot totals")
    })
}

fn kw_candidates<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = args
        .kwargs
        .iter()
        .map(|(name, votes)| Ok((name.clone(), json!(py::int(votes)?))))
        .collect::<Result<Map<String, Json>, Failure>>()?;
    on::<T>(ctx, |me, _| {
        let mut totals = Map::new();
        for row in py::at(me.results()?, "candidates")?
            .as_array()
            .into_iter()
            .flatten()
        {
            let name = py::str(&me.name_of(py::at(row, "candidate_id")?)?);
            totals.insert(name, py::at(row, "cast_votes")?.clone());
        }
        equal(
            Some(&Json::Object(totals)),
            &Json::Object(expected),
            "Persisted candidate totals",
        )
    })
}

fn kw_winners<T: Battery>(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected: Vec<Json> = args
        .varargs
        .iter()
        .map(|value| json!(value.to_robot_string()))
        .collect();
    on::<T>(ctx, |me, _| {
        let mut winners: Vec<(f64, String)> = Vec::new();
        for row in py::at(me.results()?, "candidates")?
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(position) = row.get("winning_position").filter(|p| !p.is_null()) {
                let name = py::str(&me.name_of(py::at(row, "candidate_id")?)?);
                winners.push((position.as_f64().unwrap_or(0.0), name));
            }
        }
        winners.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let names: Vec<Json> = winners.into_iter().map(|(_, name)| json!(name)).collect();
        equal(
            Some(&Json::Array(names)),
            &Json::Array(expected),
            "Persisted winner order",
        )
    })
}

fn kw_archive<T: Battery>(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on::<T>(ctx, BatteryElection::archive_and_cleanup)
}

fn kw_cleanup<T: Battery>(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on::<T>(ctx, |me, _| {
        me.cleanup();
        Ok(())
    })
}

/// The library definition.
pub fn library() -> LibraryDef {
    LibraryDef {
        name: "BatteryElection".into(),
        scope: Scope::Test,
        create: || Box::new(BatteryElection::default()),
        keywords: keywords::<BatteryElection>(),
    }
}

/// BatteryElection's keywords, run on the battery state of a `T`.
pub fn keywords<T: Battery>() -> Vec<KeywordDef> {
    vec![
            KeywordDef::native("a synthetic election event with ${count:\\d+} eligible voters", &[], kw_new_event::<T>),
            KeywordDef::native("a second area offers early voting to its own voters", &[], kw_early_area::<T>),
            KeywordDef::native("the ${owner} setting \"${path}\" is ${value}", &[], kw_set_setting::<T>),
            KeywordDef::native("the fixture leaves out the ${owner} setting \"${path}\"", &[], kw_leave_out::<T>),
            KeywordDef::native("apply fixture settings", &["**assignments"], kw_apply::<T>),
            KeywordDef::native("the administrator imports the election event", &[], kw_import::<T>),
            KeywordDef::native("importing the election event should be refused", &[], kw_import_refused::<T>),
            KeywordDef::native("the import refusal should report \"${reason}\"", &[], kw_refusal_reports::<T>),
            KeywordDef::native(
                "the failed import task should give the cause \"${reason}\"",
                &[],
                kw_failed_task_cause::<T>,
            ),
            KeywordDef::native("the stored ${owner} setting \"${path}\" should be ${value}", &[], kw_check_stored::<T>),
            KeywordDef::native("the stored ${owner} has no \"${path}\" setting", &[], kw_stored_absent::<T>),
            KeywordDef::native("the stored ${owner} settings should be", &["**expected"], kw_check_stored_many::<T>),
            KeywordDef::native("the effective configuration is recorded in the log", &[], kw_record::<T>),
            KeywordDef::native("the published ballot style setting \"${path}\" should be ${value}", &[], kw_check_published::<T>),
            KeywordDef::native("the published ballot style settings should be", &["**expected"], kw_check_published_many::<T>),
            KeywordDef::native("the trustees complete the automatic key ceremony", &[], kw_key_ceremony::<T>),
            KeywordDef::native("the administrator publishes the ballot", &[], kw_publish::<T>),
            KeywordDef::native("the administrator sets online voting to ${status}", &[], kw_set_event_voting::<T>),
            KeywordDef::native("the administrator prepares the election and opens online voting", &[], kw_prepare_and_open::<T>),
            KeywordDef::native("the administrator sets online voting of the election to ${status}", &[], kw_set_election_voting::<T>),
            KeywordDef::native("the administrator tries to set online voting of the election to ${status}", &[], kw_try_election_voting::<T>),
            KeywordDef::native("the stored online voting status of the election should be ${status}", &[], kw_check_election_voting::<T>),
            KeywordDef::native("the administrator sets early voting of the election to ${status}", &[], kw_set_early_voting::<T>),
            KeywordDef::native("the stored early voting status of the election should be ${status}", &[], kw_check_early_voting::<T>),
            KeywordDef::native(
                "every stored ballot of the election should be recorded on the ${channel} channel",
                &[],
                kw_stored_channels::<T>,
            ),
            KeywordDef::native("the status change should be accepted", &[], kw_status_accepted::<T>),
            KeywordDef::native("the status change should be refused", &[], kw_status_refused::<T>),
            KeywordDef::native(
                "the status change should be refused because \"${reason}\"",
                &[],
                kw_status_refused_because::<T>,
            ),
            KeywordDef::native("voter ${number:\\d+} signs in", &[], kw_sign_in::<T>),
            KeywordDef::native("voter ${number:\\d+} casts a ballot for ${choices}", &[], kw_cast::<T>),
            KeywordDef::native("voter ${number:\\d+} tries to cast a ballot for ${choices}", &[], kw_try_cast::<T>),
            KeywordDef::native("the ballot should be accepted", &[], kw_ballot_accepted::<T>),
            KeywordDef::native("the ballot should be refused with \"${code}\"", &[], kw_ballot_refused::<T>),
            KeywordDef::native("the refusal should mention \"${text}\"", &[], kw_refusal_mentions::<T>),
            KeywordDef::native("the ballot outcome should be ${outcome}", &[], kw_ballot_outcome::<T>),
            KeywordDef::native("the status change outcome should be ${outcome}", &[], kw_status_outcome::<T>),
            KeywordDef::native(
                "the ballot voter ${number:\\d+} receives should show \"${path}\" as ${value}",
                &[],
                kw_voter_file::<T>,
            ),
            KeywordDef::native("voter ${number:\\d+} should have ${count} stored ballot${plural:s?}", &[], kw_voter_ballots::<T>),
            KeywordDef::native("the ballot box of the election should hold ${count:\\d+} ballot${plural:s?}", &[], kw_ballot_box::<T>),
            KeywordDef::native(
                "the public ballot lookup of voter ${number:\\d+}'s Ballot ID should answer ${status:found|not-found}",
                &[],
                kw_public_lookup::<T>,
            ),
            KeywordDef::native(
                "the public ballot lookup of an unknown Ballot ID should answer ${status:found|not-found}",
                &[],
                kw_public_lookup_unknown::<T>,
            ),
            KeywordDef::native("the administrator completes the tally", &[], kw_tally::<T>),
            KeywordDef::native("the administrator closes voting and completes the tally", &[], kw_close_and_tally::<T>),
            KeywordDef::native(
                "there should be ${valid:\\d+} valid ballots, ${blank:\\d+} blank ballots and ${invalid:\\d+} invalid ballots",
                &[],
                kw_turnout::<T>,
            ),
            KeywordDef::native("the candidate totals should be", &["**expected"], kw_candidates::<T>),
            KeywordDef::native("the elected candidates in order should be", &["*expected"], kw_winners::<T>),
            KeywordDef::native("archive the election event and remove the local fixture", &[], kw_archive::<T>),
            KeywordDef::native("remove the local fixture and CLI session", &[], kw_cleanup::<T>),
    ]
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_release_10_1_s_b3_board_failure_is_imported_again() {
        let b3 = "Error processing election event file: Error upserting b3 board for tenant ID t";
        assert!(super::retries_b3_failure(b3, false));
        assert!(!super::retries_b3_failure(b3, true));
        assert!(!super::retries_b3_failure(
            "Error processing election event file: Error inserting candidates",
            false
        ));
    }

    use super::*;

    #[test]
    fn a_status_refusal_gives_its_reason_as_each_product_answers_it() {
        let reason = "has the voting period end disallowed";
        let ovcs = r#"Response body: Response { data: None, errors: Some([Error { message: "election \"e1\" has the voting period end disallowed", extensions: Some({"code": String("VotingStatusValidation")}) }]) }"#;
        assert!(status_refusal_reason(ovcs, "e1", reason, true).is_ok());
        let other = "initialization report must be generated before opening the election";
        assert!(status_refusal_reason(ovcs, "e1", other, true).is_err());
        let plain = |kept: &str| {
            format!(
                r#"Response body: Response {{ data: None, errors: Some([Error {{ message: "{PLAIN_TEXT_REFUSAL}", extensions: Some({{"internal": Object {{"error": String("invalid json: Error in $: Failed reading: not a valid json value at '{kept}'")}}}}) }}]) }}"#
            )
        };
        let read = status_refusal_reason(
            &plain("electione1-a hasthevotingperiodenddisallowed"),
            "e1-a",
            reason,
            false,
        )
        .expect("the whole reason");
        assert!(
            read.ends_with("for 31 of its 31 letters and digits"),
            "{read}"
        );
        assert!(
            status_refusal_reason(&plain("electione1-ahasthevot"), "e1-a", reason, false).is_ok()
        );
        for refused in [
            plain("electione1-ainitializationreport"),
            plain("electione1-a"),
            plain("electione2hasthevotingperiodenddisallowed"),
            ovcs.to_string(),
        ] {
            assert!(
                status_refusal_reason(&refused, "e1-a", reason, false).is_err(),
                "{refused}"
            );
        }
    }

    /// Review N2: any failed import task of the tenant since the import began
    /// was read as this import's.
    #[test]
    fn only_the_one_import_task_that_began_is_this_imports() {
        let failed = json!({"id": "t1", "execution_status": TASK_FAILED});
        let other = json!({"id": "t2", "execution_status": TASK_FAILED});
        let success = json!({"id": "t3", "execution_status": "SUCCESS"});
        assert_eq!(
            this_import(std::slice::from_ref(&failed)),
            Some(failed.clone())
        );
        assert_eq!(this_import(&[other, failed.clone()]), None);
        assert_eq!(this_import(&[success.clone(), failed]), None);
        assert_eq!(this_import(&[success]), None);
        assert_eq!(this_import(&[]), None);
    }

    #[test]
    fn transport_authentication_and_server_failures_are_no_refusal() {
        for (code, output) in [
            (1, "Error! Failed to publish: HTTP Status: 401 Unauthorized\nError Message: x"),
            (1, "Error! Failed to update: HTTP Status: 503 Service Unavailable"),
            (1, "Error! Failed to publish: error sending request for url (http://h/v1/graphql)"),
            (1, "Error! Failed to publish: tcp connect error: Connection refused (os error 111)"),
            (1, "Error! x: operation timed out"),
            (0, "Response body: Response { errors: Some([Error { extensions: {\"code\": \"invalid-jwt\"} }]) }"),
            (101, "thread 'main' panicked at src/main.rs:1:1"),
            (101, ""),
            (-9, ""),
            // Review F3: what Hasura and harvest answer when a service failed.
            (1, r#"Error! Failed to update: Response body: Response { errors: Some([Error { message: "http exception when calling webhook", extensions: Some({"code": String("unexpected")}) }]) }"#),
            (1, "Error! Failed to publish: Error getting hasura db pool: timed out waiting for connection"),
            (1, "Error! Failed to import: Failed to insert task execution record: pool closed"),
        ] {
            assert!(not_a_refusal(code, output).is_some(), "{code} {output}");
        }
        // Release 10.1 answers in plain text, which Hasura keeps squeezed.
        let plain = format!(
            r#"Response body: Response {{ errors: Some([Error {{ message: "{PLAIN_TEXT_REFUSAL}", extensions: Some({{"internal": Object {{"error": String("invalid json: Error in $: Failed reading: not a valid json value at 'Errorstartinghasuratransactionpool'")}}}}) }}]) }}"#
        );
        assert!(not_a_refusal(1, &plain).is_some(), "{plain}");
        for (code, output) in [
            (1, "Error! Failed to publish: Election event is locked down"),
            (
                0,
                "Error! Failed to update: election \"e\" has the voting period end disallowed",
            ),
            (
                1,
                "Error! Failed to publish: Timeout while waiting for publication to be available",
            ),
            (1, "Error! Failed to update: HTTP Status: 400 Bad Request"),
            (
                0,
                "Error! Failed to start Keys Ceremony: not a valid json response from webhook",
            ),
        ] {
            assert_eq!(not_a_refusal(code, output), None, "{code} {output}");
        }
    }

    #[test]
    fn a_failed_tally_names_its_recorded_failure_or_its_last_log() {
        let failure = json!({"failure": {"reason": "TRUSTEE_HALTED", "detail": "trustee-1 halted"},
                             "logs": [{"log_text": "earlier"}]});
        assert_eq!(
            tally_failure(Some(&failure)),
            "TRUSTEE_HALTED: trustee-1 halted"
        );
        let logs = json!({"failure": null, "logs": [{"log_text": "first"}, {"log_text": "last"}]});
        assert_eq!(tally_failure(Some(&logs)), "last");
        assert_eq!(tally_failure(None), "no failure recorded");
        assert_eq!(
            tally_failure(Some(&json!({"logs": []}))),
            "no failure recorded"
        );
    }

    #[test]
    fn cast_vote_channels_and_dict_keys_read_as_python_does() {
        assert_eq!(
            annotated_channel(&json!({"annotations": {"voting_channel": "ONLINE"}})).unwrap(),
            json!("ONLINE")
        );
        assert_eq!(
            annotated_channel(&json!({"annotations": null})).unwrap(),
            Json::Null
        );
        assert_eq!(
            annotated_channel(&json!({"annotations": {}})).unwrap(),
            Json::Null
        );
        assert!(annotated_channel(&json!({})).is_err());
        assert_eq!(json_key(&json!("KIOSK")), "KIOSK");
        assert_eq!(json_key(&Json::Null), "null");
    }

    #[test]
    fn shorten_cuts_at_a_word() {
        assert_eq!(shorten("a  b\nc", 10), "a b c");
        assert_eq!(shorten("alpha beta gamma delta", 15), "alpha [...]");
        // Python 3.11 textwrap.shorten, which also breaks after hyphens.
        for (text, width, short) in [
            (
                "well-known hyphen-ated words keep going on",
                20,
                "well-known [...]",
            ),
            ("abc-def-ghi jkl", 10, "abc- [...]"),
            ("aaaaaaaaaaaaaaaaaaaaaaaaaaaaa", 10, "[...]"),
            ("x-y z", 5, "x-y z"),
            ("one two-three four", 14, "one two- [...]"),
            ("one two-three four", 12, "one [...]"),
            ("Error: the-quick-brown-fox jumps", 22, "Error: the- [...]"),
            ("ab cd", 8, "ab cd"),
            ("abcdefgh-ijk lmn", 13, "[...]"),
            ("a-b-c-d-e-f-g-h", 10, "a-b- [...]"),
            ("well--done and more words here", 14, "well-- [...]"),
            ("", 10, ""),
            ("x--y aaa bbb ccc", 9, "x-- [...]"),
            ("a-bc-de fg", 6, "[...]"),
            ("ab-c-de-fg hij", 9, "ab- [...]"),
        ] {
            assert_eq!(shorten(text, width), short, "{text:?} {width}");
        }
    }

    #[test]
    fn receipts_fill_withheld_ballot_ids() {
        let votes = [
            json!({"status": "valid", "ballot_id": null, "election_id": "e"}),
            json!({"status": "valid", "ballot_id": "b", "election_id": "e"}),
            json!({"status": "valid", "ballot_id": "", "election_id": "e"}),
            json!({"status": "spoiled", "ballot_id": "x", "election_id": "e"}),
        ];
        let rows = stored_rows(2, &votes, &["r1".to_string()]).expect("rows");
        let sources: Vec<_> = rows
            .iter()
            .map(|row| row["ballot_id_source"].clone())
            .collect();
        assert_eq!(sources, [json!("receipt"), json!("box"), json!("hidden")]);
        assert_eq!(rows[0]["ballot_id"], json!("r1"));
    }

    // Ported from SeveralElectionsTests in scripts/e2e/test_robot.py.

    use crate::library::{Args, KwResult};
    use crate::output::Status;
    use crate::test_support::{
        fragments_left, in_child, run_keyword, SYNTHETIC_JWT, SYNTHETIC_SECRET,
    };
    use crate::value::Value;

    #[test]
    fn the_election_is_only_defined_for_a_single_election_event() {
        let mut library = BatteryElection {
            elections: vec![json!({"id": "first", "external_id": "council-a"})],
            ..BatteryElection::default()
        };
        assert_eq!(library.election().expect("one election"), "first");
        library
            .elections
            .push(json!({"id": "second", "external_id": "council-b"}));
        let failure = library.election().expect_err("two elections");
        assert!(
            failure.message.contains("2 elections"),
            "{}",
            failure.message
        );
    }

    #[test]
    fn the_lines_an_import_refusal_logs_are_redacted() {
        let env = [(
            "ROBOT_PROBE_PASSWORD",
            std::ffi::OsStr::new(SYNTHETIC_SECRET),
        )];
        if !in_child(
            module_path!(),
            "the_lines_an_import_refusal_logs_are_redacted",
            &env,
        ) {
            return;
        }
        let task = json!({
            "created_at": "2026-01-01T00:00:00Z",
            "logs": [{"log_text": format!("Error: bad {SYNTHETIC_JWT}")}],
        });
        let output = format!("Error! import failed with {SYNTHETIC_SECRET}\n");
        // import_refused logs only the number of failed tasks; the outcome holds the lines.
        let text = refusal_message(&output, &[task]);
        assert!(text.contains("import failed with <redacted>"), "{text}");
        assert!(text.contains("Error: bad <redacted token>"), "{text}");
        assert_eq!(
            fragments_left(&text, SYNTHETIC_SECRET),
            Vec::<String>::new()
        );
        for segment in SYNTHETIC_JWT.split('.') {
            assert_eq!(fragments_left(&text, segment), Vec::<String>::new());
        }
    }

    #[test]
    fn an_import_refusal_matches_display_and_debug_formatted_reasons() {
        fn body(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
            let mut library = BatteryElection::default();
            let reason = r#"invalid type: string "robot-sometimes", expected a boolean"#;
            for line in [
                format!("Error: Error processing election event document: {reason}"),
                r#"Error checking import: Error("invalid type: string \"robot-sometimes\", expected a boolean")"#
                    .to_string(),
            ] {
                library.last_outcome =
                    Some(Outcome::new("Import", false, "import-refused", &line));
                library.import_refusal_reports(ctx, reason)?;
            }
            library.last_outcome = Some(Outcome::new(
                "Import",
                false,
                "import-refused",
                "Error: task failed",
            ));
            let failure = library
                .import_refusal_reports(ctx, reason)
                .expect_err("an unreported reason");
            assert!(
                failure.message.contains("does not report"),
                "{}",
                failure.message
            );
            Ok(Value::None)
        }
        let (status, message) = run_keyword(body);
        assert_eq!(status, Status::Pass, "{message}");
    }
}

/// Ported from StoredBallotTests, ReleaseStoredBallotTests, FailedImportCauseTests,
/// ImportRefusalTests and SealWaitTests in common/test_battery_election.py. The
/// stack is a fake Hasura and Keycloak; each test runs in a child as its product.
#[cfg(test)]
mod logic {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::output::Status;
    use crate::test_support::{in_child, run_with_ctx, FakeHttp, Outcome as Run};
    use base64::Engine as _;

    const OVCS: &str = "ovcs";
    const RELEASE: &str = "release-10.1";

    fn as_product(test: &str, product: &str) -> bool {
        in_child(
            module_path!(),
            test,
            &[("STEP_E2E_PRODUCT", std::ffi::OsStr::new(product))],
        )
    }

    /// What the fake stack answers; tests change it between calls.
    #[derive(Default)]
    struct Rows {
        /// The administrator's `sequent_backend_cast_vote` rows (release 10.1).
        cast_votes: Json,
        /// Each voter token's `get_voter_cast_votes` (OVCS).
        voter_votes: BTreeMap<String, Json>,
        /// The election statistics' `voters_by_channel` (OVCS).
        stats: Json,
        /// The event's presentation.
        presentation: Json,
        /// The published styles.
        styles: Vec<Json>,
        /// The ballot box seals.
        seals: Json,
    }

    type Shared = Arc<Mutex<Rows>>;

    /// Serves `rows`; the requests it answered are kept.
    fn serve(rows: &Shared) -> FakeHttp {
        let rows = rows.clone();
        let http = FakeHttp::serve(Box::new(move |request: &crate::test_support::Request| {
            let rows = rows.lock().unwrap();
            if request.path.contains("/protocol/openid-connect/token") {
                return (200, json!({"access_token": "admin-token"}).to_string());
            }
            let query = request.query();
            let token = request
                .header("Authorization")
                .and_then(|value| value.strip_prefix("Bearer "))
                .unwrap_or_default();
            let listed = |rows: Json| json!({"rows": rows});
            let data = if query.contains("getElectionStats") {
                json!({"getElectionStats": {"voters_by_channel": rows.stats}})
            } else if query.contains("get_voter_cast_votes") {
                json!({"get_voter_cast_votes": rows.voter_votes.get(token).cloned().unwrap_or(json!([]))})
            } else if query.contains("sequent_backend_cast_vote(") {
                listed(rows.cast_votes.clone())
            } else if query.contains("sequent_backend_election_event(") {
                listed(json!([{"presentation": rows.presentation}]))
            } else if query.contains("sequent_backend_ballot_publication(") {
                listed(json!([{"id": "p1"}]))
            } else if query.contains("sequent_backend_ballot_style(") {
                listed(Json::Array(
                    rows.styles
                        .iter()
                        .map(|style| json!({"ballot_eml": style.to_string()}))
                        .collect(),
                ))
            } else if query.contains("sequent_backend_ballot_box_seal(") {
                listed(rows.seals.clone())
            } else {
                return (200, json!({"errors": [{"message": query}]}).to_string());
            };
            (200, json!({"data": data}).to_string())
        }));
        http.point_the_stack_here();
        http
    }

    fn passes(outcome: &Run) {
        assert_eq!(outcome.status, Status::Pass, "{}", outcome.message);
    }

    /// A failure whose message holds `text`.
    fn fails_with(result: Result<(), Failure>, text: &str) {
        let failure = result.expect_err(text);
        assert!(failure.message.contains(text), "{}", failure.message);
    }

    /// An unsigned JWT whose payload names `sub`, as the library decodes it.
    fn token(sub: &str) -> String {
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(json!({"sub": sub}).to_string());
        format!("header.{payload}.signature")
    }

    /// From `StoredBallotTests.test_only_accepted_ballots_and_the_id_source_is_named`.
    #[test]
    fn only_accepted_ballots_and_the_id_source_is_named() {
        let votes = [
            json!({"election_id": "e1", "area_id": "a", "ballot_id": "box-id", "status": "valid"}),
            json!({"election_id": "e1", "area_id": "a", "ballot_id": null, "status": "pending"}),
            json!({"election_id": "e2", "area_id": "a", "ballot_id": null, "status": "valid"}),
            json!({"election_id": "e2", "area_id": "a", "ballot_id": null, "status": "valid"}),
        ];
        let rows = stored_rows(3, &votes, &["receipt-1".into(), "receipt-2".into()]).unwrap();
        let seen: Vec<Json> = rows
            .iter()
            .map(|r| {
                json!([
                    r["ballot_id"],
                    r["ballot_id_source"],
                    r["election_id"],
                    r["voter"]
                ])
            })
            .collect();
        assert_eq!(
            seen,
            [
                json!(["box-id", "box", "e1", 3]),
                json!(["receipt-2", "receipt", "e2", 3]),
                json!([null, "hidden", "e2", 3]),
            ]
        );
        assert!(rows.iter().all(|row| row.get("voting_channel").is_none()));
    }

    /// From `StoredBallotTests.test_the_channel_check_compares_stored_voters_with_the_statistics`.
    #[test]
    fn the_channel_check_compares_stored_voters_with_the_statistics() {
        if !as_product(
            "the_channel_check_compares_stored_voters_with_the_statistics",
            OVCS,
        ) {
            return;
        }
        let vote =
            json!({"election_id": "e1", "area_id": "a", "ballot_id": "b", "status": "valid"});
        let rows: Shared = Arc::new(Mutex::new(Rows {
            voter_votes: [
                ("t1".to_string(), json!([vote, vote])),
                ("t2".to_string(), json!([vote])),
            ]
            .into_iter()
            .collect(),
            stats: json!([{"channel": "ONLINE", "count": 2}]),
            ..Rows::default()
        }));
        let _http = serve(&rows);
        let shared = rows.clone();
        passes(&run_with_ctx(move |ctx| {
            let mut library = BatteryElection {
                event: Some("event".into()),
                elections: vec![json!({"id": "e1"})],
                voters: vec!["e2e-a1".into(), "e2e-a2".into()],
                tokens: [(1, "t1".into()), (2, "t2".into())].into_iter().collect(),
                ..BatteryElection::default()
            };
            library.check_stored_channels(ctx, "ONLINE")?;
            shared.lock().unwrap().stats =
                json!([{"channel": "ONLINE", "count": 1}, {"channel": "KIOSK", "count": 1}]);
            fails_with(
                library.check_stored_channels(ctx, "ONLINE"),
                "Voters per voting channel",
            );
            shared.lock().unwrap().voter_votes.clear();
            fails_with(
                library.check_stored_channels(ctx, "ONLINE"),
                "no stored ballot",
            );
            Ok(())
        }));
    }

    /// `ReleaseStoredBallotTests.ROWS`.
    fn release_rows() -> Vec<Json> {
        let row = |ballot: &str, status: &str, voter: &str, channel: &str, second: u8| {
            json!({"ballot_id": ballot, "status": status, "election_id": "e1", "area_id": "a",
                   "voter_id_string": voter, "annotations": {"voting_channel": channel},
                   "created_at": format!("2026-01-01T00:00:0{second}")})
        };
        vec![
            row("b1", "valid", "u1", "ONLINE", 1),
            row("b2", "valid", "u2", "ONLINE", 2),
            row("b3", "valid", "u2", "KIOSK", 3),
            row("b4", "pending", "u1", "TELEPHONE", 4),
            row("b5", "valid", "stranger", "ONLINE", 5),
        ]
    }

    /// `ReleaseStoredBallotTests.setUp`: two census voters signed in as u1 and u2.
    fn release_library() -> BatteryElection {
        BatteryElection {
            event: Some("event".into()),
            elections: vec![json!({"id": "e1"})],
            voters: vec!["e2e-a1".into(), "e2e-a2".into()],
            tokens: [(1, token("u1")), (2, token("u2"))].into_iter().collect(),
            ..BatteryElection::default()
        }
    }

    fn release_stack(rows: Vec<Json>) -> (Shared, FakeHttp) {
        let shared: Shared = Arc::new(Mutex::new(Rows {
            cast_votes: Json::Array(rows),
            ..Rows::default()
        }));
        let http = serve(&shared);
        (shared, http)
    }

    /// From `ReleaseStoredBallotTests.test_stored_ballots_are_the_census_voters_accepted_rows`.
    #[test]
    fn stored_ballots_are_the_census_voters_accepted_rows() {
        if !as_product(
            "stored_ballots_are_the_census_voters_accepted_rows",
            RELEASE,
        ) {
            return;
        }
        let (_rows, http) = release_stack(release_rows());
        passes(&run_with_ctx(|ctx| {
            let rows = release_library().stored_ballots(ctx)?;
            let seen: Vec<Json> = rows
                .iter()
                .map(|r| json!([r["ballot_id"], r["ballot_id_source"], r["voter"]]))
                .collect();
            assert_eq!(
                seen,
                [
                    json!(["b1", "box", 1]),
                    json!(["b2", "box", 2]),
                    json!(["b3", "box", 2])
                ]
            );
            Ok(())
        }));
        assert!(http
            .queries()
            .last()
            .unwrap()
            .contains("sequent_backend_cast_vote"));
    }

    /// From `ReleaseStoredBallotTests.test_voters_count_on_the_channel_of_their_latest_accepted_ballot`.
    #[test]
    fn voters_count_on_the_channel_of_their_latest_accepted_ballot() {
        if !as_product(
            "voters_count_on_the_channel_of_their_latest_accepted_ballot",
            RELEASE,
        ) {
            return;
        }
        let (_rows, _http) = release_stack(release_rows());
        assert_eq!(
            release_library().voters_by_channel("e1").unwrap(),
            json!({"ONLINE": 2, "KIOSK": 1})
        );
    }

    /// From `ReleaseStoredBallotTests.test_the_channel_check_reads_every_row_of_the_election`.
    #[test]
    fn the_channel_check_reads_every_row_of_the_election() {
        if !as_product("the_channel_check_reads_every_row_of_the_election", RELEASE) {
            return;
        }
        let (rows, _http) = release_stack(release_rows()[..2].to_vec());
        passes(&run_with_ctx(move |ctx| {
            let mut library = release_library();
            library.check_stored_channels(ctx, "ONLINE")?;
            rows.lock().unwrap().cast_votes = Json::Array(release_rows()[..3].to_vec());
            fails_with(
                library.check_stored_channels(ctx, "ONLINE"),
                "Voting channel of the stored ballots",
            );
            Ok(())
        }));
    }

    /// From `ReleaseStoredBallotTests.test_ovcs_has_no_administrator_cast_votes`.
    #[test]
    fn ovcs_has_no_administrator_cast_votes() {
        if !as_product("ovcs_has_no_administrator_cast_votes", OVCS) {
            return;
        }
        fails_with(
            release_library().admin_cast_votes(None).map(|_| ()),
            "OVCS has no sequent_backend_cast_vote",
        );
    }

    /// From `ReleaseStoredBallotTests.test_release_keeps_one_area_for_early_voting`.
    #[test]
    fn release_keeps_one_area_for_early_voting() {
        if !as_product("release_keeps_one_area_for_early_voting", RELEASE) {
            return;
        }
        passes(&run_with_ctx(|ctx| {
            let mut library = BatteryElection {
                document: json!({"areas": [{"id": "a"}], "area_contests": [{"id": "l"}]}),
                ..release_library()
            };
            library.add_early_voting_area(ctx)?;
            assert_eq!(library.document["areas"].as_array().unwrap().len(), 1);
            Ok(())
        }));
    }

    // FailedImportCauseTests: Python mocked `import_refusal_reports`; here the
    // refusal's message "message" does not report the reason, so a check that
    // delegates to it fails, and one that does not passes.

    fn refused(code: &str) -> BatteryElection {
        BatteryElection {
            last_outcome: Some(Outcome::new("Import", false, code, "message")),
            ..BatteryElection::default()
        }
    }

    const CAUSE: &str = "unknown variant `sometimes`";

    /// From `FailedImportCauseTests.test_ovcs_reads_the_cause_of_the_failed_step`.
    #[test]
    fn ovcs_reads_the_cause_of_the_failed_step() {
        if !as_product("ovcs_reads_the_cause_of_the_failed_step", OVCS) {
            return;
        }
        passes(&run_with_ctx(|ctx| {
            fails_with(
                refused("import-refused").failed_import_task_cause(ctx, CAUSE),
                "The refusal does not report 'unknown variant `sometimes`'",
            );
            let reported = BatteryElection {
                last_outcome: Some(Outcome::new(
                    "Import",
                    false,
                    "import-refused",
                    &format!("Error: {CAUSE}"),
                )),
                ..BatteryElection::default()
            };
            reported.failed_import_task_cause(ctx, CAUSE)
        }));
    }

    /// From `FailedImportCauseTests.test_release_has_no_cause_to_read_but_needs_a_refused_import`.
    #[test]
    fn release_has_no_cause_to_read_but_needs_a_refused_import() {
        if !as_product(
            "release_has_no_cause_to_read_but_needs_a_refused_import",
            RELEASE,
        ) {
            return;
        }
        passes(&run_with_ctx(|ctx| {
            refused("import-refused").failed_import_task_cause(ctx, CAUSE)?;
            fails_with(
                refused("").failed_import_task_cause(ctx, CAUSE),
                "No import was refused in this case",
            );
            Ok(())
        }));
    }

    /// Whether scan-artifacts refuses to publish `text` when the OVCS signer
    /// database password is `electoral_log`.
    fn scan_refuses(text: &str) -> bool {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("output.txt"), text).unwrap();
        let secrets = crate::tools::scan_artifacts::Secrets::from([(
            "electoral_log".to_string(),
            "ELECTORAL_LOG_PG_PASSWORD".to_string(),
        )]);
        !crate::tools::scan_artifacts::findings(directory.path(), &secrets, &Default::default())
            .is_empty()
    }

    /// From `ImportRefusalTests.test_only_the_complete_matched_reason_is_logged`.
    #[test]
    fn only_the_complete_matched_reason_is_logged() {
        let reason = "'robot-signer' is not a valid electoral_log_signer_policy";
        // The last copy of the field used to be clipped at character 500.
        let reply = format!("{:x<474} electoral_log_signer_policy", format!("{reason} "));
        assert!(scan_refuses(&reply[..500]));
        let shared = Arc::new(Mutex::new(String::new()));
        let mismatch = shared.clone();
        passes(&run_with_ctx(move |ctx| {
            let election = BatteryElection {
                last_outcome: Some(Outcome::new("Import", false, "import-refused", &reply)),
                ..BatteryElection::default()
            };
            election.import_refusal_reports(ctx, reason)?;
            let failure = election
                .import_refusal_reports(ctx, "a different refusal")
                .expect_err("not reported");
            assert!(failure.message.contains("does not report"));
            *mismatch.lock().unwrap() = failure.message;
            Ok(())
        }));
        let mismatch = shared.lock().unwrap().clone();
        assert!(mismatch.contains(reason), "{mismatch}");
        assert!(!scan_refuses(&mismatch));
        // The one line the match logs.
        assert!(!scan_refuses(&format!(
            "Matched the import refusal: {reason}"
        )));
    }

    // ----- SealWaitTests ---------------------------------------------------------------------

    fn seal_stack(policy: &str, contests: Json, seals: Json) -> (Shared, FakeHttp) {
        let shared: Shared = Arc::new(Mutex::new(Rows {
            presentation: json!({"ballot_box_seal_policy": policy}),
            styles: vec![json!({"election_id": "e1", "area_id": "a1", "contests": contests})],
            seals,
            ..Rows::default()
        }));
        let http = serve(&shared);
        (shared, http)
    }

    fn seal_library() -> BatteryElection {
        BatteryElection {
            event: Some("event".into()),
            ..BatteryElection::default()
        }
    }

    fn wait(timeout: u64) -> Result<(), Failure> {
        let result = Arc::new(Mutex::new(None));
        let kept = result.clone();
        let outcome = run_with_ctx(move |ctx| {
            *kept.lock().unwrap() = Some(seal_library().wait_for_ballot_box_seals(ctx, timeout));
            Ok(())
        });
        passes(&outcome);
        let result = result.lock().unwrap().take();
        result.unwrap()
    }

    /// From `SealWaitTests.test_an_event_that_does_not_seal_never_waits`.
    #[test]
    fn an_event_that_does_not_seal_never_waits() {
        if !as_product("an_event_that_does_not_seal_never_waits", OVCS) {
            return;
        }
        let (_rows, http) = seal_stack(DO_NOT_SEAL, json!([{}]), json!([]));
        wait(600).unwrap();
        assert!(!http
            .queries()
            .iter()
            .any(|query| query.contains("sequent_backend_ballot_box_seal")));
    }

    /// From `SealWaitTests.test_seal_at_close_waits_for_every_published_box_on_the_board`.
    #[test]
    fn seal_at_close_waits_for_every_published_box_on_the_board() {
        if !as_product(
            "seal_at_close_waits_for_every_published_box_on_the_board",
            OVCS,
        ) {
            return;
        }
        let (rows, _http) = seal_stack(
            "seal-at-close",
            json!([{}]),
            json!([{"election_id": "e1", "area_id": "a1", "status": "published"}]),
        );
        wait(1).unwrap();
        rows.lock().unwrap().seals =
            json!([{"election_id": "e1", "area_id": "a1", "status": "sealed"}]);
        fails_with(wait(0), "Last observed seals were ['sealed'].");
    }

    /// From `SealWaitTests.test_only_fully_acclaimed_styles_have_no_ballot_box`.
    #[test]
    fn only_fully_acclaimed_styles_have_no_ballot_box() {
        if !as_product("only_fully_acclaimed_styles_have_no_ballot_box", OVCS) {
            return;
        }
        let (rows, _http) = seal_stack("seal-at-close", json!([{"is_acclaimed": true}]), json!([]));
        wait(1).unwrap();
        rows.lock().unwrap().styles[0]["contests"] =
            json!([{"is_acclaimed": true}, {"is_acclaimed": false}]);
        fails_with(wait(0), "Last observed seals were ['absent'].");
    }

    /// A box's state is its latest seal row, read oldest first: a seal that failed and
    /// was then published again leaves the box published.
    #[test]
    fn each_box_is_read_at_its_latest_seal() {
        if !as_product("each_box_is_read_at_its_latest_seal", OVCS) {
            return;
        }
        let (rows, http) = seal_stack(
            "seal-at-close",
            json!([{}]),
            json!([{"election_id": "e1", "area_id": "a1", "status": "failed", "failure_reason": "first try"},
                   {"election_id": "e1", "area_id": "a1", "status": "published"}]),
        );
        wait(1).unwrap();
        assert!(http
            .queries()
            .iter()
            .any(|query| query.contains("sequent_backend_ballot_box_seal")
                && query.contains("order_by: {created_at: asc}")));
        rows.lock().unwrap().seals = json!([{"election_id": "e1", "area_id": "a1", "status": "published"},
                   {"election_id": "e1", "area_id": "a1", "status": "failed", "failure_reason": "later"}]);
        fails_with(wait(1), "seal failed: later");
    }

    /// An event that seals its boxes but has no published ballot style fails at once,
    /// instead of passing with no seal checked.
    #[test]
    fn no_published_style_fails_the_seal_wait() {
        if !as_product("no_published_style_fails_the_seal_wait", OVCS) {
            return;
        }
        let (rows, http) = seal_stack("seal-at-close", json!([{}]), json!([]));
        rows.lock().unwrap().styles.clear();
        fails_with(wait(600), "No ballot style is published");
        assert!(!http
            .queries()
            .iter()
            .any(|query| query.contains("sequent_backend_ballot_box_seal")));
    }

    /// From `SealWaitTests.test_release_has_no_seals_to_wait_for`.
    #[test]
    fn release_has_no_seals_to_wait_for() {
        if !as_product("release_has_no_seals_to_wait_for", RELEASE) {
            return;
        }
        let (_rows, http) = seal_stack("seal-at-close", json!([{}]), json!([]));
        wait(600).unwrap();
        assert_eq!(http.requests().len(), 0);
    }

    /// From `SealWaitTests.test_a_failed_seal_fails_the_case`.
    #[test]
    fn a_failed_seal_fails_the_case() {
        if !as_product("a_failed_seal_fails_the_case", OVCS) {
            return;
        }
        let (_rows, _http) = seal_stack(
            "seal-at-close",
            json!([{}]),
            json!([{"election_id": "e1", "area_id": "a1", "status": "failed",
                    "failure_reason": "synthetic"}]),
        );
        fails_with(wait(1), "seal failed: synthetic");
    }

    /// The public "Locate your ballot" route takes no credentials: the
    /// lookup sends the four IDs and nothing else, and reads `status`.
    #[test]
    fn the_public_ballot_lookup_posts_the_ids_without_credentials() {
        let http = FakeHttp::serve(|request: &crate::test_support::Request| {
            let found = request.json()["ballot_id"] == json!("ab".repeat(32));
            match request.path.as_str() {
                "/api/public/locate-ballot" if found => (200, r#"{"status":"found"}"#.to_string()),
                "/api/public/locate-ballot" => (200, r#"{"status":"not-found"}"#.to_string()),
                _ => (404, String::new()),
            }
        });
        let look = |ballot: &str| public_ballot_lookup(&http.base, "t", "e", "x", ballot);
        assert_eq!(look(&"ab".repeat(32)).unwrap(), "found");
        assert_eq!(look(UNKNOWN_BALLOT_ID).unwrap(), "not-found");
        let sent = &http.requests()[0];
        assert_eq!(
            sent.json(),
            json!({"tenant_id": "t", "election_event_id": "e", "election_id": "x",
                   "ballot_id": "ab".repeat(32)})
        );
        assert!(sent.header("Authorization").is_none());
        let refused = FakeHttp::serve(|_: &crate::test_support::Request| {
            (400, r#"{"message":"Invalid request"}"#.to_string())
        });
        let failure = public_ballot_lookup(&refused.base, "t", "e", "x", "z").unwrap_err();
        assert!(
            failure.message.contains("answered 400"),
            "{}",
            failure.message
        );
    }
}
