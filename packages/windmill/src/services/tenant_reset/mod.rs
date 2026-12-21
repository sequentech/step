// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Returning a tenant to what it was before its first configuration package,
//! so that the package and its roster can be imported again.
//!
//! What the tenant was is its baseline (`tenant_reset_baseline`), recorded
//! when the first package is uploaded. A tenant with none (its first package
//! was imported before resets existed, or while it had an election event)
//! goes back to what a newly created tenant has instead.
//!
//! The super-admin tenant's reset may also delete other tenants, each only
//! when the admin chooses it. The others are not changed: what the reset
//! touches is the super-admin tenant's own (its rows, boards, files and
//! realm, whose service accounts and clients it keeps). A reset runs in four
//! steps:
//!
//! 1. claim: the tenant becomes RESETTING (it takes no new rows from then
//!    on), the refusals are checked again, and what the external cleanup
//!    needs (election events, boards, documents) is written in the task's
//!    annotations, since the next step deletes the rows that name it;
//! 2. purge and restore: the tenant's rows are deleted and the baseline's
//!    rows put back, in one transaction;
//! 3. external cleanup: electoral-log databases, protocol boards and their
//!    message bodies, stored files, custom URLs in Cloudflare and election
//!    event realms; then the tenant realm is put back;
//! 4. finish: the audit entry, and the tenant is ACTIVE again.
//!
//! A reset that fails leaves the tenant RESETTING. It is never rolled back:
//! running it again (every step is idempotent) finishes it.

pub mod board_bodies;
pub mod realm;

use crate::postgres::tenant_reset::{
    allow_tenant_reset, apply_runs, capture_new_tenant_rows, capture_rows, capture_tenant_row,
    claim_reset, count_tenant_rows, delete_tenant_rows, get_baseline, has_baseline, has_imported,
    lifecycle_state, lock_tenant, operator_provisioned_tables, other_tenants, purge_tenant_rows,
    reset_tenant_row, restore_rows, restore_tenant_row, save_baseline, set_lifecycle_state,
    try_application_lock, Baseline, LifecycleState, TableCounts,
};
use crate::services::audit_log::{stage, AdminAction, AuditActor, AuditObject};
use crate::services::custom_url::{delete_tenant_custom_urls, CustomUrlCleanup};
use crate::services::database::get_hasura_pool;
use crate::services::delete_election_event::{
    delete_election_event_related_documents, delete_keycloak_realm,
};
use crate::services::delete_tenant::delete_tenant_related_documents;
use crate::services::electoral_log_board::get_event_databases;
use crate::services::serialize_tasks_logs::append_general_log;
use crate::services::task_audit;
use crate::tasks::insert_tenant::{prepare_new_tenant_realm, read_default_tenant_realm};
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use realm::{
    caller_kept, caller_refusal, capture_realm, check_caller, event_realms, new_tenant_realm,
    orphan_event_realms, restore_realm, CallerKept, CallerRefusal, RealmBaseline,
    RealmRestoreSummary, RealmTarget,
};
use sequent_core::services::keycloak::{get_event_realm, get_tenant_realm, KeycloakAdminClient};
use sequent_core::services::s3;
use sequent_core::types::hasura::core::TasksExecution;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use tracing::{info, instrument, warn};
use uuid::Uuid;

/// Set to `false` to turn resets off for the whole deployment.
pub const ENABLED_ENV: &str = "TENANT_RESET_ENABLED";
/// Set to `true` to let a reset erase cast or sealed ballots, after the
/// admin types `ERASE_BALLOTS_PHRASE`.
pub const ALLOW_BALLOTS_ENV: &str = "TENANT_RESET_ALLOW_BALLOTS";
pub const ERASE_BALLOTS_PHRASE: &str = "ERASE BALLOTS";
/// What the admin types to confirm a reset.
pub const CONFIRMATION_PHRASE: &str = "RESET";
/// The task's annotation with what the external cleanup needs.
pub const MANIFEST_ANNOTATION: &str = "reset_manifest";
/// The task's annotation with the other tenants a super-admin reset deletes:
/// those the admin chose.
pub const DELETED_TENANTS_ANNOTATION: &str = "reset_deleted_tenants";
pub const TASK_TYPE: &str = "RESET_TENANT";
/// A task still IN_PROGRESS after this long is taken as dead, not running.
const STALE_TASK_HOURS: i32 = 6;
/// Where uploaded configuration packages wait to be applied.
const STAGING_PREFIX: &str = "configuration-package-staging";

pub fn enabled() -> bool {
    std::env::var(ENABLED_ENV).map_or(true, |v| v.trim() != "false")
}

pub fn ballots_override_allowed() -> bool {
    std::env::var(ALLOW_BALLOTS_ENV).is_ok_and(|v| v.trim() == "true")
}

/// Why a tenant can't be reset now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Refusal {
    /// Resets are turned off in this deployment.
    Disabled,
    /// A tenant the admin chose to delete with the super-admin tenant's
    /// reset can't be deleted now, for `refusal`.
    OtherTenant {
        tenant_id: String,
        slug: String,
        refusal: Box<Refusal>,
    },
    /// The deployment's operator provisioned rows of the tenant in `tables`,
    /// which nothing deletes.
    OperatorProvisioned { tables: Vec<String> },
    /// Nothing was imported, and the tenant has no election event to delete
    /// (nor, for the super-admin tenant, another tenant chosen to delete).
    NothingToReset,
    /// Another task of the tenant is running.
    TaskRunning { task_id: String, name: String },
    /// An election event has voting open on some channel, in the event
    /// itself or in `elections`.
    VotingOpen {
        election_event_id: String,
        #[serde(default)]
        election_event: Option<Named>,
        #[serde(default)]
        elections: Vec<Named>,
    },
    /// An election event is locked down.
    LockedDown {
        election_event_id: String,
        #[serde(default)]
        election_event: Option<Named>,
    },
    /// Ballots were cast, or ballot boxes sealed. `overridable` when the
    /// deployment lets an admin erase them by typing `ERASE_BALLOTS_PHRASE`.
    Ballots {
        cast: u64,
        sealed: u64,
        overridable: bool,
        /// The elections that hold them. The ballots of deleted events are
        /// counted in `cast` only.
        #[serde(default)]
        elections: Vec<ElectionBallots>,
    },
    /// The ballots in the tenant's event databases can't be counted now, so
    /// it isn't known whether deleting it would erase any.
    BallotsUnknown,
    /// The admin doing the reset would lose their account or access.
    CallerAccess { access: CallerRefusal },
}

/// An election event or election, with what the Admin Portal names it by:
/// its presentation (alias, else name) and its labels (display suffix).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Named {
    pub id: String,
    pub presentation: Option<Value>,
    pub labels: Option<Value>,
}

impl Named {
    /// A record no longer found, known by its ID only.
    pub fn unnamed(id: &str) -> Self {
        Named {
            id: id.to_string(),
            presentation: None,
            labels: None,
        }
    }
}

/// The ballots of one election that a reset would erase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ElectionBallots {
    pub election_event: Named,
    pub election: Named,
    pub cast: u64,
    pub sealed: u64,
}

/// Ballot counts by (election event ID, election ID).
pub type ByElection = BTreeMap<(String, String), u64>;

/// The ballots cast in a tenant's event databases.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CastBallots {
    pub total: u64,
    /// By election, for the events that still exist, when they were counted
    /// that way: the other tenants a super-admin reset may delete are
    /// counted in total only.
    pub by_election: Option<ByElection>,
}

impl From<u64> for CastBallots {
    fn from(total: u64) -> Self {
        CastBallots {
            total,
            by_election: None,
        }
    }
}

/// The elections that hold the `cast` ballots and the `seals`, named from
/// `events` and `elections` by ID. None when the ballots were counted in
/// total only: the seals alone would read as elections with no ballots.
pub fn election_ballots(
    cast: &CastBallots,
    seals: &ByElection,
    events: &BTreeMap<String, Named>,
    elections: &BTreeMap<String, Named>,
) -> Vec<ElectionBallots> {
    let Some(by_election) = &cast.by_election else {
        return vec![];
    };
    let keys: BTreeSet<&(String, String)> = by_election.keys().chain(seals.keys()).collect();
    keys.into_iter()
        .map(|key| {
            let (event, election) = key;
            ElectionBallots {
                election_event: events
                    .get(event)
                    .cloned()
                    .unwrap_or_else(|| Named::unnamed(event)),
                election: elections
                    .get(election)
                    .cloned()
                    .unwrap_or_else(|| Named::unnamed(election)),
                cast: by_election.get(key).copied().unwrap_or(0),
                sealed: seals.get(key).copied().unwrap_or(0),
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventSummary {
    pub id: String,
    pub name: Option<String>,
}

/// Another tenant, as the super-admin tenant's preview lists it. The
/// super-admin tenant is the only one that creates tenants, so its reset may
/// also delete them, with everything in them, each one only when the admin
/// chooses it. A tenant left is not changed, and keeps working.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtherTenant {
    pub id: String,
    /// What the admin types to confirm its deletion.
    pub slug: String,
    pub election_events: Vec<EventSummary>,
    /// Its stored records, all tables together.
    pub rows: u64,
    pub cast_ballots: u64,
    pub sealed_ballots: u64,
    /// Why it can't be deleted now. They stop the reset only when the admin
    /// chooses to delete it.
    #[serde(default)]
    pub refusals: Vec<Refusal>,
}

/// What a reset would delete, and whether it may run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preview {
    pub enabled: bool,
    pub has_baseline: bool,
    pub baseline_captured_at: Option<String>,
    /// A previous reset did not finish: running again finishes it.
    pub resetting: bool,
    pub election_events: Vec<EventSummary>,
    /// Rows per table now.
    pub rows: TableCounts,
    pub cast_ballots: u64,
    pub sealed_ballots: u64,
    pub refusals: Vec<Refusal>,
    pub erase_ballots_phrase: &'static str,
    /// For the super-admin tenant, the other tenants, which its reset
    /// deletes only when the admin chooses them.
    #[serde(default)]
    pub other_tenants: Vec<OtherTenant>,
    /// What an import that stopped part-way left without a package or an
    /// event row.
    #[serde(default)]
    pub leftovers: Leftovers,
}

/// What an import that stopped part-way leaves in a tenant that has no
/// configuration package row and no row for some or all of its events: the
/// Apply runs (their task rows are what the Import screen reads as an
/// unfinished run) and the event realms with no event. A reset removes
/// both, so either one is something to reset.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Leftovers {
    pub apply_runs: Vec<String>,
    pub event_realms: Vec<String>,
}

impl Leftovers {
    pub fn is_empty(&self) -> bool {
        self.apply_runs.is_empty() && self.event_realms.is_empty()
    }
}

/// `refused`, where `NothingToReset` stands only when nothing an import
/// left behind is found. With or without a baseline: a tenant without one
/// goes back to a new tenant's state.
pub fn settle_nothing_to_reset(refused: Vec<Refusal>, leftovers: &Leftovers) -> Vec<Refusal> {
    if leftovers.is_empty() {
        return refused;
    }
    refused
        .into_iter()
        .filter(|refusal| *refusal != Refusal::NothingToReset)
        .collect()
}

/// The tenant's event realms in Keycloak that have no election event in
/// `events`.
async fn orphan_realms(tenant_id: &str, events: &[EventSummary]) -> Result<Vec<String>> {
    let keycloak = KeycloakAdminClient::pub_new().await?;
    let realms = event_realms(&keycloak, tenant_id).await?;
    let events: BTreeSet<String> = events.iter().map(|event| event.id.clone()).collect();
    Ok(orphan_event_realms(&realms, tenant_id, &events))
}

/// What the external cleanup needs, read before the rows that name it are
/// deleted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub election_event_ids: BTreeSet<String>,
    pub board_names: BTreeSet<String>,
    /// Tenant-level documents the baseline doesn't have.
    pub document_ids: BTreeSet<String>,
    /// When the first configuration package was applied, in ms since the
    /// epoch: realm users created since are the import's.
    pub created_after_ms: Option<i64>,
}

