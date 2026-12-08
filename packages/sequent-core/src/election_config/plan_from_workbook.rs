// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Reading a [`Workbook`] back as a [`Blueprint`].
//!
//! The inverse of [`super::architect::to_workbook`], and the reason the wizard can
//! open a spreadsheet at all. One file rather than several, because it is the
//! mirror of one function: splitting it would put the two halves of a single
//! mapping in two places, and the failure mode of that is a column somebody added
//! to the writer and forgot here — which the round-trip test exists to catch and
//! could not if the halves drifted apart quietly.
//!
//! **Every error is collected, never returned early.** A workbook with four hundred
//! problems is the normal case for a first attempt, and the screen that shows them
//! groups by tab and by kind. A reader that stopped at the first would make that
//! screen pointless and turn one afternoon's fixing into four hundred rounds.
//!
//! **What cannot come back exactly**, all of it behaviour-preserving:
//!
//! - The Contests sheet carries *resolved* behaviour — event defaults, then the
//!   election's shared set or the contest's own overrides, flattened by
//!   `resolve`. Read back, every contest carries its values explicitly. The ballot
//!   behaves identically; the plan is shaped differently, and `blueprint.json`
//!   remains the record of which level a value was set at.
//! - A contest on every area was written as one row per area, and comes back as an
//!   explicit list rather than the empty "all of them".
//! - A plan with no areas emitted the synthesised `all-voters`, which comes back as
//!   a real area.
//! - **A missing translation becomes a real one.** `Translated::get` falls back to
//!   English on purpose — a blank is never the right answer for a candidate's name
//!   — so the writer fills every language column, and reading them back
//!   materialises the fallback as text. A plan with an English-only candidate comes
//!   back with that name in every language. Every screen and every ballot shows
//!   exactly what it showed before; only the plan's shape differs.
//! - A small PNG can be supplied inline in a candidate's image_data_url column.
//!   Other attachments use the plan's file workflow rather than workbook cells.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::election_config::architect::{
    Blueprint, Contact, IvrPhase, MessageKind, MessageSchedule, Milestone,
    PlannedArea, PlannedCandidate, PlannedContest, PlannedElection, PlannedIvr,
    PlannedMaterial, PlannedMessage, PlannedVoter, Translated, Trustee,
    VotingChannelSet, BLUEPRINT_VERSION,
};
use crate::election_config::architect::{PlannedReport, REPORT_SHEET_COLUMNS};
use crate::election_config::emit::MULTI_VALUE_SEPARATOR;
use crate::election_config::paths::cell_text;
use crate::election_config::policy::{
    Behaviour, LayoutPatch, Overrides, PolicyPatch, PolicyValue, TallyPatch,
};
use crate::election_config::problem::{Code, Problem, Report};
use crate::election_config::report::{ReportFormat, ReportType};
use crate::election_config::schedule_scope::{
    has_scope, resolve_rows, ScheduleTarget,
};
use crate::election_config::sheet::SHEET_REPORTS;
use crate::election_config::sheet::{Origin, Row, Sheet, Workbook};
use crate::election_config::time::Timestamp;
use crate::types::ceremonies::CeremoniesPolicy;
use crate::types::scheduled_event::EventProcessors;
use std::str::FromStr;

/// A plan read out of a workbook, and anything odd about it.
#[derive(Debug, Clone)]
pub struct ReadPlan {
    pub plan: Blueprint,
    /// Warnings only. Errors come back as `Err(Report)`.
    pub report: Report,

    /// The Voters sheet, as a census beside the plan rather than inside it.
    ///
    /// A workbook is the one door that always carried its members in the same
    /// file, so this is where they land now that a plan has nowhere to put them.
    pub sources: crate::election_config::sources::Sources,
}

/// Sheets the wizard has no screens for, carried rather than interpreted.
const PLATFORM_SHEETS: &[&str] = &[
    "parameters",
    "adminusers",
    "permissions",
    "templates",
    "reports",
    // The ERT event's synthetic roster, carried whole to the build, which
    // writes it as the ERT census member. Whether there is an ERT event is the
    // plan's companion policy, never this sheet.
    super::sheet::SHEET_ERT_VOTERS,
];

/// Read a workbook as a plan.
///
/// Errors come back as `Err(Report)` and warnings ride in [`ReadPlan::report`] —
/// the same split [`super::build::build`] makes, so the wizard and the janitor
/// treat a bad document the same way.
pub fn plan_from_workbook(workbook: &Workbook) -> Result<ReadPlan, Report> {
    super::demo_credentials::reject_ordinary_credentials(workbook.sheets())?;
    super::portable_messaging::validate_workbook_sheets(
        workbook.sheets(),
        None,
    )
    .map_err(Report::from_problem)?;
    let mut report = Report::default();
    let mut plan = Blueprint {
        version: BLUEPRINT_VERSION,
        ..Blueprint::default()
    };

    // The event row as the build reads it, presentation whole and all.
    let event = event_row(workbook);
    read_event(workbook, event.as_ref(), &mut plan, &mut report);
    plan.keycloak_messages = read_login_texts(workbook);

    // The ballot's rows as the build reads them, presentations spread.
    let entities = entity_sheets(workbook);
    let areas = read_areas(&entities, &mut report);
    let (mut elections, by_election) = read_elections(&entities, &mut report);
    let by_contest =
        read_contests(&entities, &mut elections, &by_election, &mut report);
    read_candidates(&entities, &mut elections, &by_contest, &mut report);
    read_area_contests(
        workbook,
        &areas,
        &mut elections,
        &by_contest,
        &mut report,
    );

    plan.areas = areas;
    plan.elections = elections;
    hoist_common_behaviour(&mut plan);
    let voters = read_voters(workbook, &plan.areas, &mut report);
    plan.materials = read_materials(workbook, &plan.languages, &mut report);

    read_schedule(workbook, &mut plan, &mut report);
    read_ceremony(workbook, &mut plan, &mut report);
    plan.messages = read_messages(workbook, &mut report);
    let (message_templates, problems) =
        super::message_templates::read(workbook);
    plan.message_templates = message_templates;
    for problem in problems {
        report.push(problem);
    }
    plan.contacts = read_contacts(workbook);
    plan.trustees = read_trustees(workbook);
    plan.notes = read_notes(workbook);
    match super::signing_sheet::PlannedSigning::from_workbook(workbook) {
        Ok(signing) => {
            if let Some(problem) = signing.receiver_notice("SigningRules") {
                report.push(problem);
            }
            plan.signing = signing;
        }
        Err(problems) => {
            for problem in problems {
                report.push(problem);
            }
        }
    }
    // The delivery project plan: absent tab, absent plan; a header-only tab,
    // an explicit empty one. Every bad row is reported against its cell.
    match super::project_tasks::from_workbook(workbook) {
        Ok(tasks) => plan.project_tasks = tasks,
        Err(problems) => {
            for problem in problems {
                report.push(problem);
            }
        }
    }
    let (reports, platform) =
        lift_reports(without_read_parameters(carried(workbook)));
    plan.reports = reports;
    plan.platform.extend(platform);
    if let Err(problem) = super::messaging_config::from_plan(&plan) {
        report.push(problem);
    }

    if report.has_errors() {
        return Err(report);
    }
    carry_unread_columns(&entities, event.as_ref(), &mut plan);
    // After, because carry_unread_columns replaces the event's columns.
    carry_ballot_identity(event.as_ref(), &mut plan);
    Ok(ReadPlan {
        sources: crate::election_config::sources::Sources {
            census: (!voters.is_empty()).then(|| {
                std::sync::Arc::new(
                    crate::election_config::sources::VecCensus::new(voters),
                )
                    as std::sync::Arc<
                        dyn crate::election_config::sources::CensusSource,
                    >
            }),
            ..Default::default()
        },
        plan,
        report,
    })
}

// -- saying what is wrong ------------------------------------------------------

/// Every complaint goes through here, so none can be raised without its cell.
///
/// The same discipline `Builder::problem` enforces on the other side: a locator
/// that is optional at the call site is a locator somebody forgets, and the screen
/// that groups these by tab then has a bucket labelled "somewhere".
fn refuse(
    report: &mut Report,
    row: &Row,
    column: &str,
    code: Code,
    message: impl Into<String>,
) {
    let origin = row.origin(Some(column));
    report.push(Problem::error(code, origin.to_string(), message).at(&origin));
}

fn warn_about(
    report: &mut Report,
    row: &Row,
    column: &str,
    message: impl Into<String>,
) {
    let origin = row.origin(Some(column));
    report.push(
        Problem::warning(Code::InvalidValue, origin.to_string(), message)
            .at(&origin),
    );
}

// -- reading cells -------------------------------------------------------------

/// A cell as text, whatever it is.
///
/// Not `Row::text`, which answers only for a string: a `key | value` sheet holds a
/// threshold as a *number*, and the ceremony's offset likewise, so reading only
/// strings there finds an empty cell and complains that `''` is not a number of
/// trustees. `cell_text` is the writer's own rendering, which makes this pair
/// symmetrical rather than nearly so.
fn text(row: &Row, column: &str) -> String {
    match row.get(column) {
        None => String::new(),
        Some(Value::String(value)) => value.trim().to_string(),
        Some(other) => cell_text(other, false),
    }
}

