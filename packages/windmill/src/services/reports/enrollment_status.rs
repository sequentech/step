// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The Enrollment Status List (`ENROLLMENT_STATUS`, meta#15660 item 4): for
//! the Post (election) its report names, or every Post of the event, each
//! enrollment application with its status, the portal and mode of its
//! decision and the reason of a disapproval or a manual verification, as a
//! PDF and a CSV of the same rows.
//!
//! - Status: ACCEPTED is APPROVED, PENDING is MANUAL VERIFICATION and
//!   REJECTED is DISAPPROVED.
//! - Portal: SBEI when the officer who decided belongs to an SBEI group,
//!   Admin for any other officer, `-` for a decision of the system.
//! - Mode of approval: System for an automatic decision, SBEI or OFOV for an
//!   officer's.
//! - A Post's applications are the ones its Approvals tab lists (its
//!   permission label); all of its areas are listed, never split.
//! - Decided at: the time the Approvals tab shows for a decision, the
//!   application's last change, else its creation. None while it awaits a
//!   manual verification.
//! - Each area names its SBEI members: the event's SBEI users its
//!   annotations list.

use super::generation::GeneratedFile;
use super::ov_who_voted::post_name;
use super::report_variables::{
    area_sbei_members, extract_election_data, extract_election_event_annotations, get_app_hash,
    get_app_version, get_date_and_time, get_report_hash, ExecutionAnnotations, InspectorData,
};
use super::template_renderer::*;
use super::utils::defuse_formula;
use crate::postgres::application::get_applications_by_election;
use crate::postgres::area::get_areas_by_election_id;
use crate::postgres::election::{get_election_by_id, get_elections};
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::reports::{ReportFormat, ReportType};
use crate::services::consolidation::eml_generator::ValidateAnnotations;
use crate::services::reports::activity_log::csv_export_writer;
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use chrono::{SecondsFormat, Utc};
use deadpool_postgres::Transaction;
use sequent_core::election_config::manifest::ConfigurationStamp;
use sequent_core::services::translations::{Alias, Name};
use sequent_core::types::hasura::core::{Application, Election};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use tokio::sync::OnceCell;
use tracing::instrument;

/// The name of an area, portal, mode or reason that does not apply.
const NONE: &str = "-";

/// The columns of the CSV, in order: the same rows as the PDF.
pub const CSV_COLUMNS: [&str; 14] = [
    "election_id",
    "election_external_id",
    "post",
    "area_id",
    "area",
    "number",
    "application_id",
    "applicant",
    "status",
    "portal",
    "approval_mode",
    "reason",
    "decided_by",
    "decided_at",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EnrollmentStatus {
    #[serde(rename = "APPROVED")]
    Approved,
    #[serde(rename = "MANUAL VERIFICATION")]
    ManualVerification,
    #[serde(rename = "DISAPPROVED")]
    Disapproved,
}

impl EnrollmentStatus {
    /// The report's status of an application status.
    pub fn of(status: &str) -> Result<Self> {
        match status {
            "ACCEPTED" => Ok(Self::Approved),
            "PENDING" => Ok(Self::ManualVerification),
            "REJECTED" => Ok(Self::Disapproved),
            other => Err(anyhow!("Unknown application status {other}")),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Approved => "APPROVED",
            Self::ManualVerification => "MANUAL VERIFICATION",
            Self::Disapproved => "DISAPPROVED",
        }
    }
}

/// One application, as the list prints it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrollmentRow {
    pub number: usize,
    pub application_id: String,
    pub applicant: String,
    pub status: String,
    pub portal: String,
    pub approval_mode: String,
    pub reason: String,
    pub decided_by: String,
    /// When it was decided, as an RFC 3339 instant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrollmentArea {
    pub election_id: String,
    pub election_external_id: String,
    pub post: String,
    pub area_id: String,
    pub area: String,
    pub approved: usize,
    pub manual_verification: usize,
    pub disapproved: usize,
    #[serde(default)]
    pub sbei_members: Vec<InspectorData>,
    pub rows: Vec<EnrollmentRow>,
}