impl Manifest {
    pub fn merge(&mut self, other: Manifest) {
        self.election_event_ids.extend(other.election_event_ids);
        self.board_names.extend(other.board_names);
        self.document_ids.extend(other.document_ids);
        self.created_after_ms = match (self.created_after_ms, other.created_after_ms) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }
}

/// What the admin confirmed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResetOptions {
    /// The admin typed `ERASE_BALLOTS_PHRASE`.
    #[serde(default)]
    pub erase_ballots: bool,
    /// The other tenants the admin chose to delete with the super-admin
    /// tenant's reset, by ID. Every other tenant is kept as it is.
    #[serde(default)]
    pub delete_tenants: BTreeSet<String>,
}

/// A tenant the admin chose to delete with the super-admin tenant's reset, as
/// its claim found it:
/// what its external cleanup needs once its rows are gone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeletedTenant {
    pub tenant_id: String,
    pub slug: String,
    pub manifest: Manifest,
    /// The reset moved it from ACTIVE to RESETTING: if the admin no longer
    /// chooses it when an attempt is run again, it goes back to ACTIVE.
    #[serde(default)]
    pub claimed: bool,
}

/// What a reset did, kept in its task's annotations.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ResetSummary {
    pub rows_deleted: TableCounts,
    pub rows_restored: TableCounts,
    pub election_events: usize,
    pub electoral_log_databases_dropped: usize,
    pub boards_deleted: usize,
    /// Message bodies deleted from b4's bucket.
    #[serde(default)]
    pub board_bodies_deleted: usize,
    /// The election events' custom URLs removed from Cloudflare.
    #[serde(default)]
    pub custom_urls: CustomUrlCleanup,
    pub realms_deleted: Vec<String>,
    pub realm: RealmRestoreSummary,
    /// What the reset could not clean, for the admin to know.
    pub not_cleaned: Vec<String>,
    /// The other tenants deleted with the super-admin tenant's reset, by slug.
    #[serde(default)]
    pub tenants_deleted: Vec<String>,
}

async fn hasura_client() -> Result<deadpool_postgres::Object> {
    get_hasura_pool()
        .await
        .get()
        .await
        .map_err(|e| anyhow!("Error getting a Hasura database client: {e}"))
}

async fn tenant_events(tx: &Transaction<'_>, tenant: &Uuid) -> Result<Vec<EventSummary>> {
    Ok(tx
        .query(
            "SELECT id::text, presentation FROM sequent_backend.election_event \
             WHERE tenant_id = $1 ORDER BY created_at, id",
            &[tenant],
        )
        .await?
        .iter()
        .map(|row| EventSummary {
            id: row.get(0),
            name: crate::services::delete_election_event::event_display_name(
                row.get::<_, Option<Value>>(1).as_ref(),
            ),
        })
        .collect())
}

/// Ballots cast in the tenant's election events, from their electoral-log
/// databases. As the application role: windmill, which runs the reset, has
/// no reader-role credentials (only harvest does).
async fn count_cast(tenant_id: &str) -> Result<CastBallots> {
    let databases = get_event_databases().await?;
    let tenant = Uuid::parse_str(tenant_id)?;
    let mut cast = CastBallots::default();
    let mut by_election = ByElection::new();
    for event in databases.events().await? {
        if Uuid::parse_str(&event.tenant_id)? != tenant {
            continue;
        }
        let store = databases.store(&event.election_event_id).await?;
        let client = store.client().await?;
        let rows = client
            .query(
                "SELECT election_id::text, count(*) FROM ballot_box_ballot GROUP BY election_id",
                &[],
            )
            .await
            .with_context(|| {
                format!("Error counting the ballots of {}", event.election_event_id)
            })?;
        for row in rows {
            let count = row.get::<_, i64>(1) as u64;
            cast.total += count;
            *by_election
                .entry((event.election_event_id.to_string(), row.get(0)))
                .or_default() += count;
        }
    }
    // Deleted events' retired copies keep their ballots until erased, and a
    // reset drops them: they count, so erasing them needs ERASE_BALLOTS too.
    cast.total += databases.retired_ballots(tenant_id).await?;
    cast.by_election = Some(by_election);
    Ok(cast)
}

async fn cast_ballots(tenant_id: &str) -> Result<u64> {
    Ok(count_cast(tenant_id).await?.total)
}

/// The tenant's election events, with what the Admin Portal names them by.
async fn named_events(tx: &Transaction<'_>, tenant: &Uuid) -> Result<Vec<Named>> {
    Ok(tx
        .query(
            "SELECT id::text, presentation, labels FROM sequent_backend.election_event \
             WHERE tenant_id = $1 ORDER BY created_at, id",
            &[tenant],
        )
        .await?
        .iter()
        .map(|row| Named {
            id: row.get(0),
            presentation: row.get(1),
            labels: row.get(2),
        })
        .collect())
}

/// Whether the tenant is the deployment's super-admin tenant, whose realm
/// holds the admins of every other tenant.
pub fn is_super_admin_tenant(tenant_id: &str) -> bool {
    let tenant = Uuid::parse_str(tenant_id).ok();
    super_admin_tenant().is_some_and(|id| Some(id) == tenant)
}

/// The deployment's super-admin tenant (`SUPER_ADMIN_TENANT_ID`).
fn super_admin_tenant() -> Option<Uuid> {
    std::env::var("SUPER_ADMIN_TENANT_ID")
        .ok()
        .and_then(|id| Uuid::parse_str(&id).ok())
}

/// The logs a reset of `tenant_id` is recorded in: the tenant's own, and the
/// super-admin tenant's, where the deployment's operators see every reset.
pub fn reset_log_tenants(tenant_id: &str, super_admin: Option<Uuid>) -> Result<Vec<Uuid>> {
    let tenant = Uuid::parse_str(tenant_id).context("Invalid tenant id")?;
    let mut tenants = vec![tenant];
    tenants.extend(super_admin.filter(|id| *id != tenant));
    Ok(tenants)
}

/// Waits until no vote of the tenant can still be on its way into a
/// ballot box. A vote is accepted under its event's activity mark, written
/// at most `ACTIVITY_MARK_INTERVAL` before it, and the sequencer trusts a
/// mark older than `ACTIVITY_CLEAR_MARGIN` to cover no vote in flight.
async fn settle_ballot_activity(tenant_id: &str) -> Result<()> {
    use electoral_log::adapters::events::{ACTIVITY_CLEAR_MARGIN, ACTIVITY_MARK_INTERVAL};
    let tenant = Uuid::parse_str(tenant_id)?;
    let settle = ACTIVITY_MARK_INTERVAL + ACTIVITY_CLEAR_MARGIN;
    let wait = crate::services::ballot_box::events_with_ballot_activity()
        .await?
        .into_iter()
        .filter(|a| Uuid::parse_str(&a.tenant_id).is_ok_and(|t| t == tenant))
        .filter_map(|a| {
            let age = a.listed_at.duration_since(a.marked_at).unwrap_or_default();
            settle.checked_sub(age)
        })
        .max();
    if let Some(wait) = wait {
        info!("Waiting {wait:?} for votes on their way into a ballot box");
        tokio::time::sleep(wait).await;
    }
    Ok(())
}

/// The other tenants of a super-admin tenant's reset as `refusals` read
/// them: ID, slug, and why each can't be deleted now.
type OthersRead = Vec<(Uuid, String, Vec<Refusal>)>;

/// Whether the admin chose to delete `tenant` with the reset (`chosen` holds
/// tenant IDs, in any case).
pub fn is_chosen(tenant: &Uuid, chosen: &BTreeSet<String>) -> bool {
    chosen
        .iter()
        .any(|id| Uuid::parse_str(id).is_ok_and(|id| id == *tenant))
}