pub(super) fn flag(row: &Row, column: &str) -> Option<bool> {
    match row.get(column) {
        Some(Value::Bool(value)) => Some(*value),
        Some(Value::String(value)) => {
            match value.trim().to_lowercase().as_str() {
                "true" | "yes" | "1" | "x" => Some(true),
                "false" | "no" | "0" => Some(false),
                _ => None,
            }
        }
        Some(Value::Number(value)) => Some(value.as_i64() != Some(0)),
        _ => None,
    }
}

/// An area's `presentation.allow_early_voting`, as either writer spells it.
///
/// `to_workbook` writes the platform's own words, `allow_early_voting` or
/// `no_early_voting`, because that is what the bundle carries. Reading only a
/// yes/no here turned every area that allowed early voting into one that did not
/// on the way back, so a round trip through the workbook quietly closed the
/// early-voting channel for everybody.
fn early_voting(row: &Row) -> bool {
    const COLUMN: &str = "presentation.allow_early_voting";
    match text(row, COLUMN).as_str() {
        crate::election_config::validate::ALLOW_EARLY_VOTING => true,
        crate::election_config::validate::NO_EARLY_VOTING => false,
        _ => flag(row, COLUMN).unwrap_or(false),
    }
}

fn whole(row: &Row, column: &str) -> Option<i64> {
    match row.get(column) {
        Some(Value::Number(value)) => value.as_i64(),
        Some(Value::String(value)) => value.trim().parse().ok(),
        _ => None,
    }
}

/// The i18n columns for one field, gathered back into a `Translated`.
fn translated(row: &Row, prefix: &str, field: &str) -> Translated {
    let mut by_language = BTreeMap::new();
    for (header, value) in &row.cells {
        let wanted = format!("{prefix}.i18n.");
        let Some(rest) = header.strip_prefix(&wanted) else {
            continue;
        };
        let Some((language, name)) = rest.split_once('.') else {
            continue;
        };
        if name != field {
            continue;
        }
        if let Value::String(text) = value {
            if !text.trim().is_empty() {
                by_language.insert(language.to_string(), text.clone());
            }
        }
    }
    // The same text inside a language's whole object, which is how an export's
    // `presentation.i18n.<lang>` arrives when its portal keys are dotted. A
    // column of its own wins.
    for (language, keys) in i18n_objects(row, prefix) {
        if let Some(Value::String(text)) = keys.get(field) {
            if !text.trim().is_empty() {
                by_language.entry(language).or_insert_with(|| text.clone());
            }
        }
    }
    Translated { by_language }
}

/// The `<prefix>.i18n.<lang>` cells that hold a language's texts as one JSON
/// object, by language.
fn i18n_objects(
    row: &Row,
    prefix: &str,
) -> Vec<(String, serde_json::Map<String, Value>)> {
    let wanted = format!("{prefix}.i18n.");
    row.cells
        .iter()
        .filter_map(|(header, value)| {
            let language = header.strip_prefix(&wanted)?;
            match value {
                Value::Object(keys) if !language.contains('.') => {
                    Some((language.to_string(), keys.clone()))
                }
                _ => None,
            }
        })
        .collect()
}

/// An event's portal texts: the keys of its per-language objects other than
/// the ones the plan reads as fields of its own, which the wizard edits there.
fn portal_texts(row: &Row) -> BTreeMap<String, BTreeMap<String, String>> {
    const FIELDS: [&str; 5] = [
        "name",
        "description",
        "alias",
        "materialsTitle",
        "materialsSubtitle",
    ];
    i18n_objects(row, "presentation")
        .into_iter()
        .map(|(language, keys)| {
            let texts = keys
                .into_iter()
                .filter(|(key, _)| !FIELDS.contains(&key.as_str()))
                .filter_map(|(key, value)| match value {
                    Value::String(text) => Some((key, text)),
                    _ => None,
                })
                .collect::<BTreeMap<_, _>>();
            (language, texts)
        })
        .filter(|(_, texts)| !texts.is_empty())
        .collect()
}

// -- the event's presentation --------------------------------------------------

/// The Parameters key that replaces the event's whole presentation, and the
/// prefix of the keys that set one path inside it (`build.rs`,
/// `parameter_patches("election_event.")`).
const PRESENTATION_PARAMETER: &str = "election_event.presentation";

/// The Parameters prefix of the sign-in page's wording, one row per locale and
/// key, which `keycloak_message_rows` writes from `Blueprint::keycloak_messages`.
const LOGIN_TEXTS_PARAMETER: &str = "keycloak_event_realm.localizationTexts.";

/// The Parameters sheet's rows as `(key, value)`, in sheet order.
fn parameters(workbook: &Workbook) -> Vec<(String, Value)> {
    workbook
        .rows(super::sheet::SHEET_PARAMETERS)
        .iter()
        .filter_map(|row| {
            let key = row.text("key")?.trim().to_string();
            let value = row.get("value").filter(|value| !blank(value))?;
            Some((key, value.clone()))
        })
        .collect()
}

/// The path inside the presentation a Parameters key sets: `Some("")` for the
/// whole of it, `None` for a key about something else.
fn presentation_path(key: &str) -> Option<&str> {
    let rest = key.strip_prefix(PRESENTATION_PARAMETER)?;
    if rest.is_empty() {
        return Some("");
    }
    rest.strip_prefix('.').filter(|path| !path.is_empty())
}

/// A JSON object held as text, which is how a cell the reader did not coerce
/// carries one.
fn as_object(value: &Value) -> Option<Value> {
    match value {
        Value::Object(_) => Some(value.clone()),
        Value::String(text) => serde_json::from_str::<Value>(text.trim())
            .ok()
            .filter(Value::is_object),
        _ => None,
    }
}

/// The event's row with its presentation in the dotted columns the plan reads.
///
/// A workbook keeps the event's display settings as one JSON `presentation`
/// cell (the demo workbook's `ElectionEvent!B2:L2`), and may replace it whole
/// from Parameters (`election_event.presentation`, applied after the row, see
/// meta#15573). The readers below look up `presentation.language_conf.…`,
/// `presentation.css` and the rest one column each, so an event whose
/// presentation arrived as an object opened with no languages, no CSS, no logo
/// and no portal wording, and the build then restored them from the carried
/// cell. Spreading the presentation the build applies into those columns makes
/// the wizard show what the build makes.
///
/// `presentation.i18n.<lang>` stays one object per language: its keys are
/// dotted (`votingPortal:breadcrumbSteps.electionList`), and the readers take
/// it whole. A column the row states on its own wins over the object, as it
/// does in the build, which applies it later.
fn event_row(workbook: &Workbook) -> Option<Row> {
    let mut row = workbook.rows("electionevent").first()?.clone();

    let mut whole: Option<Value> = None;
    let mut at = row
        .cells
        .iter()
        .position(|(header, _)| header == "presentation");
    if let Some(index) = at {
        whole = as_object(&row.cells[index].1);
    }
    let mut patches: Vec<(String, Value)> = Vec::new();
    for (key, value) in parameters(workbook) {
        match presentation_path(&key) {
            None => {}
            Some("") => {
                // The build replaces the presentation the row made, its own
                // dotted columns included, and any path set before this one.
                let Some(object) = as_object(&value) else {
                    continue;
                };
                whole = Some(object);
                patches.clear();
                row.cells
                    .retain(|(header, _)| !header.starts_with("presentation."));
                at = row
                    .cells
                    .iter()
                    .position(|(header, _)| header == "presentation");
            }
            Some(path) => {
                patches.push((format!("presentation.{path}"), value));
            }
        }
    }

    if let Some(whole) = whole {
        spread_into(&mut row, at, &whole, Languages::Whole);
    }
    for (path, value) in patches {
        row.cells.retain(|(header, _)| header != &path);
        row.cells.push((path, value));
    }
    Some(row)
}

/// How a presentation's `i18n.<lang>` objects become columns.
#[derive(Clone, Copy, PartialEq)]
enum Languages {
    /// One object per language. The event's: its portal keys are dotted
    /// (`votingPortal:breadcrumbSteps.electionList`) and are read whole.
    Whole,
    /// One column per text, `presentation.i18n.<lang>.<field>`, when no key of
    /// that language has a dot: an election's, contest's or candidate's
    /// `name`, `alias` and `description`, which the plan reads, or carries,
    /// one column each.
    Spread,
}

/// Replace the row's `presentation` object cell, at `at`, by its leaves as
/// dotted columns. A column the row states on its own is kept and wins, as it
/// does in the build, which applies it after the object.
fn spread_into(
    row: &mut Row,
    at: Option<usize>,
    whole: &Value,
    languages: Languages,
) {
    let mut spread = Vec::new();
    spread_presentation("presentation", whole, languages, &mut spread);
    spread.retain(|(path, _)| row.get(path).is_none());
    let index = at.unwrap_or(row.cells.len());
    row.cells.retain(|(header, _)| header != "presentation");
    let index = index.min(row.cells.len());
    row.cells.splice(index..index, spread);
}

