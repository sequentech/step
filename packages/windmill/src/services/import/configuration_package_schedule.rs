// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The schedule of a signed configuration package, read for planning.
//!
//! The package is verified against the tenant's signing trust exactly as an
//! import would verify it, but nothing is imported or recorded: the schedule,
//! the configuration's revision and the manifest's digest come out together,
//! from the same verified bytes, so a plan built from them names the package
//! it came from. An unsigned or encrypted delivery is refused: a schedule
//! without a signature has no revision or digest to bind it to.
//!
//! The package's optional workbook task list (`projects_tasks.json`) is read
//! the same way, only from the verified package's members: absent is told
//! apart from an explicit empty list, and a malformed one is refused.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use deadpool_postgres::Transaction;
use sequent_core::election_config::encrypted_delivery::is_encrypted_signed_delivery;
use sequent_core::election_config::manifest::read_zip;
use sequent_core::election_config::package_verify::{
    importable_member, Admission, ConfigurationSigning, Freshness, LastImport, VerifiedPackage,
};
use sequent_core::election_config::project_tasks::{self, MEMBER as PROJECT_TASKS};
use sequent_core::election_config::Rejected;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use serde::Serialize;
use serde_json::{json, Value};

use crate::postgres::configuration_packages;
use crate::postgres::document::get_document;
use crate::services::audit_log_export::sha256_hex;
use crate::services::browser_package_policy::{admit_with_policy, freshness, BrowserPolicy};
use crate::services::documents::read_configuration_package;
use crate::services::import::configuration_package::tenant_setting;
use crate::services::schedule_csv::{default_language, schedule_election, FALLBACK_LANGUAGE};
use crate::types::documents::EDocuments;

const WHAT: &str = "configuration package";
/// Election names longer than a plan's title allows are cut, not refused:
/// they only label tasks.
const MAX_ELECTION_NAME: usize = 150;

