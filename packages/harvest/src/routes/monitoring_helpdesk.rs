// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The helpdesk issue log: issues recorded in Step until a helpdesk system
//! is connected, which the Dashboard's Helpdesk source counts.
//!
//! Every route needs `monitoring-helpdesk-write`. A viewer limited to some
//! Posts lists and changes only those Posts' issues. An issue of no Post is
//! the whole event's, so only a viewer who sees every Post lists, records or
//! changes it. Each change names its admin to the audit log.
//!
//! `record-issues` takes a batch, and an issue with an `external_id` the
//! event already has updates that issue: a connected helpdesk system sends
//! its issues the same way, each under its own reference.

use crate::routes::monitoring::authorize_monitoring;
use crate::services::audit;
use crate::services::dependencies::HarvestServices;
use crate::services::monitoring::{
    hasura_client, parse_uuid, request_body, viewer, MonitoringBody,
    MonitoringError, MonitoringResult, Viewer,
};
use chrono::{DateTime, Utc};
use deadpool_postgres::Transaction;
use rocket::serde::json::Json;
use rocket::State;
use sequent_core::monitoring::sources::HelpdeskIssueStatus;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use strum::IntoEnumIterator;
use tokio_postgres::error::SqlState;
use tokio_postgres::Row;
use tracing::instrument;
use uuid::Uuid;
use windmill::tasks::audit_log_outbox::kick_audit_log_outbox;

/// Issues listed at once when the request names no limit.
const DEFAULT_LIMIT: i64 = 20;
/// The most issues one request lists.
const MAX_LIMIT: i64 = 200;
/// The most issues one request records.
const MAX_BATCH: usize = 500;
/// The longest category, in characters, as the table allows it.
const MAX_CATEGORY: usize = 100;
/// The longest region or external reference, in characters.
const MAX_TEXT: usize = 200;

const COLUMNS: &str = "id, election_id, region, category, status, \
                       reported_at, resolved_at, external_id";

fn helpdesk(claims: &JwtClaims) -> MonitoringResult<()> {
    authorize_monitoring(claims, vec![Permissions::MONITORING_HELPDESK_WRITE])
}

/// Which issues a list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IssueFilter {
    Open,
    InProgress,
    Resolved,
    /// Every issue not resolved.
    Pending,
}

impl IssueFilter {
    fn statuses(self) -> Vec<String> {
        HelpdeskIssueStatus::iter()
            .filter(|status| match self {
                IssueFilter::Open => *status == HelpdeskIssueStatus::Open,
                IssueFilter::InProgress => {
                    *status == HelpdeskIssueStatus::InProgress
                }
                IssueFilter::Resolved => {
                    *status == HelpdeskIssueStatus::Resolved
                }
                IssueFilter::Pending => status.is_pending(),
            })
            .map(|status| status.to_string())
            .collect()
    }
}

/// An issue as the routes answer it.
#[derive(Debug, Serialize)]
pub struct IssueView {
    id: String,
    post_id: Option<String>,
    /// The Post's name; `None` for no Post, or one no longer in the event.
    post: Option<String>,
    region: Option<String>,
    category: String,
    status: HelpdeskIssueStatus,
    reported_at: DateTime<Utc>,
    resolved_at: Option<DateTime<Utc>>,
    external_id: Option<String>,
}

fn issue_view(
    row: &Row,
    names: &HashMap<Uuid, String>,
) -> MonitoringResult<IssueView> {
    let id: Uuid = row.get("id");
    let post: Option<Uuid> = row.get("election_id");
    let status: String = row.get("status");
    Ok(IssueView {
        id: id.to_string(),
        post_id: post.map(|post| post.to_string()),
        post: post.and_then(|post| names.get(&post).cloned()),
        region: row.get("region"),
        category: row.get("category"),
        status: status.parse().map_err(MonitoringError::internal)?,
        reported_at: row.get("reported_at"),
        resolved_at: row.get("resolved_at"),
        external_id: row.get("external_id"),
    })
}