/// Why the tenant can't be reset, with `cast` ballots counted elsewhere.
/// `super_admin` when it is the deployment's super-admin tenant, whose
/// reset may delete other tenants.
/// `retry` is a reset finishing an earlier one, which finds nothing
/// imported: the earlier one deleted it. `keep_task` is the reset's own
/// task, set only when claiming: then the checks also take the locks that
/// keep a new tenant and an Apply out until the claim commits.
/// Also returns the tenant's sealed ballots, and, for a super-admin tenant,
/// the other tenants as it read them. Only those in
/// `options.delete_tenants` are deleted, so only their refusals stop the
/// reset; a claim reads no others'.
#[allow(clippy::too_many_arguments)]
async fn refusals(
    tx: &Transaction<'_>,
    tenant_id: &str,
    super_admin: bool,
    cast: &CastBallots,
    options: &ResetOptions,
    keep_task: Option<&Uuid>,
    retry: bool,
    other_casts: &OtherCasts,
) -> Result<(Vec<Refusal>, u64, OthersRead)> {
    let tenant = Uuid::parse_str(tenant_id)?;
    let claiming = keep_task.is_some();
    let mut refused = vec![];
    if !enabled() {
        refused.push(Refusal::Disabled);
    }
    // When claiming, the lock is held until the claim commits; the reset
    // state row then refuses new tenants until the reset finishes.
    let others = if super_admin {
        other_tenants(tx, tenant_id, claiming).await?
    } else {
        vec![]
    };
    let chosen = |other: &Uuid| is_chosen(other, &options.delete_tenants);
    // A tenant with no baseline goes back to a new tenant's state.
    if !retry
        && !others.iter().any(|(other, _)| chosen(other))
        && !has_imported(tx, tenant_id).await?
        && tenant_events(tx, &tenant).await?.is_empty()
    {
        refused.push(Refusal::NothingToReset);
    }

    let take_lock = claiming && refused.is_empty();
    let (activity, sealed) =
        activity_refusals(tx, tenant_id, cast, options, keep_task, take_lock).await?;
    refused.extend(activity);

    let mut read = Vec::with_capacity(others.len());
    for (other, slug) in others {
        let other_id = other.to_string();
        let mut why = vec![];
        if claiming && !chosen(&other) {
            read.push((other, slug, why));
            continue;
        }
        let provisioned = operator_provisioned_tables(tx, &other_id).await?;
        if !provisioned.is_empty() {
            why.push(Refusal::OperatorProvisioned {
                tables: provisioned,
            });
        }
        let other_cast = match other_casts.get(&other_id) {
            Some(Some(cast)) => *cast,
            Some(None) => {
                why.push(Refusal::BallotsUnknown);
                0
            }
            None => 0,
        };
        let take_lock = claiming && refused.is_empty() && why.is_empty();
        let (activity, _) =
            activity_refusals(tx, &other_id, &other_cast.into(), options, None, take_lock).await?;
        why.extend(activity);
        if chosen(&other) {
            refused.extend(why.iter().cloned().map(|refusal| Refusal::OtherTenant {
                tenant_id: other_id.clone(),
                slug: slug.clone(),
                refusal: Box::new(refusal),
            }));
        }
        read.push((other, slug, why));
    }
    Ok((refused, sealed, read))
}

/// The tenant's sealed ballot boxes, by election.
async fn seals_by_election(tx: &Transaction<'_>, tenant: &Uuid) -> Result<ByElection> {
    Ok(tx
        .query(
            "SELECT election_event_id::text, election_id::text, count(*) \
             FROM sequent_backend.ballot_box_seal WHERE tenant_id = $1 \
             GROUP BY election_event_id, election_id",
            &[tenant],
        )
        .await?
        .iter()
        .map(|row| ((row.get(0), row.get(1)), row.get::<_, i64>(2) as u64))
        .collect())
}

/// The tenant's sealed ballot boxes.
async fn sealed_ballots(tx: &Transaction<'_>, tenant: &Uuid) -> Result<u64> {
    let sealed: i64 = tx
        .query_one(
            "SELECT count(*) FROM sequent_backend.ballot_box_seal WHERE tenant_id = $1",
            &[tenant],
        )
        .await?
        .get(0);
    Ok(sealed as u64)
}

/// What the tenant is doing that stops its rows going: a task running (other
/// than `keep_task`), an Apply holding its lock (taken until the
/// transaction ends when `take_application_lock`), voting open, an event
/// locked down, and ballots, `cast` in its event databases or sealed.
/// Returns them with the sealed ballots.
async fn activity_refusals(
    tx: &Transaction<'_>,
    tenant_id: &str,
    cast: &CastBallots,
    options: &ResetOptions,
    keep_task: Option<&Uuid>,
    take_application_lock: bool,
) -> Result<(Vec<Refusal>, u64)> {
    let tenant = Uuid::parse_str(tenant_id)?;
    let mut refused = vec![];
    for row in tx
        .query(
            "SELECT id::text, name FROM sequent_backend.tasks_execution \
             WHERE tenant_id = $1 AND execution_status = 'IN_PROGRESS' \
               AND created_at > now() - make_interval(hours => $2) \
               AND ($3::uuid IS NULL OR id <> $3) \
             ORDER BY created_at LIMIT 1",
            &[&tenant, &STALE_TASK_HOURS, &keep_task],
        )
        .await?
    {
        refused.push(Refusal::TaskRunning {
            task_id: row.get(0),
            name: row.get(1),
        });
    }
    // An Apply holds its lock for its whole run, however old its task is.
    if take_application_lock && refused.is_empty() && !try_application_lock(tx, tenant_id).await? {
        let running = tx
            .query_opt(
                "SELECT id::text, name FROM sequent_backend.tasks_execution \
                 WHERE tenant_id = $1 AND execution_status = 'IN_PROGRESS' \
                   AND type = 'APPLY_CONFIGURATION_PACKAGE' \
                 ORDER BY created_at DESC LIMIT 1",
                &[&tenant],
            )
            .await?;
        refused.push(Refusal::TaskRunning {
            task_id: running.as_ref().map(|r| r.get(0)).unwrap_or_default(),
            name: running
                .as_ref()
                .map(|r| r.get(1))
                .unwrap_or_else(|| "Apply configuration package".to_string()),
        });
    }

    use crate::services::delete_election_event::{
        elections_with_voting_open, find_election_event_deletion_refusal,
        ElectionEventDeletionRefusal,
    };
    let mut events = BTreeMap::new();
    let mut named_elections = BTreeMap::new();
    for event in named_events(tx, &tenant).await? {
        let elections = crate::postgres::election::get_elections(tx, tenant_id, &event.id).await?;
        // Permission labels don't limit a reset, which is the whole
        // tenant's: every election's label is passed.
        let labels: Vec<String> = elections
            .iter()
            .filter_map(|e| e.permission_label.clone())
            .collect();
        let named = |election: &sequent_core::types::hasura::core::Election| Named {
            id: election.id.clone(),
            presentation: election.presentation.clone(),
            labels: election.labels.clone(),
        };
        match find_election_event_deletion_refusal(tx, tenant_id, &event.id, &labels).await? {
            Some(ElectionEventDeletionRefusal::VotingInProgress) => {
                refused.push(Refusal::VotingOpen {
                    election_event_id: event.id.clone(),
                    election_event: Some(event.clone()),
                    elections: elections_with_voting_open(&elections)?
                        .into_iter()
                        .map(named)
                        .collect(),
                })
            }
            Some(ElectionEventDeletionRefusal::LockedDown) => refused.push(Refusal::LockedDown {
                election_event_id: event.id.clone(),
                election_event: Some(event.clone()),
            }),
            _ => {}
        }
        named_elections.extend(elections.iter().map(|e| (e.id.clone(), named(e))));
        events.insert(event.id.clone(), event);
    }

    let seals = seals_by_election(tx, &tenant).await?;
    let sealed: u64 = seals.values().sum();
    if cast.total > 0 || sealed > 0 {
        let overridable = ballots_override_allowed();
        if !(overridable && options.erase_ballots) {
            refused.push(Refusal::Ballots {
                cast: cast.total,
                sealed,
                overridable,
                elections: election_ballots(cast, &seals, &events, &named_elections),
            });
        }
    }
    Ok((refused, sealed))
}

/// The ballots cast in each other tenant's event databases, by tenant ID,
/// when `tenant_id` is the super-admin tenant (its reset may delete them).
/// For a reset, only those in `only`, and a count that can't be read stops
/// it. For the preview (`only` is None), a count that can't be read is
/// None: that tenant can't be deleted now, and the others are still listed.
async fn other_tenant_casts(
    tenant_id: &str,
    only: Option<&BTreeSet<String>>,
) -> Result<OtherCasts> {
    if !is_super_admin_tenant(tenant_id) {
        return Ok(BTreeMap::new());
    }
    let others = {
        let mut client = hasura_client().await?;
        let tx = client.build_transaction().read_only(true).start().await?;
        let others = other_tenants(&tx, tenant_id, false).await?;
        tx.commit().await?;
        others
    };
    let mut casts = BTreeMap::new();
    for (other, _) in others {
        if only.is_some_and(|only| !is_chosen(&other, only)) {
            continue;
        }
        let other = other.to_string();
        let cast = match (cast_ballots(&other).await, only) {
            (Ok(cast), _) => Some(cast),
            (Err(error), Some(_)) => return Err(error),
            (Err(error), None) => {
                warn!("Can't count the ballots of tenant {other}: {error:#}");
                None
            }
        };
        casts.insert(other, cast);
    }
    Ok(casts)
}

/// The ballots in other tenants' event databases, by tenant ID: None when
/// they can't be counted now.
pub type OtherCasts = BTreeMap<String, Option<u64>>;

