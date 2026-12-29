// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::generation::{
    attach_report_manifest, write_report_manifest, GeneratedFile, ReportRequester,
};
use super::report_variables::configuration_stamp_without_template;
use super::template_renderer::*;
use super::template_time::load_i18n_defaults;
use crate::postgres::election::get_elections;
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::reports::{Report, ReportFormat as OutputFormat, ReportType};
use crate::services::documents::upload_and_return_document_with_annotations;
use crate::services::electoral_log::{
    count_electoral_log, ElectoralLogRow, GetElectoralLogBody, MinuteRange, OrderField,
    ELECTORAL_LOG_ROWS_LIMIT,
};
use crate::services::electoral_log_audit::{run_electoral_log_audit, AuditResult};
use crate::services::electoral_log_board::{get_board_client, get_event_board};
use crate::services::providers::email_sender::{Attachment, EmailSender};
use crate::services::reports::transmission_report::{
    country_area_ids, event_annotated_areas, AnnotatedArea,
};
use crate::services::time_zones::parse_zone;
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use chrono_tz::Tz;
use csv::WriterBuilder;
use deadpool_postgres::Transaction;
use electoral_log::domain::{
    Filter, LogQuery, NumberColumn, NumberComparison, OrderColumn, SortDirection, SqlCompOperators,
    TextColumn,
};
use electoral_log::messages::message::Message;
use electoral_log::messages::statement::StatementBody;
use electoral_log::ElectoralLogMessage;
use sequent_core::ballot::{ElectionEventPresentation, ElectionPresentation};
use sequent_core::election_config::manifest::ConfigurationStamp;
use sequent_core::services::keycloak::get_tenant_realm;
use sequent_core::services::reports::{template_time_variables, DateTimeZoneStyle, TimeZoneTexts};
use sequent_core::services::s3::get_minio_url;
use sequent_core::time_zones::log_time_zone;
use sequent_core::types::hasura::core::{DocumentAnnotations, TasksExecution};
use sequent_core::types::templates::{
    ActivityLogView, ReportExtraConfig, ReportOptions, SendTemplateBody,
};
use sequent_core::util::temp_path::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write;
use std::mem;
use std::path::Path;
use std::str::FromStr;
use strum_macros::EnumString;
use tempfile::NamedTempFile;
use tokio::sync::OnceCell;
use tracing::{debug, info, instrument, warn};
use velvet::pipes::report_manifest::csv_stamp_line;
use voting_crypto::RecordDeserialize;

#[derive(Serialize, Deserialize, Debug, Clone, EnumString, PartialEq, Copy)]
pub enum ReportFormat {
    CSV,
    PDF,
}

/// What the Logs tab's export dialog asks for: a range of `created`
/// (RFC 3339 instants, inclusive to the minute) and the zone to show the
/// times in. Absent fields: every row, each in its log zone.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct ActivityLogExportOptions {
    #[serde(default)]
    pub created_from: Option<String>,
    #[serde(default)]
    pub created_to: Option<String>,
    #[serde(default)]
    pub time_zone: Option<String>,
    /// Only the entries of this Post (election).
    #[serde(default)]
    pub election_id: Option<String>,
    /// Only the entries of these countries (areas); every country when empty.
    #[serde(default)]
    pub area_ids: Vec<String>,
    /// Only the entries of this kind of account.
    #[serde(default)]
    pub account_kind: Option<LogAccountKind>,
    /// The tally authorization view: each tally and closure of voting with
    /// the SBEI signatures and certificates that authorized it.
    #[serde(default)]
    pub tally_authorization: bool,
}

/// The kinds of account the logs can be filtered by.
#[derive(
    Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, EnumString, strum_macros::Display,
)]
#[serde(rename_all = "UPPERCASE")]
#[strum(serialize_all = "UPPERCASE", ascii_case_insensitive)]
pub enum LogAccountKind {
    /// Members of the `sbei` group of the tenant's realm.
    SBEI,
    /// Members of the `ofov` group of the tenant's realm.
    OFOV,
    /// Voters: their entries name a pseudonym, so they are told by kind.
    VOTER,
}

impl LogAccountKind {
    /// The Keycloak group of the tenant realm whose members are of this
    /// kind; `None` for voters.
    pub fn group(self) -> Option<&'static str> {
        match self {
            LogAccountKind::SBEI => Some("sbei"),
            LogAccountKind::OFOV => Some("ofov"),
            LogAccountKind::VOTER => None,
        }
    }
}

/// A Reports-tab row's own filters, from its template's `report_options`:
/// the ids of the `areas` (id, name, annotations) of its `country`, and its
/// `account_kind`. Both unset: no area and no kind, as before they existed.
/// A country no area is of, or an unknown kind, is refused rather than
/// widened to every entry.
pub fn report_options_filters(
    report_options: &ReportOptions,
    areas: &[AnnotatedArea],
) -> Result<(Vec<String>, Option<LogAccountKind>)> {
    let account_kind = given(&report_options.account_kind)
        .map(|kind| {
            LogAccountKind::from_str(kind).map_err(|_| {
                anyhow!("Unknown account kind {kind} in report_options: use SBEI, OFOV or VOTER")
            })
        })
        .transpose()?;
    let area_ids = country_area_ids(given(&report_options.country), areas)?.unwrap_or_default();
    Ok((area_ids, account_kind))
}

/// The statement kinds a voter's actions write.
pub const VOTER_STATEMENT_KINDS: &[&str] = &[
    "CastVote",
    "CastVoteError",
    "VoterPublicKey",
    "KeycloakUserEvent",
    "CertificateAuthEvent",
    "BallotReceived",
    "BallotAudited",
];

/// The statement kinds of the tally authorization view: the tallies and the
/// signing steps that authorize a tally or a closure of voting.
pub const TALLY_AUTHORIZATION_KINDS: &[&str] = &[
    "TallyOpen",
    "TallyClose",
    "SigningRequestSigned",
    "SigningActionExecuted",
];

/// The protected actions whose signatures authorize a tally or a closure.
pub const TALLY_AUTHORIZATION_ACTIONS: &[&str] = &[
    "close-voting",
    "generate-election-returns",
    "transmit-results",
];

fn given(value: &Option<String>) -> Option<&str> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn text_in(column: TextColumn, values: &[&str]) -> Filter {
    Filter::TextIn(
        column,
        values.iter().map(|value| value.to_string()).collect(),
    )
}

impl ActivityLogExportOptions {
    /// A Reports-tab row's `log_view`: the tally authorization view, or
    /// every entry when unset.
    pub fn set_view(&mut self, view: Option<ActivityLogView>) {
        self.tally_authorization = match view.unwrap_or_default() {
            ActivityLogView::ALL_ENTRIES => false,
            ActivityLogView::TALLY_AUTHORIZATION => true,
        };
    }

    /// Whether the export keeps only some entries besides its range.
    pub fn is_scoped(&self) -> bool {
        given(&self.election_id).is_some()
            || self.area_ids.iter().any(|area| !area.trim().is_empty())
            || self.account_kind.is_some()
            || self.tally_authorization
    }

    /// The query's filters: the range, the Post, the countries, the kind of
    /// account (`accounts`: the ids of the accounts of that kind, needed for
    /// SBEI and OFOV) and the tally authorization view.
    pub fn filters(&self, accounts: Option<&[String]>) -> Result<Vec<Filter>> {
        let mut filters: Vec<Filter> = self.range()?.filters(NumberColumn::Created).collect();
        if let Some(election_id) = given(&self.election_id) {
            filters.push(Filter::Text(
                TextColumn::ElectionId,
                SqlCompOperators::Equal,
                election_id.to_string(),
            ));
        }
        let areas: Vec<String> = self
            .area_ids
            .iter()
            .map(|area| area.trim())
            .filter(|area| !area.is_empty())
            .map(str::to_string)
            .collect();
        if !areas.is_empty() {
            filters.push(Filter::TextIn(TextColumn::AreaId, areas));
        }
        match self.account_kind {
            Some(LogAccountKind::VOTER) => {
                filters.push(text_in(TextColumn::StatementKind, VOTER_STATEMENT_KINDS));
            }
            Some(kind) => {
                let accounts = accounts.ok_or_else(|| {
                    anyhow!("The {kind} accounts were not read before the export")
                })?;
                filters.push(Filter::TextIn(TextColumn::UserId, accounts.to_vec()));
            }
            None => {}
        }
        if self.tally_authorization {
            filters.push(text_in(
                TextColumn::StatementKind,
                TALLY_AUTHORIZATION_KINDS,
            ));
        }
        Ok(filters)
    }

    /// Whether a row the query returned belongs in the export: in the tally
    /// authorization view, a signing step only of an action that authorizes
    /// a tally or a closure.
    pub fn keeps(&self, entry: &ElectoralLogMessage) -> bool {
        if !self.tally_authorization {
            return true;
        }
        let Ok(message) = Message::record_deserialize(&entry.message) else {
            return true;
        };
        match &message.statement.body {
            StatementBody::Signing(entry) => {
                serde_json::from_str::<serde_json::Value>(&entry.details_json)
                    .ok()
                    .and_then(|details| details["action"].as_str().map(str::to_string))
                    .is_some_and(|action| TALLY_AUTHORIZATION_ACTIONS.contains(&action.as_str()))
            }
            _ => true,
        }
    }

    /// The range of `created` to export.
    pub fn range(&self) -> Result<MinuteRange> {
        MinuteRange::parse(self.created_from.as_deref(), self.created_to.as_deref())
    }

    /// The chosen zone, if any.
    pub fn zone(&self) -> Result<Option<Tz>> {
        self.time_zone
            .as_deref()
            .map(str::trim)
            .filter(|zone| !zone.is_empty())
            .map(parse_zone)
            .transpose()
    }
}

/// The zone each exported row is shown in: the zone the export chose, else
/// the log zone (`sequent_core::time_zones::log_time_zone`: the primary, or
/// with the ELECTION policy the row's election zone).
#[derive(Debug, Clone, PartialEq)]
pub struct LogZones {
    chosen: Option<Tz>,
    event: Tz,
    elections: HashMap<String, Tz>,
    texts: TimeZoneTexts,
}

/// A stored zone name chrono-tz can't read: UTC, as the resolver's last
/// fallback, with a warning.
fn zone_or_utc(name: &str) -> Tz {
    parse_zone(name).unwrap_or_else(|err| {
        warn!("{err:?}; showing log times in UTC");
        Tz::UTC
    })
}

impl LogZones {
    pub fn new(
        chosen: Option<Tz>,
        event: Option<&ElectionEventPresentation>,
        elections: &[(String, Option<ElectionPresentation>)],
    ) -> Self {
        Self::with_defaults(chosen, event, elections, &serde_json::Value::Null)
    }

    fn with_defaults(
        chosen: Option<Tz>,
        event: Option<&ElectionEventPresentation>,
        elections: &[(String, Option<ElectionPresentation>)],
        defaults: &serde_json::Value,
    ) -> Self {
        LogZones {
            chosen,
            texts: TimeZoneTexts::from_variables(&template_time_variables(event, None, defaults)),
            event: zone_or_utc(&log_time_zone(event, None)),
            elections: elections
                .iter()
                .map(|(id, presentation)| {
                    (
                        id.clone(),
                        zone_or_utc(&log_time_zone(event, presentation.as_ref())),
                    )
                })
                .collect(),
        }
    }

    /// Uses the shared template formatter's defaults and scoped overrides.
    pub fn label(&self, zone: Tz, instant: DateTime<Utc>) -> String {
        self.texts.label(zone.name(), instant)
    }

    /// "April 09, 2028 06:00:03 PhST": a time in `zone` with its label.
    pub fn labelled(&self, ts: i64, zone: Tz, what: &str) -> Result<String> {
        let at = instant(ts, what)?;
        Ok(self.texts.date_time_zone(
            at,
            zone.name(),
            "%B %d, %Y %H:%M:%S",
            DateTimeZoneStyle::Label,
        ))
    }

    /// The zone of a row of `election_id` (event-wide rows: the event's).
    pub fn zone_of(&self, election_id: Option<&str>) -> Tz {
        self.chosen.unwrap_or_else(|| {
            election_id
                .and_then(|id| self.elections.get(id))
                .copied()
                .unwrap_or(self.event)
        })
    }
}

/// A Unix time in seconds as an instant.
fn instant(ts: i64, what: &str) -> Result<DateTime<Utc>> {
    DateTime::<Utc>::from_timestamp(ts, 0).ok_or_else(|| anyhow!("Error parsing {what}: {ts}"))
}