/// An entity row with its `presentation` object cell spread into the dotted
/// columns the plan reads; any other row as it was.
fn spread_entity(row: &Row) -> Row {
    let mut row = row.clone();
    let at = row
        .cells
        .iter()
        .position(|(header, _)| header == "presentation");
    if let Some(whole) = at.and_then(|index| as_object(&row.cells[index].1)) {
        spread_into(&mut row, at, &whole, Languages::Spread);
    }
    row
}

/// The ballot's sheets with each row's presentation spread, as
/// [`event_row`] does for the event.
///
/// A companion workbook keeps an election's, contest's or candidate's display
/// settings as one JSON `presentation` cell too: its names in every language
/// among them. Read only from columns, an election came back with its English
/// name alone and wrote the English one into every other language.
///
/// Only these sheets are copied: the census can be large, and is read from
/// the workbook as it is.
fn entity_sheets(workbook: &Workbook) -> Workbook {
    let sheets = ["elections", "contests", "candidates", "areas"]
        .into_iter()
        .filter_map(|key| workbook.sheet(key))
        .map(|sheet| Sheet {
            rows: sheet.rows.iter().map(spread_entity).collect(),
            ..sheet.clone()
        })
        .collect();
    Workbook::new(sheets).unwrap_or_default()
}

/// One object's leaves as dotted columns, `prefix` first.
///
/// An object whose keys have dots of their own is kept whole, since no column
/// could name its leaves; so is each language under `i18n` unless
/// `languages` says to spread it.
fn spread_presentation(
    prefix: &str,
    value: &Value,
    languages: Languages,
    out: &mut Vec<(String, Value)>,
) {
    let dotless = |map: &serde_json::Map<String, Value>| {
        map.keys().all(|key| !key.contains('.'))
    };
    match value {
        Value::Null => {}
        Value::Object(map) if prefix.ends_with(".i18n") => {
            for (language, texts) in map {
                let column = format!("{prefix}.{language}");
                match texts {
                    Value::Null => {}
                    Value::Object(keys)
                        if languages == Languages::Spread && dotless(keys) =>
                    {
                        for (key, text) in keys {
                            if !text.is_null() {
                                out.push((
                                    format!("{column}.{key}"),
                                    text.clone(),
                                ));
                            }
                        }
                    }
                    other => out.push((column, other.clone())),
                }
            }
        }
        Value::Object(map) if !map.is_empty() && dotless(map) => {
            for (key, value) in map {
                spread_presentation(
                    &format!("{prefix}.{key}"),
                    value,
                    languages,
                    out,
                );
            }
        }
        other => out.push((prefix.to_string(), other.clone())),
    }
}

/// The sign-in page's wording, from the Parameters rows that set it.
///
/// The writer puts `Blueprint::keycloak_messages` there, so reading them back
/// is what lets the wizard's Login Page tabs show the workbook's wording and
/// its login CSS. The CSS is stored escaped for `MessageFormat`; the plan holds
/// it as a browser receives it, and the writer escapes it again.
fn read_login_texts(
    workbook: &Workbook,
) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut texts: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for (key, value) in parameters(workbook) {
        let Some((locale, name)) = key
            .strip_prefix(LOGIN_TEXTS_PARAMETER)
            .and_then(|rest| rest.split_once('.'))
        else {
            continue;
        };
        if locale.trim().is_empty() || name.trim().is_empty() {
            continue;
        }
        let text = match &value {
            Value::String(text) => text.clone(),
            other => cell_text(other, false),
        };
        let text = if name.trim() == super::branding::LOGIN_CUSTOM_CSS_KEY {
            super::branding::unescape_message_format(&text)
        } else {
            text
        };
        texts
            .entry(locale.trim().to_string())
            .or_default()
            .insert(name.trim().to_string(), text);
    }
    texts
}

/// Whether a Parameters row says something the plan has read into fields of
/// its own.
fn read_parameter(key: &str) -> bool {
    presentation_path(key).is_some()
        || key
            .strip_prefix(LOGIN_TEXTS_PARAMETER)
            .and_then(|rest| rest.split_once('.'))
            .is_some_and(|(locale, name)| {
                !locale.trim().is_empty() && !name.trim().is_empty()
            })
}

/// The carried sheets less the Parameters rows the plan now holds.
///
/// Kept, `election_event.presentation` would replace the presentation the
/// wizard edited when the package is built, and the sign-in wording would be
/// written twice. The plan writes both back, so nothing is lost.
fn without_read_parameters(sheets: Vec<Sheet>) -> Vec<Sheet> {
    sheets
        .into_iter()
        .filter_map(|mut sheet| {
            if sheet.key != super::sheet::SHEET_PARAMETERS {
                return Some(sheet);
            }
            sheet.rows.retain(|row| {
                row.get("value").is_none_or(blank)
                    || !row
                        .text("key")
                        .is_some_and(|key| read_parameter(key.trim()))
            });
            (!sheet.rows.is_empty()).then_some(sheet)
        })
        .collect()
}

// -- the sheets ----------------------------------------------------------------

fn read_event(
    workbook: &Workbook,
    event: Option<&Row>,
    plan: &mut Blueprint,
    report: &mut Report,
) {
    let rows = workbook.rows("electionevent");
    let Some(row) = event else {
        // No row to point at, but there is a tab — which is what the screen
        // groups by, so a sheet-level complaint still belongs somewhere rather
        // than in a bucket labelled "somewhere".
        report.push(
            Problem::error(
                Code::MissingField,
                "sheet 'ElectionEvent'",
                "a configuration needs an ElectionEvent sheet with one row in it",
            )
            .at(&Origin::sheet("ElectionEvent")),
        );
        return;
    };
    if rows.len() > 1 {
        warn_about(
            report,
            &rows[1],
            "external_id",
            "only the first ElectionEvent row is read; the rest are ignored",
        );
    }

    plan.external_id = text(row, "external_id");
    if plan.external_id.is_empty() {
        refuse(
            report,
            row,
            "external_id",
            Code::MissingField,
            "the election event needs an external_id: every generated \
             identifier is derived from it",
        );
    }

    plan.name = translated(row, "presentation", "name");
    plan.description = translated(row, "presentation", "description");

    plan.languages =
        match row.get("presentation.language_conf.enabled_language_codes") {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect(),
            Some(Value::String(one)) if !one.trim().is_empty() => {
                vec![one.trim().to_string()]
            }
            _ => Vec::new(),
        };
    let default_language =
        text(row, "presentation.language_conf.default_language_code");
    plan.default_language =
        (!default_language.is_empty()).then_some(default_language);
    let detection =
        text(row, "presentation.language_conf.language_detection_policy");
    plan.language_detection_policy =
        (!detection.is_empty()).then_some(detection);

    plan.elections_order = text(row, "presentation.elections_order");
    plan.show_cast_vote_logs = text(row, "presentation.show_cast_vote_logs");

    plan.voting_channels = VotingChannelSet {
        online: flag(row, "voting_channels.online").unwrap_or(true),
        kiosk: flag(row, "voting_channels.kiosk").unwrap_or(false),
        telephone: flag(row, "voting_channels.telephone").unwrap_or(false),
        early_voting: flag(row, "voting_channels.early_voting")
            .unwrap_or(false),
    };

    let logo_url = text(row, "presentation.logo_url");
    plan.logo_url = (!logo_url.is_empty()).then_some(logo_url);
    // The *name* of a logo file, with no bytes behind it. Said out loud rather
    // than dropped silently: somebody who rebuilds from this workbook alone gets
    // an election event with no logo, and would otherwise find out by looking.
    let logo_file = text(row, "presentation.logo_file");
    if !logo_file.is_empty() {
        warn_about(
            report,
            row,
            "presentation.logo_file",
            format!(
                "'{logo_file}' names an image this file cannot carry. Choose it \
                 again on the Election Event screen, or the build has no logo."
            ),
        );
    }

    plan.skip_election_list = flag(row, "presentation.skip_election_list");
    plan.show_user_profile = flag(row, "presentation.show_user_profile");
    plan.materials_activated = flag(row, "presentation.materials.activated");
    plan.materials_title = translated(row, "presentation", "materialsTitle");
    plan.materials_subtitle =
        translated(row, "presentation", "materialsSubtitle");
    plan.ivr = read_ivr(row);
    plan.ivr_prompt = ivr_prompt_of(row);
    plan.css = text(row, "presentation.css");
    plan.i18n = portal_texts(row);
    // What the Admin Portal's ceremony screens follow. A Ceremony sheet, read
    // later, says it again for the wizard and wins.
    let ceremonies = text(row, "presentation.ceremonies_policy");
    if !ceremonies.is_empty() {
        match ceremonies.parse::<CeremoniesPolicy>() {
            Ok(policy) => plan.ceremony_policy = policy,
            Err(_) => warn_about(
                report,
                row,
                "presentation.ceremonies_policy",
                format!(
                    "'{ceremonies}' is not a way to run a ceremony; the \
                     ceremony is manual"
                ),
            ),
        }
    }
    plan.annotations = annotations_of(row);
}