/// A Post's applications and the names of its areas.
#[derive(Debug, Clone, Default)]
pub struct PostApplications {
    pub election_id: String,
    pub election_external_id: String,
    pub post: String,
    pub areas: Vec<(String, String)>,
    /// The SBEI members of each area, by area id.
    pub sbei_members: HashMap<String, Vec<InspectorData>>,
    pub applications: Vec<Application>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserData {
    #[serde(default)]
    pub election_event_name: String,
    pub all_posts: bool,
    pub areas: Vec<EnrollmentArea>,
    pub total: usize,
    pub approved: usize,
    pub manual_verification: usize,
    pub disapproved: usize,
    pub execution_annotations: ExecutionAnnotations,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemData {
    pub rendered_user_template: String,
}

fn annotation<'a>(annotations: Option<&'a Value>, key: &str) -> Option<&'a str> {
    annotations?
        .get(key)?
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// The groups of the officer who decided: stored as a JSON array, or as a
/// string holding one.
fn officer_roles(annotations: Option<&Value>) -> Vec<String> {
    let Some(value) = annotations.and_then(|value| value.get("verified_by_role")) else {
        return vec![];
    };
    let parsed = match value {
        Value::String(text) => serde_json::from_str::<Value>(text).unwrap_or(Value::Null),
        other => other.clone(),
    };
    match parsed {
        Value::Array(items) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect(),
        _ => vec![],
    }
}

/// The portal and the mode of an application's decision.
pub fn portal_and_mode(application: &Application) -> (String, String) {
    let status = EnrollmentStatus::of(&application.status).ok();
    if application.verification_type == "AUTOMATIC" {
        return (NONE.to_string(), "System".to_string());
    }
    if status == Some(EnrollmentStatus::ManualVerification) {
        return (NONE.to_string(), NONE.to_string());
    }
    let sbei = officer_roles(application.annotations.as_ref())
        .iter()
        .any(|role| role.to_lowercase().contains("sbei"));
    if sbei {
        ("SBEI".to_string(), "SBEI".to_string())
    } else {
        ("Admin".to_string(), "OFOV".to_string())
    }
}

/// Why an application was disapproved or awaits a manual verification.
pub fn reason(application: &Application, status: EnrollmentStatus) -> String {
    let annotations = application.annotations.as_ref();
    let reason = match status {
        EnrollmentStatus::Approved => None,
        EnrollmentStatus::Disapproved => {
            let code = annotation(annotations, "rejection_reason");
            let message = annotation(annotations, "rejection_message");
            match (code, message) {
                (Some(code), Some(message)) => Some(format!("{code}: {message}")),
                (Some(text), None) | (None, Some(text)) => Some(text.to_string()),
                (None, None) => None,
            }
        }
        EnrollmentStatus::ManualVerification => {
            annotation(annotations, "manual_verify_reason").map(str::to_string)
        }
    };
    reason.unwrap_or_else(|| NONE.to_string())
}

/// When an application was decided; none while it awaits a manual
/// verification.
pub fn decided_at(application: &Application, status: EnrollmentStatus) -> Option<String> {
    match status {
        EnrollmentStatus::ManualVerification => None,
        EnrollmentStatus::Approved | EnrollmentStatus::Disapproved => {
            application.updated_at.or(application.created_at).map(|at| {
                at.with_timezone(&Utc)
                    .to_rfc3339_opts(SecondsFormat::Secs, true)
            })
        }
    }
}

/// The applicant's name as the application gives it.
pub fn applicant_name(application: &Application) -> String {
    let field = |key: &str| {
        application
            .applicant_data
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let name: Vec<String> = ["lastName", "firstName", "middleName"]
        .iter()
        .filter_map(|key| field(key))
        .collect();
    match name.as_slice() {
        [] => field("username")
            .or_else(|| field("email"))
            .unwrap_or_else(|| application.applicant_id.clone()),
        [last, rest @ ..] if !rest.is_empty() => format!("{last}, {}", rest.join(" ")),
        [only] => only.clone(),
        _ => unreachable!(),
    }
}

/// Builds the list: one entry per Post area, its applications by status and
/// applicant name.
pub fn build(posts: Vec<PostApplications>) -> Result<Vec<EnrollmentArea>> {
    let mut out = Vec::new();
    for post in posts {
        let names: HashMap<&str, &str> = post
            .areas
            .iter()
            .map(|(id, name)| (id.as_str(), name.as_str()))
            .collect();
        let mut by_area: Vec<(String, String, Vec<(EnrollmentStatus, &Application)>)> = post
            .areas
            .iter()
            .map(|(id, name)| (id.clone(), name.clone(), vec![]))
            .collect();
        for application in &post.applications {
            let status = EnrollmentStatus::of(&application.status)?;
            let area_id = application.area_id.clone().unwrap_or_default();
            let index = match by_area.iter().position(|(id, _, _)| *id == area_id) {
                Some(index) => index,
                None => {
                    let name = names.get(area_id.as_str()).unwrap_or(&NONE).to_string();
                    by_area.push((area_id.clone(), name, vec![]));
                    by_area.len() - 1
                }
            };
            by_area[index].2.push((status, application));
        }
        by_area.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        for (area_id, area, mut applications) in by_area {
            applications.sort_by_cached_key(|(status, application)| {
                (
                    *status as u8,
                    applicant_name(application),
                    application.id.clone(),
                )
            });
            let count = |wanted: EnrollmentStatus| {
                applications
                    .iter()
                    .filter(|(status, _)| *status == wanted)
                    .count()
            };
            out.push(EnrollmentArea {
                election_id: post.election_id.clone(),
                election_external_id: post.election_external_id.clone(),
                post: post.post.clone(),
                sbei_members: post.sbei_members.get(&area_id).cloned().unwrap_or_default(),
                area_id: if area_id.is_empty() {
                    NONE.to_string()
                } else {
                    area_id
                },
                area,
                approved: count(EnrollmentStatus::Approved),
                manual_verification: count(EnrollmentStatus::ManualVerification),
                disapproved: count(EnrollmentStatus::Disapproved),
                rows: applications
                    .iter()
                    .enumerate()
                    .map(|(index, (status, application))| {
                        let (portal, approval_mode) = portal_and_mode(application);
                        EnrollmentRow {
                            number: index + 1,
                            application_id: application.id.clone(),
                            applicant: applicant_name(application),
                            status: status.label().to_string(),
                            portal,
                            approval_mode,
                            reason: reason(application, *status),
                            decided_by: annotation(application.annotations.as_ref(), "verified_by")
                                .unwrap_or(NONE)
                                .to_string(),
                            decided_at: decided_at(application, *status),
                        }
                    })
                    .collect(),
            });
        }
    }
    Ok(out)
}

pub fn write_csv<W: std::io::Write>(
    areas: &[EnrollmentArea],
    writer: W,
    stamp: Option<&ConfigurationStamp>,
) -> Result<W> {
    let mut csv = csv_export_writer(writer, stamp)?;
    csv.write_record(CSV_COLUMNS)
        .context("Error writing the CSV header")?;
    for area in areas {
        for row in &area.rows {
            let record = [
                area.election_id.clone(),
                area.election_external_id.clone(),
                area.post.clone(),
                area.area_id.clone(),
                area.area.clone(),
                row.number.to_string(),
                row.application_id.clone(),
                row.applicant.clone(),
                row.status.clone(),
                row.portal.clone(),
                row.approval_mode.clone(),
                row.reason.clone(),
                row.decided_by.clone(),
                row.decided_at.clone().unwrap_or_else(|| NONE.to_string()),
            ]
            .map(|cell| defuse_formula(&cell));
            csv.write_record(&record)
                .context("Error writing a CSV row")?;
        }
    }
    csv.into_inner()
        .map_err(|error| anyhow!("Error finishing the CSV: {error}"))
}

/// What the report prints: the election event's name and its Posts' areas.
#[derive(Debug, Clone)]
struct EnrollmentList {
    election_event_name: String,
    areas: Vec<EnrollmentArea>,
}

#[derive(Debug)]
pub struct EnrollmentStatusTemplate {
    ids: ReportOrigins,
    list: OnceCell<EnrollmentList>,
}

impl EnrollmentStatusTemplate {
    pub fn new(ids: ReportOrigins) -> Self {
        EnrollmentStatusTemplate {
            ids,
            list: OnceCell::new(),
        }
    }

    async fn posts(&self, hasura_transaction: &Transaction<'_>) -> Result<Vec<Election>> {
        match &self.ids.election_id {
            Some(election_id) => Ok(vec![get_election_by_id(
                hasura_transaction,
                &self.ids.tenant_id,
                &self.ids.election_event_id,
                election_id,
            )
            .await
            .context("Error reading the report's election")?
            .ok_or_else(|| anyhow!("The report's election {election_id} does not exist"))?]),
            None => get_elections(
                hasura_transaction,
                &self.ids.tenant_id,
                &self.ids.election_event_id,
            )
            .await
            .context("Error reading the event's elections"),
        }
    }

    async fn list(&self, hasura_transaction: &Transaction<'_>) -> Result<&EnrollmentList> {
        self.list
            .get_or_try_init(|| self.read_list(hasura_transaction))
            .await
    }

    #[instrument(skip_all, err)]
    async fn read_list(&self, hasura_transaction: &Transaction<'_>) -> Result<EnrollmentList> {
        let tenant_id = &self.ids.tenant_id;
        let event_id = &self.ids.election_event_id;
        let election_event = get_election_event_by_id(hasura_transaction, tenant_id, event_id)
            .await
            .context("Error reading the election event")?;
        let election_event_name = election_event.get_name(&election_event.get_default_language());
        let sbei_users = extract_election_event_annotations(&election_event)
            .await
            .context("Error reading the election event's SBEI members")?
            .sbei_users;
        let mut posts = Vec::new();
        for election in self.posts(hasura_transaction).await? {
            let language = election.get_default_language();
            let title = election
                .get_alias(&language)
                .unwrap_or_else(|| election.get_name(&language));
            let post = post_name(&extract_election_data(&election).await?.post, &title);
            let areas =
                get_areas_by_election_id(hasura_transaction, tenant_id, event_id, &election.id)
                    .await
                    .context("Error reading the Post's areas")?;
            let applications = get_applications_by_election(
                hasura_transaction,
                tenant_id,
                event_id,
                Some(&election.id),
            )
            .await
            .context("Error reading the Post's applications")?;
            let mut sbei_members = HashMap::new();
            for area in &areas {
                let annotations = area.get_annotations_or_empty_values().with_context(|| {
                    format!("Error reading the annotations of area {}", area.id)
                })?;
                sbei_members.insert(
                    area.id.clone(),
                    area_sbei_members(&annotations.sbei_ids, &sbei_users),
                );
            }
            posts.push(PostApplications {
                election_id: election.id.clone(),
                election_external_id: election.external_id.clone().unwrap_or_default(),
                post,
                areas: areas
                    .iter()
                    .map(|area| {
                        (
                            area.id.clone(),
                            area.name.clone().unwrap_or_else(|| NONE.to_string()),
                        )
                    })
                    .collect(),
                sbei_members,
                applications,
            });
        }
        Ok(EnrollmentList {
            election_event_name,
            areas: build(posts)?,
        })
    }
}

pub fn user_data(
    election_event_name: String,
    all_posts: bool,
    areas: Vec<EnrollmentArea>,
    execution_annotations: ExecutionAnnotations,
) -> UserData {
    UserData {
        election_event_name,
        all_posts,
        total: areas.iter().map(|area| area.rows.len()).sum(),
        approved: areas.iter().map(|area| area.approved).sum(),
        manual_verification: areas.iter().map(|area| area.manual_verification).sum(),
        disapproved: areas.iter().map(|area| area.disapproved).sum(),
        areas,
        execution_annotations,
    }
}

#[async_trait]
impl TemplateRenderer for EnrollmentStatusTemplate {
    type UserData = UserData;
    type SystemData = SystemData;

    fn get_report_type(&self) -> ReportType {
        ReportType::ENROLLMENT_STATUS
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

    fn get_election_id(&self) -> Option<String> {
        self.ids.election_id.clone()
    }

    /// It lists applicants by name.
    fn contains_sensitive_data(&self) -> bool {
        true
    }

    /// A list of named applicants is never mailed.
    fn should_send_email(&self, _is_scheduled_task: bool) -> bool {
        false
    }

    fn requested_by(&self) -> Option<String> {
        self.ids.executer_username.clone()
    }

    fn base_name(&self) -> String {
        "enrollment_status".to_string()
    }

    fn prefix(&self) -> String {
        match &self.ids.election_id {
            Some(election_id) => format!(
                "enrollment_status_{}_{}",
                self.ids.election_event_id, election_id
            ),
            None => format!("enrollment_status_{}_all_posts", self.ids.election_event_id),
        }
    }

    #[instrument(err, skip_all)]
    async fn prepare_user_data(
        &self,
        hasura_transaction: &Transaction<'_>,
        _keycloak_transaction: &Transaction<'_>,
    ) -> Result<Self::UserData> {
        let list = self.list(hasura_transaction).await?.clone();
        let app_version = get_app_version();
        Ok(user_data(
            list.election_event_name,
            self.ids.election_id.is_none(),
            list.areas,
            ExecutionAnnotations {
                date_printed: get_date_and_time(),
                report_hash: get_report_hash(&ReportType::ENROLLMENT_STATUS.to_string())
                    .await
                    .unwrap_or_else(|_| NONE.to_string()),
                software_version: app_version.clone(),
                app_version,
                app_hash: get_app_hash(),
                executer_username: self.ids.executer_username.clone(),
                results_hash: None,
            },
        ))
    }

    #[instrument(err, skip_all)]
    async fn prepare_system_data(
        &self,
        rendered_user_template: String,
    ) -> Result<Self::SystemData> {
        Ok(SystemData {
            rendered_user_template,
        })
    }

    #[instrument(err, skip_all)]
    async fn write_format(
        &self,
        format: ReportFormat,
        hasura_transaction: &Transaction<'_>,
        _keycloak_transaction: &Transaction<'_>,
        stamp: Option<&ConfigurationStamp>,
        directory: &Path,
    ) -> Result<Option<GeneratedFile>> {
        if format != ReportFormat::Csv {
            return Ok(None);
        }
        let areas = &self.list(hasura_transaction).await?.areas;
        let name = format!("{}.{}", self.prefix(), format.extension());
        let path = directory.join(&name);
        let file =
            std::fs::File::create(&path).with_context(|| format!("Error creating {name}"))?;
        let mut file = write_csv(areas, std::io::BufWriter::new(file), stamp)?;
        std::io::Write::flush(&mut file).with_context(|| format!("Error writing {name}"))?;
        Ok(Some(GeneratedFile {
            name,
            path: path.to_string_lossy().to_string(),
            media_type: format.media_type().to_string(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{DateTime, Local};
    use serde_json::json;

    fn at(rfc3339: &str) -> Option<DateTime<Local>> {
        Some(
            DateTime::parse_from_rfc3339(rfc3339)
                .unwrap()
                .with_timezone(&Local),
        )
    }

    fn chairperson() -> InspectorData {
        InspectorData {
            role: "Chairperson".into(),
            name: "Maria L. Santos".into(),
        }
    }

    fn application(
        id: &str,
        area: &str,
        status: &str,
        kind: &str,
        last: &str,
        annotations: Value,
    ) -> Application {
        Application {
            id: id.into(),
            created_at: None,
            updated_at: None,
            tenant_id: "t".into(),
            election_event_id: "e".into(),
            area_id: Some(area.into()),
            applicant_id: format!("applicant-{id}"),
            applicant_data: json!({"lastName": last, "firstName": "Juan"}),
            labels: None,
            annotations: Some(annotations),
            verification_type: kind.into(),
            status: status.into(),
        }
    }

    fn fixture() -> Vec<PostApplications> {
        vec![PostApplications {
            election_id: "post-1".into(),
            election_external_id: "P1".into(),
            post: "Bangkok PE".into(),
            areas: vec![
                ("a1".into(), "Thailand".into()),
                ("a2".into(), "Laos".into()),
            ],
            sbei_members: HashMap::from([("a1".to_string(), vec![chairperson()])]),
            applications: vec![
                Application {
                    created_at: at("2026-12-04T06:00:00+08:00"),
                    ..application("1", "a1", "ACCEPTED", "AUTOMATIC", "Cruz", json!({}))
                },
                Application {
                    created_at: at("2026-12-04T07:00:00+08:00"),
                    updated_at: at("2026-12-04T11:15:00+08:00"),
                    ..application(
                        "2",
                        "a1",
                        "ACCEPTED",
                        "MANUAL",
                        "Bautista",
                        json!({"verified_by": "sbei-bkk-1", "verified_by_role": "[\"sbei\"]"}),
                    )
                },
                Application {
                    updated_at: at("2026-12-04T13:30:00+08:00"),
                    ..application(
                        "3",
                        "a1",
                        "REJECTED",
                        "MANUAL",
                        "Abad",
                        json!({"verified_by": "ofov-1", "verified_by_role": ["admin"],
                               "rejection_reason": "no-matching-voter"}),
                    )
                },
                Application {
                    updated_at: at("2026-12-04T14:00:00+08:00"),
                    ..application(
                        "4",
                        "a2",
                        "PENDING",
                        "MANUAL",
                        "Diaz",
                        json!({"manual_verify_reason": "details-differ"}),
                    )
                },
            ],
        }]
    }

    fn annotations() -> ExecutionAnnotations {
        ExecutionAnnotations {
            date_printed: "2026-12-04T00:00:00Z".into(),
            report_hash: "-".into(),
            app_version: "v".into(),
            software_version: "v".into(),
            app_hash: "h".into(),
            executer_username: None,
            results_hash: None,
        }
    }

    #[test]
    fn the_statuses_map_to_the_lists_three() {
        assert_eq!(
            EnrollmentStatus::of("ACCEPTED").unwrap().label(),
            "APPROVED"
        );
        assert_eq!(
            EnrollmentStatus::of("PENDING").unwrap().label(),
            "MANUAL VERIFICATION"
        );
        assert_eq!(
            EnrollmentStatus::of("REJECTED").unwrap().label(),
            "DISAPPROVED"
        );
        assert!(EnrollmentStatus::of("OTHER").is_err());
    }

    #[test]
    fn each_area_of_the_post_lists_its_applications_with_portal_mode_and_reason() {
        let areas = build(fixture()).unwrap();
        assert_eq!(areas.len(), 2, "every area of the Post, empty or not");
        let laos = &areas[0];
        assert_eq!(
            (laos.area.as_str(), laos.post.as_str()),
            ("Laos", "Bangkok PE")
        );
        assert_eq!(laos.manual_verification, 1);
        assert_eq!(laos.rows[0].status, "MANUAL VERIFICATION");
        assert_eq!(laos.rows[0].reason, "details-differ");
        assert_eq!(
            (
                laos.rows[0].portal.as_str(),
                laos.rows[0].approval_mode.as_str()
            ),
            ("-", "-")
        );

        let thailand = &areas[1];
        assert_eq!((thailand.approved, thailand.disapproved), (2, 1));
        let rows: Vec<(&str, &str, &str, &str, &str)> = thailand
            .rows
            .iter()
            .map(|row| {
                (
                    row.applicant.as_str(),
                    row.status.as_str(),
                    row.portal.as_str(),
                    row.approval_mode.as_str(),
                    row.reason.as_str(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                ("Bautista, Juan", "APPROVED", "SBEI", "SBEI", "-"),
                ("Cruz, Juan", "APPROVED", "-", "System", "-"),
                (
                    "Abad, Juan",
                    "DISAPPROVED",
                    "Admin",
                    "OFOV",
                    "no-matching-voter"
                ),
            ]
        );
        assert_eq!(thailand.rows[2].decided_by, "ofov-1");
    }

    #[test]
    fn a_decision_is_dated_and_each_area_names_its_sbei_members() {
        let areas = build(fixture()).unwrap();
        let (laos, thailand) = (&areas[0], &areas[1]);
        assert_eq!(
            laos.rows[0].decided_at, None,
            "a manual verification is not decided yet"
        );
        let decided: Vec<(&str, Option<&str>)> = thailand
            .rows
            .iter()
            .map(|row| (row.applicant.as_str(), row.decided_at.as_deref()))
            .collect();
        assert_eq!(
            decided,
            vec![
                ("Bautista, Juan", Some("2026-12-04T03:15:00Z")),
                ("Cruz, Juan", Some("2026-12-03T22:00:00Z")),
                ("Abad, Juan", Some("2026-12-04T05:30:00Z")),
            ]
        );
        assert_eq!(thailand.sbei_members, vec![chairperson()]);
        assert!(laos.sbei_members.is_empty());
    }

    #[test]
    fn a_list_stored_before_the_decision_time_still_reads() {
        let row: EnrollmentRow = serde_json::from_value(json!({
            "number": 1, "application_id": "1", "applicant": "Cruz, Ana",
            "status": "APPROVED", "portal": "-", "approval_mode": "System",
            "reason": "-", "decided_by": "-"
        }))
        .unwrap();
        assert_eq!(row.decided_at, None);
        assert!(!serde_json::to_value(&row)
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("decided_at"));
    }

    #[test]
    fn the_csv_has_the_columns_and_the_pdfs_rows() {
        let areas = build(fixture()).unwrap();
        let bytes = write_csv(&areas, Vec::new(), None).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        let lines: Vec<&str> = text.lines().filter(|line| !line.starts_with('#')).collect();
        assert_eq!(lines[0], CSV_COLUMNS.join(","));
        assert_eq!(lines.len(), 5);
        assert!(lines.iter().any(|line| line
            .contains("DISAPPROVED,Admin,OFOV,no-matching-voter,ofov-1,2026-12-04T05:30:00Z")));
        assert!(lines
            .iter()
            .any(|line| line.ends_with("MANUAL VERIFICATION,'-,'-,details-differ,'-,'-")));
        assert!(lines.iter().all(
            |line| line.starts_with("election_id") || line.starts_with("post-1,P1,Bangkok PE")
        ));
    }

    #[test]
    fn the_totals_add_up_the_posts_areas() {
        let data = user_data(
            "OV 2028".into(),
            false,
            build(fixture()).unwrap(),
            annotations(),
        );
        assert_eq!(data.election_event_name, "OV 2028");
        assert_eq!(
            (
                data.total,
                data.approved,
                data.manual_verification,
                data.disapproved
            ),
            (4, 2, 1, 1)
        );
    }

    #[tokio::test]
    async fn the_default_template_draws_the_preview() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.devcontainer/minio/public-assets");
        let template = std::fs::read_to_string(root.join("enrollment_status_user.hbs")).unwrap();
        let data: UserData = serde_json::from_str(
            &std::fs::read_to_string(root.join("enrollment_status.json")).unwrap(),
        )
        .unwrap();
        let mut map = serde_json::to_value(&data)
            .unwrap()
            .as_object()
            .unwrap()
            .clone();
        map.insert("electionEventTimezone".into(), json!("Asia/Manila"));
        let rendered =
            sequent_core::services::reports::render_template_text(&template, map).unwrap();
        for text in [
            "APPROVED",
            "MANUAL VERIFICATION",
            "DISAPPROVED",
            "Portal",
            "Mode of approval",
            "Overseas Voting 2028",
            "SBEI: Maria L. Santos (Chairperson), Jose R. Dela Cruz (Poll Clerk)",
            "Decided at",
            "December 04, 2026 11:15",
        ] {
            assert!(rendered.contains(text), "{text}");
        }
        assert!(!rendered.contains("SBEI: </p>"), "an area without members");
    }
}