fn post_names(viewer: &Viewer) -> HashMap<Uuid, String> {
    viewer
        .elections
        .iter()
        .map(|election| (election.id, election.name.clone()))
        .collect()
}

/// The Posts whose issues the viewer may see: `None` for every issue of the
/// event, those of no Post included.
fn visible_posts(viewer: &Viewer) -> Option<Vec<Uuid>> {
    match viewer.pinned {
        Some(pinned) => Some(vec![pinned]),
        None => viewer.restricted.then(|| viewer.election_ids()),
    }
}

/// A refusal for a change the table's constraints refuse.
fn write_error(error: tokio_postgres::Error) -> MonitoringError {
    match error.code() {
        Some(code) if *code == SqlState::CHECK_VIOLATION => {
            MonitoringError::unprocessable(
                "The issue is not consistent: only a resolved issue has a \
                 resolution time, which is not before it was reported.",
            )
        }
        Some(code) if *code == SqlState::FOREIGN_KEY_VIOLATION => {
            MonitoringError::not_found("There is no such election event.")
        }
        _ => MonitoringError::internal(error),
    }
}

async fn begin<'a>(
    client: &'a mut deadpool_postgres::Client,
) -> MonitoringResult<Transaction<'a>> {
    client
        .transaction()
        .await
        .map_err(MonitoringError::internal)
}

// ---------------------------------------------------------------------------
// list-issues
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct ListIssuesInput {
    election_event_id: String,
    /// An election's page: its Post's issues only.
    #[serde(default)]
    election_id: Option<String>,
    /// Every issue when none.
    #[serde(default)]
    status: Option<IssueFilter>,
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    offset: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct ListIssuesOutput {
    /// The newest reported first.
    issues: Vec<IssueView>,
    /// Every issue the filter keeps, beyond this page.
    total: i64,
}

#[instrument(skip(claims, services))]
#[post("/monitoring/helpdesk/list-issues", format = "json", data = "<body>")]
pub async fn list_issues(
    body: MonitoringBody<'_, ListIssuesInput>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> MonitoringResult<Json<ListIssuesOutput>> {
    helpdesk(&claims)?;
    let input = request_body(body)?;
    let limit = input.limit.unwrap_or(DEFAULT_LIMIT);
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(MonitoringError::unprocessable(format!(
            "limit must be between 1 and {MAX_LIMIT}"
        )));
    }
    let offset = input.offset.unwrap_or(0);
    if offset < 0 {
        return Err(MonitoringError::unprocessable(
            "offset must not be negative",
        ));
    }
    let statuses = input.status.map(IssueFilter::statuses);
    let mut client = hasura_client(services).await?;
    let transaction = begin(&mut client).await?;
    let viewer = viewer(
        &transaction,
        &claims,
        &input.election_event_id,
        input.election_id.as_deref(),
    )
    .await?;
    let posts = visible_posts(&viewer);
    let filter = "WHERE tenant_id = $1 AND election_event_id = $2
          AND ($3::uuid[] IS NULL OR election_id = ANY($3))
          AND ($4::text[] IS NULL OR status = ANY($4))";
    let total: i64 = transaction
        .query_one(
            &format!(
                "SELECT count(*) FROM sequent_backend.monitoring_helpdesk_issue {filter}"
            ),
            &[
                &viewer.event.tenant_id,
                &viewer.event.election_event_id,
                &posts,
                &statuses,
            ],
        )
        .await
        .map_err(MonitoringError::internal)?
        .get(0);
    let rows = transaction
        .query(
            &format!(
                "SELECT {COLUMNS} FROM sequent_backend.monitoring_helpdesk_issue {filter}
                 ORDER BY reported_at DESC, id
                 LIMIT $5 OFFSET $6"
            ),
            &[
                &viewer.event.tenant_id,
                &viewer.event.election_event_id,
                &posts,
                &statuses,
                &limit,
                &offset,
            ],
        )
        .await
        .map_err(MonitoringError::internal)?;
    transaction
        .commit()
        .await
        .map_err(MonitoringError::internal)?;
    let names = post_names(&viewer);
    let issues = rows
        .iter()
        .map(|row| issue_view(row, &names))
        .collect::<MonitoringResult<_>>()?;
    Ok(Json(ListIssuesOutput { issues, total }))
}