/// RFC 3339 in `zone`'s offset: "2028-04-09T06:00:03+08:00".
fn rfc3339_in(ts: i64, zone: Tz, what: &str) -> Result<String> {
    Ok(instant(ts, what)?
        .with_timezone(&zone)
        .to_rfc3339_opts(SecondsFormat::Secs, false))
}

/// One changed field of an administrative change, as the signed entry
/// records it: a secret shows no value, a long text its SHA-256.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct LogFieldChange {
    pub field: String,
    pub old: String,
    pub new: String,
}

/// The authorization a signing step records: the protected action, its
/// request, who signed and the certificate the signature was checked with.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct LogAuthorization {
    pub action: String,
    pub code: String,
    pub signer: String,
    pub certificate_subject: String,
    pub certificate_serial: String,
    pub certificate_fingerprint: String,
}

/// What an entry's signed details say beyond its head: the object and
/// fields an administrative change changed, or a signing step's
/// authorization.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EntryDetails {
    pub object: String,
    pub changes: Vec<LogFieldChange>,
    pub authorization: Option<LogAuthorization>,
}

fn json_text(value: &serde_json::Value, key: &str) -> String {
    match &value[key] {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// A changed field's value as printed: absent is empty, a text as is.
fn change_value(change: &serde_json::Value, side: &str) -> String {
    if change["secret"].as_bool() == Some(true) {
        return "(secret)".to_string();
    }
    let digest = json_text(change, &format!("{side}_sha256"));
    if !digest.is_empty() {
        return format!("sha256:{digest}");
    }
    json_text(change, side)
}

impl EntryDetails {
    /// The details of `message`, an entry of `username`.
    pub fn of(message: &Message, username: Option<&str>) -> Self {
        let read = |details_json: &str| {
            serde_json::from_str::<serde_json::Value>(details_json).unwrap_or_default()
        };
        match &message.statement.body {
            StatementBody::Audit(entry) => {
                let details = read(&entry.details_json);
                let object = &details["object"];
                let name = Some(json_text(object, "name"))
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| json_text(object, "id"));
                let kind = json_text(object, "type");
                let changes = details["changes"]
                    .as_array()
                    .map(|changes| {
                        changes
                            .iter()
                            .map(|change| LogFieldChange {
                                field: json_text(change, "path"),
                                old: change_value(change, "old"),
                                new: change_value(change, "new"),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                EntryDetails {
                    object: format!("{kind} {name}").trim().to_string(),
                    changes,
                    authorization: None,
                }
            }
            StatementBody::Signing(entry) => {
                let details = read(&entry.details_json);
                let certificate = &details["certificate"];
                let signer = username
                    .filter(|username| !username.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| json_text(&details, "final_signer"));
                EntryDetails {
                    authorization: Some(LogAuthorization {
                        action: json_text(&details, "action"),
                        code: json_text(&details, "code"),
                        signer,
                        certificate_subject: json_text(certificate, "subject"),
                        certificate_serial: json_text(certificate, "serial"),
                        certificate_fingerprint: json_text(certificate, "fingerprint"),
                    }),
                    ..Default::default()
                }
            }
            _ => EntryDetails::default(),
        }
    }

    /// The changed fields, their old and their new values as three JSON
    /// lists in the same order; empty when nothing changed.
    fn change_columns(&self) -> (String, String, String) {
        if self.changes.is_empty() {
            return Default::default();
        }
        let list = |pick: fn(&LogFieldChange) -> &String| {
            serde_json::to_string(&self.changes.iter().map(pick).collect::<Vec<_>>())
                .unwrap_or_default()
        };
        (
            list(|change| &change.field),
            list(|change| &change.old),
            list(|change| &change.new),
        )
    }
}

/// Who authorized a tally or a closure of voting `message` records: the
/// signer of a signing step of such an action, or who ran the tally.
fn authorized_by(message: &Message, details: &EntryDetails, username: &str) -> String {
    match (&message.statement.body, &details.authorization) {
        (StatementBody::TallyOpen(_) | StatementBody::TallyClose(_), _) => username.to_string(),
        (StatementBody::Signing(_), Some(authorization))
            if TALLY_AUTHORIZATION_ACTIONS.contains(&authorization.action.as_str()) =>
        {
            authorization.signer.clone()
        }
        _ => String::new(),
    }
}

/// SHA-256 of the signed entries a file prints, in order.
fn entries_sha256<'a>(entries: impl Iterator<Item = &'a [u8]>) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for entry in entries {
        hasher.update((entry.len() as u64).to_be_bytes());
        hasher.update(entry);
    }
    hex::encode(hasher.finalize())
}

/// A row of the PDF. The template prints `created_label` and
/// `statement_timestamp_label` (the time in the row's zone with the zone's
/// label), their UTC instants and the IANA name. `created` and
/// `statement_timestamp` stay RFC 3339 for custom templates.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ActivityLogRow {
    id: i64,
    created: String,
    created_label: String,
    #[serde(default)]
    created_utc: String,
    statement_timestamp: String,
    statement_timestamp_label: String,
    #[serde(default)]
    statement_timestamp_utc: String,
    statement_kind: String,
    event_type: String,
    log_type: String,
    description: String,
    message: String,
    user_id: String,
    /// The username the entry names, empty when it names none.
    #[serde(default)]
    username: String,
    time_zone: String,
    /// The Post and the country of the entry, empty when it has none.
    #[serde(default)]
    election_id: String,
    #[serde(default)]
    area_id: String,
    /// What an administrative change changed, each field from old to new.
    #[serde(default)]
    object: String,
    #[serde(default)]
    changes: Vec<LogFieldChange>,
    /// The signature that authorized a signing step's action.
    #[serde(default)]
    authorization: Option<LogAuthorization>,
    /// Who authorized a tally or a closure of voting: the signer of its
    /// signing step, or the account that ran the tally. Empty otherwise.
    #[serde(default)]
    authorized_by: String,
}

/// A row of the CSV export: the board row, then the head's event type and
/// log type, then `created` as an ISO 8601 UTC instant, as the time in the
/// row's zone (RFC 3339 with its offset) and the zone's IANA name. New
/// columns go at the end, and the importer reads the columns it needs by
/// name, so files with and without them import.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ElectoralLogCsvRow {
    pub id: i64,
    pub created: i64,
    pub statement_timestamp: i64,
    pub statement_kind: String,
    pub message: String,
    pub data: String,
    pub user_id: Option<String>,
    pub username: Option<String>,
    pub event_type: String,
    pub log_type: String,
    pub created_utc: String,
    pub created_local: String,
    pub time_zone: String,
    #[serde(default)]
    pub election_id: String,
    #[serde(default)]
    pub area_id: String,
    /// The object an administrative change is about.
    #[serde(default)]
    pub object: String,
    /// The changed fields, their old and their new values: JSON lists in
    /// the same order.
    #[serde(default)]
    pub changed_fields: String,
    #[serde(default)]
    pub old_values: String,
    #[serde(default)]
    pub new_values: String,
    /// A signing step's action, request code, signer and certificate.
    #[serde(default)]
    pub signing_action: String,
    #[serde(default)]
    pub signing_code: String,
    #[serde(default)]
    pub signer: String,
    #[serde(default)]
    pub certificate_subject: String,
    #[serde(default)]
    pub certificate_serial: String,
    #[serde(default)]
    pub certificate_fingerprint: String,
}

impl ElectoralLogCsvRow {
    pub fn new(entry: ElectoralLogMessage, zones: &LogZones) -> Result<Self> {
        let zone = zones.zone_of(entry.election_id.as_deref());
        let election_id = entry.election_id.clone().unwrap_or_default();
        let area_id = entry.area_id.clone().unwrap_or_default();
        let details = Message::record_deserialize(&entry.message)
            .map(|message| EntryDetails::of(&message, entry.username.as_deref()))
            .map_err(|e| anyhow!("Error deserializing message: {e:?}"))?;
        let (changed_fields, old_values, new_values) = details.change_columns();
        let authorization = details.authorization.clone().unwrap_or_default();
        let row = ElectoralLogRow::try_from(entry)?;
        let head = row
            .statement_head_data()
            .context("Error reading the statement head")?;
        Ok(ElectoralLogCsvRow {
            id: row.id,
            created: row.created,
            statement_timestamp: row.statement_timestamp,
            statement_kind: row.statement_kind,
            message: row.message.replace('\n', " ").replace('\r', " "),
            data: row.data,
            user_id: row.user_id,
            username: row.username,
            event_type: head.event_type,
            log_type: head.log_type,
            created_utc: instant(row.created, "created")?
                .to_rfc3339_opts(SecondsFormat::Secs, true),
            created_local: rfc3339_in(row.created, zone, "created")?,
            time_zone: zone.name().to_string(),
            election_id,
            area_id,
            object: details.object,
            changed_fields,
            old_values,
            new_values,
            signing_action: authorization.action,
            signing_code: authorization.code,
            signer: authorization.signer,
            certificate_subject: authorization.certificate_subject,
            certificate_serial: authorization.certificate_serial,
            certificate_fingerprint: authorization.certificate_fingerprint,
        })
    }
}

/// Struct for User Data
/// act_log is for PDF
/// electoral_log is for CSV
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct UserData {
    pub act_log: Vec<ActivityLogRow>,
    pub electoral_log: Vec<ElectoralLogRow>,
    /// The hash-chain check of the log, printed on the first PDF.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_integrity: Option<LogIntegrity>,
    /// What the operator chose: the range, the zone and the filters.
    #[serde(default)]
    pub export_filters: ActivityLogExportOptions,
    /// When the report was generated (UTC, RFC 3339) and by whom.
    #[serde(default)]
    pub generated_at: String,
    #[serde(default)]
    pub generated_by: String,
    /// SHA-256 of the signed log entries this file prints, in order.
    #[serde(default)]
    pub report_hash: String,
}

/// Findings printed on the report; the count is always printed.
const PRINTED_FINDINGS: usize = 20;

/// The result of checking the event's electoral log (its hash tree against
/// the signed checkpoints published of it) when the report was generated.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct LogIntegrity {
    pub passed: bool,
    pub board: String,
    pub entries: i64,
    pub root: String,
    pub published_checkpoints: usize,
    pub findings_count: usize,
    pub findings: Vec<String>,
    /// Why the check could not run; it then did not pass.
    pub error: Option<String>,
}

impl LogIntegrity {
    pub fn from_audit(result: &Result<AuditResult>) -> Self {
        match result {
            Ok(audit) => LogIntegrity {
                passed: audit.findings.is_empty(),
                board: audit.board.clone(),
                entries: audit.tree_size,
                root: audit.root.clone(),
                published_checkpoints: audit.published_checkpoints,
                findings_count: audit.findings.len(),
                findings: audit
                    .findings
                    .iter()
                    .take(PRINTED_FINDINGS)
                    .cloned()
                    .collect(),
                error: None,
            },
            Err(error) => LogIntegrity {
                passed: false,
                board: String::new(),
                entries: 0,
                root: String::new(),
                published_checkpoints: 0,
                findings_count: 0,
                findings: vec![],
                error: Some(format!("{error:#}")),
            },
        }
    }
}

/// Struct for System Data
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SystemData {
    pub rendered_user_template: String,
}

/// Implementation of TemplateRenderer for Activity Logs
#[derive(Debug)]
pub struct ActivityLogsTemplate {
    ids: ReportOrigins,
    report_format: ReportFormat,
    formats: Vec<OutputFormat>,
    options: ActivityLogExportOptions,
    zones: OnceCell<LogZones>,
    /// The ids of the accounts of the kind the export keeps, read once.
    accounts: OnceCell<Option<Vec<String>>>,
    /// The hash-chain check, run once and printed on every PDF.
    integrity: OnceCell<LogIntegrity>,
}

/// The ids of the members of `group` (any case) in `realm`.
#[instrument(err, skip(keycloak_transaction))]
pub async fn group_member_ids(
    keycloak_transaction: &Transaction<'_>,
    realm: &str,
    group: &str,
) -> Result<Vec<String>> {
    let rows = keycloak_transaction
        .query(
            "SELECT DISTINCT u.id
             FROM user_entity u
             JOIN realm r ON r.id = u.realm_id
             JOIN user_group_membership m ON m.user_id = u.id
             JOIN keycloak_group g ON g.id = m.group_id AND g.realm_id = u.realm_id
             WHERE r.name = $1 AND lower(g.name) = lower($2)",
            &[&realm, &group],
        )
        .await
        .context("Error reading the members of a group")?;
    rows.iter()
        .map(|row| row.try_get::<_, String>(0).map_err(Into::into))
        .collect()
}