/// What a plan may take from a verified package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageSchedule {
    /// The configuration's external id: every revision plans one project.
    pub external_id: String,
    pub revision: u64,
    /// SHA-256 of the signed manifest, lowercase hex.
    pub manifest_sha256: String,
    /// The `export_scheduled_events` member, as the package carries it.
    pub schedule: String,
    /// The package's election names by id, for task titles.
    pub elections: BTreeMap<String, String>,
    /// The signed event's primary timezone (`presentation.timezones.primary`),
    /// when it names one: a new project's zone where the schedule names no
    /// single one. Never a default or a browser's zone.
    pub primary_timezone: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum PackageScheduleError {
    /// The document is not a signed package this tenant trusts, or it
    /// carries no readable schedule. The message is for the operator.
    #[error("{0}")]
    Refused(String),
    /// The verified event carries no scheduled-events member at all (an
    /// older signed package). Distinct from a present member that is not
    /// UTF-8, ambiguous or malformed, which is `Refused`: an optional import
    /// reports this as a skip, a caller that needs a schedule refuses it.
    #[error("{0}")]
    Absent(String),
    /// Storage or the database failed; details are logged, never returned.
    #[error("the configuration package could not be read")]
    Unavailable(#[source] anyhow::Error),
}

fn refused(message: impl Into<String>) -> PackageScheduleError {
    PackageScheduleError::Refused(message.into())
}

/// Reads the schedule and election names of a package's event archive (its
/// importable member), the way the importer finds them.
pub fn schedule_from_event_zip(
    external_id: &str,
    revision: u64,
    manifest_sha256: &str,
    event_zip: &[u8],
) -> Result<PackageSchedule, PackageScheduleError> {
    let members = read_zip(event_zip, "election event").map_err(|p| refused(p.to_string()))?;
    let kind = EDocuments::SCHEDULED_EVENTS;
    let prefix = kind.to_file_name();
    let schedules: Vec<_> = members
        .iter()
        .filter(|member| member.name.contains(prefix))
        .collect();
    // Current Architect always writes the member, with its header even when
    // there is no scheduled event; older signed packages have none. A
    // missing member is reported as such (the caller decides whether that
    // is a skip or a refusal); two, or a non-CSV one, is malformed.
    let schedule = match schedules.as_slice() {
        [one] if one.name.ends_with(".csv") => one,
        [] => {
            return Err(PackageScheduleError::Absent(
                "The package's event has no scheduled-events file".into(),
            ))
        }
        _ => {
            return Err(refused(format!(
            "The package's event has {} scheduled-events files ({}); exactly one CSV is expected",
            schedules.len(),
            schedules
                .iter()
                .map(|member| member.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )))
        }
    };
    let schedule = String::from_utf8(schedule.bytes.clone())
        .map_err(|_| refused("The package's scheduled-events file is not UTF-8"))?;

    let document = event_document(&members)?;
    Ok(PackageSchedule {
        external_id: external_id.to_owned(),
        revision,
        manifest_sha256: manifest_sha256.to_owned(),
        schedule,
        elections: election_names(&document),
        primary_timezone: primary_timezone(&document),
    })
}

/// The event document among an event archive's members, as the importer
/// finds it. A missing or unreadable one is malformed, never "no zone".
fn event_document(
    members: &[sequent_core::election_config::archive::Artifact],
) -> Result<Value, PackageScheduleError> {
    let document = members
        .iter()
        .find(|member| {
            member
                .name
                .contains(EDocuments::ELECTION_EVENT.to_file_name())
                && member.name.ends_with(".json")
        })
        .ok_or_else(|| refused("The package's event has no event document"))?;
    serde_json::from_slice(&document.bytes)
        .map_err(|_| refused("The package's event document is not JSON"))
}

/// The signed event's primary timezone from its event archive alone, read
/// whether or not the event carries a scheduled-events member: a package
/// that plans only its workbook task list still names its zone there.
pub fn event_primary_timezone(event_zip: &[u8]) -> Result<Option<String>, PackageScheduleError> {
    let members = read_zip(event_zip, "election event").map_err(|p| refused(p.to_string()))?;
    Ok(primary_timezone(&event_document(&members)?))
}

/// The signed event document's primary timezone, as signed (trimmed), or
/// none when it names none.
fn primary_timezone(document: &Value) -> Option<String> {
    document
        .pointer("/election_event/presentation/timezones/primary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|zone| !zone.is_empty())
        .map(str::to_owned)
}

/// Election ids to the names the Admin Portal shows: alias, else name, in the
/// election's language, else the event's, else English.
fn election_names(document: &Value) -> BTreeMap<String, String> {
    let event_language = document
        .pointer("/election_event/presentation")
        .and_then(default_language)
        .unwrap_or_else(|| FALLBACK_LANGUAGE.to_string());
    document
        .get("elections")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|election| {
            let id = election.get("id")?.as_str()?.to_owned();
            let named =
                schedule_election(id.clone(), election.get("presentation"), &event_language);
            let name: String = named
                .alias
                .or(named.name)?
                .trim()
                .chars()
                .take(MAX_ELECTION_NAME)
                .collect();
            (!name.trim().is_empty()).then(|| (id, name.trim().to_owned()))
        })
        .collect()
}

/// The schedule of a verified package's official event.
pub fn schedule_from_verified(
    verified: &VerifiedPackage,
) -> Result<PackageSchedule, PackageScheduleError> {
    let event_zip = importable_member(verified).map_err(|p| refused(p.to_string()))?;
    let configuration = &verified.manifest.configuration;
    schedule_from_event_zip(
        &configuration.external_id,
        configuration.revision,
        &verified.manifest_sha256,
        event_zip,
    )
}

/// One task of a package's workbook task list (`projects_tasks.json`), as
/// the Projects plugin's host-only import takes it. Narrow on purpose: the
/// plugin does not depend on `sequent_core` and validates it again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PackageTask {
    pub id: String,
    /// `task` or `milestone`.
    pub kind: String,
    pub title: String,
    /// RFC 3339 with an offset, as the package carries it.
    pub start: String,
    pub end: Option<String>,
}

/// Whether the package's official event carries a schedule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleMember {
    Carried(PackageSchedule),
    /// The package has no applicable election event.
    NoEvent,
    /// The event has no scheduled-events member (an older package).
    Absent(String),
}