// ---------------------------------------------------------------------------
// record-issues
// ---------------------------------------------------------------------------

/// An issue to record. One whose `external_id` the event already has
/// updates that issue, keeping its report time when none is given.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueInput {
    #[serde(default)]
    external_id: Option<String>,
    #[serde(default)]
    post_id: Option<String>,
    /// The Post's region when none.
    #[serde(default)]
    region: Option<String>,
    category: String,
    /// Open when none.
    #[serde(default)]
    status: Option<HelpdeskIssueStatus>,
    /// Now when none.
    #[serde(default)]
    reported_at: Option<DateTime<Utc>>,
    /// Only for a resolved issue; now when none.
    #[serde(default)]
    resolved_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize)]
pub struct RecordIssuesInput {
    election_event_id: String,
    issues: Vec<IssueInput>,
}

#[derive(Debug, Serialize)]
pub struct RecordIssuesOutput {
    /// Each issue's id, in the order given.
    issue_ids: Vec<String>,
}

/// An issue as it is written, its values checked.
#[derive(Debug, PartialEq)]
struct CheckedIssue {
    external_id: Option<String>,
    post: Option<Uuid>,
    region: Option<String>,
    category: String,
    status: HelpdeskIssueStatus,
    reported_at: Option<DateTime<Utc>>,
    resolved_at: Option<DateTime<Utc>>,
}

/// `value` trimmed, `None` when blank; refused when longer than `max`.
fn text(
    value: Option<String>,
    max: usize,
    name: &str,
) -> MonitoringResult<Option<String>> {
    let value = value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    match value {
        Some(value) if value.chars().count() > max => {
            Err(MonitoringError::unprocessable(format!(
                "{name} is longer than {max} characters"
            )))
        }
        value => Ok(value),
    }
}

fn check_issue(
    issue: IssueInput,
    index: usize,
    now: DateTime<Utc>,
) -> MonitoringResult<CheckedIssue> {
    let at = |name: &str| format!("issues[{index}].{name}");
    let category = text(Some(issue.category), MAX_CATEGORY, &at("category"))?
        .ok_or_else(|| {
        MonitoringError::unprocessable(format!(
            "{} must not be blank",
            at("category")
        ))
    })?;
    let status = issue.status.unwrap_or(HelpdeskIssueStatus::Open);
    if issue.reported_at.is_some_and(|reported| reported > now) {
        return Err(MonitoringError::unprocessable(format!(
            "{} is in the future",
            at("reported_at")
        )));
    }
    if issue.resolved_at.is_some() && status != HelpdeskIssueStatus::Resolved {
        return Err(MonitoringError::unprocessable(format!(
            "{} is only for a resolved issue",
            at("resolved_at")
        )));
    }
    if let (Some(reported), Some(resolved)) =
        (issue.reported_at, issue.resolved_at)
    {
        if resolved < reported {
            return Err(MonitoringError::unprocessable(format!(
                "{} is before the issue was reported",
                at("resolved_at")
            )));
        }
    }
    Ok(CheckedIssue {
        external_id: text(issue.external_id, MAX_TEXT, &at("external_id"))?,
        post: text(issue.post_id, MAX_TEXT, &at("post_id"))?
            .map(|post| parse_uuid(&post, &at("post_id")))
            .transpose()?,
        region: text(issue.region, MAX_TEXT, &at("region"))?,
        category,
        status,
        reported_at: issue.reported_at,
        resolved_at: issue.resolved_at,
    })
}