/// The entity sheets whose rows the plan reads field by field.
const ENTITY_SHEETS: [&str; 5] = [
    "electionevent",
    "elections",
    "contests",
    "candidates",
    "areas",
];

/// The event's identity mode, carried whatever else happens.
///
/// A reopened event states its mode on the ElectionEvent row
/// (`presentation.ballot_identity`, see `plan_from_event`), and a workbook made
/// from it carries no base export. [`carry_unread_columns`] carries nothing
/// when the writer refuses some other part of the plan, and the build would
/// then make a legacy event pseudonymous. Identity is immutable, so this one
/// column is kept on its own.
fn carry_ballot_identity(event: Option<&Row>, plan: &mut Blueprint) {
    const COLUMN: &str = "presentation.ballot_identity";
    let Some(value) = event
        .and_then(|row| row.get(COLUMN))
        .filter(|value| !blank(value))
    else {
        return;
    };
    plan.columns
        .entry(COLUMN.to_string())
        .or_insert_with(|| value.clone());
}

/// Keep, on each entity, the columns of its row the plan did not take in.
///
/// Decided by writing the plan back out and comparing, rather than by a list of
/// the columns each reader reads: a list would be a second statement of the
/// readers that could drift from them, and the first column a reader learned
/// would then be read *and* carried. A column the writer produces with a value
/// is the plan's; one it leaves out or blank is carried. Annotations are
/// skipped because [`annotations_of`] has read them all.
///
/// A plan the writer refuses carries nothing: it is opened as before and its
/// problems are on the screens.
fn carry_unread_columns(
    workbook: &Workbook,
    event: Option<&Row>,
    plan: &mut Blueprint,
) {
    let Ok(written) = crate::election_config::architect::to_workbook(
        plan,
        &crate::election_config::sources::Sources::default(),
    ) else {
        return;
    };
    let key_of = |sheet: &str, row: &Row| -> Option<String> {
        if sheet == "electionevent" {
            return Some(String::new());
        }
        row.text("external_id").map(str::to_string)
    };
    let mut carried: BTreeMap<(&'static str, String), BTreeMap<String, Value>> =
        BTreeMap::new();
    for sheet in ENTITY_SHEETS {
        let ours: BTreeMap<String, &Row> = written
            .rows(sheet)
            .iter()
            .filter_map(|row| Some((key_of(sheet, row)?, row)))
            .collect();
        // The event's row as it was read: its presentation spread into the
        // columns the plan reads, so only what the plan left is carried.
        let rows: Vec<&Row> = match sheet {
            "electionevent" => event.into_iter().collect(),
            _ => workbook.rows(sheet).iter().collect(),
        };
        for row in rows {
            let Some(key) = key_of(sheet, row) else {
                continue;
            };
            let Some(mine) = ours.get(&key) else { continue };
            for (column, value) in &row.cells {
                // A language's whole object is read: its texts by
                // `translated`, its portal keys by `portal_texts`. Carried, it
                // would land over the wizard's edits of them.
                if column == "annotations"
                    || column.starts_with("annotations.")
                    || column
                        .strip_prefix("presentation.i18n.")
                        .is_some_and(|language| !language.contains('.'))
                    || blank(value)
                    || mine.get(column).is_some_and(|ours| !blank(ours))
                {
                    continue;
                }
                carried
                    .entry((sheet, key.clone()))
                    .or_default()
                    .insert(column.clone(), value.clone());
            }
        }
    }
    let mut take = |sheet: &'static str, key: &str| {
        carried
            .remove(&(sheet, key.to_string()))
            .unwrap_or_default()
    };
    plan.columns = take("electionevent", "");
    for area in &mut plan.areas {
        area.columns = take("areas", &area.external_id);
    }
    for election in &mut plan.elections {
        election.columns = take("elections", &election.external_id);
        for contest in &mut election.contests {
            contest.columns = take("contests", &contest.external_id);
            for candidate in &mut contest.candidates {
                candidate.columns = take("candidates", &candidate.external_id);
                if candidate.image.is_some() {
                    // The canonical typed image is emitted as a document reference,
                    // so comparison assumes its consumed raw cell is unread.
                    candidate.columns.remove(super::workbook_photo::COLUMN);
                }
            }
        }
    }
}

/// A cell with nothing in it.
fn blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        _ => false,
    }
}

/// A row's annotations, from the one `annotations` column the writer uses and
/// from one `annotations.<key>` column per key, which is how a janitor workbook
/// and a historical conversion write them.
///
/// The telephone channel's keys are left out: [`read_ivr`] reads those into
/// fields of their own, and the writer puts them back from there. Values stay
/// strings, as the platform's annotations are; anything else is written as
/// JSON.
fn annotations_of(row: &Row) -> BTreeMap<String, String> {
    let as_text = |value: &Value| match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let mut annotations = BTreeMap::new();
    if let Some(Value::Object(whole)) = row.get("annotations") {
        for (key, value) in whole {
            annotations.insert(key.clone(), as_text(value));
        }
    }
    for (column, value) in &row.cells {
        let Some(key) = column.strip_prefix("annotations.") else {
            continue;
        };
        if key.starts_with("ivr:") || value.is_null() {
            continue;
        }
        annotations.insert(key.to_string(), as_text(value));
    }
    annotations.retain(|key, _| !key.starts_with("ivr:"));
    annotations
}

/// The telephone channel's configuration, back out of the event sheet.
///
/// The three columns hold what the platform's annotations hold: JSON strings.
/// `Row` has already run each cell through `coerce_scalar`, so the bracketed ones
/// arrive as objects — the same thing that caught the writer out — and this reads
/// either form. A hand-written workbook may therefore put a real JSON object in
/// the cell, which is what somebody editing a spreadsheet would do first.
///
/// A part that will not parse is dropped rather than refusing the workbook, for
/// the reason `ivr_from_annotations` gives at more length: a broken flow should
/// leave the rest openable.
fn read_ivr(row: &Row) -> Option<PlannedIvr> {
    let phone_number = text(row, super::build::IVR_PHONE_COLUMN);

    let parsed = |column: &str| -> Option<Value> {
        match row.get(column)? {
            Value::Null => None,
            Value::String(raw) => serde_json::from_str(raw.trim()).ok(),
            other => Some(other.clone()),
        }
    };

    // One parse, three fields, for the reason `plan_from_event` gives: the cell
    // is one document and reading it per field would drop all of it on a typo.
    let config = parsed(super::build::IVR_CONFIG_COLUMN).unwrap_or(Value::Null);

    let flow = config
        .get("flow")
        .cloned()
        .and_then(|flow| serde_json::from_value::<Vec<IvrPhase>>(flow).ok())
        .unwrap_or_default();

    let retry_limits = config
        .get("retry_limits")
        .cloned()
        .and_then(|limits| {
            serde_json::from_value::<BTreeMap<String, u32>>(limits).ok()
        })
        .unwrap_or_default();

    let assistance_phone = config
        .get("assistance_phone")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();

    let prompts = parsed(super::build::IVR_PROMPTS_COLUMN)
        .and_then(|value| {
            serde_json::from_value::<
                BTreeMap<String, BTreeMap<String, String>>,
            >(value)
            .ok()
        })
        .unwrap_or_default();

    if phone_number.is_empty()
        && flow.is_empty()
        && prompts.is_empty()
        && retry_limits.is_empty()
        && assistance_phone.is_empty()
    {
        return None;
    }

    Some(PlannedIvr {
        phone_number,
        flow,
        prompts,
        retry_limits,
        assistance_phone,
    })
}

fn read_areas(workbook: &Workbook, report: &mut Report) -> Vec<PlannedArea> {
    workbook
        .rows("areas")
        .iter()
        .filter_map(|row| {
            let external_id = text(row, "external_id");
            if external_id.is_empty() {
                refuse(
                    report,
                    row,
                    "external_id",
                    Code::MissingField,
                    "an area needs an external_id, because voters and contests \
                     name it by one",
                );
                return None;
            }
            Some(PlannedArea {
                external_id,
                name: text(row, "name"),
                parent_external_id: {
                    let parent = text(row, "parent.external_id");
                    (!parent.is_empty()).then_some(parent)
                },
                allow_early_voting: early_voting(row),
                description: text(row, "description"),
                annotations: annotations_of(row),
                columns: Default::default(),
            })
        })
        .collect()
}