/// Everything a plan may take from one verified package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackagePlan {
    pub external_id: String,
    pub revision: u64,
    /// SHA-256 of the signed manifest, lowercase hex.
    pub manifest_sha256: String,
    pub schedule: ScheduleMember,
    /// The signed event's primary timezone, read from the event document
    /// whenever the package carries an event, even one without a
    /// scheduled-events member. `None`: no event, or it names none.
    pub primary_timezone: Option<String>,
    /// The workbook task list. `None`: the package carries none, so the
    /// tasks earlier imports planned from one are left as they are.
    /// `Some` (even empty): the authenticated list they now follow.
    pub tasks: Option<Vec<PackageTask>>,
}

/// The workbook task list among a verified package's root members: exactly
/// the member named `projects_tasks.json`, parsed by the producer's own
/// parser. Absent is `None`; a malformed, duplicated or unsupported one is
/// refused, never ignored.
pub fn tasks_from_members<'a>(
    members: impl IntoIterator<Item = (&'a str, &'a [u8])>,
) -> Result<Option<Vec<PackageTask>>, PackageScheduleError> {
    let found: Vec<&[u8]> = members
        .into_iter()
        .filter(|(name, _)| *name == PROJECT_TASKS)
        .map(|(_, bytes)| bytes)
        .collect();
    let bytes = match found.as_slice() {
        [] => return Ok(None),
        [bytes] => *bytes,
        many => {
            return Err(refused(format!(
                "The package carries {} {PROJECT_TASKS} files; at most one is expected",
                many.len()
            )))
        }
    };
    let document = project_tasks::parse_member(bytes).map_err(|error| {
        refused(format!(
            "The package's {PROJECT_TASKS} is malformed: {error}"
        ))
    })?;
    if document.version != 1 {
        return Err(refused(format!(
            "The package's {PROJECT_TASKS} has an unsupported version"
        )));
    }
    Ok(Some(
        document
            .tasks
            .into_iter()
            .map(|task| PackageTask {
                id: task.id,
                kind: task.kind.as_str().to_owned(),
                title: task.title,
                start: task.start,
                end: task.end,
            })
            .collect(),
    ))
}

/// The workbook task list of a verified package (its signed members only).
pub fn tasks_from_verified(
    verified: &VerifiedPackage,
) -> Result<Option<Vec<PackageTask>>, PackageScheduleError> {
    tasks_from_members(
        verified
            .members
            .iter()
            .map(|member| (member.name.as_str(), member.bytes.as_slice())),
    )
}

/// Everything a plan takes from a verified package. `carries_event` is
/// whether it has an applicable election event (where its schedule lives).
pub fn plan_from_verified(
    verified: &VerifiedPackage,
    carries_event: bool,
) -> Result<PackagePlan, PackageScheduleError> {
    let tasks = tasks_from_verified(verified)?;
    let (schedule, primary_timezone) = if !carries_event {
        (ScheduleMember::NoEvent, None)
    } else {
        match schedule_from_verified(verified) {
            Ok(schedule) => {
                let primary = schedule.primary_timezone.clone();
                (ScheduleMember::Carried(schedule), primary)
            }
            // No scheduled-events member: the event's own primary zone is
            // still the signed zone a workbook-only plan is labelled with.
            Err(PackageScheduleError::Absent(message)) => {
                let event_zip = importable_member(verified).map_err(|p| refused(p.to_string()))?;
                (
                    ScheduleMember::Absent(message),
                    event_primary_timezone(event_zip)?,
                )
            }
            Err(error) => return Err(error),
        }
    };
    let configuration = &verified.manifest.configuration;
    Ok(PackagePlan {
        external_id: configuration.external_id.clone(),
        revision: configuration.revision,
        manifest_sha256: verified.manifest_sha256.clone(),
        schedule,
        primary_timezone,
        tasks,
    })
}