/// The issues of a batch, checked, before anything is read.
fn check_batch(
    issues: Vec<IssueInput>,
    now: DateTime<Utc>,
) -> MonitoringResult<Vec<CheckedIssue>> {
    if issues.is_empty() || issues.len() > MAX_BATCH {
        return Err(MonitoringError::unprocessable(format!(
            "issues must hold between 1 and {MAX_BATCH} issues"
        )));
    }
    let checked = issues
        .into_iter()
        .enumerate()
        .map(|(index, issue)| check_issue(issue, index, now))
        .collect::<MonitoringResult<Vec<_>>>()?;
    let mut references = HashSet::new();
    for issue in &checked {
        if let Some(reference) = &issue.external_id {
            if !references.insert(reference) {
                return Err(MonitoringError::unprocessable(format!(
                    "external_id {reference} is given twice"
                )));
            }
        }
    }
    Ok(checked)
}

/// Refuses an issue of a Post the viewer may not see, and one of no Post
/// from a viewer who does not see every Post.
fn check_scope(viewer: &Viewer, issue: &CheckedIssue) -> MonitoringResult<()> {
    match issue.post {
        Some(post) if !viewer.may_see(&post.to_string()) => {
            Err(MonitoringError::forbidden_scope(
                "The Post is not one the viewer may see.",
            ))
        }
        None if viewer.restricted => Err(MonitoringError::forbidden_scope(
            "An issue of no Post is the whole event's: only a viewer who \
             sees every Post may record it.",
        )),
        _ => Ok(()),
    }
}

const RECORD: &str = "
    INSERT INTO sequent_backend.monitoring_helpdesk_issue
        (tenant_id, election_event_id, election_id, region, category, status,
         reported_at, resolved_at, external_id)
    VALUES ($1, $2, $3::uuid, $4::text, $5::text, $6::text,
            COALESCE($7::timestamptz, $10::timestamptz),
            CASE WHEN $6::text = 'RESOLVED' THEN COALESCE(
                $8::timestamptz,
                GREATEST($10::timestamptz, COALESCE($7::timestamptz, $10::timestamptz))
            ) END,
            $9::text)
    ON CONFLICT (tenant_id, election_event_id, external_id)
        WHERE external_id IS NOT NULL
    DO UPDATE SET
        election_id = EXCLUDED.election_id,
        region = EXCLUDED.region,
        category = EXCLUDED.category,
        status = EXCLUDED.status,
        reported_at = COALESCE($7, monitoring_helpdesk_issue.reported_at),
        resolved_at = CASE WHEN EXCLUDED.status = 'RESOLVED' THEN COALESCE(
            $8,
            monitoring_helpdesk_issue.resolved_at,
            GREATEST($10, COALESCE($7, monitoring_helpdesk_issue.reported_at))
        ) END
    WHERE $11::uuid[] IS NULL OR monitoring_helpdesk_issue.election_id = ANY($11)
    RETURNING id";

#[instrument(skip(claims, services))]
#[post("/monitoring/helpdesk/record-issues", format = "json", data = "<body>")]
pub async fn record_issues(
    body: MonitoringBody<'_, RecordIssuesInput>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> MonitoringResult<Json<RecordIssuesOutput>> {
    helpdesk(&claims)?;
    let input = request_body(body)?;
    let now = Utc::now();
    let issues = check_batch(input.issues, now)?;
    let mut client = hasura_client(services).await?;
    let transaction = begin(&mut client).await?;
    audit::act_for(&transaction, &claims).await?;
    let viewer =
        viewer(&transaction, &claims, &input.election_event_id, None).await?;
    let posts = visible_posts(&viewer);
    let mut issue_ids = Vec::with_capacity(issues.len());
    for issue in &issues {
        check_scope(&viewer, issue)?;
        let row = transaction
            .query_opt(
                RECORD,
                &[
                    &viewer.event.tenant_id,
                    &viewer.event.election_event_id,
                    &issue.post,
                    &issue.region,
                    &issue.category,
                    &issue.status.to_string(),
                    &issue.reported_at,
                    &issue.resolved_at,
                    &issue.external_id,
                    &now,
                    &posts,
                ],
            )
            .await
            .map_err(write_error)?;
        let Some(row) = row else {
            return Err(MonitoringError::forbidden_scope(
                "The issue with that external_id is of a Post the viewer \
                 may not see.",
            ));
        };
        let id: Uuid = row.get("id");
        issue_ids.push(id.to_string());
    }
    transaction
        .commit()
        .await
        .map_err(MonitoringError::internal)?;
    kick_audit_log_outbox();
    Ok(Json(RecordIssuesOutput { issue_ids }))
}