fn read_elections(
    workbook: &Workbook,
    report: &mut Report,
) -> (Vec<PlannedElection>, BTreeMap<String, usize>) {
    let mut elections = Vec::new();
    let mut by_id = BTreeMap::new();

    for row in workbook.rows("elections") {
        let external_id = text(row, "external_id");
        if external_id.is_empty() {
            refuse(
                report,
                row,
                "external_id",
                Code::MissingField,
                "an election needs an external_id: its contests name it by one",
            );
            continue;
        }
        if by_id.contains_key(&external_id) {
            refuse(
                report,
                row,
                "external_id",
                Code::DuplicateId,
                format!("'{external_id}' names two elections"),
            );
            continue;
        }

        by_id.insert(external_id.clone(), elections.len());
        elections.push(PlannedElection {
            external_id,
            name: translated(row, "presentation", "name"),
            description: translated(row, "presentation", "description"),
            ivr_prompt: ivr_prompt_of(row),
            num_allowed_revotes: whole(row, "num_allowed_revotes").unwrap_or(1),
            spoil_ballot_option: flag(row, "spoil_ballot_option")
                .unwrap_or(false),
            permission_label: text(row, "permission_label"),
            grace_period_policy: text(row, "presentation.grace_period_policy"),
            grace_period_secs: whole(row, "presentation.grace_period_secs")
                .unwrap_or_default(),
            start_screen_title_policy: text(
                row,
                "presentation.start_screen_title_policy",
            ),
            contests_order: text(row, "presentation.contests_order"),
            annotations: annotations_of(row),
            ..PlannedElection::default()
        });
    }

    (elections, by_id)
}

fn read_contests(
    workbook: &Workbook,
    elections: &mut [PlannedElection],
    by_election: &BTreeMap<String, usize>,
    report: &mut Report,
) -> BTreeMap<String, (usize, usize)> {
    let mut by_id = BTreeMap::new();

    for row in in_sheet_order(workbook.rows("contests")) {
        let external_id = text(row, "external_id");
        let election_id = text(row, "election.external_id");

        if external_id.is_empty() {
            refuse(
                report,
                row,
                "external_id",
                Code::MissingField,
                "a contest needs an external_id: its candidates name it by one",
            );
            continue;
        }
        let Some(&at) = by_election.get(&election_id) else {
            // Dropped rather than attached to the first election, which would
            // put a contest on a ballot nobody asked for.
            refuse(
                report,
                row,
                "election.external_id",
                Code::DanglingReference,
                format!("no election is called '{election_id}'"),
            );
            continue;
        };

        let contest = PlannedContest {
            external_id: external_id.clone(),
            name: translated(row, "presentation", "name"),
            description: translated(row, "presentation", "description"),
            ivr_prompt: ivr_prompt_of(row),
            max_votes: whole(row, "max_votes").unwrap_or(1),
            winners: whole(row, "winning_candidates_num").unwrap_or(1),
            allow_writeins: flag(row, "presentation.allow_writeins")
                .unwrap_or(false),
            annotations: annotations_of(row),
            overrides: overrides_of(row, report),
            ..PlannedContest::default()
        };

        by_id.insert(external_id, (at, elections[at].contests.len()));
        elections[at].contests.push(contest);
    }

    by_id
}