/// What a reset of the tenant would do, and why it would be refused, also
/// to `caller`, the admin who would do it, when given.
#[instrument(err)]
pub async fn preview(tenant_id: &str, caller: Option<&str>) -> Result<Preview> {
    let cast = count_cast(tenant_id).await?;
    let other_casts = other_tenant_casts(tenant_id, None).await?;
    let mut client = hasura_client().await?;
    let tx = client.build_transaction().read_only(true).start().await?;
    let super_admin = is_super_admin_tenant(tenant_id);
    let mut preview = preview_in(&tx, tenant_id, super_admin, cast, &other_casts).await?;
    let tenant = Uuid::parse_str(tenant_id)?;
    let pending = pending_deleted_tenants(&tx, &tenant).await?;
    tx.commit().await?;
    // A tenant an unfinished reset deleted the rows of is no longer listed,
    // but its event databases may still hold ballots: running the reset
    // again drops them, so they need the erase phrase too.
    let mut pending_casts = OtherCasts::new();
    for deleted in &pending {
        let cast = match cast_ballots(&deleted.tenant_id).await {
            Ok(cast) => Some(cast),
            Err(error) => {
                warn!(
                    "Can't count the ballots of deleted tenant {}: {error:#}",
                    deleted.slug
                );
                None
            }
        };
        pending_casts.insert(deleted.tenant_id.clone(), cast);
    }
    preview.refusals.extend(pending_cleanup_refusals(
        &pending,
        &pending_casts,
        ballots_override_allowed(),
    ));
    // Event realms are in Keycloak, not in the transaction: an import that
    // stopped part-way can leave them with no row at all.
    preview.leftovers.event_realms = orphan_realms(tenant_id, &preview.election_events).await?;
    preview.refusals =
        settle_nothing_to_reset(std::mem::take(&mut preview.refusals), &preview.leftovers);
    if let Some(caller) = caller {
        let check = caller_check(tenant_id, caller).await;
        preview
            .refusals
            .extend(caller_access_refusal(tenant_id, check));
    }
    Ok(preview)
}

/// The preview's refusal from the caller check. A check that can't be made,
/// say with Keycloak unreachable, refuses nothing here: the reset makes it
/// again before it claims the tenant.
fn caller_access_refusal(tenant_id: &str, check: Result<Option<CallerRefusal>>) -> Option<Refusal> {
    match check {
        Ok(access) => access.map(|access| Refusal::CallerAccess { access }),
        Err(error) => {
            warn!("Can't check the admin's access for a reset of {tenant_id}: {error:#}");
            None
        }
    }
}

/// Why restoring the tenant's realm would cost `caller` their account or
/// access, if it would: the check a reset makes before it claims the tenant.
async fn caller_check(tenant_id: &str, caller: &str) -> Result<Option<CallerRefusal>> {
    let (_, realm) = realm_to_restore(tenant_id).await?;
    let Some(realm) = realm else {
        return Ok(None);
    };
    let keycloak = KeycloakAdminClient::pub_new().await?;
    caller_refusal(&keycloak, &get_tenant_realm(tenant_id), &realm, caller).await
}

/// `preview` inside `tx`, with `cast` ballots counted in the tenant's event
/// databases and `other_casts` in those of the other tenants, which a
/// `super_admin` tenant's reset may delete.
pub async fn preview_in(
    tx: &Transaction<'_>,
    tenant_id: &str,
    super_admin: bool,
    cast: impl Into<CastBallots>,
    other_casts: &OtherCasts,
) -> Result<Preview> {
    let cast = cast.into();
    let tenant = Uuid::parse_str(tenant_id)?;
    let resetting = lifecycle_state(tx, tenant_id).await? == LifecycleState::Resetting;
    // One read of the other tenants for the refusals and the list.
    let (refused, sealed, others) = refusals(
        tx,
        tenant_id,
        super_admin,
        &cast,
        &ResetOptions::default(),
        None,
        resetting,
        other_casts,
    )
    .await?;
    let mut other_tenants = vec![];
    for (other, slug, refusals) in others {
        let other_id = other.to_string();
        other_tenants.push(OtherTenant {
            election_events: tenant_events(tx, &other).await?,
            rows: count_tenant_rows(tx, &other_id).await?.values().sum(),
            cast_ballots: other_casts.get(&other_id).copied().flatten().unwrap_or(0),
            sealed_ballots: sealed_ballots(tx, &other).await?,
            id: other_id,
            slug,
            refusals,
        });
    }
    let captured_at: Option<String> = tx
        .query_opt(
            "SELECT captured_at::text FROM sequent_backend.tenant_reset_baseline WHERE tenant_id = $1",
            &[&tenant],
        )
        .await?
        .map(|row| row.get(0));
    let leftovers = Leftovers {
        apply_runs: apply_runs(tx, tenant_id).await?,
        event_realms: vec![],
    };
    let refused = settle_nothing_to_reset(refused, &leftovers);
    let preview = Preview {
        enabled: enabled(),
        has_baseline: captured_at.is_some(),
        baseline_captured_at: captured_at,
        resetting,
        election_events: tenant_events(tx, &tenant).await?,
        rows: count_tenant_rows(tx, tenant_id).await?,
        cast_ballots: cast.total,
        sealed_ballots: sealed,
        // The ballot refusal is shown, but an admin can still confirm past
        // it when the deployment allows.
        refusals: refused,
        erase_ballots_phrase: ERASE_BALLOTS_PHRASE,
        other_tenants,
        leftovers,
    };
    Ok(preview)
}

/// Whether a baseline can be recorded now: none is, nothing was imported,
/// and the tenant has no election event. The baseline holds no event data,
/// so a reset would delete an event made before it without restoring it;
/// such a tenant has no baseline, and a reset returns it to a new tenant's
/// state instead.
async fn baseline_possible(tx: &Transaction<'_>, tenant_id: &str) -> Result<bool> {
    let tenant = Uuid::parse_str(tenant_id)?;
    Ok(!has_baseline(tx, tenant_id).await?
        && !has_imported(tx, tenant_id).await?
        && tenant_events(tx, &tenant).await?.is_empty())
}

/// Records the baseline if the tenant has none and has imported nothing:
/// called when a configuration package is uploaded and when one is applied.
/// Returns whether it recorded one.
#[instrument(err)]
pub async fn ensure_baseline(tenant_id: &str, task_id: Option<&str>) -> Result<bool> {
    {
        let mut client = hasura_client().await?;
        let tx = client.build_transaction().read_only(true).start().await?;
        let needed = baseline_possible(&tx, tenant_id).await?;
        tx.commit().await?;
        if !needed {
            return Ok(false);
        }
    }
    // Keycloak first, outside the transaction.
    let keycloak = KeycloakAdminClient::pub_new().await?;
    let realm = capture_realm(&keycloak, &get_tenant_realm(tenant_id)).await?;

    let mut client = hasura_client().await?;
    let tx = client.transaction().await?;
    let saved = record_baseline(&tx, tenant_id, serde_json::to_value(&realm)?, task_id).await?;
    tx.commit().await?;
    if saved {
        info!("Recorded the reset baseline of tenant {tenant_id}");
    }
    Ok(saved)
}

/// The final step of `ensure_baseline`, with the realm already captured: the
/// caller commits. Checked again: another upload may have recorded one, or
/// applied. The tenant row lock, held until the baseline commits, waits for
/// writers already in (they hold a key-share lock on it) and keeps new ones
/// out, so an event can't commit between the check and the baseline.
pub async fn record_baseline(
    tx: &Transaction<'_>,
    tenant_id: &str,
    realm: Value,
    task_id: Option<&str>,
) -> Result<bool> {
    lock_tenant(tx, tenant_id).await?;
    if !baseline_possible(tx, tenant_id).await? {
        return Ok(false);
    }
    let baseline = Baseline {
        tenant_row: capture_tenant_row(tx, tenant_id).await?,
        rows: capture_rows(tx, tenant_id).await?,
        realm,
    };
    save_baseline(tx, tenant_id, &baseline, task_id).await
}

async fn compute_manifest(
    tx: &Transaction<'_>,
    tenant_id: &str,
    baseline: Option<&Baseline>,
) -> Result<Manifest> {
    let tenant = Uuid::parse_str(tenant_id)?;
    let strings = |rows: Vec<tokio_postgres::Row>| -> BTreeSet<String> {
        rows.iter().map(|row| row.get::<_, String>(0)).collect()
    };
    let election_event_ids = strings(
        tx.query(
            "SELECT id::text FROM sequent_backend.election_event WHERE tenant_id = $1",
            &[&tenant],
        )
        .await?,
    );
    let board_names = strings(
        tx.query(
            "SELECT name FROM sequent_backend.protocol_board WHERE tenant_id = $1",
            &[&tenant],
        )
        .await?,
    );
    let kept_documents: BTreeSet<String> = baseline
        .and_then(|b| b.rows.get("document"))
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|r| r.get("id").and_then(Value::as_str).map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let document_ids = strings(
        tx.query(
            "SELECT id::text FROM sequent_backend.document \
             WHERE tenant_id = $1 AND election_event_id IS NULL",
            &[&tenant],
        )
        .await?,
    )
    .into_iter()
    .filter(|id| !kept_documents.contains(id))
    .collect();
    let created_after_ms: Option<i64> = tx
        .query_one(
            "SELECT (extract(epoch FROM least( \
                 (SELECT min(created_at) FROM sequent_backend.tasks_execution \
                   WHERE tenant_id = $1 AND type = 'APPLY_CONFIGURATION_PACKAGE'), \
                 (SELECT min(imported_at) FROM sequent_backend.configuration_package \
                   WHERE tenant_id = $1))) * 1000)::bigint",
            &[&tenant],
        )
        .await?
        .get(0);
    Ok(Manifest {
        election_event_ids,
        board_names,
        document_ids,
        created_after_ms,
    })
}

/// The manifests of earlier resets of the tenant that did not finish: their
/// rows are gone, so what they named is only there.
async fn unfinished_manifests(tx: &Transaction<'_>, tenant: &Uuid) -> Result<Manifest> {
    let mut merged = Manifest::default();
    // The reset's own task too: a redelivery runs after the purge, so what
    // its first run recorded is no longer in the tables.
    for row in tx
        .query(
            "SELECT annotations -> $2 FROM sequent_backend.tasks_execution \
             WHERE tenant_id = $1 AND type = $3 \
               AND execution_status <> 'SUCCESS' AND annotations ? $2",
            &[tenant, &MANIFEST_ANNOTATION, &TASK_TYPE],
        )
        .await?
    {
        if let Some(value) = row.get::<_, Option<Value>>(0) {
            match serde_json::from_value::<Manifest>(value) {
                Ok(manifest) => merged.merge(manifest),
                Err(error) => warn!("Ignoring an unreadable reset manifest: {error}"),
            }
        }
    }
    Ok(merged)
}