/// The host-only import's input, shared by the standalone dialog and the
/// Settings application so both plan the same verified input the same way.
/// `with_schedule` says whether this import instructs the schedule (else
/// the tasks earlier imports planned from it are left as they are); the
/// task list is forwarded exactly when the package carries one.
pub fn plan_input(
    plan: &PackagePlan,
    with_schedule: bool,
    name: &str,
    timezone: Option<&str>,
) -> Value {
    let mut input = json!({
        "source": {
            "key": plan.external_id,
            "revision": plan.revision,
            "sha256": plan.manifest_sha256,
        },
        "name": name,
        "timezone": timezone,
    });
    if let (true, ScheduleMember::Carried(schedule)) = (with_schedule, &plan.schedule) {
        input["schedule"] = json!(schedule.schedule);
        input["elections"] = json!(schedule.elections);
    }
    if let Some(tasks) = &plan.tasks {
        input["tasks"] = json!(tasks);
    }
    input
}

/// Verifies `bytes` against the tenant's trust, as an import would. Only a
/// verified signed package is accepted.
fn admit_signed(
    bytes: &[u8],
    setting: Option<&ConfigurationSigning>,
    tenant_id: &str,
    revocation_lists: Vec<Vec<u8>>,
    now: DateTime<Utc>,
    policy: &BrowserPolicy,
) -> Result<Box<VerifiedPackage>, PackageScheduleError> {
    if is_encrypted_signed_delivery(bytes) {
        return Err(refused(
            "This document is an encrypted configuration package (.ezip). Upload it with its password first",
        ));
    }
    match admit_with_policy(bytes, setting, tenant_id, revocation_lists, now, policy) {
        Ok(Admission::Verified(verified)) => Ok(verified),
        Ok(Admission::Unsigned) => Err(refused(
            "A plan's schedule must come from a signed configuration package",
        )),
        Err(report) => Err(refused(Rejected::new(WHAT, report).to_string())),
    }
}

/// The plan of a verified package that fits the tenant's import chain: the
/// package imported last for its configuration, or one that may follow it.
/// An older or off-chain revision is refused as an import would refuse it,
/// so a plan never starts from a superseded schedule or task list. The
/// standalone dialog plans an event's package, as before.
fn fresh_schedule(
    verified: &VerifiedPackage,
    last: Option<&LastImport>,
) -> Result<PackagePlan, PackageScheduleError> {
    match freshness(verified, last) {
        Ok(Freshness::New | Freshness::AlreadyImported) => plan_from_verified(verified, true),
        Err(problem) => Err(refused(Rejected::one(WHAT, problem).to_string())),
    }
}

/// Verifies `bytes` and reads its plan, given the tenant's last import of
/// the package's configuration (`None` if it has none).
pub fn admit_schedule(
    bytes: &[u8],
    setting: Option<&ConfigurationSigning>,
    tenant_id: &str,
    revocation_lists: Vec<Vec<u8>>,
    now: DateTime<Utc>,
    policy: &BrowserPolicy,
    last: Option<&LastImport>,
) -> Result<PackagePlan, PackageScheduleError> {
    let verified = admit_signed(bytes, setting, tenant_id, revocation_lists, now, policy)?;
    fresh_schedule(&verified, last)
}