/// Move what every contest says alike up to the event's defaults.
///
/// [`overrides_of`] gives each contest the whole of its row's behaviour, which
/// is faithful and leaves the event's own settings screen saying nothing: a
/// change made there would be overridden by every contest. A value all the
/// contests share is the event's, so it goes there, and a contest keeps only
/// where it differs. One field at a time, through each group's serialised
/// form, so a field added to a patch is hoisted without being listed here.
fn hoist_common_behaviour(plan: &mut Blueprint) {
    let contests = || {
        plan.elections
            .iter()
            .flat_map(|election| election.contests.iter())
    };
    if contests().next().is_none() {
        return;
    }
    let as_map = |overrides: &Overrides| match serde_json::to_value(overrides) {
        Ok(Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    };
    let patches: Vec<serde_json::Map<String, Value>> = contests()
        .map(|contest| as_map(&contest.overrides))
        .collect();
    let Ok(Value::Object(mut defaults)) = serde_json::to_value(&plan.defaults)
    else {
        return;
    };

    let mut common: Vec<(String, String, Value)> = Vec::new();
    for (group, fields) in &patches[0] {
        let Value::Object(fields) = fields else {
            continue;
        };
        for (field, value) in fields {
            let shared = patches.iter().all(|patch| {
                patch.get(group).and_then(|g| g.get(field)) == Some(value)
            });
            if shared {
                common.push((group.clone(), field.clone(), value.clone()));
            }
        }
    }
    if common.is_empty() {
        return;
    }
    for (group, field, value) in &common {
        if let Some(Value::Object(fields)) = defaults.get_mut(group) {
            fields.insert(field.clone(), value.clone());
        }
    }
    let Ok(hoisted) = serde_json::from_value(Value::Object(defaults)) else {
        return;
    };
    plan.defaults = hoisted;

    for election in &mut plan.elections {
        for contest in &mut election.contests {
            let mut patch = as_map(&contest.overrides);
            for (group, field, _) in &common {
                if let Some(Value::Object(fields)) = patch.get_mut(group) {
                    fields.remove(field);
                }
            }
            if let Ok(rest) = serde_json::from_value(Value::Object(patch)) {
                contest.overrides = rest;
            }
        }
    }
}

/// Rows in the order their `presentation.sort_order` gives, ties and rows
/// without one keeping their place.
///
/// The writer numbers contests and candidates by their position in the plan,
/// so the position is the order: reading rows as they sit on the sheet would
/// reorder a ballot somebody sorted by that column.
fn in_sheet_order(rows: &[Row]) -> Vec<&Row> {
    let mut sorted: Vec<&Row> = rows.iter().collect();
    sorted.sort_by_key(|row| {
        whole(row, "presentation.sort_order").unwrap_or(i64::MAX)
    });
    sorted
}

/// The row with every blank behaviour cell filled from the built-in contest
/// template.
///
/// `build` leaves a blank cell to the template, and the template's defaults
/// are not the plan's: it breaks a tie at random where a new plan leaves it to
/// an external procedure. Reading a blank as the plan's default would change
/// how an imported contest is counted the first time it is saved.
fn with_template_behaviour(row: &Row) -> Row {
    static TEMPLATE: std::sync::OnceLock<
        Option<serde_json::Map<String, Value>>,
    > = std::sync::OnceLock::new();
    let template = TEMPLATE.get_or_init(|| {
        crate::election_config::render::TemplateSet::builtin()
            .and_then(|set| set.render_json("contest", &serde_json::json!({})))
            .ok()
    });
    let mut row = row.clone();
    let Some(template) = template else {
        return row;
    };
    for (column, _) in Behaviour::default().columns() {
        if !row.get(column).map_or(true, blank) {
            continue;
        }
        let mut at = column.split('.');
        let first = at.next().and_then(|key| template.get(key));
        let found = at.try_fold(first, |value, key| Some(value?.get(key)));
        if let Some(Some(value)) = found {
            if !value.is_null() {
                row.cells.push((column.to_string(), value.clone()));
            }
        }
    }
    row
}

/// A contest's ballot behaviour, as its row states it.
///
/// The Contests sheet carries every contest's resolved behaviour, so whatever
/// a row says becomes the contest's own override: the plan then writes the
/// same values back. A blank cell means what `build` makes of it, the contest
/// template's value, and a value the platform does not have is reported and
/// left out rather than guessed at.
fn overrides_of(row: &Row, report: &mut Report) -> Overrides {
    let row = &with_template_behaviour(row);
    fn policy<T: PolicyValue + FromStr>(
        row: &Row,
        report: &mut Report,
    ) -> Option<T> {
        let value = text(row, T::COLUMN);
        if value.is_empty() {
            return None;
        }
        let parsed = T::from_str(&value).ok();
        if parsed.is_none() {
            warn_about(
                report,
                row,
                T::COLUMN,
                format!("'{value}' is not a value this column takes; left out"),
            );
        }
        parsed
    }
    let some_text =
        |column: &str| Some(text(row, column)).filter(|v| !v.is_empty());

    Overrides {
        policies: PolicyPatch {
            over_vote: policy(row, report),
            blank_vote: policy(row, report),
            under_vote: policy(row, report),
            invalid_vote: policy(row, report),
            duplicated_rank: policy(row, report),
            preference_gaps: policy(row, report),
            candidates_order: policy(row, report),
        },
        tally: TallyPatch {
            voting_type: some_text("voting_type"),
            counting_algorithm: some_text("counting_algorithm"),
            min_votes: whole(row, "min_votes"),
            is_encrypted: flag(row, "is_encrypted"),
            tie_breaking_policy: some_text(
                "tally_configuration.tie_breaking_policy",
            ),
        },
        layout: LayoutPatch {
            columns: whole(row, "presentation.columns"),
            collapsible_lists: some_text("presentation.collapsible_lists"),
            enable_checkable_lists: some_text(
                "presentation.enable_checkable_lists",
            ),
            max_selections_per_type: whole(
                row,
                "presentation.max_selections_per_type",
            ),
        },
    }
}

fn read_candidates(
    workbook: &Workbook,
    elections: &mut [PlannedElection],
    by_contest: &BTreeMap<String, (usize, usize)>,
    report: &mut Report,
) {
    let mut photos = super::workbook_photo::Budget::default();
    for row in in_sheet_order(workbook.rows("candidates")) {
        let contest_id = text(row, "contest.external_id");
        let Some(&(election, contest)) = by_contest.get(&contest_id) else {
            refuse(
                report,
                row,
                "contest.external_id",
                Code::DanglingReference,
                format!("no contest is called '{contest_id}'"),
            );
            continue;
        };

        let image = match photos.read(row) {
            Ok(image) => image,
            Err(problem) => {
                report.push(problem);
                None
            }
        };

        // A write-in row is a *slot*, not a candidate. Reading them as candidates
        // gives a contest people called "Write-in 1" standing in it, and makes
        // "how many are standing" wrong on every screen that counts.
        if flag(row, "presentation.is_write_in").unwrap_or(false) {
            let target = &mut elections[election].contests[contest];
            target.allow_writeins = true;
            target.write_in_slots += 1;
            continue;
        }

        let external_id = text(row, "external_id");
        if external_id.is_empty() {
            refuse(
                report,
                row,
                "external_id",
                Code::MissingField,
                "a candidate needs an external_id",
            );
            continue;
        }

        elections[election].contests[contest].candidates.push(
            PlannedCandidate {
                external_id,
                name: translated(row, "presentation", "name"),
                description: translated(row, "presentation", "description"),
                ivr_prompt: ivr_prompt_of(row),
                explicit_blank: flag(row, "presentation.is_explicit_blank")
                    .unwrap_or(false),
                explicit_invalid: flag(row, "presentation.is_explicit_invalid")
                    .unwrap_or(false),
                disabled: flag(row, "presentation.is_disabled")
                    .unwrap_or(false),
                image,
                annotations: annotations_of(row),
                columns: Default::default(),
            },
        );
    }
}

fn read_area_contests(
    workbook: &Workbook,
    areas: &[PlannedArea],
    elections: &mut [PlannedElection],
    by_contest: &BTreeMap<String, (usize, usize)>,
    report: &mut Report,
) {
    let mut wanted: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for row in workbook.rows("areacontests") {
        let contest_id = text(row, "contest.external_id");
        let area_id = text(row, "area.external_id");

        if !by_contest.contains_key(&contest_id) {
            refuse(
                report,
                row,
                "contest.external_id",
                Code::DanglingReference,
                format!("no contest is called '{contest_id}'"),
            );
            continue;
        }
        if !areas.iter().any(|area| area.external_id == area_id) {
            refuse(
                report,
                row,
                "area.external_id",
                Code::DanglingReference,
                format!("no area is called '{area_id}'"),
            );
            continue;
        }
        wanted.entry(contest_id).or_default().push(area_id);
    }

    for (contest_id, mut on) in wanted {
        let Some(&(election, contest)) = by_contest.get(&contest_id) else {
            continue;
        };
        on.sort();
        on.dedup();
        // Every area means "no restriction", which is how the writer expanded an
        // empty list in the first place. Anything less stays explicit.
        let all: Vec<String> =
            areas.iter().map(|area| area.external_id.clone()).collect();
        let mut sorted_all = all.clone();
        sorted_all.sort();
        elections[election].contests[contest].areas =
            if on == sorted_all { Vec::new() } else { on };
    }
}

/// A voter's area, by identifier, however the sheet spelled it.
///
/// `area.external_id` when it is there. Otherwise the older `area_name`, resolved
/// against the plan's own areas — and an unmatched name is **kept as written**
/// rather than blanked, so validation reports "no area has external_id 'North
/// Local 4'" against the row that has it. A blank would be a voter who silently
/// gets no ballot, which is the same information with nowhere to act on it.
fn area_of(row: &Row, areas: &[PlannedArea]) -> String {
    let by_id = text(row, "area.external_id");
    if !by_id.trim().is_empty() {
        return by_id;
    }

    let name = text(row, "area_name");
    let name = name.trim();
    if name.is_empty() {
        return String::new();
    }
    areas
        .iter()
        .find(|area| area.name.trim() == name)
        .map(|area| area.external_id.clone())
        .unwrap_or_else(|| name.to_string())
}

/// The voters sheet, keyed to areas by `area.external_id`.
///
/// `areas` is passed in for one reason: a file written before this column existed
/// carries `area_name` instead, and every census a client already has is such a
/// file. Read strictly, all of them would open with every voter's area blank —
/// thousands of rows, each of them refused by the build, and nothing on screen to
/// say the column had simply moved. So a sheet with no `area.external_id` falls
/// back to resolving the name, once, on the way in.
fn read_voters(
    workbook: &Workbook,
    areas: &[PlannedArea],
    report: &mut Report,
) -> Vec<PlannedVoter> {
    let known = [
        "username",
        "email",
        "first_name",
        "last_name",
        "area_name",
        "area.external_id",
    ];

    workbook
        .rows("voters")
        .iter()
        .filter_map(|row| {
            let username = text(row, "username");
            if username.is_empty() {
                refuse(
                    report,
                    row,
                    "username",
                    Code::MissingField,
                    "a voter needs a username: it is what they sign in as",
                );
                return None;
            }

            let extra = row
                .cells
                .iter()
                .filter(|(header, _)| !known.contains(&header.as_str()))
                // Every kind of cell, not only text: an `.xlsx` number arrives as
                // a JSON number, and `as_str` dropped a numeric `member_id` from
                // every voter without a word. Rendered the way `SheetCensus`
                // renders it; an empty cell is still no attribute at all.
                .filter_map(|(header, value)| match value {
                    Value::Null => None,
                    Value::String(text) => {
                        Some((header.clone(), text.to_string()))
                    }
                    other => Some((
                        header.clone(),
                        cell_text(
                            other,
                            super::sheet::multi_value_columns("voters")
                                .contains(&header.as_str()),
                        ),
                    )),
                })
                .collect();

            Some(PlannedVoter {
                username,
                email: text(row, "email"),
                first_name: text(row, "first_name"),
                last_name: text(row, "last_name"),
                area_external_id: area_of(row, areas),
                extra,
            })
        })
        .collect()
}

fn read_materials(
    workbook: &Workbook,
    languages: &[String],
    report: &mut Report,
) -> Vec<PlannedMaterial> {
    let _ = languages;
    workbook
        .rows("materials")
        .iter()
        .map(|row| {
            let file_name = text(row, "file");
            if !file_name.is_empty() {
                warn_about(
                    report,
                    row,
                    "file",
                    format!(
                        "'{file_name}' names a document this file cannot carry. \
                         Add it again on the Election Event screen, or the build \
                         has no support materials."
                    ),
                );
            }
            PlannedMaterial {
                external_id: text(row, "external_id"),
                title: translated(row, "presentation", "title"),
                kind: text(row, "kind"),
                file_name,
                is_hidden: flag(row, "is_hidden").unwrap_or(false),
                bytes: Vec::new(),
            }
        })
        .collect()
}

fn read_schedule(
    workbook: &Workbook,
    plan: &mut Blueprint,
    report: &mut Report,
) {
    let Some(sheet) = workbook.sheet("scheduledevents") else {
        read_milestones(workbook, plan);
        return;
    };
    // A scoped voting row does not become the wizard's whole-event window, even
    // when another scoped row happens to share its start or close instant. With
    // one present, every voting row stays on the carried sheet, where
    // `check_imported_schedule` refuses an event-wide one beside it.
    let scoped_voting = sheet.rows.iter().any(|row| {
        is_voting_transition(&text(row, "event_type"))
            && (!text(row, "election.external_id").is_empty() || has_scope(row))
    });
    // Rows the wizard has no window for — `ALLOW_INIT_REPORT` and the
    // enrollment period — are kept on the platform sheet with the plan rather
    // than left behind in the source file: dropping them here is what emptied
    // the scheduled events of an Architect package (Meta #15465).
    let mut carried = sheet.clone();
    carried.rows.clear();
    for row in &sheet.rows {
        let scope = match ScheduleTarget::from_row(row) {
            Ok(scope) => scope,
            Err(problem) => {
                report.push(problem);
                continue;
            }
        };
        let kind = text(row, "event_type");
        // Besides the wizard's own window, an event-wide row is carried too:
        // Step applies it to every election. An election's
        // END_ENROLLMENT_PERIOD is carried for `check_imported_schedule` to
        // refuse rather than dropped with a warning.
        let carry = if is_voting_transition(&kind) {
            scoped_voting
        } else {
            carried_action(&kind).is_some()
        };
        if carry {
            carried.rows.push(row.clone());
            continue;
        }
        if !is_voting_transition(&kind) {
            // An explicit target is an instruction, never silently discard it.
            if scope.is_some() {
                refuse(report, row, "event_type", Code::InvalidValue,
                    format!("'{kind}' is not a supported targeted action; expected {}", carried_action_names()));
                continue;
            }
            warn_about(
                report,
                row,
                "event_type",
                format!(
                    "'{kind}' is not one of the scheduled actions the wizard \
                     keeps ({}), so the build will not schedule it. It is kept \
                     in the file it came from.",
                    carried_action_names()
                ),
            );
            continue;
        }
        let when = text(row, "scheduled_datetime");
        if when.is_empty() {
            continue;
        }
        let stamp = Timestamp::from_rfc3339(&when)
            .unwrap_or_else(|_| Timestamp::utc(when.clone()));
        let slot = if kind == "START_VOTING_PERIOD" {
            &mut plan.schedule.voting_opens
        } else {
            &mut plan.schedule.voting_closes
        };
        if slot.is_some() {
            refuse(
                report,
                row,
                "event_type",
                Code::DuplicateId,
                format!("the event already has a {kind} row"),
            );
        } else {
            *slot = Some(stamp);
        }
    }
    if !carried.rows.is_empty() {
        check_imported_schedule(plan, &carried, report);
        plan.platform.push(carried);
    }
    read_milestones(workbook, plan);
}

fn read_milestones(workbook: &Workbook, plan: &mut Blueprint) {
    plan.schedule.milestones = workbook
        .rows("milestones")
        .iter()
        .map(|row| Milestone {
            event: text(row, "event"),
            date: text(row, "date"),
        })
        .collect();
}

fn is_voting_transition(kind: &str) -> bool {
    matches!(kind, "START_VOTING_PERIOD" | "END_VOTING_PERIOD")
}

/// What the carried sheet may hold: an election's voting transitions, the
/// actions that allow an initialization report and the voting period's end,
/// enrollment's opening and close, and the lockdown period's start and end.
/// Step closes enrollment, and starts and ends lockdown, for the whole event
/// only.
const CARRIED_ACTIONS: [EventProcessors; 8] = [
    EventProcessors::START_VOTING_PERIOD,
    EventProcessors::END_VOTING_PERIOD,
    EventProcessors::ALLOW_INIT_REPORT,
    EventProcessors::ALLOW_VOTING_PERIOD_END,
    EventProcessors::START_ENROLLMENT_PERIOD,
    EventProcessors::END_ENROLLMENT_PERIOD,
    EventProcessors::START_LOCKDOWN_PERIOD,
    EventProcessors::END_LOCKDOWN_PERIOD,
];

/// The lockdown period's start or end: Step refuses one naming an election.
fn is_lockdown(action: &EventProcessors) -> bool {
    matches!(
        action,
        EventProcessors::START_LOCKDOWN_PERIOD
            | EventProcessors::END_LOCKDOWN_PERIOD
    )
}

/// `kind` as one of [`CARRIED_ACTIONS`], matched as written.
fn carried_action(kind: &str) -> Option<EventProcessors> {
    EventProcessors::from_str(kind)
        .ok()
        .filter(|action| CARRIED_ACTIONS.contains(action))
}

fn carried_action_names() -> String {
    CARRIED_ACTIONS
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Check imported rows again after an edit: removing a Post, changing a
/// target, or adding a shared voting window can invalidate its schedule.
pub(super) fn check_imported_schedule(
    plan: &Blueprint,
    sheet: &super::sheet::Sheet,
    report: &mut Report,
) {
    if !sheet.rows.iter().any(has_scope) {
        // Preserve the pre-scope validator (and its exact diagnostics) for old workbooks.
        check_effective_schedule(plan, &sheet.rows, true, report);
        return;
    }
    // The wizard has one shared open/close window. Rows in the workbook may
    // be event-wide in one event and per-Post in another. Validate each
    // target independently, never borrowing another event's dates or scope.
    let mut reported = BTreeSet::new();
    for target in ScheduleTarget::ALL {
        let mut result = Report::default();
        match resolve_rows(&sheet.rows, target) {
            Ok(rows) => {
                let per_post = rows.iter().any(|row| {
                    is_voting_transition(&text(row, "event_type"))
                        && !text(row, "election.external_id").is_empty()
                });
                check_effective_schedule(plan, &rows, per_post, &mut result);
            }
            Err(errors) => result.problems.extend(errors),
        }
        for problem in result.problems {
            // A shared cell can be bad in all three targets: report it once.
            if reported.insert((problem.path.clone(), problem.message.clone()))
            {
                report.push(problem);
            }
        }
    }
}

fn check_effective_schedule(
    plan: &Blueprint,
    effective_rows: &[Row],
    refuse_event_wide_voting: bool,
    report: &mut Report,
) {
    let carries_voting = effective_rows
        .iter()
        .any(|row| is_voting_transition(&text(row, "event_type")));
    let has_window =
        [&plan.schedule.voting_opens, &plan.schedule.voting_closes]
            .into_iter()
            .any(|at| at.as_ref().is_some_and(|at| !at.is_empty()));
    if carries_voting && has_window {
        report.push(Problem::error(
            Code::InvalidValue,
            "schedule",
            "an imported per-election schedule is retained; clear the event-wide voting window to avoid overlapping it",
        ));
    }
    let known: BTreeSet<_> = plan
        .elections
        .iter()
        .map(|election| election.external_id.as_str())
        .collect();
    let mut rows = BTreeMap::new();
    for row in effective_rows {
        let kind = text(row, "event_type");
        let Some(action) = carried_action(&kind) else {
            refuse(
                report,
                row,
                "event_type",
                Code::InvalidValue,
                format!(
                    "'{kind}' is not a supported scheduled action; the imported \
                     schedule may contain {}",
                    carried_action_names()
                ),
            );
            continue;
        };
        let election = text(row, "election.external_id");
        if refuse_event_wide_voting
            && election.is_empty()
            && is_voting_transition(&kind)
        {
            refuse(report, row, "election.external_id", Code::InvalidValue,
                "an event-wide voting transition cannot be mixed with imported per-election transitions");
            continue;
        }
        // Step would close enrollment for every election, not only this one.
        if !election.is_empty()
            && action == EventProcessors::END_ENROLLMENT_PERIOD
        {
            refuse(
                report,
                row,
                "election.external_id",
                Code::InvalidValue,
                format!(
                    "the enrollment close is event-wide, so {kind} cannot be \
                     scheduled for '{election}'; schedule it once for the whole \
                     event, naming no election"
                ),
            );
            continue;
        }
        // Lockdown is the whole event's: Step's import refuses a row naming
        // an election.
        if !election.is_empty() && is_lockdown(&action) {
            refuse(
                report,
                row,
                "election.external_id",
                Code::InvalidValue,
                format!(
                    "lockdown is event-wide, so {kind} cannot be scheduled for \
                     '{election}'; schedule it once for the whole event, \
                     naming no election"
                ),
            );
            continue;
        }
        if !election.is_empty() && !known.contains(election.as_str()) {
            refuse(
                report,
                row,
                "election.external_id",
                Code::DanglingReference,
                format!(
                    "'{election}' names no election in the Elections sheet"
                ),
            );
            continue;
        }
        let when = text(row, "scheduled_datetime");
        let Ok(at) = chrono::DateTime::parse_from_rfc3339(&when) else {
            refuse(
                report,
                row,
                "scheduled_datetime",
                Code::InvalidValue,
                format!(
                    "{kind} needs an RFC3339 instant with a timezone offset"
                ),
            );
            continue;
        };
        if let std::collections::btree_map::Entry::Vacant(entry) =
            rows.entry((election.clone(), kind.clone()))
        {
            entry.insert((at, row));
        } else {
            refuse(
                report,
                row,
                "event_type",
                Code::DuplicateId,
                if election.is_empty() {
                    format!("{kind} is already scheduled for the whole event")
                } else {
                    format!("{kind} is already scheduled for '{election}'")
                },
            );
        }
    }
    for ((election, kind), (end, row)) in &rows {
        if kind != "END_VOTING_PERIOD" {
            continue;
        }
        if let Some((start, _)) =
            rows.get(&(election.clone(), "START_VOTING_PERIOD".to_string()))
        {
            if end <= start {
                refuse(
                    report,
                    row,
                    "scheduled_datetime",
                    Code::InvalidValue,
                    format!(
                        "voting for '{election}' must close after it opens"
                    ),
                );
            }
        }
    }
    let starts = EventProcessors::START_LOCKDOWN_PERIOD.to_string();
    let ends = EventProcessors::END_LOCKDOWN_PERIOD.to_string();
    if let (Some((start, _)), Some((end, row))) = (
        rows.get(&(String::new(), starts)),
        rows.get(&(String::new(), ends)),
    ) {
        if end <= start {
            refuse(
                report,
                row,
                "scheduled_datetime",
                Code::InvalidValue,
                "lockdown must end after it starts",
            );
        }
    }
    // The close is the event's, so it comes after every opening: the event's
    // own and each election's.
    let opens = EventProcessors::START_ENROLLMENT_PERIOD.to_string();
    let closes = EventProcessors::END_ENROLLMENT_PERIOD.to_string();
    if let Some((end, row)) = rows.get(&(String::new(), closes)) {
        if let Some(((election, _), _)) = rows
            .iter()
            .find(|((_, kind), (start, _))| *kind == opens && start >= end)
        {
            refuse(
                report,
                row,
                "scheduled_datetime",
                Code::InvalidValue,
                if election.is_empty() {
                    "enrollment must close after it opens".to_string()
                } else {
                    format!(
                        "enrollment must close after it opens for \
                         '{election}', because it closes for the whole event"
                    )
                },
            );
        }
    }
}

fn read_ceremony(
    workbook: &Workbook,
    plan: &mut Blueprint,
    report: &mut Report,
) {
    let mut said: BTreeMap<String, (String, Row)> = BTreeMap::new();
    for row in workbook.rows("ceremony") {
        let key = text(row, "key");
        if !key.is_empty() {
            said.insert(key, (text(row, "value"), row.clone()));
        }
    }
    let value = |name: &str| said.get(name).map(|(text, _)| text.clone());

    if let Some(threshold) = value("threshold") {
        match threshold.parse::<u32>() {
            Ok(parsed) => plan.trustee_threshold = parsed,
            Err(_) => {
                if let Some((_, row)) = said.get("threshold") {
                    refuse(
                        report,
                        row,
                        "value",
                        Code::InvalidValue,
                        format!("'{threshold}' is not a number of trustees"),
                    );
                }
            }
        }
    }

    if let Some(policy) = value("policy") {
        match policy.as_str() {
            "manual-ceremonies" => {
                plan.ceremony_policy = CeremoniesPolicy::MANUAL_CEREMONIES
            }
            "automated-ceremonies" => {
                plan.ceremony_policy = CeremoniesPolicy::AUTOMATED_CEREMONIES
            }
            other => {
                if let Some((_, row)) = said.get("policy") {
                    refuse(
                        report,
                        row,
                        "value",
                        Code::InvalidValue,
                        format!(
                            "'{other}' is not a way to run a ceremony. It is \
                             either manual-ceremonies or automated-ceremonies."
                        ),
                    );
                }
            }
        }
    }

    let stamp = |name: &str| -> Option<Timestamp> {
        let local = value(name)?;
        Some(Timestamp {
            local,
            zone: value(&format!("{name}.zone")).unwrap_or_default(),
            offset_minutes: value(&format!("{name}.offset_minutes"))
                .and_then(|minutes| minutes.parse().ok())
                .unwrap_or(0),
        })
    };
    plan.schedule.key_ceremony = stamp("key_ceremony");
    plan.schedule.tally_ceremony = stamp("tally_ceremony");

    // The voting window's zone *name*, put back on the stamps `read_schedule`
    // already built from RFC3339. It cannot come from there: RFC3339 carries the
    // offset and not the name, so a window written in Los Angeles reopens as an
    // instant with no place attached, and the next edit resolves against whatever
    // zone the browser is in. Runs after `read_schedule` for that reason — it is
    // patching what that produced, not producing it.
    for (name, when) in [
        ("voting_opens", &mut plan.schedule.voting_opens),
        ("voting_closes", &mut plan.schedule.voting_closes),
    ] {
        if let (Some(stamp), Some(zone)) =
            (when.as_mut(), value(&format!("{name}.zone")))
        {
            stamp.zone = zone;
        }
    }
}

/// The messages, out of the sheet the writer put them in.
///
/// `schedule` is one JSON cell, which is the format's own convention for a
/// structured value — a send schedule is a list of timestamps each carrying a zone
/// and an offset, and spreading that across parallel `||` columns would be exact
/// only while every send shared a zone.
fn read_messages(
    workbook: &Workbook,
    report: &mut Report,
) -> Vec<PlannedMessage> {
    workbook
        .rows("messages")
        .iter()
        .filter_map(|row| {
            let alias = text(row, "kind");
            let kind = match alias.as_str() {
                "invitation-to-vote" => MessageKind::InvitationToVote,
                "get-out-the-vote" => MessageKind::GetOutTheVote,
                other => {
                    refuse(
                        report,
                        row,
                        "kind",
                        Code::InvalidValue,
                        format!(
                            "'{other}' is not a message the wizard sends. It is \
                             invitation-to-vote or get-out-the-vote."
                        ),
                    );
                    return None;
                }
            };

            let schedule = match row.get("schedule") {
                Some(value) => serde_json::from_value(value.clone())
                    .unwrap_or_else(|_| {
                        warn_about(
                            report,
                            row,
                            "schedule",
                            "this send schedule could not be read, so the \
                             message is loaded with none",
                        );
                        MessageSchedule::default()
                    }),
                None => MessageSchedule::default(),
            };

            Some(PlannedMessage {
                kind,
                subject: translated(row, "presentation", "subject"),
                body: translated(row, "presentation", "body"),
                html: translated(row, "presentation", "html"),
                schedule,
            })
        })
        .collect()
}

fn read_contacts(workbook: &Workbook) -> Vec<Contact> {
    workbook
        .rows("contacts")
        .iter()
        .map(|row| Contact {
            name: text(row, "name"),
            role: text(row, "role"),
            email: text(row, "email"),
        })
        .collect()
}

fn read_trustees(workbook: &Workbook) -> Vec<Trustee> {
    workbook
        .rows("trustees")
        .iter()
        .map(|row| Trustee {
            name: text(row, "name"),
            email: text(row, "email"),
        })
        .collect()
}

fn read_notes(workbook: &Workbook) -> String {
    workbook
        .rows("notes")
        .first()
        .map(|row| text(row, "notes"))
        .unwrap_or_default()
}

/// The sheets the wizard has no screens for, kept exactly as they came.
///
/// See [`Blueprint::platform`]: `build` already knows what every one of these
/// means, so the wizard's job is to hold on to them rather than to have an opinion.
fn carried(workbook: &Workbook) -> Vec<Sheet> {
    workbook
        .sheets()
        .iter()
        .filter(|sheet| PLATFORM_SHEETS.contains(&sheet.key.as_str()))
        .cloned()
        .collect()
}

/// The Reports rows the plan's own reports field can hold, lifted out of the
/// carried sheets: those that use only its columns and read cleanly. Any
/// other row stays in the sheet for `build` to read as it always has, and a
/// sheet left with no rows is dropped.
fn lift_reports(sheets: Vec<Sheet>) -> (Vec<PlannedReport>, Vec<Sheet>) {
    let mut reports = Vec::new();
    let mut kept = Vec::new();
    for mut sheet in sheets {
        if sheet.key != SHEET_REPORTS {
            kept.push(sheet);
            continue;
        }
        sheet.rows.retain(|row| match planned_report(row) {
            Some(report) => {
                reports.push(report);
                false
            }
            None => true,
        });
        if !sheet.rows.is_empty() {
            kept.push(sheet);
        }
    }
    (reports, kept)
}

fn planned_report(row: &Row) -> Option<PlannedReport> {
    if !row
        .cells
        .iter()
        .all(|(column, _)| REPORT_SHEET_COLUMNS.contains(&column.as_str()))
    {
        return None;
    }
    let cell = |column: &str| {
        row.cells
            .iter()
            .find(|(name, _)| name == column)
            .and_then(|(_, value)| match value {
                Value::String(text) => Some(text.trim().to_string()),
                Value::Number(number) => Some(number.to_string()),
                _ => None,
            })
            .filter(|text| !text.is_empty())
    };
    let report_type = ReportType::from_str(&cell("report_type")?).ok()?;
    let copies = match cell("copies") {
        Some(text) => text.parse::<u32>().ok().filter(|count| *count > 0)?,
        None => 1,
    };
    let formats = match cell("output_formats") {
        Some(text) => text
            .split(MULTI_VALUE_SEPARATOR)
            .map(|name| {
                ReportFormat::from_str(&name.trim().to_ascii_lowercase()).ok()
            })
            .collect::<Option<Vec<_>>>()?,
        None => Vec::new(),
    };
    Some(PlannedReport {
        report_type,
        election: cell("election.external_id"),
        formats,
        copies,
        template: cell("template.alias"),
    })
}

#[cfg(test)]
#[path = "plan_from_workbook_tests.rs"]
mod plan_from_workbook_tests;

/// An entity's spoken prompt, back out of its `ivr:i18n` column.
///
/// `{lang: {prompt}}` in the annotation, a plain `Translated` in the plan: the
/// wizard edits one text per language, and the nesting exists only because the
/// platform's annotation carries other per-entity IVR keys beside `prompt`.
///
/// Reads either a JSON string or an object, because `Row` has already coerced a
/// bracketed cell into the latter and a hand-written workbook would spell it that
/// way too.
fn ivr_prompt_of(row: &Row) -> Translated {
    let Some(value) = row.get(super::build::IVR_I18N_COLUMN) else {
        return Translated::default();
    };
    let parsed: Value = match value {
        Value::String(raw) => match serde_json::from_str(raw.trim()) {
            Ok(parsed) => parsed,
            Err(_) => return Translated::default(),
        },
        other => other.clone(),
    };
    let Some(languages) = parsed.as_object() else {
        return Translated::default();
    };

    Translated {
        by_language: languages
            .iter()
            .filter_map(|(language, keys)| {
                let said = keys.get("prompt")?.as_str()?.trim();
                if said.is_empty() {
                    return None;
                }
                Some((language.clone(), said.to_string()))
            })
            .collect(),
    }
}