impl ActivityLogsTemplate {
    /// An export in the one format its caller chose.
    pub fn new(ids: ReportOrigins, report_format: ReportFormat) -> Self {
        ActivityLogsTemplate {
            ids,
            report_format,
            formats: vec![match report_format {
                ReportFormat::CSV => OutputFormat::Csv,
                ReportFormat::PDF => OutputFormat::Pdf,
            }],
            options: ActivityLogExportOptions::default(),
            zones: OnceCell::new(),
            accounts: OnceCell::new(),
            integrity: OnceCell::new(),
        }
    }

    /// The report in the formats its definition asks for.
    /// A report of a Post keeps the Post's entries.
    pub fn in_formats(ids: ReportOrigins, formats: Vec<OutputFormat>) -> Self {
        let options = ActivityLogExportOptions {
            election_id: ids.election_id.clone(),
            ..Default::default()
        };
        ActivityLogsTemplate {
            formats,
            ..Self::new(ids, ReportFormat::PDF)
        }
        .with_options(options)
    }

    /// A Reports-tab row also keeps the country, the kind of account and the
    /// view its template's `report_options` name; unset, the export is
    /// unchanged.
    #[instrument(err, skip_all)]
    pub async fn with_report_options(
        mut self,
        hasura_transaction: &Transaction<'_>,
    ) -> Result<Self> {
        let report_options = self
            .user_tpl_and_extra_cfg_provider(hasura_transaction)
            .await?
            .1
            .report_options;
        let areas = match given(&report_options.country) {
            None => vec![],
            Some(_) => {
                event_annotated_areas(
                    hasura_transaction,
                    &self.ids.tenant_id,
                    &self.ids.election_event_id,
                )
                .await?
            }
        };
        let (area_ids, account_kind) = report_options_filters(&report_options, &areas)?;
        self.options.area_ids = area_ids;
        self.options.account_kind = account_kind;
        self.options.set_view(report_options.log_view);
        Ok(self)
    }

    /// The ids of the accounts of the kind the export keeps (SBEI or OFOV),
    /// read once from the tenant's realm.
    async fn accounts(&self, keycloak_transaction: &Transaction<'_>) -> Result<Option<&[String]>> {
        let ids = self
            .accounts
            .get_or_try_init(|| async {
                match self.options.account_kind.and_then(LogAccountKind::group) {
                    Some(group) => group_member_ids(
                        keycloak_transaction,
                        &get_tenant_realm(&self.ids.tenant_id),
                        group,
                    )
                    .await
                    .map(Some),
                    None => Ok(None),
                }
            })
            .await?;
        Ok(ids.as_deref())
    }

    /// The query of the export's rows, the accounts read before.
    fn scoped_query(&self) -> Result<LogQuery> {
        let accounts = self.accounts.get().and_then(|ids| ids.as_deref());
        Ok(LogQuery {
            filters: self.options.filters(accounts)?,
            order: vec![(OrderColumn::Id, SortDirection::Asc)],
            ..LogQuery::default()
        })
    }

    fn export_name(&self) -> String {
        format!("export-election-event-logs-{}", self.ids.election_event_id)
    }

    /// The export's range as the log list's filter (inclusive to the minute).
    fn range_filter(&self) -> Option<HashMap<OrderField, String>> {
        let mut filter = HashMap::new();
        let bounds = [
            (OrderField::CreatedFrom, &self.options.created_from),
            (OrderField::CreatedTo, &self.options.created_to),
        ];
        for (field, value) in bounds {
            if let Some(value) = value.as_ref().filter(|value| !value.trim().is_empty()) {
                filter.insert(field, value.clone());
            }
        }
        (!filter.is_empty()).then_some(filter)
    }

    /// The Logs tab's export: a range and a zone.
    pub fn with_options(mut self, options: ActivityLogExportOptions) -> Self {
        self.options = options;
        self
    }

    /// The zone of each row, read once per export.
    #[instrument(err, skip_all)]
    async fn log_zones(&self, hasura_transaction: &Transaction<'_>) -> Result<&LogZones> {
        self.zones
            .get_or_try_init(|| async {
                let chosen = self.options.zone()?;
                let tenant_id = self.ids.tenant_id.as_str();
                let election_event_id = self.ids.election_event_id.as_str();
                let event =
                    get_election_event_by_id(hasura_transaction, tenant_id, election_event_id)
                        .await
                        .context("Error reading the election event")?;
                // A presentation that doesn't read never blocks the export:
                // its rows show in UTC, the resolver's last fallback.
                let event_presentation = event.get_presentation().unwrap_or_else(|err| {
                    warn!("Error reading the event presentation: {err:?}");
                    None
                });
                let defaults = load_i18n_defaults().await;
                if chosen.is_some() {
                    // Every row in the chosen zone; the event gives the labels.
                    return Ok(LogZones::with_defaults(
                        chosen,
                        event_presentation.as_ref(),
                        &[],
                        &defaults,
                    ));
                }
                let elections: Vec<(String, Option<ElectionPresentation>)> =
                    get_elections(hasura_transaction, tenant_id, election_event_id)
                        .await
                        .context("Error reading the elections")?
                        .into_iter()
                        .map(|election| {
                            let presentation = election.get_presentation();
                            (election.id, presentation)
                        })
                        .collect();
                Ok(LogZones::with_defaults(
                    None,
                    event_presentation.as_ref(),
                    &elections,
                    &defaults,
                ))
            })
            .await
    }

    /// The CSV of every row with the zone columns in UTC, as the election
    /// event export (a backup the importer reads) writes it.
    pub async fn generate_export_csv_data(&self, name: &str) -> Result<NamedTempFile> {
        self.generate_export_csv_data_in(name, &LogZones::new(Some(Tz::UTC), None, &[]), None)
            .await
    }

    /// The CSV of the rows in the export's range, each row's time in its
    /// zone, streamed from the electoral-log board in batches. Its first
    /// line names the configuration of an event imported from a signed one.
    #[instrument(err, skip(self, zones, stamp))]
    pub async fn generate_export_csv_data_in(
        &self,
        name: &str,
        zones: &LogZones,
        stamp: Option<&ConfigurationStamp>,
    ) -> Result<NamedTempFile> {
        let mut temp_file =
            generate_temp_file(name, ".csv").with_context(|| "Error creating named temp file")?;
        let mut csv_writer = csv_export_writer(temp_file.as_file_mut(), stamp)?;
        self.export_rows(zones, |row| {
            csv_writer
                .serialize(row)
                .map_err(|e| anyhow!("Error serializing to CSV: {e:?}"))
        })
        .await?;
        csv_writer
            .flush()
            .map_err(|e| anyhow!("Error flushing CSV writer: {e:?}"))?;
        drop(csv_writer);

        Ok(temp_file)
    }

    /// The same rows as PostgreSQL statements: the table and an `INSERT` for
    /// each row, in one transaction. Its first line names the configuration
    /// of an event imported from a signed one.
    #[instrument(err, skip(self, zones, stamp))]
    pub async fn generate_export_sql_data_in(
        &self,
        name: &str,
        zones: &LogZones,
        stamp: Option<&ConfigurationStamp>,
    ) -> Result<NamedTempFile> {
        let mut temp_file =
            generate_temp_file(name, ".sql").with_context(|| "Error creating named temp file")?;
        let file = temp_file.as_file_mut();
        file.write_all(sql_header(stamp).as_bytes())
            .context("Error writing the SQL export")?;
        self.export_rows(zones, |row| {
            file.write_all(sql_insert(&row).as_bytes())
                .context("Error writing the SQL export")
        })
        .await?;
        file.write_all(SQL_FOOTER.as_bytes())
            .context("Error writing the SQL export")?;
        file.flush().context("Error flushing the SQL export")?;

        Ok(temp_file)
    }

    /// Each row in the export's range, in the order of the board, streamed
    /// from it in batches.
    async fn export_rows(
        &self,
        zones: &LogZones,
        mut write: impl FnMut(ElectoralLogCsvRow) -> Result<()>,
    ) -> Result<()> {
        let scoped = self.scoped_query()?;
        let limit = ELECTORAL_LOG_ROWS_LIMIT as i64;
        let mut last_id: i64 = 0;
        let slug = std::env::var("ENV_SLUG").with_context(|| "missing env var ENV_SLUG")?;
        let board_name = get_event_board(
            self.ids.tenant_id.as_str(),
            self.ids.election_event_id.as_str(),
            &slug,
        );

        let board_client = get_board_client().await?;

        loop {
            info!("last_id: {last_id}");
            let query = LogQuery {
                filters: std::iter::once(Filter::Number(
                    NumberColumn::Id,
                    NumberComparison::GreaterThan,
                    last_id,
                ))
                .chain(scoped.filters.iter().cloned())
                .collect(),
                order: vec![(OrderColumn::Id, SortDirection::Asc)],
                limit,
                ..LogQuery::default()
            };
            let msgs = board_client
                .query(&board_name, &query)
                .await
                .map_err(|e| anyhow!("Error fetching electoral log batch: {e:?}"))?;

            let batch_size = msgs.len() * mem::size_of::<ElectoralLogMessage>();
            info!(
                "Logs batch size: {} entries ({} bytes)",
                msgs.len(),
                batch_size
            );
            let is_last_batch = msgs.len() < limit as usize;

            for entry in msgs {
                last_id = entry.id;
                if !self.options.keeps(&entry) {
                    continue;
                }
                let row = ElectoralLogCsvRow::new(entry, zones)
                    .map_err(|e| anyhow!("Error converting log entry to row: {e:?}"))?;
                write(row)?;
            }

            if is_last_batch {
                break;
            }
        }

        Ok(())
    }
}

/// The writer of a CSV export of the log into `file`. For an event imported
/// from a signed configuration the file starts with a comment line naming
/// it, which `exported_log_reader` skips; otherwise with its header row.
pub fn csv_export_writer<W: Write>(
    mut file: W,
    stamp: Option<&ConfigurationStamp>,
) -> Result<csv::Writer<W>> {
    file.write_all(csv_stamp_line(stamp).as_bytes())
        .context("Error writing the CSV export")?;
    Ok(WriterBuilder::new().from_writer(file))
}

/// The table an SQL export of the log fills.
pub const SQL_TABLE: &str = "electoral_log";
const SQL_FOOTER: &str = "COMMIT;\n";

/// A text as an SQL literal. PostgreSQL text holds no NUL.
fn sql_text(value: &str) -> String {
    format!("'{}'", value.replace('\0', "").replace('\'', "''"))
}

fn sql_optional_text(value: Option<&str>) -> String {
    value.map(sql_text).unwrap_or_else(|| "NULL".to_string())
}

/// What an SQL export starts with: the configuration it came from, as a
/// comment, for an event imported from a signed one, and the table.
pub fn sql_header(stamp: Option<&ConfigurationStamp>) -> String {
    let comment = stamp
        .map(|stamp| format!("-- {}\n", stamp.line()))
        .unwrap_or_default();
    format!(
        "{comment}BEGIN;\n\
         CREATE TABLE {SQL_TABLE} (\n  \
         id BIGINT PRIMARY KEY,\n  \
         created BIGINT NOT NULL,\n  \
         statement_timestamp BIGINT NOT NULL,\n  \
         statement_kind TEXT NOT NULL,\n  \
         message TEXT NOT NULL,\n  \
         data TEXT NOT NULL,\n  \
         user_id TEXT,\n  \
         username TEXT,\n  \
         event_type TEXT NOT NULL,\n  \
         log_type TEXT NOT NULL,\n  \
         created_utc TIMESTAMPTZ NOT NULL,\n  \
         created_local TEXT NOT NULL,\n  \
         time_zone TEXT NOT NULL,\n  \
         election_id TEXT NOT NULL,\n  \
         area_id TEXT NOT NULL,\n  \
         object TEXT NOT NULL,\n  \
         changed_fields TEXT NOT NULL,\n  \
         old_values TEXT NOT NULL,\n  \
         new_values TEXT NOT NULL,\n  \
         signing_action TEXT NOT NULL,\n  \
         signing_code TEXT NOT NULL,\n  \
         signer TEXT NOT NULL,\n  \
         certificate_subject TEXT NOT NULL,\n  \
         certificate_serial TEXT NOT NULL,\n  \
         certificate_fingerprint TEXT NOT NULL\n\
         );\n"
    )
}