/// Reads the uploaded package `document_id` of the tenant and returns its
/// verified schedule. Reads only: nothing is imported or recorded.
///
/// The bytes come from the same reader Preview and Apply use, so an encrypted
/// delivery staged in Settings is read as its server-unwrapped signed ZIP once
/// it has been unwrapped, and as the encrypted original (which is refused)
/// before.
pub async fn package_schedule(
    tx: &Transaction<'_>,
    tenant_id: &str,
    document_id: &str,
) -> Result<PackagePlan, PackageScheduleError> {
    let unavailable = PackageScheduleError::Unavailable;
    if parse_uuid_v4(document_id).is_err() {
        return Err(refused("The document id is not a valid id"));
    }
    // A package uploaded in Settings is a protected staging object: a plan
    // reaches it only through the receipt of its successful application.
    if staged_in_settings(tx, tenant_id, document_id)
        .await
        .map_err(unavailable)?
    {
        return Err(refused(STAGED_IN_SETTINGS));
    }
    let document = get_document(tx, tenant_id, None, document_id)
        .await
        .map_err(unavailable)?
        .ok_or_else(|| refused("No uploaded configuration package has that document id"))?;
    let (file, protected) = read_configuration_package(tx, tenant_id, &document)
        .await
        .map_err(unavailable)?;
    if protected {
        return Err(refused(STAGED_IN_SETTINGS));
    }
    let bytes =
        std::fs::read(file.path()).map_err(|error| unavailable(anyhow::Error::new(error)))?;
    let applied = applied_digest(tx, tenant_id, document_id)
        .await
        .map_err(unavailable)?;
    bound_to_applied(applied.as_deref(), &bytes)?;
    verified_schedule(tx, tenant_id, &bytes).await
}

const STAGED_IN_SETTINGS: &str =
    "This package was uploaded in Settings. Plan the package applied there instead";

/// Whether `document_id` is a package staged in Settings (a protected
/// staging object, read only by package applications and their receipts).
pub async fn staged_in_settings(
    tx: &Transaction<'_>,
    tenant_id: &str,
    document_id: &str,
) -> anyhow::Result<bool> {
    let row = tx
        .query_opt(
            "SELECT 1 FROM sequent_backend.configuration_package_staging
             WHERE tenant_id = $1 AND document_id = $2",
            &[&parse_uuid_v4(tenant_id)?, &parse_uuid_v4(document_id)?],
        )
        .await?;
    Ok(row.is_some())
}

/// A successful Settings application that applied its package: the document
/// it read and the package digest it recorded, both as the server wrote them
/// on the task row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedReceipt {
    pub document_id: String,
    pub package_sha256: String,
}

/// The tenant's application `task_id`, if it is a successful Apply that
/// applied its package and kept the document it read. Another tenant's task,
/// a preview, a refusal or a failed run is none.
pub async fn applied_receipt(
    tx: &Transaction<'_>,
    tenant_id: &str,
    task_id: &str,
) -> anyhow::Result<Option<AppliedReceipt>> {
    let Ok(task) = parse_uuid_v4(task_id) else {
        return Ok(None);
    };
    let row = tx
        .query_opt(
            "SELECT annotations->>'documentId', annotations->>'packageSha256'
             FROM sequent_backend.tasks_execution
             WHERE id = $1 AND tenant_id = $2 AND type = 'APPLY_CONFIGURATION_PACKAGE'
               AND execution_status = 'SUCCESS'
               AND annotations->'application'->>'outcome' = 'applied'",
            &[&task, &parse_uuid_v4(tenant_id)?],
        )
        .await?;
    Ok(row.and_then(|row| {
        Some(AppliedReceipt {
            document_id: row.get::<_, Option<String>>(0)?,
            package_sha256: row.get::<_, Option<String>>(1)?,
        })
    }))
}