// ---------------------------------------------------------------------------
// set-issue-status
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct SetIssueStatusInput {
    election_event_id: String,
    issue_id: String,
    status: HelpdeskIssueStatus,
}

#[derive(Debug, Serialize)]
pub struct SetIssueStatusOutput {
    issue: IssueView,
}

#[instrument(skip(claims, services))]
#[post(
    "/monitoring/helpdesk/set-issue-status",
    format = "json",
    data = "<body>"
)]
pub async fn set_issue_status(
    body: MonitoringBody<'_, SetIssueStatusInput>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> MonitoringResult<Json<SetIssueStatusOutput>> {
    helpdesk(&claims)?;
    let input = request_body(body)?;
    let issue_id = parse_uuid(&input.issue_id, "issue_id")?;
    let now = Utc::now();
    let mut client = hasura_client(services).await?;
    let transaction = begin(&mut client).await?;
    audit::act_for(&transaction, &claims).await?;
    let viewer =
        viewer(&transaction, &claims, &input.election_event_id, None).await?;
    let posts = visible_posts(&viewer);
    let row = transaction
        .query_opt(
            &format!(
                "UPDATE sequent_backend.monitoring_helpdesk_issue
                 SET status = $4::text,
                     resolved_at = CASE WHEN $4::text = 'RESOLVED'
                         THEN COALESCE(resolved_at, GREATEST($5::timestamptz, reported_at)) END
                 WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3
                   AND ($6::uuid[] IS NULL OR election_id = ANY($6))
                 RETURNING {COLUMNS}"
            ),
            &[
                &viewer.event.tenant_id,
                &viewer.event.election_event_id,
                &issue_id,
                &input.status.to_string(),
                &now,
                &posts,
            ],
        )
        .await
        .map_err(write_error)?;
    let Some(row) = row else {
        return Err(MonitoringError::not_found(
            "There is no such issue the viewer may see.",
        ));
    };
    let issue = issue_view(&row, &post_names(&viewer))?;
    transaction
        .commit()
        .await
        .map_err(MonitoringError::internal)?;
    kick_audit_log_outbox();
    Ok(Json(SetIssueStatusOutput { issue }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 10, 1, 12, 0, 0).unwrap()
    }

    fn input(category: &str) -> IssueInput {
        IssueInput {
            external_id: None,
            post_id: None,
            region: None,
            category: category.to_string(),
            status: None,
            reported_at: None,
            resolved_at: None,
        }
    }

    fn refusal(result: MonitoringResult<Vec<CheckedIssue>>) -> String {
        result.unwrap_err().message
    }

    #[test]
    fn a_pending_list_shows_every_issue_not_resolved() {
        assert_eq!(
            IssueFilter::Pending.statuses(),
            vec!["OPEN", "IN_PROGRESS"]
        );
        assert_eq!(IssueFilter::Resolved.statuses(), vec!["RESOLVED"]);
        assert_eq!(IssueFilter::InProgress.statuses(), vec!["IN_PROGRESS"]);
    }

    #[test]
    fn an_issue_is_open_trimmed_and_blank_values_are_none() {
        let mut issue = input("  Connectivity ");
        issue.region = Some("  ".to_string());
        issue.external_id = Some(" HD-1 ".to_string());
        issue.post_id =
            Some("00000000-0000-0000-0000-000000000001".to_string());
        assert_eq!(
            check_batch(vec![issue], now()).unwrap(),
            vec![CheckedIssue {
                external_id: Some("HD-1".to_string()),
                post: Some(Uuid::from_u128(1)),
                region: None,
                category: "Connectivity".to_string(),
                status: HelpdeskIssueStatus::Open,
                reported_at: None,
                resolved_at: None,
            }]
        );
    }

    #[test]
    fn an_issue_that_does_not_hold_together_is_refused() {
        assert!(refusal(check_batch(vec![], now())).contains("between 1"));
        assert!(refusal(check_batch(vec![input(" ")], now()))
            .contains("issues[0].category must not be blank"));
        assert!(refusal(check_batch(vec![input(&"x".repeat(101))], now()))
            .contains("longer than 100"));
        let mut future = input("Printer");
        future.reported_at = Some(now() + Duration::minutes(1));
        assert!(refusal(check_batch(vec![future], now())).contains("future"));
        let mut open = input("Printer");
        open.resolved_at = Some(now());
        assert!(refusal(check_batch(vec![open], now()))
            .contains("only for a resolved issue"));
        let mut early = input("Printer");
        early.status = Some(HelpdeskIssueStatus::Resolved);
        early.reported_at = Some(now());
        early.resolved_at = Some(now() - Duration::minutes(1));
        assert!(refusal(check_batch(vec![early], now()))
            .contains("before the issue was reported"));
        let mut post = input("Printer");
        post.post_id = Some("Madrid".to_string());
        assert!(refusal(check_batch(vec![post], now())).contains("not a UUID"));
        let twice = || {
            let mut issue = input("Printer");
            issue.external_id = Some("HD-1".to_string());
            issue
        };
        assert!(refusal(check_batch(vec![twice(), twice()], now()))
            .contains("given twice"));
        let too_many = (0..=MAX_BATCH).map(|_| input("Printer")).collect();
        assert!(refusal(check_batch(too_many, now())).contains("between 1"));
    }

    #[test]
    fn a_restricted_viewer_records_only_issues_of_its_posts() {
        let election = |n: u128| crate::services::monitoring::EventElection {
            id: Uuid::from_u128(n),
            name: format!("Post {n}"),
            permission_label: None,
            annotations: None,
        };
        let viewer = Viewer {
            event: windmill::services::monitoring::config_store::EventRef {
                tenant_id: Uuid::from_u128(100),
                election_event_id: Uuid::from_u128(101),
            },
            elections: vec![election(1)],
            restricted: true,
            pinned: None,
            election_set_key: "set".to_string(),
        };
        let issue = |post: Option<u128>| CheckedIssue {
            external_id: None,
            post: post.map(Uuid::from_u128),
            region: None,
            category: "Printer".to_string(),
            status: HelpdeskIssueStatus::Open,
            reported_at: None,
            resolved_at: None,
        };
        assert!(check_scope(&viewer, &issue(Some(1))).is_ok());
        assert_eq!(
            check_scope(&viewer, &issue(Some(2))).unwrap_err().code,
            "MONITORING_FORBIDDEN_SCOPE"
        );
        assert_eq!(
            check_scope(&viewer, &issue(None)).unwrap_err().code,
            "MONITORING_FORBIDDEN_SCOPE"
        );
        assert_eq!(visible_posts(&viewer), Some(vec![Uuid::from_u128(1)]));
        let every = Viewer {
            restricted: false,
            ..viewer.clone()
        };
        assert!(check_scope(&every, &issue(None)).is_ok());
        assert_eq!(visible_posts(&every), None);
        let pinned = Viewer {
            pinned: Some(Uuid::from_u128(1)),
            ..every
        };
        assert_eq!(visible_posts(&pinned), Some(vec![Uuid::from_u128(1)]));
    }
}