/// Adds `found` to `deleted`, merging its manifest into the entry of the same
/// tenant from an earlier attempt.
pub fn merge_deleted_tenant(deleted: &mut Vec<DeletedTenant>, found: DeletedTenant) {
    match deleted.iter_mut().find(|d| d.tenant_id == found.tenant_id) {
        Some(earlier) => {
            earlier.manifest.merge(found.manifest);
            earlier.claimed |= found.claimed;
        }
        None => deleted.push(found),
    }
}

/// The tenants that earlier, unfinished resets of the tenant (its own task
/// included) were deleting: their rows may be gone, so they are only there.
async fn unfinished_deleted_tenants(
    tx: &Transaction<'_>,
    tenant: &Uuid,
) -> Result<Vec<DeletedTenant>> {
    let mut deleted = vec![];
    for row in tx
        .query(
            "SELECT annotations -> $2 FROM sequent_backend.tasks_execution \
             WHERE tenant_id = $1 AND type = $3 \
               AND execution_status <> 'SUCCESS' AND annotations ? $2",
            &[tenant, &DELETED_TENANTS_ANNOTATION, &TASK_TYPE],
        )
        .await?
    {
        if let Some(value) = row.get::<_, Option<Value>>(0) {
            match serde_json::from_value::<Vec<DeletedTenant>>(value) {
                Ok(found) => found
                    .into_iter()
                    .for_each(|f| merge_deleted_tenant(&mut deleted, f)),
                Err(error) => warn!("Ignoring unreadable deleted tenants: {error}"),
            }
        }
    }
    Ok(deleted)
}

/// Of the tenants unfinished resets of the tenant were deleting, those whose
/// rows are already gone: running the reset again finishes their cleanup.
pub async fn pending_deleted_tenants(
    tx: &Transaction<'_>,
    tenant: &Uuid,
) -> Result<Vec<DeletedTenant>> {
    let mut pending = vec![];
    for found in unfinished_deleted_tenants(tx, tenant).await? {
        let other = Uuid::parse_str(&found.tenant_id)?;
        let exists: bool = tx
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM sequent_backend.tenant WHERE id = $1)",
                &[&other],
            )
            .await?
            .get(0);
        if !exists {
            pending.push(found);
        }
    }
    Ok(pending)
}

/// The refusals for the ballots still in the event databases of `pending`
/// tenants, whose rows an unfinished reset deleted, by `casts` (None: they
/// can't be counted now). They are the reset's own: those tenants can't be
/// chosen or left any more.
pub fn pending_cleanup_refusals(
    pending: &[DeletedTenant],
    casts: &OtherCasts,
    overridable: bool,
) -> Vec<Refusal> {
    pending
        .iter()
        .filter_map(|deleted| {
            let refusal = match casts.get(&deleted.tenant_id).copied().flatten() {
                None => Refusal::BallotsUnknown,
                Some(0) => return None,
                Some(cast) => Refusal::Ballots {
                    cast,
                    sealed: 0,
                    overridable,
                    elections: vec![],
                },
            };
            Some(Refusal::OtherTenant {
                tenant_id: deleted.tenant_id.clone(),
                slug: deleted.slug.clone(),
                refusal: Box::new(refusal),
            })
        })
        .collect()
}

/// Of the tenants earlier, unfinished attempts of the reset were deleting,
/// those it still deletes: the ones whose rows are already gone, so that
/// their cleanup finishes, and the ones the admin chose again (`chosen`).
/// Any other is not deleted: its rows were never reached, and one an earlier
/// attempt moved to RESETTING goes back to ACTIVE.
pub async fn settle_unfinished_tenants(
    tx: &Transaction<'_>,
    tenant: &Uuid,
    chosen: &BTreeSet<String>,
) -> Result<Vec<DeletedTenant>> {
    let mut kept = vec![];
    for found in unfinished_deleted_tenants(tx, tenant).await? {
        let other = Uuid::parse_str(&found.tenant_id)?;
        let exists: bool = tx
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM sequent_backend.tenant WHERE id = $1)",
                &[&other],
            )
            .await?
            .get(0);
        if !exists || is_chosen(&other, chosen) {
            kept.push(found);
        } else if found.claimed {
            info!(
                "Tenant {} is no longer chosen for deletion: it goes back to ACTIVE",
                found.slug
            );
            set_lifecycle_state(tx, &found.tenant_id, LifecycleState::Active).await?;
        }
    }
    Ok(kept)
}

/// Records in the reset's task the tenants it deletes (`deleted`, which
/// holds what earlier attempts still had to delete), and clears what those
/// attempts recorded, in the claim's transaction. A tenant an earlier
/// attempt claimed and this one released is then recorded nowhere: a later
/// attempt can't take it for one it claimed, and change it back to ACTIVE
/// while the tenant's own reset runs.
pub async fn record_deleted_tenants(
    tx: &Transaction<'_>,
    tenant: &Uuid,
    task_id: &Uuid,
    deleted: &[DeletedTenant],
) -> Result<()> {
    annotate_task(
        tx,
        task_id,
        DELETED_TENANTS_ANNOTATION,
        serde_json::to_value(deleted)?,
    )
    .await?;
    forget_deleted_tenants(tx, tenant, Some(task_id)).await
}

/// Clears what the tenant's unfinished resets, other than `except`, recorded
/// as the tenants they delete. Once a reset finished or was backed out, none
/// of them is being deleted any more, and a later reset deletes only those
/// its admin chooses.
pub async fn forget_deleted_tenants(
    tx: &Transaction<'_>,
    tenant: &Uuid,
    except: Option<&Uuid>,
) -> Result<()> {
    tx.execute(
        "UPDATE sequent_backend.tasks_execution SET annotations = annotations - $2 \
         WHERE tenant_id = $1 AND type = $3 AND execution_status <> 'SUCCESS' \
           AND annotations ? $2 AND ($4::uuid IS NULL OR id <> $4)",
        &[tenant, &DELETED_TENANTS_ANNOTATION, &TASK_TYPE, &except],
    )
    .await
    .context("Error clearing the tenants an unfinished reset deleted")?;
    Ok(())
}

/// What a deleted tenant has outside the database: its electoral-log
/// databases (events, retired events and its own log), boards, files, event
/// realms and tenant realm. Idempotent.
async fn delete_tenant_external_data(tenant_id: &str, manifest: &Manifest) -> Result<()> {
    drop_electoral_logs(tenant_id, manifest).await?;
    get_event_databases().await?.drop_tenant(tenant_id).await?;
    delete_boards(&manifest.board_names).await?;
    for event in &manifest.election_event_ids {
        delete_election_event_related_documents(tenant_id, event).await?;
    }
    delete_tenant_related_documents(tenant_id).await?;
    s3::delete_files_from_s3(
        s3::get_private_bucket()?,
        format!("{STAGING_PREFIX}/tenant-{tenant_id}/"),
        s3::S3Endpoint::Server,
    )
    .await
    .map_err(|e| anyhow!("Error deleting staged packages: {e:?}"))?;
    let keycloak = KeycloakAdminClient::pub_new().await?;
    let mut realms: BTreeSet<String> = event_realms(&keycloak, tenant_id)
        .await?
        .into_iter()
        .collect();
    realms.extend(
        manifest
            .election_event_ids
            .iter()
            .map(|event| get_event_realm(tenant_id, event)),
    );
    realms.insert(get_tenant_realm(tenant_id));
    for name in &realms {
        delete_keycloak_realm(name).await?;
    }
    Ok(())
}

async fn annotate_task(tx: &Transaction<'_>, task: &Uuid, key: &str, value: Value) -> Result<()> {
    tx.execute(
        "UPDATE sequent_backend.tasks_execution \
         SET annotations = coalesce(annotations, '{}'::jsonb) || jsonb_build_object($2::text, $3::jsonb) \
         WHERE id = $1",
        &[task, &key, &value],
    )
    .await
    .context("Error annotating the reset task")?;
    Ok(())
}

/// Deletes protocol boards and their messages from the board database. The
/// bodies of large messages, in b4's bucket, go next (`board_bodies`).
async fn delete_boards(names: &BTreeSet<String>) -> Result<usize> {
    if names.is_empty() {
        return Ok(0);
    }
    let url = std::env::var("WBRAID_BOARD_DATABASE_URL")
        .context("WBRAID_BOARD_DATABASE_URL must be set")?;
    let mut options: sqlx::postgres::PgConnectOptions = url.parse()?;
    if let Ok(password) = std::env::var("WBRAID_B4_PG_PASSWORD") {
        options = options.password(&password);
    }
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await?;
    let names: Vec<String> = names.iter().cloned().collect();
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM messages WHERE board_name = ANY($1)")
        .bind(&names)
        .execute(&mut *tx)
        .await?;
    let deleted = sqlx::query("DELETE FROM boards WHERE name = ANY($1)")
        .bind(&names)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    tx.commit().await?;
    Ok(deleted as usize)
}

/// Deletes the message bodies of `boards` from b4's bucket: after the boards'
/// rows, so b4 never serves a message without its body (the manifest keeps
/// the names for a retry). Without b4's bucket settings they stay, and
/// `not_cleaned` says so, naming `deleted_tenant` for another tenant's
/// boards. Read only when there are boards: a tenant without any never
/// needs b4's bucket, however its settings are.
async fn delete_bodies(
    boards: &BTreeSet<String>,
    deleted_tenant: Option<&str>,
    not_cleaned: &mut Vec<String>,
) -> Result<usize> {
    if boards.is_empty() {
        return Ok(0);
    }
    match board_bodies::BodyStoreSettings::from_env()? {
        Some(store) => board_bodies::delete_board_bodies(&store, boards).await,
        None => {
            let whose = deleted_tenant
                .map(|slug| format!(" of the deleted tenant {slug}"))
                .unwrap_or_default();
            not_cleaned.push(format!(
                "protocol board message bodies{whose} in the board service's bucket ({} is not set)",
                board_bodies::BUCKET_ENV
            ));
            Ok(0)
        }
    }
}