/// The verified schedule of the package the tenant's application `task_id`
/// applied in Settings. The server resolves the document from the receipt
/// itself and requires its bytes to be exactly the package the receipt
/// recorded, then verifies them as an import would. Reads only.
pub async fn applied_package_schedule(
    tx: &Transaction<'_>,
    tenant_id: &str,
    task_id: &str,
) -> Result<PackagePlan, PackageScheduleError> {
    let unavailable = PackageScheduleError::Unavailable;
    let receipt = applied_receipt(tx, tenant_id, task_id)
        .await
        .map_err(unavailable)?
        .ok_or_else(|| refused("That is not a package this tenant applied in Settings"))?;
    let document = get_document(tx, tenant_id, None, &receipt.document_id)
        .await
        .map_err(unavailable)?
        .ok_or_else(|| refused("The package applied in Settings is no longer available"))?;
    let (file, _) = read_configuration_package(tx, tenant_id, &document)
        .await
        .map_err(unavailable)?;
    let bytes =
        std::fs::read(file.path()).map_err(|error| unavailable(anyhow::Error::new(error)))?;
    bound_to_applied(Some(&receipt.package_sha256), &bytes)?;
    verified_schedule(tx, tenant_id, &bytes).await
}

/// The digest of the package a successful Settings application read from
/// `document_id` (its task row's `packageSha256`), if one did.
pub async fn applied_digest(
    tx: &Transaction<'_>,
    tenant_id: &str,
    document_id: &str,
) -> anyhow::Result<Option<String>> {
    let row = tx
        .query_opt(
            "SELECT annotations->>'packageSha256' FROM sequent_backend.tasks_execution
             WHERE tenant_id = $1 AND type = 'APPLY_CONFIGURATION_PACKAGE'
               AND execution_status = 'SUCCESS'
               AND annotations->>'documentId' = $2
               AND annotations->'application'->>'outcome' = 'applied'
             ORDER BY created_at DESC LIMIT 1",
            &[&parse_uuid_v4(tenant_id)?, &document_id],
        )
        .await?;
    Ok(row.and_then(|row| row.get::<_, Option<String>>(0)))
}

/// A document a Settings application read must still hold exactly the
/// package it applied: a plan made from it is bound to those bytes. Any other
/// document is verified as an upload.
pub fn bound_to_applied(applied: Option<&str>, bytes: &[u8]) -> Result<(), PackageScheduleError> {
    let Some(digest) = applied else {
        return Ok(());
    };
    if digest.eq_ignore_ascii_case(&sha256_hex(bytes)) {
        return Ok(());
    }
    Err(refused(
        "This document no longer holds the package applied in Settings. Apply the package again",
    ))
}

/// Verifies package `bytes` against the tenant's trust and import chain, as
/// an import would, and reads its schedule. Reads only.
pub async fn verified_schedule(
    tx: &Transaction<'_>,
    tenant_id: &str,
    bytes: &[u8],
) -> Result<PackagePlan, PackageScheduleError> {
    let unavailable = PackageScheduleError::Unavailable;
    // The policy and the last import are read under the import lock, as an
    // import reads them, so a concurrent import or policy change can't
    // interleave with this check.
    configuration_packages::lock_imports(tx, tenant_id)
        .await
        .map_err(unavailable)?;
    let policy = BrowserPolicy::load_with_db(tx, tenant_id).await;
    let setting = tenant_setting(tx, tenant_id).await.map_err(unavailable)?;
    let lists = configuration_packages::revocation_lists(tx, tenant_id)
        .await
        .map_err(unavailable)?;
    let verified = admit_signed(
        bytes,
        setting.as_ref(),
        tenant_id,
        lists,
        Utc::now(),
        &policy,
    )?;
    // The official event's chain, as imports record it.
    let last = configuration_packages::last_import(
        tx,
        tenant_id,
        &verified.manifest.configuration.external_id,
    )
    .await
    .map_err(unavailable)?;
    fresh_schedule(&verified, last.as_ref())
}

#[cfg(test)]
#[allow(dead_code)]
#[path = "../../../tests/support/browser_admission_fixture.rs"]
mod browser_admission_fixture;

#[cfg(test)]
#[path = "../../../tests/support/configuration_package_schedule_tests.rs"]
mod tests;