/// A row of the log as its `INSERT`, on one line.
pub fn sql_insert(row: &ElectoralLogCsvRow) -> String {
    format!(
        "INSERT INTO {SQL_TABLE} VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, \
         {}, {}, {}, {}, {}, {}, {}, {}, {}, {});\n",
        row.id,
        row.created,
        row.statement_timestamp,
        sql_text(&row.statement_kind),
        sql_text(&row.message),
        sql_text(&row.data.replace('\n', " ").replace('\r', " ")),
        sql_optional_text(row.user_id.as_deref()),
        sql_optional_text(row.username.as_deref()),
        sql_text(&row.event_type),
        sql_text(&row.log_type),
        sql_text(&row.created_utc),
        sql_text(&row.created_local),
        sql_text(&row.time_zone),
        sql_text(&row.election_id),
        sql_text(&row.area_id),
        sql_text(&row.object),
        sql_text(&row.changed_fields),
        sql_text(&row.old_values),
        sql_text(&row.new_values),
        sql_text(&row.signing_action),
        sql_text(&row.signing_code),
        sql_text(&row.signer),
        sql_text(&row.certificate_subject),
        sql_text(&row.certificate_serial),
        sql_text(&row.certificate_fingerprint),
    )
}

impl ActivityLogRow {
    pub fn new(electoral_log: ElectoralLogMessage, zones: &LogZones) -> Result<Self> {
        let zone = zones.zone_of(electoral_log.election_id.as_deref());
        let user_id = match electoral_log.user_id {
            Some(user_id) => user_id.to_string(),
            None => "-".to_string(),
        };
        let username = electoral_log.username.clone().unwrap_or_default();

        let statement_timestamp = rfc3339_in(
            electoral_log.statement_timestamp,
            zone,
            "statement_timestamp",
        )?;
        let created = rfc3339_in(electoral_log.created, zone, "created")?;
        let statement_timestamp_label = zones.labelled(
            electoral_log.statement_timestamp,
            zone,
            "statement_timestamp",
        )?;
        let created_label = zones.labelled(electoral_log.created, zone, "created")?;
        let created_utc =
            instant(electoral_log.created, "created")?.to_rfc3339_opts(SecondsFormat::Secs, true);
        let statement_timestamp_utc =
            instant(electoral_log.statement_timestamp, "statement_timestamp")?
                .to_rfc3339_opts(SecondsFormat::Secs, true);

        let deserialized_message = Message::record_deserialize(&electoral_log.message)
            .map_err(|e| anyhow!("Error deserializing message: {e:?}"))?;

        let details = EntryDetails::of(&deserialized_message, electoral_log.username.as_deref());
        let authorized_by = authorized_by(&deserialized_message, &details, &username);
        let head_data = deserialized_message.statement.head.clone();
        let event_type = head_data.event_type.to_string();
        let log_type = head_data.log_type.to_string();
        let description = head_data.description;

        Ok(ActivityLogRow {
            id: electoral_log.id,
            user_id,
            username,
            created,
            created_label,
            created_utc,
            statement_timestamp,
            statement_timestamp_label,
            statement_timestamp_utc,
            statement_kind: electoral_log.statement_kind,
            event_type,
            log_type,
            description,
            message: deserialized_message.to_string(),
            time_zone: zone.name().to_string(),
            election_id: electoral_log.election_id.unwrap_or_default(),
            area_id: electoral_log.area_id.unwrap_or_default(),
            object: details.object,
            changes: details.changes,
            authorization: details.authorization,
            authorized_by,
        })
    }
}

#[async_trait]
impl TemplateRenderer for ActivityLogsTemplate {
    type UserData = UserData;
    type SystemData = SystemData;

    fn get_report_type(&self) -> ReportType {
        ReportType::ACTIVITY_LOGS
    }

    fn get_tenant_id(&self) -> String {
        self.ids.tenant_id.clone()
    }

    fn get_election_event_id(&self) -> String {
        self.ids.election_event_id.clone()
    }

    fn get_initial_template_alias(&self) -> Option<String> {
        self.ids.template_alias.clone()
    }

    fn get_report_origin(&self) -> ReportOriginatedFrom {
        self.ids.report_origin
    }

    fn base_name(&self) -> String {
        "activity_logs".to_string()
    }

    fn prefix(&self) -> String {
        format!("activity_logs_{}", rand::random::<u64>())
    }
    /// The logs always render their PDF in batches, delivered in a ZIP.
    fn renders_pdf_in_batches(&self, _items_count: i64, _per_report_limit: i64) -> bool {
        true
    }

    async fn count_items(
        &self,
        _hasura_transaction: &Transaction<'_>,
        keycloak_transaction: &Transaction<'_>,
    ) -> Result<Option<i64>> {
        // A scoped export counts the rows its filters keep.
        if self.options.is_scoped() {
            self.accounts(keycloak_transaction).await?;
            let slug = std::env::var("ENV_SLUG").with_context(|| "missing env var ENV_SLUG")?;
            let board_name = get_event_board(
                self.ids.tenant_id.as_str(),
                self.ids.election_event_id.as_str(),
                &slug,
            );
            let total = get_board_client()
                .await?
                .count(&board_name, &self.scoped_query()?)
                .await
                .map_err(|e| anyhow!("Error counting the export's log entries: {e:?}"))?;
            return Ok(Some(total));
        }
        // A ranged export counts the rows in its range, so each batch has rows.
        if let Some(filter) = self.range_filter() {
            let total = count_electoral_log(GetElectoralLogBody {
                tenant_id: self.ids.tenant_id.clone(),
                election_event_id: self.ids.election_event_id.clone(),
                filter: Some(filter),
                ..Default::default()
            })
            .await
            .map_err(|e| anyhow!("Error counting electoral log messages in range: {e:?}"))?;
            return Ok(Some(total));
        }
        let client = get_board_client().await?;
        let slug = std::env::var("ENV_SLUG").with_context(|| "missing env var ENV_SLUG")?;
        let board_name = get_event_board(
            self.ids.tenant_id.as_str(),
            self.ids.election_event_id.as_str(),
            &slug,
        );
        let total = client
            .count_electoral_log_messages(&board_name, None)
            .await
            .map_err(|e| anyhow!("Error counting electoral log messages: {e:?}"))?;
        Ok(Some(total))
    }

    #[instrument(err, skip_all)]
    async fn prepare_user_data_batch(
        &self,
        hasura_transaction: &Transaction<'_>,
        _keycloak_transaction: &Transaction<'_>,
        offset: &mut i64,
        limit: i64,
    ) -> Result<Self::UserData> {
        let mut act_log: Vec<ActivityLogRow> = vec![];
        let mut electoral_log: Vec<ElectoralLogRow> = vec![];
        let range = self.options.range()?;
        let zones = self.log_zones(hasura_transaction).await?;
        let client = get_board_client().await?;
        let slug = std::env::var("ENV_SLUG").with_context(|| "missing env var ENV_SLUG")?;
        let board_name = get_event_board(
            self.ids.tenant_id.as_str(),
            self.ids.election_event_id.as_str(),
            &slug,
        );
        // Uses offset-based pagination because the caller framework pre-computes
        // `offset = batch_index * limit` and processes batches in parallel (rayon),
        // which is incompatible with cursor-based pagination.
        let msgs = if self.options.is_scoped() {
            // The batch's rows that the export's filters keep (the count
            // was of those too).
            let query = LogQuery {
                limit,
                offset: *offset,
                ..self.scoped_query()?
            };
            client.query(&board_name, &query).await
        } else if range.is_unbounded() {
            client
                .get_electoral_log_messages_at_offset(&board_name, limit, *offset)
                .await
        } else {
            // The batch's rows within the range (the count was of the range too).
            client
                .get_electoral_log_messages_filtered(
                    &board_name,
                    None,
                    range.start,
                    range.end.map(|end| end - 1),
                    Some(limit),
                    Some(*offset),
                    Some(HashMap::from([("id".to_string(), "asc".to_string())])),
                )
                .await
        }
        .map_err(|e| anyhow!("Failed to get electoral log messages batch: {e:?}"))?;
        info!("Format: {:#?}", self.report_format);
        let mut printed: Vec<Vec<u8>> = vec![];
        for entry in msgs {
            if !range.contains(entry.created) || !self.options.keeps(&entry) {
                continue;
            }
            printed.push(entry.message.clone());
            match self.report_format {
                ReportFormat::PDF => {
                    act_log.push(ActivityLogRow::new(entry, zones)?);
                }
                ReportFormat::CSV => {
                    electoral_log.push(entry.try_into()?);
                }
            }
        }

        // Every PDF says whether the log's hash chain verifies; the check
        // runs once per report.
        let log_integrity = if self.report_format == ReportFormat::PDF {
            Some(
                self.integrity
                    .get_or_init(|| async {
                        let audit = run_electoral_log_audit(
                            &self.ids.tenant_id,
                            &self.ids.election_event_id,
                        )
                        .await;
                        if let Err(error) = &audit {
                            warn!("The activity log report could not check the log: {error:?}");
                        }
                        LogIntegrity::from_audit(&audit)
                    })
                    .await
                    .clone(),
            )
        } else {
            None
        };

        Ok(UserData {
            act_log,
            electoral_log,
            log_integrity,
            export_filters: self.options.clone(),
            generated_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
            generated_by: self.ids.executer_username.clone().unwrap_or_default(),
            report_hash: entries_sha256(printed.iter().map(Vec::as_slice)),
        })
    }

    #[instrument(err, skip_all)]
    async fn prepare_user_data(
        &self,
        _hasura_transaction: &Transaction<'_>,
        _keycloak_transaction: &Transaction<'_>,
    ) -> Result<Self::UserData> {
        Err(anyhow!(
            "prepare_user_data should not be used for this report type, use prepare_user_data_batch instead"
        ))
    }

    #[instrument(err, skip_all)]
    async fn prepare_system_data(
        &self,
        rendered_user_template: String,
    ) -> Result<Self::SystemData> {
        let public_asset_path = get_public_assets_path_env_var()?;
        let minio_endpoint_base =
            get_minio_url().with_context(|| "Error getting minio endpoint")?;

        Ok(SystemData {
            rendered_user_template,
        })
    }

    /// The formats it was built for: the one an export from the Logs tab
    /// asked for, or those the Reports tab read from its report.
    fn output_formats(&self, _report: Option<&Report>) -> Result<Vec<OutputFormat>> {
        Ok(self.formats.clone())
    }

    fn requested_by(&self) -> Option<String> {
        self.ids.executer_username.clone()
    }

    #[instrument(err, skip_all)]
    async fn write_format(
        &self,
        format: OutputFormat,
        hasura_transaction: &Transaction<'_>,
        keycloak_transaction: &Transaction<'_>,
        stamp: Option<&ConfigurationStamp>,
        directory: &Path,
    ) -> Result<Option<GeneratedFile>> {
        let name = self.export_name();
        let zones = self.log_zones(hasura_transaction).await?;
        self.accounts(keycloak_transaction).await?;
        let temp_file = match format {
            OutputFormat::Csv => self.generate_export_csv_data_in(&name, zones, stamp).await,
            OutputFormat::Sql => self.generate_export_sql_data_in(&name, zones, stamp).await,
            OutputFormat::Pdf | OutputFormat::Xml => return Ok(None),
        }
        .map_err(|e| anyhow!("Error generating export data: {e:?}"))?;
        let full_name = format!("{name}.{}", format.extension());
        let path = directory.join(&full_name);
        std::fs::copy(temp_file.path(), &path)
            .with_context(|| format!("Error writing {full_name}"))?;
        Ok(Some(GeneratedFile {
            name: full_name,
            path: path.to_string_lossy().to_string(),
            media_type: format.media_type().to_string(),
        }))
    }