/// Drops the tenant's electoral-log event databases, live and retired. The
/// tenant's own log database is kept: it holds the record of the reset.
async fn drop_electoral_logs(tenant_id: &str, manifest: &Manifest) -> Result<usize> {
    let databases = get_event_databases().await?;
    let tenant = Uuid::parse_str(tenant_id)?;
    let mut events: BTreeSet<String> = manifest.election_event_ids.clone();
    for event in databases.events().await? {
        if Uuid::parse_str(&event.tenant_id)? == tenant {
            events.insert(event.election_event_id);
        }
    }
    let mut dropped = 0;
    for event in &events {
        databases.drop_event(tenant_id, event).await?;
        dropped += 1;
    }
    for retired in databases.retired_events(tenant_id).await? {
        databases.drop_retired(&retired).await?;
        dropped += 1;
    }
    Ok(dropped)
}

async fn delete_files(tenant_id: &str, manifest: &Manifest) -> Result<()> {
    for event in &manifest.election_event_ids {
        delete_election_event_related_documents(tenant_id, event).await?;
    }
    let private = s3::get_private_bucket()?;
    let public = s3::get_public_bucket()?;
    for document in &manifest.document_ids {
        let prefix = format!("tenant-{tenant_id}/document-{document}/");
        for bucket in [&private, &public] {
            s3::delete_files_from_s3(bucket.clone(), prefix.clone(), s3::S3Endpoint::Server)
                .await
                .map_err(|e| anyhow!("Error deleting document files: {e:?}"))?;
        }
    }
    s3::delete_files_from_s3(
        private,
        format!("{STAGING_PREFIX}/tenant-{tenant_id}/"),
        s3::S3Endpoint::Server,
    )
    .await
    .map_err(|e| anyhow!("Error deleting staged configuration packages: {e:?}"))?;
    Ok(())
}

/// Locks the tenant for its reset: it becomes RESETTING, and takes no new
/// rows until the reset finishes. Only once the caller check passed.
async fn claim(tx: &Transaction<'_>, tenant_id: &str, _kept: &CallerKept) -> Result<()> {
    claim_reset(tx, tenant_id, is_super_admin_tenant(tenant_id)).await?;
    Ok(())
}

/// Runs, or finishes, the reset of `tenant_id` for the task `task`.
/// `keep_user` is the Keycloak id of the admin doing it, who stays as they
/// are in the tenant realm.
#[instrument(skip(task, actor), err)]
pub async fn run_reset(
    task: &TasksExecution,
    tenant_id: &str,
    actor: Option<AuditActor>,
    keep_user: &str,
    options: &ResetOptions,
) -> Result<ResetSummary> {
    let tenant = Uuid::parse_str(tenant_id)?;
    let task_id = Uuid::parse_str(&task.id)?;
    // A redelivery of a reset that finished: the tenant may already have
    // been imported into again.
    if let Some(summary) = finished_summary(&task_id).await? {
        info!("Reset task {task_id} already finished");
        return Ok(summary);
    }
    // The admin doing it keeps their account and access: checked before
    // anything changes, the claim included, which needs `kept`. The roles
    // may have changed since the preview checked them.
    let (recorded, realm) = realm_to_restore(tenant_id).await?;
    let kept = match &realm {
        Some(realm) => {
            let keycloak = KeycloakAdminClient::pub_new().await?;
            check_caller(&keycloak, &get_tenant_realm(tenant_id), realm, keep_user).await?
        }
        // The realm is not restored: the admin's account stays as it is.
        None => caller_kept(None)?,
    };
    let cast = count_cast(tenant_id).await?;
    let other_casts = other_tenant_casts(tenant_id, Some(&options.delete_tenants)).await?;
    let mut summary = ResetSummary::default();
    // Every event realm of the tenant, read before the claim: those of an
    // import that stopped part-way have no event row to be found by.
    let keycloak_realms = {
        let keycloak = KeycloakAdminClient::pub_new().await?;
        event_realms(&keycloak, tenant_id).await?
    };

    // 1. Claim, with the other tenants the admin chose to delete with a
    // super-admin reset.
    let (manifest, retry, deleted_tenants, newly_claimed) = {
        let mut client = hasura_client().await?;
        let tx = client.transaction().await?;
        let retry = lock_tenant(&tx, tenant_id).await? == LifecycleState::Resetting;
        let (refused, _, others) = refusals(
            &tx,
            tenant_id,
            is_super_admin_tenant(tenant_id),
            &cast,
            options,
            Some(&task_id),
            retry,
            &other_casts,
        )
        .await?;
        let events: BTreeSet<String> = tenant_events(&tx, &tenant)
            .await?
            .into_iter()
            .map(|event| event.id)
            .collect();
        let leftovers = Leftovers {
            apply_runs: apply_runs(&tx, tenant_id).await?,
            event_realms: orphan_event_realms(&keycloak_realms, tenant_id, &events),
        };
        let mut refused = settle_nothing_to_reset(refused, &leftovers);
        // `refusals` takes the Apply lock only when it found nothing to
        // refuse; with the leftovers that may have changed. Taking it again
        // in the same transaction is a no-op when it is already held.
        if refused.is_empty() && !try_application_lock(&tx, tenant_id).await? {
            refused.push(Refusal::TaskRunning {
                task_id: String::new(),
                name: "Apply configuration package".to_string(),
            });
        }
        if !refused.is_empty() {
            tx.rollback().await?;
            return Err(anyhow!(
                "The tenant can't be reset: {}",
                serde_json::to_string(&refused)?
            ));
        }
        claim(&tx, tenant_id, &kept).await?;
        let baseline = get_baseline(&tx, tenant_id).await?;
        // What the realm goes back to was read before the claim: a baseline
        // recorded since then (an Apply that finished meanwhile) is checked
        // here, before anything is deleted.
        if baseline.is_some() != recorded {
            tx.rollback().await?;
            return Err(anyhow!(
                "The tenant's reset baseline changed while the reset started: run it again"
            ));
        }
        let mut manifest = compute_manifest(&tx, tenant_id, baseline.as_ref()).await?;
        manifest.merge(unfinished_manifests(&tx, &tenant).await?);
        annotate_task(
            &tx,
            &task_id,
            MANIFEST_ANNOTATION,
            serde_json::to_value(&manifest)?,
        )
        .await?;
        // Each tenant to delete takes no new rows from now on either.
        let mut deleted_tenants =
            settle_unfinished_tenants(&tx, &tenant, &options.delete_tenants).await?;
        let mut newly_claimed = vec![];
        // refusals read the others under the lock that keeps new tenants
        // out. Only those the admin chose go; one chosen that no longer
        // exists is already gone.
        for (other, slug, _) in others
            .iter()
            .filter(|(other, ..)| is_chosen(other, &options.delete_tenants))
        {
            let other_id = other.to_string();
            let claimed = claim_reset(&tx, &other_id, false).await? == LifecycleState::Active;
            if claimed {
                newly_claimed.push(other_id.clone());
            }
            // With what its own unfinished reset was still to clean: its
            // tasks go with its rows.
            let mut manifest = compute_manifest(&tx, &other_id, None).await?;
            manifest.merge(unfinished_manifests(&tx, other).await?);
            let found = DeletedTenant {
                manifest,
                tenant_id: other_id,
                slug: slug.clone(),
                claimed,
            };
            merge_deleted_tenant(&mut deleted_tenants, found);
        }
        record_deleted_tenants(&tx, &tenant, &task_id, &deleted_tenants).await?;
        tx.commit().await?;
        (manifest, retry, deleted_tenants, newly_claimed)
    };
    summary.election_events = manifest.election_event_ids.len();

    // Voting was closed when the claim committed, but a vote seen open just
    // before can still be on its way into a ballot box: count again once
    // none can be.
    if !(options.erase_ballots && ballots_override_allowed()) {
        let mut late_refusals = vec![];
        settle_ballot_activity(tenant_id).await?;
        let late = cast_ballots(tenant_id).await?;
        if late > 0 {
            late_refusals.push(Refusal::Ballots {
                cast: late,
                sealed: 0,
                overridable: ballots_override_allowed(),
                elections: vec![],
            });
        }
        for deleted in &deleted_tenants {
            settle_ballot_activity(&deleted.tenant_id).await?;
            let late = cast_ballots(&deleted.tenant_id).await?;
            if late > 0 {
                late_refusals.push(Refusal::OtherTenant {
                    tenant_id: deleted.tenant_id.clone(),
                    slug: deleted.slug.clone(),
                    refusal: Box::new(Refusal::Ballots {
                        cast: late,
                        sealed: 0,
                        overridable: ballots_override_allowed(),
                        elections: vec![],
                    }),
                });
            }
        }
        if !late_refusals.is_empty() {
            if !retry {
                let mut client = hasura_client().await?;
                let tx = client.transaction().await?;
                set_lifecycle_state(&tx, tenant_id, LifecycleState::Active).await?;
                // Only the tenants this claim marked: one whose own reset
                // did not finish stays resetting.
                for other in &newly_claimed {
                    set_lifecycle_state(&tx, other, LifecycleState::Active).await?;
                }
                // Backed out: a later reset deletes only what its admin
                // chooses.
                forget_deleted_tenants(&tx, &tenant, None).await?;
                tx.commit().await?;
            }
            return Err(anyhow!(
                "The tenant can't be reset: {}",
                serde_json::to_string(&late_refusals)?
            ));
        }
    }

    // 2a. Delete the tenants chosen: their rows, then what they have
    // outside the database. A retry finishes those whose rows are gone.
    for deleted in &deleted_tenants {
        let existed = {
            let mut client = hasura_client().await?;
            let tx = client.transaction().await?;
            let other = Uuid::parse_str(&deleted.tenant_id)?;
            let existed: bool = tx
                .query_one(
                    "SELECT EXISTS (SELECT 1 FROM sequent_backend.tenant WHERE id = $1)",
                    &[&other],
                )
                .await?
                .get(0);
            allow_tenant_reset(&tx, &deleted.tenant_id).await?;
            delete_tenant_rows(&tx, &deleted.tenant_id).await?;
            // The administration tenant's log records the deletion in the
            // transaction that does it, as it records a tenant deleted on
            // its own: an entry exactly when the rows went.
            if existed {
                allow_tenant_reset(&tx, tenant_id).await?;
                let change = task_audit::change(
                    actor.clone(),
                    task_audit::target(tenant_id, None)?,
                    AuditObject::new(task_audit::TENANT, &deleted.tenant_id, Some(&deleted.slug)),
                    AdminAction::Delete,
                )
                .with_extra(json!({
                    "task_id": task.id,
                    "election_events": deleted.manifest.election_event_ids,
                    "deleted_by_reset_of": tenant_id,
                }));
                stage(&tx, &change).await?;
            }
            tx.commit().await?;
            existed
        };
        delete_tenant_external_data(&deleted.tenant_id, &deleted.manifest).await?;
        summary.board_bodies_deleted += delete_bodies(
            &deleted.manifest.board_names,
            Some(&deleted.slug),
            &mut summary.not_cleaned,
        )
        .await?;
        let urls =
            delete_tenant_custom_urls(&deleted.tenant_id, &deleted.manifest.election_event_ids)
                .await?;
        summary.custom_urls.dns_records_deleted += urls.dns_records_deleted;
        summary.custom_urls.page_rules_deleted += urls.page_rules_deleted;
        // An earlier attempt's deletion, finished here, is not this run's.
        if existed {
            summary.tenants_deleted.push(deleted.slug.clone());
        }
    }

    // 2b. Purge and restore: the baseline's rows, or a new tenant's.
    {
        let mut client = hasura_client().await?;
        let tx = client.transaction().await?;
        allow_tenant_reset(&tx, tenant_id).await?;
        let baseline = get_baseline(&tx, tenant_id).await?;
        if baseline.is_some() != recorded {
            return Err(anyhow!(
                "The tenant's reset baseline changed while the reset started: run it again"
            ));
        }
        let rows = match &baseline {
            Some(baseline) => baseline.rows.clone(),
            None => capture_new_tenant_rows(&tx, tenant_id).await?,
        };
        summary.rows_deleted = purge_tenant_rows(&tx, tenant_id, Some(task_id)).await?;
        summary.rows_restored = restore_rows(&tx, tenant_id, &rows).await?;
        match &baseline {
            Some(baseline) => restore_tenant_row(&tx, tenant_id, &baseline.tenant_row).await?,
            None => reset_tenant_row(&tx, tenant_id).await?,
        }
        tx.commit().await?;
    }

    // 3. External cleanup.
    summary.electoral_log_databases_dropped = drop_electoral_logs(tenant_id, &manifest).await?;
    summary.boards_deleted = delete_boards(&manifest.board_names).await?;
    summary.board_bodies_deleted +=
        delete_bodies(&manifest.board_names, None, &mut summary.not_cleaned).await?;
    delete_files(tenant_id, &manifest).await?;
    let urls = delete_tenant_custom_urls(tenant_id, &manifest.election_event_ids).await?;
    summary.custom_urls.dns_records_deleted += urls.dns_records_deleted;
    summary.custom_urls.page_rules_deleted += urls.page_rules_deleted;
    let keycloak = KeycloakAdminClient::pub_new().await?;
    let mut realms: BTreeSet<String> = event_realms(&keycloak, tenant_id)
        .await?
        .into_iter()
        .collect();
    realms.extend(
        manifest
            .election_event_ids
            .iter()
            .map(|event| get_event_realm(tenant_id, event)),
    );
    for name in &realms {
        delete_keycloak_realm(name).await?;
    }
    summary.realms_deleted = realms.into_iter().collect();
    let target = match &realm {
        Some(realm) if recorded => RealmTarget::Recorded(realm),
        Some(realm) => RealmTarget::New(realm),
        None => RealmTarget::Unknown,
    };
    summary.realm = restore_realm(
        &keycloak,
        &get_tenant_realm(tenant_id),
        target,
        keep_user,
        manifest.created_after_ms,
    )
    .await?;

    // 4. Finish.
    let mut client = hasura_client().await?;
    let tx = client.transaction().await?;
    // The tenant is still RESETTING: the audit entry needs the reset's leave.
    allow_tenant_reset(&tx, tenant_id).await?;
    // The earlier attempts this one finished delete nothing more.
    forget_deleted_tenants(&tx, &tenant, Some(&task_id)).await?;
    let extra = json!({
        "task_id": task.id,
        "election_events": manifest.election_event_ids,
        "rows_deleted": summary.rows_deleted,
        "rows_restored": summary.rows_restored,
        "realms_deleted": summary.realms_deleted,
        "users_deleted": summary.realm.users_deleted,
        "board_bodies_deleted": summary.board_bodies_deleted,
        "custom_urls": summary.custom_urls,
        "erase_ballots": options.erase_ballots,
        "cast_ballots": cast.total,
        "tenants_deleted": summary.tenants_deleted,
        "returned_to": if recorded { "baseline" } else { "new_tenant" },
    });
    for log_tenant in reset_log_tenants(tenant_id, super_admin_tenant())? {
        let change = task_audit::change(
            actor.clone(),
            task_audit::target(&log_tenant.to_string(), None)?,
            AuditObject::new(task_audit::TENANT, tenant_id, None),
            AdminAction::Reset,
        )
        .with_extra(extra.clone());
        stage(&tx, &change).await?;
    }
    annotate_task(
        &tx,
        &task_id,
        "reset_summary",
        serde_json::to_value(&summary)?,
    )
    .await?;
    set_lifecycle_state(&tx, tenant_id, LifecycleState::Active).await?;
    // Completed with the reset, so that a redelivery finds it done.
    let logs = serde_json::to_value(append_general_log(
        &task.logs,
        "Task completed successfully",
    ))?;
    tx.execute(
        "UPDATE sequent_backend.tasks_execution \
         SET execution_status = 'SUCCESS', end_at = now(), logs = $2 WHERE id = $1",
        &[&task_id, &logs],
    )
    .await
    .context("Error completing the reset task")?;
    tx.commit().await?;
    crate::tasks::audit_log_outbox::kick_audit_log_outbox();
    Ok(summary)
}

/// The realm a reset returns the tenant to, and whether the tenant has a
/// baseline: the baseline's realm, or a newly created tenant's when it has
/// none. `None` for a baseline that recorded no realm.
async fn realm_to_restore(tenant_id: &str) -> Result<(bool, Option<RealmBaseline>)> {
    let tenant = Uuid::parse_str(tenant_id)?;
    let (baseline, slug) = {
        let mut client = hasura_client().await?;
        let tx = client.build_transaction().read_only(true).start().await?;
        let baseline = get_baseline(&tx, tenant_id).await?;
        let slug: String = tx
            .query_one(
                "SELECT slug FROM sequent_backend.tenant WHERE id = $1",
                &[&tenant],
            )
            .await
            .context("Error reading the tenant")?
            .get(0);
        tx.commit().await?;
        (baseline, slug)
    };
    Ok(match baseline {
        Some(baseline) if baseline.realm.is_null() => (true, None),
        Some(baseline) => (
            true,
            Some(serde_json::from_value(baseline.realm).context("Unreadable realm baseline")?),
        ),
        None => {
            let mut template = read_default_tenant_realm().await?;
            prepare_new_tenant_realm(&mut template);
            (false, Some(new_tenant_realm(&template, &slug)))
        }
    })
}

/// The summary of a reset task that already finished.
async fn finished_summary(task: &Uuid) -> Result<Option<ResetSummary>> {
    let client = hasura_client().await?;
    let row = client
        .query_opt(
            "SELECT execution_status, annotations -> 'reset_summary' \
             FROM sequent_backend.tasks_execution WHERE id = $1",
            &[task],
        )
        .await
        .context("Error reading the reset task")?;
    let Some(row) = row else { return Ok(None) };
    let status: Option<String> = row.get(0);
    let summary: Option<Value> = row.get(1);
    Ok(match summary {
        Some(summary) => Some(serde_json::from_value(summary).unwrap_or_default()),
        None if status.as_deref() == Some("SUCCESS") => Some(ResetSummary::default()),
        None => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ballots_left_by_a_deleted_tenant_need_the_erase_phrase() {
        let deleted = |id: &str| DeletedTenant {
            tenant_id: id.to_string(),
            slug: format!("slug-{id}"),
            manifest: Manifest::default(),
            claimed: true,
        };
        let pending = [deleted("a"), deleted("b"), deleted("c")];
        let casts = OtherCasts::from([
            ("a".to_string(), Some(3)),
            ("b".to_string(), Some(0)),
            ("c".to_string(), None),
        ]);
        let other = |id: &str, refusal| Refusal::OtherTenant {
            tenant_id: id.to_string(),
            slug: format!("slug-{id}"),
            refusal: Box::new(refusal),
        };
        assert_eq!(
            pending_cleanup_refusals(&pending, &casts, true),
            [
                other(
                    "a",
                    Refusal::Ballots {
                        cast: 3,
                        sealed: 0,
                        overridable: true,
                        elections: vec![],
                    }
                ),
                other("c", Refusal::BallotsUnknown),
            ]
        );
    }

    #[test]
    fn only_the_tenants_the_admin_chose_are_deleted() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let both: BTreeSet<String> = [a.to_string(), b.to_string().to_uppercase()].into();
        assert!(is_chosen(&a, &both) && is_chosen(&b, &both));
        let only_a: BTreeSet<String> = [a.to_string()].into();
        assert!(is_chosen(&a, &only_a));
        assert!(!is_chosen(&b, &only_a));
        // None chosen keeps every other tenant, one created since included.
        assert!(!is_chosen(&a, &BTreeSet::new()));
        assert!(!is_chosen(&a, &["not-a-tenant".to_string()].into()));
    }

    #[test]
    fn a_retry_keeps_what_earlier_attempts_were_deleting() {
        let deleted = |board: &str| DeletedTenant {
            tenant_id: "t".into(),
            slug: "alpha".into(),
            manifest: Manifest {
                board_names: [board.to_string()].into(),
                ..Manifest::default()
            },
            claimed: false,
        };
        let mut all = vec![deleted("first")];
        merge_deleted_tenant(
            &mut all,
            DeletedTenant {
                claimed: true,
                ..deleted("second")
            },
        );
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].manifest.board_names.len(), 2);
        // An attempt that moved it to RESETTING is remembered.
        assert!(all[0].claimed);
        merge_deleted_tenant(
            &mut all,
            DeletedTenant {
                tenant_id: "u".into(),
                ..deleted("third")
            },
        );
        assert_eq!(all.len(), 2);
    }

    #[test]
    fn refusals_of_tenants_to_delete_name_their_tenant() {
        let refusal = Refusal::OtherTenant {
            tenant_id: "t".into(),
            slug: "alpha".into(),
            refusal: Box::new(Refusal::OperatorProvisioned {
                tables: vec!["operational_setup_installation".into()],
            }),
        };
        let value = serde_json::to_value(&refusal).unwrap();
        assert_eq!(
            value,
            json!({
                "kind": "other_tenant",
                "tenant_id": "t",
                "slug": "alpha",
                "refusal": {"kind": "operator_provisioned", "tables": ["operational_setup_installation"]},
            })
        );
        assert_eq!(serde_json::from_value::<Refusal>(value).unwrap(), refusal);
        // Tasks queued before tenants could be deleted confirm none.
        let options: ResetOptions =
            serde_json::from_value(json!({"erase_ballots": false})).unwrap();
        assert!(options.delete_tenants.is_empty());
    }

    #[test]
    fn a_summary_written_before_bodies_and_custom_urls_still_reads() {
        let summary: ResetSummary = serde_json::from_value(json!({
            "rows_deleted": {}, "rows_restored": {}, "election_events": 1,
            "electoral_log_databases_dropped": 1, "boards_deleted": 2,
            "realms_deleted": [], "realm": RealmRestoreSummary::default(),
            "not_cleaned": ["protocol board message bodies in the board service's bucket"],
        }))
        .unwrap();
        assert_eq!(summary.board_bodies_deleted, 0);
        assert_eq!(summary.custom_urls, CustomUrlCleanup::default());
    }

    #[test]
    fn a_reset_is_recorded_in_its_tenants_log_and_the_super_admins() {
        let tenant = "4f1c6b38-9f5e-4a59-8d3b-2a7f0c1e5d61";
        let super_admin = Uuid::parse_str("b7e2d915-3c4a-4e8f-9a61-5d0f2c8b7e43").unwrap();
        let tenant_uuid = Uuid::parse_str(tenant).unwrap();
        assert_eq!(
            reset_log_tenants(tenant, Some(super_admin)).unwrap(),
            [tenant_uuid, super_admin]
        );
        // The super-admin tenant's own reset is recorded once.
        assert_eq!(
            reset_log_tenants(&super_admin.to_string(), Some(super_admin)).unwrap(),
            [super_admin]
        );
        assert_eq!(reset_log_tenants(tenant, None).unwrap(), [tenant_uuid]);
        assert!(reset_log_tenants("not-a-tenant", None).is_err());
    }

    #[test]
    fn manifests_merge_to_the_earliest_import() {
        let mut a = Manifest {
            election_event_ids: ["e1".to_string()].into(),
            created_after_ms: Some(20),
            ..Default::default()
        };
        a.merge(Manifest {
            election_event_ids: ["e2".to_string()].into(),
            board_names: ["b".to_string()].into(),
            created_after_ms: Some(10),
            ..Default::default()
        });
        assert_eq!(a.election_event_ids.len(), 2);
        assert_eq!(a.board_names.len(), 1);
        assert_eq!(a.created_after_ms, Some(10));
        a.merge(Manifest::default());
        assert_eq!(a.created_after_ms, Some(10));
    }

    #[test]
    fn what_a_part_way_import_left_is_something_to_reset() {
        let none = Leftovers::default();
        let realm_only = Leftovers {
            apply_runs: vec![],
            event_realms: vec!["tenant-t-event-e".into()],
        };
        let run_only = Leftovers {
            apply_runs: vec!["8715a31c-356a-4ca4-b7d0-2fda3dc25d77".into()],
            event_realms: vec![],
        };
        let running = Refusal::TaskRunning {
            task_id: "t".into(),
            name: "n".into(),
        };
        // Nothing left behind: still nothing to reset.
        assert_eq!(
            settle_nothing_to_reset(vec![Refusal::NothingToReset], &none),
            vec![Refusal::NothingToReset]
        );
        // A realm with no event, or an Apply run, is, with a baseline or
        // without one (a new tenant's state): the refusal goes, and the
        // others stay.
        for leftovers in [&realm_only, &run_only] {
            assert_eq!(
                settle_nothing_to_reset(vec![Refusal::NothingToReset], leftovers),
                vec![]
            );
            assert_eq!(
                settle_nothing_to_reset(vec![Refusal::NothingToReset, running.clone()], leftovers),
                vec![running.clone()]
            );
        }
    }

    fn named(id: &str, name: &str) -> Named {
        Named {
            id: id.to_string(),
            presentation: Some(json!({"i18n": {"en": {"name": name}}})),
            labels: None,
        }
    }

    #[test]
    fn ballots_are_named_by_the_election_that_holds_them() {
        let events = BTreeMap::from([("e1".to_string(), named("e1", "General"))]);
        let elections = BTreeMap::from([
            ("a".to_string(), named("a", "Mayor")),
            ("b".to_string(), named("b", "Council")),
        ]);
        let cast = CastBallots {
            // One more in a deleted event's retired copy.
            total: 4,
            by_election: Some(ByElection::from([(("e1".to_string(), "a".to_string()), 3)])),
        };
        let seals = ByElection::from([
            (("e1".to_string(), "a".to_string()), 1),
            (("e1".to_string(), "b".to_string()), 2),
            (("gone".to_string(), "c".to_string()), 1),
        ]);
        assert_eq!(
            election_ballots(&cast, &seals, &events, &elections),
            [
                ElectionBallots {
                    election_event: named("e1", "General"),
                    election: named("a", "Mayor"),
                    cast: 3,
                    sealed: 1,
                },
                ElectionBallots {
                    election_event: named("e1", "General"),
                    election: named("b", "Council"),
                    cast: 0,
                    sealed: 2,
                },
                ElectionBallots {
                    election_event: Named::unnamed("gone"),
                    election: Named::unnamed("c"),
                    cast: 0,
                    sealed: 1,
                },
            ]
        );
    }

    #[test]
    fn ballots_counted_in_total_only_name_no_election() {
        let seals = ByElection::from([(("e1".to_string(), "a".to_string()), 2)]);
        let events = BTreeMap::from([("e1".to_string(), named("e1", "General"))]);
        let elections = BTreeMap::from([("a".to_string(), named("a", "Mayor"))]);
        assert!(election_ballots(&CastBallots::from(5), &seals, &events, &elections).is_empty());
    }

    #[test]
    fn a_caller_check_that_cant_be_made_is_left_to_the_reset() {
        let access = CallerRefusal::RolesLost {
            roles: vec!["publish-election-write".to_string()],
        };
        assert_eq!(
            caller_access_refusal("t", Ok(Some(access.clone()))),
            Some(Refusal::CallerAccess { access })
        );
        assert_eq!(caller_access_refusal("t", Ok(None)), None);
        assert_eq!(
            caller_access_refusal("t", Err(anyhow!("Keycloak can't be reached"))),
            None
        );
    }

    #[test]
    fn an_older_refusal_without_names_still_reads() {
        let refusal: Refusal = serde_json::from_value(json!({
            "kind": "voting_open",
            "election_event_id": "e1"
        }))
        .unwrap();
        assert_eq!(
            refusal,
            Refusal::VotingOpen {
                election_event_id: "e1".to_string(),
                election_event: None,
                elections: vec![],
            }
        );
        let refusal: Refusal = serde_json::from_value(json!({
            "kind": "ballots", "cast": 1, "sealed": 0, "overridable": false
        }))
        .unwrap();
        assert!(matches!(refusal, Refusal::Ballots { elections, .. } if elections.is_empty()));
    }

    #[test]
    fn a_caller_refusal_names_what_the_admin_would_lose() {
        let value = serde_json::to_value(Refusal::CallerAccess {
            access: CallerRefusal::RolesLost {
                roles: vec!["publish-election-write".to_string()],
            },
        })
        .unwrap();
        assert_eq!(
            value,
            json!({
                "kind": "caller_access",
                "access": {"reason": "roles_lost", "roles": ["publish-election-write"]}
            })
        );
    }

    #[test]
    fn refusals_read_as_tagged_json() {
        let value = serde_json::to_value(Refusal::Ballots {
            cast: 2,
            sealed: 0,
            overridable: false,
            elections: vec![],
        })
        .unwrap();
        assert_eq!(value["kind"], "ballots");
        assert_eq!(value["cast"], 2);
        assert_eq!(
            serde_json::to_value(Refusal::NothingToReset).unwrap()["kind"],
            "nothing_to_reset"
        );
    }

    #[test]
    fn resets_are_on_unless_turned_off() {
        // Read from the environment at call time; not set in tests.
        if std::env::var(ENABLED_ENV).is_err() {
            assert!(enabled());
        }
        if std::env::var(ALLOW_BALLOTS_ENV).is_err() {
            assert!(!ballots_override_allowed());
        }
    }
}