    #[instrument(err, skip_all)]
    async fn execute_report(
        &self,
        document_id: &str,
        tenant_id: &str,
        election_event_id: &str,
        is_scheduled_task: bool,
        recipients: Vec<String>,
        generate_mode: GenerateReportMode,
        report: Option<Report>,
        hasura_transaction: &Transaction<'_>,
        keycloak_transaction: &Transaction<'_>,
        task_execution: Option<TasksExecution>,
        may_read_secret_attributes: bool,
    ) -> Result<()> {
        if self.report_format == ReportFormat::PDF {
            // Read the zones now: the batches render on a worker pool that
            // must not wait on this transaction.
            self.log_zones(hasura_transaction).await?;
            self.accounts(keycloak_transaction).await?;
            // Call the default implementation for PDF
            self.execute_report_inner(
                document_id,
                tenant_id,
                election_event_id,
                is_scheduled_task,
                recipients,
                generate_mode,
                report,
                hasura_transaction,
                keycloak_transaction,
                task_execution,
                may_read_secret_attributes,
            )
            .await
        } else {
            // Generate CSV file using generate_export_csv_data
            let name = format!("export-election-event-logs-{}", election_event_id);
            let full_name = format!("{}.csv", name);
            let zones = self.log_zones(hasura_transaction).await?;
            self.accounts(keycloak_transaction).await?;
            let stamp = configuration_stamp_without_template(
                hasura_transaction,
                tenant_id,
                election_event_id,
            )
            .await?;
            let temp_file = self
                .generate_export_csv_data_in(&name, zones, stamp.as_ref())
                .await
                .map_err(|e| anyhow!("Error generating export data: {e:?}"))?;

            // Upload document
            let temp_path = temp_file.into_temp_path();
            let temp_path_string = temp_path.to_string_lossy().to_string();
            let file_size =
                get_file_size(&temp_path_string).with_context(|| "Error obtaining file size")?;

            let report_manifest = stamp
                .as_ref()
                .map(|stamp| {
                    write_report_manifest(
                        &self.get_report_type(),
                        stamp,
                        &[GeneratedFile {
                            name: full_name.clone(),
                            path: temp_path_string.clone(),
                            media_type: OutputFormat::Csv.media_type().to_string(),
                        }],
                    )
                })
                .transpose()?;
            let mut annotations = DocumentAnnotations::default();
            let mut stored_manifest = None;
            if let Some(written) = &report_manifest {
                stored_manifest = Some(
                    attach_report_manifest(
                        hasura_transaction,
                        tenant_id,
                        election_event_id,
                        written,
                        &mut annotations,
                    )
                    .await?,
                );
            }

            let _document = upload_and_return_document_with_annotations(
                hasura_transaction,
                &temp_path_string.clone(),
                file_size,
                "text/csv",
                tenant_id,
                Some(election_event_id.to_string()),
                &full_name.clone(),
                Some(document_id.to_string()),
                false,
                &annotations,
            )
            .await
            .map_err(|err| anyhow!("Error uploading document: {err:?}"))?;

            // Send email if needed
            if self.should_send_email(is_scheduled_task) {
                // Do the query to get the user template data
                let template_data_opt: Option<SendTemplateBody> = self
                    .get_custom_user_template_data(hasura_transaction)
                    .await
                    .map_err(|e| anyhow!("Error getting custom user template: {e:?}"))?;

                // Set the data from the user or fill extra config if needed with default data
                let email_config = match template_data_opt {
                    Some(template) if template.email.is_some() => template.email.unwrap(),
                    _ => {
                        let ext_cfg: ReportExtraConfig = self
                            .get_default_extra_config()
                            .await
                            .map_err(|e| anyhow!("Error getting default extra config: {e:?}"))?;
                        ext_cfg.communication_templates.email_config
                    }
                };

                let email_recipients = self
                    .get_email_recipients(recipients, tenant_id, election_event_id)
                    .await
                    .map_err(|err| anyhow!("Error getting email recipients: {err:?}"))?;
                let email_sender = EmailSender::new()
                    .await
                    .map_err(|e| anyhow!("Error getting email sender: {e:?}"))?;
                let content_bytes = std::fs::read(&temp_path_string)
                    .map_err(|e| anyhow!("Error reading file content: {e:?}"))?;

                email_sender
                    .send(
                        email_recipients,
                        email_config.subject,
                        email_config.plaintext_body,
                        email_config.html_body,
                        vec![Attachment {
                            filename: name,
                            mimetype: "text/csv".to_string(),
                            content: content_bytes,
                        }],
                    )
                    .await
                    .map_err(|err| anyhow!("Error sending email: {err:?}"))?;
            }

            if let Some(stored) = stored_manifest {
                stored
                    .log(
                        hasura_transaction,
                        &ReportRequester::named(self.requested_by()),
                    )
                    .await?;
            }

            Ok(())
        }
    }
}

// Export data
#[instrument(err, skip(act_log))]
pub async fn generate_export_data(
    act_log: &[ElectoralLogRow],
    name: &str,
) -> Result<NamedTempFile> {
    // Create a temporary file to write CSV data
    let mut temp_file =
        generate_temp_file(&name, ".csv").with_context(|| "Error creating named temp file")?;
    let mut csv_writer = WriterBuilder::new().from_writer(temp_file.as_file_mut());

    for item in act_log {
        let mut item_clean = item.clone();

        // Replace newline characters in the message field
        item_clean.message = item_clean.message.replace('\n', " ").replace('\r', " ");
        // Serialize each item to CSV
        csv_writer
            .serialize(item_clean)
            .map_err(|e| anyhow!("Error serializing to CSV: {e:?}"))?;
    }
    // Flush and finish writing to the temporary file
    csv_writer
        .flush()
        .map_err(|e| anyhow!("Error flushing CSV writer: {e:?}"))?;
    drop(csv_writer);

    Ok(temp_file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::consolidation::eml_generator::MiruAreaAnnotations;

    fn area(id: &str, name: &str, country: &str) -> (String, Option<String>, MiruAreaAnnotations) {
        (
            id.to_string(),
            Some(name.to_string()),
            MiruAreaAnnotations {
                ccs_servers: vec![],
                station_id: String::new(),
                station_name: String::new(),
                threshold: 0,
                sbei_ids: vec![],
                country: country.to_string(),
                registered_voters: 0,
            },
        )
    }

    #[test]
    fn report_options_unset_leave_the_export_unscoped() {
        let areas = vec![area("jp-tokyo", "Tokyo", "Japan")];
        let (area_ids, kind) = report_options_filters(&ReportOptions::default(), &areas).unwrap();
        assert!(area_ids.is_empty());
        assert_eq!(kind, None);
        let blank = ReportOptions {
            country: Some("  ".into()),
            account_kind: Some("".into()),
            ..Default::default()
        };
        assert_eq!(
            report_options_filters(&blank, &areas).unwrap(),
            (vec![], None)
        );
    }

    #[test]
    fn report_options_keep_a_country_s_areas_and_an_account_kind() {
        let areas = vec![
            area("jp-tokyo", "Tokyo", "Japan"),
            area("jp-osaka", "Osaka", "japan"),
            area("ae", "Dubai", "UAE"),
        ];
        let options = ReportOptions {
            country: Some(" Japan ".into()),
            account_kind: Some("sbei".into()),
            ..Default::default()
        };
        let (area_ids, kind) = report_options_filters(&options, &areas).unwrap();
        assert_eq!(
            area_ids,
            vec!["jp-tokyo".to_string(), "jp-osaka".to_string()]
        );
        assert_eq!(kind, Some(LogAccountKind::SBEI));
        let scoped = ActivityLogExportOptions {
            area_ids,
            account_kind: Some(LogAccountKind::VOTER),
            ..Default::default()
        };
        assert!(scoped.is_scoped());

        let nowhere = ReportOptions {
            country: Some("Peru".into()),
            ..Default::default()
        };
        assert!(report_options_filters(&nowhere, &areas).is_err());
        let unknown = ReportOptions {
            account_kind: Some("admin".into()),
            ..Default::default()
        };
        assert!(report_options_filters(&unknown, &areas).is_err());
    }

    /// D.5 2.2: a Reports-tab row prints the tally authorization view when
    /// its template's `log_view` asks for it.
    #[test]
    fn a_report_row_s_log_view_prints_the_tally_authorization_view() {
        let row = |log_view: serde_json::Value| -> serde_json::Result<ReportOptions> {
            serde_json::from_value(serde_json::json!({
                "max_items_per_report": null,
                "max_threads": null,
                "log_view": log_view,
            }))
        };
        let mut options = ActivityLogExportOptions::default();
        options.set_view(row(serde_json::Value::Null).unwrap().log_view);
        assert!(!options.tally_authorization);
        assert!(!options.is_scoped());

        options.set_view(row("TALLY_AUTHORIZATION".into()).unwrap().log_view);
        assert!(options.tally_authorization);
        assert!(options.is_scoped());

        options.set_view(row("ALL_ENTRIES".into()).unwrap().log_view);
        assert!(!options.tally_authorization);

        // An unknown view is refused, not read as every entry.
        assert!(row("EVERYTHING".into()).is_err());
        // A template without one keeps its stored bytes.
        let stored = serde_json::to_value(ReportOptions::default()).unwrap();
        assert!(stored.get("log_view").is_none());
    }
    use crate::services::electoral_log::exported_log_reader;
    use crate::services::electoral_log_board::get_event_board;
    use crate::services::reports::template_renderer::ReportOriginatedFrom;
    use chrono::Utc;
    use sequent_core::util::external_config::load_external_config;
    use std::env;
    use std::io::BufRead;
    use std::process::Command;

    const NUM_LOGS: usize = 120_000;
    const STEP_CLI_DATA_DIR: &str = "/workspaces/step/packages/step-cli/data";
    const STEP_CLI_BIN: &str =
        "/workspaces/step/packages/step-cli/rust-local-target/release/step-cli";

    use sequent_core::ballot::{ElectionEventTimeZones, LogTimeZonePolicy};

    /// A board entry of `election_id`, created at `created`.
    fn entry(election_id: Option<&str>, created: &str) -> ElectoralLogMessage {
        use electoral_log::messages::message::SigningData;
        use electoral_log::messages::newtypes::{
            EventIdString, SigningLogEntry, SigningStatementKind,
        };
        use electoral_log::messages::statement::{StatementEventType, StatementLogType};
        use voting_crypto::signing::SigningKey;

        let sk = SigningKey::generate().unwrap();
        let sd = SigningData::new(sk.clone(), "", sk);
        let message = Message::signing_message(
            EventIdString("event".to_string()),
            SigningLogEntry {
                kind: SigningStatementKind::SigningActionExecuted,
                event_type: StatementEventType::SYSTEM,
                log_type: StatementLogType::INFO,
                description: "Opened voting on schedule".to_string(),
                details_json: "{}".to_string(),
                step_id: "2b7c9e40-1f5d-4a8e-9c3b-6d2e1f0a9b87".to_string(),
            },
            1_841_397_365,
            &sd,
            None,
            None,
            election_id.map(str::to_string),
            None,
        )
        .unwrap();
        let mut entry = ElectoralLogMessage::try_from(&message).unwrap();
        entry.created = DateTime::parse_from_rfc3339(created).unwrap().timestamp();
        entry
    }

    fn event(
        configured: &[&str],
        primary: &str,
        logs: LogTimeZonePolicy,
    ) -> ElectionEventPresentation {
        ElectionEventPresentation {
            timezones: Some(ElectionEventTimeZones {
                configured: configured.iter().map(|zone| zone.to_string()).collect(),
                primary: primary.to_string(),
                logs,
            }),
            ..Default::default()
        }
    }

    fn election(zone: Option<&str>) -> Option<ElectionPresentation> {
        Some(ElectionPresentation {
            timezone: zone.map(str::to_string),
            ..Default::default()
        })
    }

    /// The two configurations: a Manila primary with the logs in the primary
    /// (the COMELEC preset), and a Madrid primary with a Canary Islands
    /// office and the logs in each election's zone (the Madrid association).
    /// Expectations come from the configuration.
    fn configurations() -> Vec<(
        ElectionEventPresentation,
        Vec<(String, Option<ElectionPresentation>)>,
    )> {
        vec![
            (
                event(
                    &["Asia/Manila", "Asia/Dubai"],
                    "Asia/Manila",
                    LogTimeZonePolicy::PRIMARY,
                ),
                vec![("dubai".to_string(), election(Some("Asia/Dubai")))],
            ),
            (
                event(
                    &["Europe/Madrid", "Atlantic/Canary"],
                    "Europe/Madrid",
                    LogTimeZonePolicy::ELECTION,
                ),
                vec![
                    ("canary".to_string(), election(Some("Atlantic/Canary"))),
                    ("madrid".to_string(), election(None)),
                ],
            ),
        ]
    }

    mod filters {
        use super::*;
        use electoral_log::adapters::postgres::PostgresStore;
        use electoral_log::domain::LogEntry;
        use electoral_log::messages::message::SigningData;
        use electoral_log::messages::newtypes::{
            AuditLogEntry, AuditStatementKind, ElectionIdString, EventIdString, SigningLogEntry,
            SigningStatementKind,
        };
        use electoral_log::messages::statement::{StatementEventType, StatementLogType};
        use electoral_log::service::BoardClient;
        use std::sync::Arc;
        use voting_crypto::signing::SigningKey;

        fn signing_data() -> SigningData {
            let sk = SigningKey::generate().unwrap();
            SigningData::new(sk.clone(), "", sk)
        }

        fn row(message: &Message) -> ElectoralLogMessage {
            ElectoralLogMessage::try_from(message).unwrap()
        }

        /// A signing step of `action` in a Post and country, by `user`.
        fn signed(
            action: &str,
            election: &str,
            area: &str,
            user: Option<(&str, &str)>,
        ) -> ElectoralLogMessage {
            let details = serde_json::json!({
                "action": action,
                "code": "7F3A-91C2",
                "election_id": election,
                "area_id": area,
                "certificate": {
                    "subject": "CN=SBEI Tokyo 1",
                    "serial": "0A1B2C",
                    "fingerprint": "ab".repeat(32),
                },
            });
            let message = Message::signing_message(
                EventIdString("event".to_string()),
                SigningLogEntry {
                    kind: SigningStatementKind::SigningRequestSigned,
                    event_type: StatementEventType::USER,
                    log_type: StatementLogType::INFO,
                    description: "Signature verified".to_string(),
                    details_json: details.to_string(),
                    step_id: uuid::Uuid::new_v4().to_string(),
                },
                1_841_397_365,
                &signing_data(),
                user.map(|(id, _)| id.to_string()),
                user.map(|(_, name)| name.to_string()),
                Some(election.to_string()),
                Some(area.to_string()),
            )
            .unwrap();
            row(&message)
        }

        /// An administrative change of a field from `old` to `new`.
        fn changed(old: &str, new: &str) -> ElectoralLogMessage {
            let details = serde_json::json!({
                "object": {"type": "election", "id": "post-tokyo", "name": "Tokyo"},
                "action": "update",
                "changes": [
                    {"path": "presentation.title", "old": old, "new": new},
                    {"path": "secret_key", "secret": true},
                    {"path": "description", "old_sha256": "aa", "new_sha256": "bb"},
                    {"path": "copies", "new": 2},
                ],
            });
            let message = Message::audit_message(
                EventIdString("event".to_string()),
                AuditLogEntry {
                    kind: AuditStatementKind::AdminChange,
                    event_type: StatementEventType::USER,
                    log_type: StatementLogType::INFO,
                    description: "Updated election \"Tokyo\"".to_string(),
                    details_json: details.to_string(),
                    entry_id: uuid::Uuid::new_v4().to_string(),
                },
                1_841_397_365,
                &signing_data(),
                Some("admin-id".to_string()),
                Some("admin".to_string()),
                Some("post-tokyo".to_string()),
                None,
            )
            .unwrap();
            row(&message)
        }

        fn tally(election: &str) -> ElectoralLogMessage {
            row(&Message::tally_open_message(
                EventIdString("event".to_string()),
                ElectionIdString(Some(election.to_string())),
                &signing_data(),
                Some("sbei-1".to_string()),
                Some("sbei-tokyo-1".to_string()),
            )
            .unwrap())
        }

        fn voter(election: &str, area: &str) -> ElectoralLogMessage {
            let mut entry = signed("approve-voter", election, area, None);
            entry.statement_kind = "CastVote".to_string();
            entry
        }

        #[test]
        fn old_and_new_values_are_read_from_the_signed_change() {
            let entry = changed("Tokyo", "Tokyo Embassy");
            let message = Message::record_deserialize(&entry.message).unwrap();
            let details = EntryDetails::of(&message, Some("admin"));
            assert_eq!(details.object, "election Tokyo");
            assert_eq!(
                details.changes,
                [
                    LogFieldChange {
                        field: "presentation.title".into(),
                        old: "Tokyo".into(),
                        new: "Tokyo Embassy".into(),
                    },
                    LogFieldChange {
                        field: "secret_key".into(),
                        old: "(secret)".into(),
                        new: "(secret)".into(),
                    },
                    LogFieldChange {
                        field: "description".into(),
                        old: "sha256:aa".into(),
                        new: "sha256:bb".into(),
                    },
                    LogFieldChange {
                        field: "copies".into(),
                        old: "".into(),
                        new: "2".into(),
                    },
                ]
            );
            let zones = LogZones::new(Some(Tz::UTC), None, &[]);
            let csv = ElectoralLogCsvRow::new(entry.clone(), &zones).unwrap();
            assert_eq!(csv.object, "election Tokyo");
            assert_eq!(
                csv.changed_fields,
                r#"["presentation.title","secret_key","description","copies"]"#
            );
            assert_eq!(csv.old_values, r#"["Tokyo","(secret)","sha256:aa",""]"#);
            assert_eq!(
                csv.new_values,
                r#"["Tokyo Embassy","(secret)","sha256:bb","2"]"#
            );
            assert_eq!(csv.election_id, "post-tokyo");
            assert!(sql_insert(&csv).contains(r#"'["Tokyo","(secret)","sha256:aa",""]'"#));
            let pdf = serde_json::to_value(ActivityLogRow::new(entry, &zones).unwrap()).unwrap();
            assert_eq!(pdf["changes"][0]["old"], "Tokyo");
            assert_eq!(pdf["changes"][0]["new"], "Tokyo Embassy");
            // An entry without changes has empty change columns.
            let csv = ElectoralLogCsvRow::new(tally("post-tokyo"), &zones).unwrap();
            assert_eq!(
                (csv.changed_fields, csv.old_values, csv.new_values),
                Default::default()
            );
        }

        #[test]
        fn the_tally_authorization_names_the_signer_and_the_certificate() {
            let zones = LogZones::new(Some(Tz::UTC), None, &[]);
            let entry = signed(
                "close-voting",
                "post-tokyo",
                "jp",
                Some(("sbei-1", "sbei-tokyo-1")),
            );
            let csv = ElectoralLogCsvRow::new(entry.clone(), &zones).unwrap();
            assert_eq!(csv.signing_action, "close-voting");
            assert_eq!(csv.signing_code, "7F3A-91C2");
            assert_eq!(csv.signer, "sbei-tokyo-1");
            assert_eq!(csv.certificate_subject, "CN=SBEI Tokyo 1");
            assert_eq!(csv.certificate_serial, "0A1B2C");
            assert_eq!(csv.certificate_fingerprint, "ab".repeat(32));
            let pdf =
                serde_json::to_value(ActivityLogRow::new(entry.clone(), &zones).unwrap()).unwrap();
            assert_eq!(pdf["authorization"]["signer"], "sbei-tokyo-1");
            assert_eq!(pdf["authorization"]["certificate_serial"], "0A1B2C");
            let view = ActivityLogExportOptions {
                tally_authorization: true,
                ..Default::default()
            };
            assert!(view.keeps(&entry));
            assert!(view.keeps(&tally("post-tokyo")));
            assert!(!view.keeps(&signed("approve-voter", "post-tokyo", "jp", None)));
            assert!(ActivityLogExportOptions::default().keeps(&signed(
                "approve-voter",
                "post-tokyo",
                "jp",
                None
            )));
        }

        #[test]
        fn the_filters_name_the_post_the_countries_and_the_accounts() {
            let options = ActivityLogExportOptions {
                election_id: Some(" post-tokyo ".into()),
                area_ids: vec!["jp".into(), " ".into()],
                account_kind: Some(LogAccountKind::SBEI),
                ..Default::default()
            };
            assert!(options.is_scoped());
            assert!(options.filters(None).is_err());
            let filters: Vec<String> = options
                .filters(Some(&["sbei-1".to_string()]))
                .unwrap()
                .iter()
                .map(|filter| format!("{filter:?}"))
                .collect();
            assert_eq!(
                filters,
                [
                    r#"Text(ElectionId, Equal, "post-tokyo")"#,
                    r#"TextIn(AreaId, ["jp"])"#,
                    r#"TextIn(UserId, ["sbei-1"])"#,
                ]
            );
            assert!(!ActivityLogExportOptions::default().is_scoped());
            use std::str::FromStr;
            assert_eq!(
                LogAccountKind::from_str("ofov").unwrap(),
                LogAccountKind::OFOV
            );
            assert_eq!(LogAccountKind::VOTER.group(), None);
        }

        async fn board() -> Result<(PostgresStore, BoardClient, String)> {
            let config = std::env::var("ELECTORAL_LOG_TEST_DATABASE_URL")?.parse()?;
            let store = PostgresStore::new(config)?;
            store.initialize().await?;
            let client = BoardClient::new(Arc::new(PostgresStore::new(
                std::env::var("ELECTORAL_LOG_TEST_DATABASE_URL")?.parse()?,
            )?));
            let board = format!("test-{}", uuid::Uuid::new_v4());
            client.create_board(&board).await?;
            Ok((store, client, board))
        }

        /// The rows each export keeps from a fixture log, read back from
        /// PostgreSQL with the export's own query.
        #[tokio::test]
        #[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
        async fn the_filters_keep_the_expected_rows_of_a_fixture_log() -> Result<()> {
            let (store, client, board) = board().await?;
            let fixtures = vec![
                (
                    "tokyo-close",
                    signed(
                        "close-voting",
                        "post-tokyo",
                        "jp",
                        Some(("sbei-1", "sbei-tokyo-1")),
                    ),
                ),
                (
                    "tokyo-voter-approval",
                    signed(
                        "approve-voter",
                        "post-tokyo",
                        "jp",
                        Some(("ofov-1", "ofov-1")),
                    ),
                ),
                ("tokyo-tally", tally("post-tokyo")),
                ("tokyo-vote", voter("post-tokyo", "jp")),
                ("osaka-vote", voter("post-tokyo", "jp-osaka")),
                (
                    "dubai-close",
                    signed(
                        "close-voting",
                        "post-dubai",
                        "ae",
                        Some(("sbei-2", "sbei-dubai-1")),
                    ),
                ),
                ("change", changed("Tokyo", "Tokyo Embassy")),
            ];
            let entries: Vec<LogEntry> = fixtures
                .iter()
                .map(|(delivery, message)| LogEntry {
                    delivery_id: delivery.to_string(),
                    message: message.clone(),
                })
                .collect();
            client.append(&board, &entries).await?;
            let kept = |options: ActivityLogExportOptions, accounts: Option<Vec<String>>| {
                let client = client.clone();
                let board = board.clone();
                async move {
                    let query = LogQuery {
                        filters: options.filters(accounts.as_deref())?,
                        order: vec![(OrderColumn::Id, SortDirection::Asc)],
                        ..LogQuery::default()
                    };
                    let count = client.count(&board, &query).await?;
                    let rows = client.query(&board, &query).await?;
                    assert_eq!(count as usize, rows.len());
                    let kinds: Vec<String> = rows
                        .iter()
                        .filter(|row| options.keeps(row))
                        .map(|row| {
                            let details = EntryDetails::of(
                                &Message::record_deserialize(&row.message).unwrap(),
                                row.username.as_deref(),
                            );
                            format!(
                                "{} {} {} {}",
                                row.statement_kind,
                                row.election_id.clone().unwrap_or_default(),
                                row.area_id.clone().unwrap_or_default(),
                                details
                                    .authorization
                                    .map(|a| format!(
                                        "{}:{}:{}",
                                        a.action, a.signer, a.certificate_serial
                                    ))
                                    .unwrap_or_default(),
                            )
                            .trim()
                            .to_string()
                        })
                        .collect();
                    anyhow::Ok(kinds)
                }
            };
            let post = |id: &str| ActivityLogExportOptions {
                election_id: Some(id.into()),
                ..Default::default()
            };
            assert_eq!(
                kept(post("post-dubai"), None).await?,
                ["SigningRequestSigned post-dubai ae close-voting:sbei-dubai-1:0A1B2C"]
            );
            assert_eq!(kept(post("post-tokyo"), None).await?.len(), 6);
            let countries = ActivityLogExportOptions {
                area_ids: vec!["jp-osaka".into(), "ae".into()],
                ..Default::default()
            };
            assert_eq!(
                kept(countries, None).await?,
                [
                    "CastVote post-tokyo jp-osaka approve-voter::0A1B2C",
                    "SigningRequestSigned post-dubai ae close-voting:sbei-dubai-1:0A1B2C",
                ]
            );
            let sbei = ActivityLogExportOptions {
                account_kind: Some(LogAccountKind::SBEI),
                election_id: Some("post-tokyo".into()),
                ..Default::default()
            };
            assert_eq!(
                kept(sbei, Some(vec!["sbei-1".into(), "sbei-2".into()])).await?,
                [
                    "SigningRequestSigned post-tokyo jp close-voting:sbei-tokyo-1:0A1B2C",
                    "TallyOpen post-tokyo",
                ]
            );
            let ofov = ActivityLogExportOptions {
                account_kind: Some(LogAccountKind::OFOV),
                ..Default::default()
            };
            assert_eq!(
                kept(ofov, Some(vec!["ofov-1".into()])).await?,
                ["SigningRequestSigned post-tokyo jp approve-voter:ofov-1:0A1B2C"]
            );
            let voters = ActivityLogExportOptions {
                account_kind: Some(LogAccountKind::VOTER),
                area_ids: vec!["jp".into()],
                ..Default::default()
            };
            assert_eq!(
                kept(voters, None).await?,
                ["CastVote post-tokyo jp approve-voter::0A1B2C"]
            );
            let view = ActivityLogExportOptions {
                tally_authorization: true,
                election_id: Some("post-tokyo".into()),
                ..Default::default()
            };
            assert_eq!(
                kept(view, None).await?,
                [
                    "SigningRequestSigned post-tokyo jp close-voting:sbei-tokyo-1:0A1B2C",
                    "TallyOpen post-tokyo",
                ]
            );
            // Filtering reads the log; its hash chain still verifies.
            let audit = store.audit(&board, &[]).await?;
            assert!(audit.is_clean(), "{:?}", audit.findings());
            client.delete_board(&board).await?;
            Ok(())
        }
    }

    #[test]
    fn each_row_is_shown_in_its_log_zone() {
        for (event, elections) in configurations() {
            let zones = LogZones::new(None, Some(&event), &elections);
            let timezones = event.timezones.clone().unwrap();
            for (id, presentation) in &elections {
                let expected = match timezones.logs {
                    LogTimeZonePolicy::PRIMARY => timezones.primary.clone(),
                    LogTimeZonePolicy::ELECTION => presentation
                        .as_ref()
                        .and_then(|p| p.timezone.clone())
                        .unwrap_or(timezones.primary.clone()),
                };
                assert_eq!(zones.zone_of(Some(id)).name(), expected);
            }
            // Event-wide rows and unknown elections: the primary.
            assert_eq!(zones.zone_of(None).name(), timezones.primary);
            assert_eq!(zones.zone_of(Some("gone")).name(), timezones.primary);
            // A zone chosen in the export dialog applies to every row.
            let chosen = LogZones::new(Some(Tz::America__New_York), Some(&event), &elections);
            assert_eq!(chosen.zone_of(Some(&elections[0].0)), Tz::America__New_York);
        }
    }

    #[test]
    fn the_csv_adds_the_utc_instant_the_zone_time_and_the_zone_name() {
        for (event, elections) in configurations() {
            let zones = LogZones::new(None, Some(&event), &elections);
            let election_id = elections[0].0.as_str();
            let zone = zones.zone_of(Some(election_id));
            let row =
                ElectoralLogCsvRow::new(entry(Some(election_id), "2028-04-08T22:00:03Z"), &zones)
                    .unwrap();

            assert_eq!(row.created_utc, "2028-04-08T22:00:03Z");
            let local = DateTime::parse_from_rfc3339(&row.created_local).unwrap();
            assert_eq!(local.timestamp(), row.created);
            let expected_offset = crate::services::time_zones::offset_seconds_at(
                zone,
                DateTime::parse_from_rfc3339("2028-04-08T22:00:03Z")
                    .unwrap()
                    .with_timezone(&Utc),
            );
            assert_eq!(local.offset().local_minus_utc(), expected_offset);
            assert_eq!(row.time_zone, zone.name());
        }
    }

    #[test]
    fn the_pdf_rows_carry_the_zone_offset_and_name() {
        let (event, elections) = configurations().remove(0);
        let defaults = serde_json::json!({"en": {"timezones": {"abbr": {"Asia/Manila": "PhST"}}}});
        let zones = LogZones::with_defaults(None, Some(&event), &elections, &defaults);
        let row = ActivityLogRow::new(entry(None, "2028-04-08T22:00:03Z"), &zones).unwrap();
        assert_eq!(row.created, "2028-04-09T06:00:03+08:00");
        assert_eq!(row.created_label, "April 09, 2028 06:00:03 PhST");
        assert_eq!(row.created_utc, "2028-04-08T22:00:03Z");
        assert_eq!(row.statement_timestamp_utc, "2028-05-08T11:16:05Z");
        assert_eq!(row.time_zone, "Asia/Manila");
        let template =
            include_str!("../../../../../.devcontainer/minio/public-assets/activity_logs_user.hbs");
        let variables = serde_json::json!({"act_log": [row]})
            .as_object()
            .unwrap()
            .clone();
        let rendered =
            sequent_core::services::reports::render_template_text(template, variables).unwrap();
        assert!(rendered.contains("April 09, 2028 06:00:03 PhST"));
        assert!(rendered.contains("2028-04-08T22:00:03Z"));
        assert!(rendered.contains("2028-05-08T11:16:05Z"));
        assert!(rendered.contains("Asia/Manila"));
    }

    /// The audit report names who authorised each entry and says whether the
    /// log's hash chain verifies (D.5 2.2, meta#15616).
    #[test]
    fn the_pdf_names_the_user_and_prints_the_hash_chain_check() {
        let (event, elections) = configurations().remove(0);
        let defaults = serde_json::json!({"en": {"timezones": {"abbr": {"Asia/Manila": "PhST"}}}});
        let zones = LogZones::with_defaults(None, Some(&event), &elections, &defaults);
        let mut closure = entry(None, "2028-04-08T22:00:03Z");
        closure.user_id = Some("sbei-chair-id".to_string());
        closure.username = Some("sbei.chair".to_string());
        let row = ActivityLogRow::new(closure, &zones).unwrap();
        assert_eq!(row.username, "sbei.chair");
        let unnamed = ActivityLogRow::new(entry(None, "2028-04-08T22:00:03Z"), &zones).unwrap();
        assert_eq!(unnamed.username, "");

        let passed = LogIntegrity::from_audit(&Ok(AuditResult {
            board: "board".to_string(),
            tree_size: 42,
            root: "abcd".to_string(),
            published_checkpoints: 2,
            findings: vec![],
        }));
        assert!(passed.passed);
        let failed = LogIntegrity::from_audit(&Ok(AuditResult {
            board: "board".to_string(),
            tree_size: 42,
            root: "abcd".to_string(),
            published_checkpoints: 2,
            findings: (0..30).map(|n| format!("finding {n}")).collect(),
        }));
        assert!(!failed.passed);
        assert_eq!(failed.findings_count, 30);
        assert_eq!(failed.findings.len(), PRINTED_FINDINGS);
        let unreadable = LogIntegrity::from_audit(&Err(anyhow!("no board")));
        assert!(!unreadable.passed);
        assert_eq!(unreadable.error.as_deref(), Some("no board"));

        let template =
            include_str!("../../../../../.devcontainer/minio/public-assets/activity_logs_user.hbs");
        let render = |integrity: &LogIntegrity| {
            let variables = serde_json::json!({
                "act_log": [row.clone(), unnamed.clone()],
                "log_integrity": integrity,
            })
            .as_object()
            .unwrap()
            .clone();
            sequent_core::services::reports::render_template_text(template, variables).unwrap()
        };
        let rendered = render(&passed);
        assert!(rendered.contains("Log integrity check (hash chain)"));
        assert!(rendered.contains("PASSED"));
        assert!(rendered.contains("Entries checked: 42"));
        assert!(rendered.contains("sbei-chair-id"));
        assert!(rendered.contains("sbei.chair"));
        let rendered = render(&failed);
        assert!(rendered.contains("FAILED"));
        assert!(rendered.contains("finding 19"));
        assert!(!rendered.contains("finding 20"));
        assert!(render(&unreadable).contains("The check could not run: no board"));
    }

    /// The label follows the timezone texts: the event's override (templates:
    /// > unprefixed > global:), else the default, else the tz abbreviation,
    /// else the offset.
    #[test]
    fn the_pdf_label_follows_the_zone_texts() {
        let at = DateTime::parse_from_rfc3339("2028-04-08T22:00:03Z")
            .unwrap()
            .with_timezone(&Utc);
        let defaults = serde_json::json!({"en": {"timezones": {"abbr": {"Asia/Manila": "PhST"}}}});
        let zones = LogZones::with_defaults(None, None, &[], &defaults);
        assert_eq!(zones.label(Tz::Asia__Manila, at), "PhST");
        assert_eq!(zones.label(Tz::America__New_York, at), "EDT");
        assert_eq!(zones.label(Tz::Asia__Dubai, at), "GMT+4");
        assert_eq!(zones.label(Tz::Asia__Kathmandu, at), "GMT+5:45");
        assert_eq!(zones.label(Tz::America__St_Johns, at), "NDT");
        assert_eq!(zones.label(Tz::America__Noronha, at), "GMT-2");

        let mut event = event(&["Asia/Manila"], "Asia/Manila", LogTimeZonePolicy::PRIMARY);
        let texts = |entries: &[(&str, &str)]| {
            entries
                .iter()
                .map(|(key, value)| (key.to_string(), Some(value.to_string())))
                .collect::<HashMap<_, _>>()
        };
        event.i18n = Some(HashMap::from([(
            "en".to_string(),
            texts(&[("global:timezones.abbr.Asia/Manila", "PHT")]),
        )]));
        let zones = LogZones::new(None, Some(&event), &[]);
        assert_eq!(zones.label(Tz::Asia__Manila, at), "PHT");
        assert_eq!(
            zones
                .labelled(at.timestamp(), Tz::Asia__Manila, "created")
                .unwrap(),
            "April 09, 2028 06:00:03 PHT"
        );

        event.i18n = Some(HashMap::from([(
            "en".to_string(),
            texts(&[
                ("global:timezones.abbr.Asia/Manila", "PHT"),
                ("templates:timezones.abbr.Asia/Manila", "PH Time"),
                ("timezones.abbr.Asia/Manila", "Manila"),
            ]),
        )]));
        let zones = LogZones::new(None, Some(&event), &[]);
        assert_eq!(zones.label(Tz::Asia__Manila, at), "PH Time");
    }

    /// A ranged export counts and reads the log list's range, so no PDF
    /// batch is rendered for rows outside it.
    #[test]
    fn a_ranged_export_counts_its_range() {
        let ids = || ReportOrigins {
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            election_id: None,
            template_alias: None,
            voter_id: None,
            report_origin: ReportOriginatedFrom::ExportFunction,
            executer_username: None,
            tally_session_id: None,
        };
        let template = ActivityLogsTemplate::new(ids(), ReportFormat::PDF);
        assert_eq!(template.range_filter(), None);
        let template = ActivityLogsTemplate::new(ids(), ReportFormat::PDF).with_options(
            ActivityLogExportOptions {
                created_from: Some("2028-04-01T00:00:00+08:00".to_string()),
                created_to: Some(" ".to_string()),
                time_zone: None,
                ..Default::default()
            },
        );
        assert_eq!(
            template.range_filter(),
            Some(HashMap::from([(
                OrderField::CreatedFrom,
                "2028-04-01T00:00:00+08:00".to_string()
            )]))
        );
    }

    fn origins() -> ReportOrigins {
        ReportOrigins {
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            election_id: None,
            template_alias: None,
            voter_id: None,
            report_origin: ReportOriginatedFrom::ReportsTab,
            executer_username: None,
            tally_session_id: None,
        }
    }

    #[test]
    fn an_export_writes_the_format_its_caller_chose_and_a_report_those_it_asks_for() {
        let csv = ActivityLogsTemplate::new(origins(), ReportFormat::CSV);
        assert_eq!(csv.output_formats(None).unwrap(), vec![OutputFormat::Csv]);
        let pdf = ActivityLogsTemplate::new(origins(), ReportFormat::PDF);
        assert_eq!(pdf.output_formats(None).unwrap(), vec![OutputFormat::Pdf]);

        let asked = vec![OutputFormat::Pdf, OutputFormat::Csv, OutputFormat::Sql];
        let report = ActivityLogsTemplate::in_formats(origins(), asked.clone());
        assert_eq!(report.output_formats(None).unwrap(), asked);
        assert_eq!(report.report_format, ReportFormat::PDF);
        assert_eq!(report.export_name(), "export-election-event-logs-event");
    }

    fn sql_row() -> ElectoralLogCsvRow {
        let (event, elections) = configurations().remove(0);
        let zones = LogZones::new(Some(Tz::UTC), Some(&event), &elections);
        let mut row = ElectoralLogCsvRow::new(entry(None, "2028-04-08T22:00:03Z"), &zones).unwrap();
        row.message = "the voter's ballot; DROP TABLE electoral_log; --".to_string();
        row.data = "line one\nline two\0".to_string();
        row.user_id = None;
        row.username = Some("o'brien".to_string());
        row
    }

    #[test]
    fn the_sql_export_names_the_configuration_in_its_first_line() {
        let stamp = ConfigurationStamp {
            external_id: "ov-2028".to_string(),
            revision: 3,
            manifest_sha256: "ab".repeat(32),
            template_sha256: "cd".repeat(32),
        };
        let stamped = sql_header(Some(&stamp));
        assert_eq!(
            stamped.lines().next(),
            Some(
                format!(
                    "-- Configuration revision 3, manifest SHA-256 {}",
                    "ab".repeat(32)
                )
                .as_str()
            )
        );

        let plain = sql_header(None);
        assert!(plain.starts_with("BEGIN;\nCREATE TABLE electoral_log (\n  id BIGINT PRIMARY KEY,"));
        assert!(plain.ends_with("certificate_fingerprint TEXT NOT NULL\n);\n"));
        assert_eq!(
            stamped.lines().skip(1).collect::<Vec<_>>(),
            plain.lines().collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_sql_export_writes_each_row_as_one_statement_that_cannot_end_early() {
        let row = sql_row();
        let statement = sql_insert(&row);
        assert_eq!(statement.matches('\n').count(), 1);
        assert!(statement.ends_with(");\n"));
        assert_eq!(
            statement,
            format!(
                "INSERT INTO electoral_log VALUES ({}, {}, {}, '{}', \
                 'the voter''s ballot; DROP TABLE electoral_log; --', 'line one line two', \
                 NULL, 'o''brien', '{}', '{}', '2028-04-08T22:00:03Z', \
                 '2028-04-08T22:00:03+00:00', 'UTC', '', '', '', '', '', '', '', '', '', '', '', '');\n",
                row.id,
                row.created,
                row.statement_timestamp,
                row.statement_kind,
                row.event_type,
                row.log_type,
            )
        );
    }

    /// The export's range: "to" is inclusive to the minute in the chosen zone.
    #[test]
    fn the_export_range_includes_the_last_minute_in_the_chosen_zone() {
        let options = ActivityLogExportOptions {
            created_from: Some("2028-04-01T00:00:00+08:00".to_string()),
            created_to: Some("2028-04-09T23:59:00+08:00".to_string()),
            time_zone: Some("Asia/Manila".to_string()),
            ..Default::default()
        };
        let range = options.range().unwrap();
        let at = |rfc3339: &str| DateTime::parse_from_rfc3339(rfc3339).unwrap().timestamp();
        assert!(range.contains(at("2028-04-09T23:59:59+08:00")));
        assert!(!range.contains(at("2028-04-10T00:00:00+08:00")));
        assert!(range.contains(at("2028-04-01T00:00:00+08:00")));
        assert!(!range.contains(at("2028-03-31T23:59:59+08:00")));
        assert_eq!(options.zone().unwrap(), Some(Tz::Asia__Manila));
        assert!(ActivityLogExportOptions {
            time_zone: Some("Mars/Olympus".to_string()),
            ..Default::default()
        }
        .zone()
        .is_err());
    }

    /// The export ends with the head's event and log types and the times,
    /// and the importer still reads it.
    #[test]
    fn the_csv_export_ends_with_event_and_log_types() {
        use electoral_log::messages::message::SigningData;
        use electoral_log::messages::newtypes::{
            EventIdString, SigningLogEntry, SigningStatementKind,
        };
        use electoral_log::messages::statement::{StatementEventType, StatementLogType};
        use voting_crypto::signing::SigningKey;

        let sk = SigningKey::generate().unwrap();
        let sd = SigningData::new(sk.clone(), "", sk);
        let message = Message::signing_message(
            EventIdString("event".to_string()),
            SigningLogEntry {
                kind: SigningStatementKind::SigningSignatureRefused,
                event_type: StatementEventType::SYSTEM,
                log_type: StatementLogType::ERROR,
                description: "Refused on 7F3A-91C2: issuer not trusted".to_string(),
                details_json: "{}".to_string(),
                step_id: "2b7c9e40-1f5d-4a8e-9c3b-6d2e1f0a9b87".to_string(),
            },
            1_841_397_365,
            &sd,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let entry = ElectoralLogMessage::try_from(&message).unwrap();
        let zones = LogZones::new(None, None, &[]);
        let row = ElectoralLogCsvRow::new(entry.clone(), &zones).unwrap();
        assert_eq!(row.event_type, "SYSTEM");
        assert_eq!(row.log_type, "ERROR");
        assert!(!row.message.contains('\n'));

        let mut writer = csv_export_writer(vec![], None).unwrap();
        writer.serialize(&row).unwrap();
        let file = String::from_utf8(writer.into_inner().unwrap()).unwrap();
        let header = file.lines().next().unwrap();
        assert_eq!(
            header,
            "id,created,statement_timestamp,statement_kind,message,data,user_id,username,\
             event_type,log_type,created_utc,created_local,time_zone,election_id,area_id,\
             object,changed_fields,old_values,new_values,signing_action,signing_code,signer,\
             certificate_subject,certificate_serial,certificate_fingerprint"
        );
        assert_eq!(row.time_zone, "UTC");

        let imported: ElectoralLogRow = exported_log_reader(file.as_bytes())
            .unwrap()
            .deserialize()
            .next()
            .unwrap()
            .unwrap();
        assert_eq!(imported.data, row.data);
        assert_eq!(imported.statement_kind, "SigningSignatureRefused");
    }

    /// The CSV of an event imported from a signed configuration is the CSV
    /// of any other event after one comment line, and the importer reads
    /// the same rows from both.
    #[test]
    fn the_csv_export_names_the_configuration_in_a_first_line_the_importer_skips() {
        let (event, elections) = configurations().remove(0);
        let zones = LogZones::new(Some(Tz::UTC), Some(&event), &elections);
        let rows: Vec<ElectoralLogCsvRow> = ["2028-04-08T22:00:03Z", "2028-04-08T22:05:00Z"]
            .iter()
            .map(|created| ElectoralLogCsvRow::new(entry(None, created), &zones).unwrap())
            .collect();
        let written = |stamp: Option<&ConfigurationStamp>| {
            let mut writer = csv_export_writer(vec![], stamp).unwrap();
            for row in &rows {
                writer.serialize(row).unwrap();
            }
            String::from_utf8(writer.into_inner().unwrap()).unwrap()
        };
        let stamp = ConfigurationStamp {
            external_id: "ov-2028".to_string(),
            revision: 3,
            manifest_sha256: "ab".repeat(32),
            template_sha256: "cd".repeat(32),
        };

        let plain = written(None);
        assert!(plain.starts_with("id,created,statement_timestamp,"));
        let stamped = written(Some(&stamp));
        assert_eq!(
            stamped,
            format!(
                "# Configuration revision 3, manifest SHA-256 {}\n{plain}",
                "ab".repeat(32)
            )
        );
        // The words are those of the SQL export's comment.
        assert_eq!(
            stamped.lines().next().map(|line| &line[2..]),
            sql_header(Some(&stamp))
                .lines()
                .next()
                .map(|line| &line[3..])
        );

        for file in [&plain, &stamped] {
            let imported: Vec<ElectoralLogRow> = exported_log_reader(file.as_bytes())
                .unwrap()
                .deserialize()
                .collect::<std::result::Result<_, _>>()
                .unwrap();
            assert_eq!(imported.len(), rows.len());
            for (imported, row) in imported.iter().zip(&rows) {
                assert_eq!(imported.id, row.id);
                assert_eq!(imported.created, row.created);
                assert_eq!(imported.data, row.data);
            }
        }

        // What the importer did before: the comment line taken for the header.
        let unaware: std::result::Result<Vec<ElectoralLogRow>, _> =
            csv::Reader::from_reader(stamped.as_bytes())
                .deserialize()
                .collect();
        assert!(unaware.is_err());
    }

    // Run: cargo test --release test_generate_export_csv_data_120k_memory -- --nocapture --ignored
    // To visualize results, open DHAT Viewer in a browser and upload the generated dhat-heap.json file.
    #[tokio::test]
    #[ignore]
    async fn test_generate_export_csv_data_120k_memory() -> Result<()> {
        let config = load_external_config(STEP_CLI_DATA_DIR)
            .map_err(|e| anyhow!("Failed to load external config: {e}"))?;
        let tenant_id = config.tenant_id;
        let election_event_id = config.election_event_id;

        let test_env_slug = format!("t{}", chrono::Utc::now().timestamp());
        env::set_var("ENV_SLUG", &test_env_slug);

        let board_name = get_event_board(&tenant_id, &election_event_id, &test_env_slug);
        println!("board_name: {board_name}");

        let board_client = get_board_client().await?;
        board_client
            .create_board(&board_name)
            .await
            .map_err(|e| anyhow!("Failed to create electoral-log board: {e:?}"))?;
        println!("Set up electoral-log board: {board_name}");

        let output = Command::new(STEP_CLI_BIN)
            .args([
                "step",
                "create-electoral-logs",
                "--working-directory",
                STEP_CLI_DATA_DIR,
                "--num-logs",
                &NUM_LOGS.to_string(),
            ])
            .env("ENV_SLUG", &test_env_slug)
            .env("DEFAULT_SQL_BATCH_SIZE", "500")
            .env(
                "KC_DB_URL_HOST",
                env::var("KC_DB_URL_HOST").context("KC_DB_URL_HOST must be set")?,
            )
            .env(
                "KC_DB_URL_PORT",
                env::var("KC_DB_URL_PORT").context("KC_DB_URL_PORT must be set")?,
            )
            .env(
                "KC_DB_USERNAME",
                env::var("KC_DB_USERNAME").context("KC_DB_USERNAME must be set")?,
            )
            .env(
                "KC_DB_PASSWORD",
                env::var("KC_DB_PASSWORD").context("KC_DB_PASSWORD must be set")?,
            )
            .env("KC_DB", env::var("KC_DB").context("KC_DB must be set")?)
            .output()
            .map_err(|e| anyhow!("Failed to run step-cli: {e:?}"))?;

        assert!(
            output.status.success(),
            "step-cli failed with status: {}",
            output.status
        );

        let ids = ReportOrigins {
            tenant_id: tenant_id.clone(),
            election_event_id: election_event_id.clone(),
            election_id: None,
            template_alias: None,
            voter_id: None,
            report_origin: ReportOriginatedFrom::ReportsTab,
            executer_username: None,
            tally_session_id: None,
        };
        let template = ActivityLogsTemplate::new(ids, ReportFormat::CSV);
        let name = format!("test-export-{election_event_id}");

        // Start the profiler here so stats reflect only generate_export_csv_data
        let _profiler = dhat::Profiler::new_heap();
        let temp_file = template
            .generate_export_csv_data(&name)
            .await
            .map_err(|e| anyhow!("generate_export_csv_data failed: {e:?}"))?;
        let stats = dhat::HeapStats::get();

        println!("Peak live heap:   {} bytes", stats.max_bytes);
        println!(
            "Total allocated:  {} bytes in {} blocks",
            stats.total_bytes, stats.total_blocks,
        );
        println!(
            "Current live:     {} bytes in {} blocks",
            stats.curr_bytes, stats.curr_blocks
        );

        let metadata = std::fs::metadata(temp_file.path())
            .map_err(|e| anyhow!("Failed to get temp file metadata: {e:?}"))?;
        println!("CSV file size:    {} bytes", metadata.len());

        let file = std::fs::File::open(temp_file.path())
            .map_err(|e| anyhow!("Failed to open temp file: {e:?}"))?;
        let line_count = std::io::BufReader::new(file).lines().count();
        println!(
            "CSV line count:   {} lines ({} data rows)",
            line_count,
            line_count.saturating_sub(1)
        );
        assert_eq!(
            line_count - 1,
            NUM_LOGS,
            "expected {NUM_LOGS} data rows but got {}",
            line_count - 1
        );

        // _profiler drops here → writes dhat-heap.json in the working directory
        Ok(())
    }
}
