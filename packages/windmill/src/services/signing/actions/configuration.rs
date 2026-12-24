// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Approving a configuration version (A3): publishing a generated ballot
//! publication (`/publish-ballot`).
//!
//! The request signs the publication and the SHA-256 of what publishing it
//! writes (the event, its elections and every ballot style, as the voter
//! files hold them), recomputed and compared before it publishes. With them
//! it signs what changed since the last publication of the same target, as
//! codes the portal words: the signing rules saved since (each with what it
//! needed before and needs now), the scheduled events created since, and
//! whether the ballots and contests changed. Its configuration version is
//! the one publishing it makes. One request waits per target (the event, or
//! the Post of an election-level publication). Generating a new publication cancels the
//! one waiting for its target and the initializations waiting for its Post,
//! and an event-level one every one waiting (PayloadChanged). The HSM/KMS
//! signature of the configuration package stays with EMS-MANIFEST.
//! The approval also signs the lifecycle policies, Open/Close voting rules,
//! initialization report policies and target schedules with their fingerprints.

use super::{event_ids, gate, refuse, refuse_with_reasons, subject_of, EffectProgress};
use crate::adapters::publication_files::PgPublicationRows;
use crate::ports::publication_files::PublicationRows;
use crate::postgres::ballot_publication::{
    get_ballot_publication_by_id, get_newer_published_ballot_publication,
};
use crate::postgres::ballot_style::get_publication_style_index;
use crate::postgres::configuration_packages::manifest_of_event;
use crate::postgres::signing::{
    find_unexecuted_signing_request, list_signing_rules, list_waiting_signing_requests,
    lock_signing_event, lock_waiting_signing_request, SigningRequestRow,
};
use crate::postgres::signing_actions::{
    count_published_configuration_versions, count_scheduled_events_since, last_published_at,
    signing_rules_before,
};
use crate::postgres::template::get_template_by_alias;
use crate::services::ballot_styles::ballot_publication::{
    ensure_no_newer_publication_is_published, previous_publication_id, update_publish_ballot,
    BallotPublicationValidationError,
};
use crate::services::ballot_styles::style_reader::StyleReader;
use crate::services::scheduled_outcome::{
    lifecycle_snapshot, post_channels_of, PublicationLifecycle,
};
use crate::services::signing::guard::{GuardOutcome, GuardRequest, RequestScope};
use crate::services::signing::log::Actor;
use crate::services::signing::requests::{cancel_request, is_overdue};
use crate::services::signing::{SigningCaller, SigningError, SigningResult};
use anyhow::{Context, Result};
use deadpool_postgres::Transaction;
use futures::TryStreamExt;
use sequent_core::ballot::{EInitializeReportPolicy, LifecyclePolicies};
use sequent_core::election_config::manifest::approved_template_sha256;
use sequent_core::serialization::deserialize_with_path::deserialize_str;
use sequent_core::signing::{
    CancelReason, SigningAction, SigningRequestStatus, SigningRequirement, SigningRule,
};
use sequent_core::types::hasura::core::BallotPublication;
use sequent_core::types::scheduled_outcome::{
    LifecycleSnapshot, RuleSnapshot, ScheduledTransition,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// Whether the ballots and contests changed since the last publication.
pub const FIRST_VERSION: &str = "first-version";
pub const NO_CHANGES: &str = "no-changes";
pub const CHANGED: &str = "changed";

/// What an approve-configuration request signs: the publication, the digest
/// of what publishing it writes, and the changes the panel shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigurationSubject {
    pub ballot_publication_id: String,
    /// SHA-256 of what publishing writes; see [`publication_digest`].
    pub digest: String,
    /// The signing rules saved since the last publication, each
    /// `ACTION=BEFORE>AFTER` ([`rule_change`]). Requests started before
    /// carry the action id alone.
    pub signing_rules: Vec<String>,
    /// The active scheduled events created since the last publication.
    pub scheduled_events: i64,
    /// [`FIRST_VERSION`], [`NO_CHANGES`] or [`CHANGED`].
    pub ballots_and_contests: String,
    /// The lifecycle the approval authorizes (VOTE-LIFECYCLE §5a–§5b): the
    /// policies, the Open/Close voting rules and the scheduled openings and
    /// closings of the target, as the publication's snapshot records them.
    /// A request from before these fields reads the defaults and an empty
    /// schedule, which covers nothing.
    #[serde(default)]
    pub policies: LifecyclePolicies,
    #[serde(default)]
    pub open_voting: RuleSnapshot,
    #[serde(default)]
    pub close_voting: RuleSnapshot,
    #[serde(default)]
    pub schedule: Vec<ScheduledTransition>,
    /// Each Post's enabled voting channels (the target's Post, or every Post
    /// of the event): a covered transition runs only while they are the same.
    #[serde(default)]
    pub post_channels: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub initialization_report_policies: BTreeMap<String, EInitializeReportPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initialization_countries: Option<BTreeMap<String, Vec<String>>>,
    /// The report templates the approval covers (meta#15657): for each
    /// template alias the event's signed configuration package names for a
    /// report, the digest of the stored template
    /// ([`approved_template_sha256`]). Once executed, a report drawn with one
    /// of them passes without a new package. `None` for an event imported
    /// from no package and for requests from before the field, whose
    /// canonical payload stays as it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_templates: Option<BTreeMap<String, String>>,
}

impl ConfigurationSubject {
    /// The lifecycle snapshot it signs.
    pub fn lifecycle(&self) -> LifecycleSnapshot {
        LifecycleSnapshot {
            policies: self.policies.clone(),
            open_voting: self.open_voting.clone(),
            close_voting: self.close_voting.clone(),
            schedule: self.schedule.clone(),
            initialization_report_policies: self.initialization_report_policies.clone(),
            initialization_countries: self.initialization_countries.clone(),
        }
    }
}

/// The key one approve-configuration request waits under: the Post of an
/// election-level publication, or the event.
pub fn target_key(election_id: Option<&str>) -> String {
    election_id.unwrap_or("event").to_owned()
}

/// The scope key of the approve-configuration requests of a target.
pub fn target_scope_key(election_id: Option<&str>) -> String {
    scope(Uuid::nil(), Uuid::nil(), election_id).scope_key()
}

/// Whether `scope_key` is a configuration approval's key for `election_id`'s
/// target: the current key, or for a Post the one its requests had before
/// they carried the Post (`|||<post>`), so earlier approvals still match.
pub fn is_target_scope_key(scope_key: &str, election_id: Option<&str>) -> bool {
    scope_key == target_scope_key(election_id)
        || election_id.is_some_and(|_| scope_key == format!("|||{}", target_key(election_id)))
}

/// A Post's publication is scoped to that Post, so only those who sign for
/// its permission label can sign it; an event-level one to the event.
fn scope(tenant_id: Uuid, election_event_id: Uuid, election_id: Option<&str>) -> RequestScope {
    RequestScope {
        tenant_id,
        election_event_id,
        election_id: election_id.and_then(|id| Uuid::parse_str(id).ok()),
        area_id: None,
        trustee_id: None,
        subject_key: Some(target_key(election_id)),
    }
}

/// `value` as text with every object's keys in order. Arrays keep their
/// order, which can matter (candidates).
pub fn canonical_text(value: &Value) -> String {
    fn sorted(value: &Value) -> Value {
        match value {
            Value::Object(fields) => {
                let mut keys: Vec<&String> = fields.keys().collect();
                keys.sort();
                let mut map = Map::new();
                for key in keys {
                    map.insert(key.clone(), sorted(&fields[key]));
                }
                Value::Object(map)
            }
            Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }
    sorted(value).to_string()
}

fn sha256_hex(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// The id of a publication row.
fn row_id(row: &Value) -> Result<String> {
    row.get("id")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .context("A publication row has no id")
}

/// SHA-256 over what publishing `publication` writes: the event, then its
/// elections and every ballot style, each a row-set in order of id, each
/// row in [`canonical_text`]. The styles are hashed one at a time.
pub async fn publication_digest_of(
    rows: &impl PublicationRows,
    tenant_id: Uuid,
    election_event_id: Uuid,
    publication_id: Uuid,
) -> Result<String> {
    let event = rows.event(tenant_id, election_event_id).await?;
    let mut elections = rows
        .elections(tenant_id, election_event_id, publication_id)
        .await?
        .into_iter()
        .map(|row| Ok((row_id(&row)?, canonical_text(&row))))
        .collect::<Result<Vec<_>>>()?;
    elections.sort();
    let styles = rows
        .styles(tenant_id, election_event_id, publication_id)
        .await?;
    futures::pin_mut!(styles);
    let mut style_hashes = vec![];
    while let Some(style) = styles.try_next().await? {
        style_hashes.push((row_id(&style)?, sha256_hex(&canonical_text(&style))));
    }
    style_hashes.sort();
    let mut hasher = Sha256::new();
    hasher.update(b"event\n");
    hasher.update(canonical_text(&event).as_bytes());
    for (id, text) in elections {
        hasher.update(format!("\nelection {id}\n").as_bytes());
        hasher.update(text.as_bytes());
    }
    for (id, hash) in style_hashes {
        hasher.update(format!("\nstyle {id} {hash}").as_bytes());
    }
    Ok(hex::encode(hasher.finalize()))
}

/// [`publication_digest_of`] on the database.
pub async fn publication_digest(
    hasura_transaction: &Transaction<'_>,
    tenant_id: Uuid,
    election_event_id: Uuid,
    publication_id: Uuid,
) -> Result<String> {
    publication_digest_of(
        &PgPublicationRows {
            transaction: hasura_transaction,
        },
        tenant_id,
        election_event_id,
        publication_id,
    )
    .await
}

/// SHA-256 over the readable ballot styles of a publication (only those of
/// `election_id` when given), each in [`canonical_text`], in the order the
/// Review screen's diff lists them. Read a page at a time.
async fn ballots_digest(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    publication_id: &str,
    election_id: Option<&str>,
) -> Result<[u8; 32]> {
    let ids: Vec<Uuid> = get_publication_style_index(
        hasura_transaction,
        tenant_id,
        election_event_id,
        publication_id,
        election_id,
    )
    .await?
    .into_iter()
    .filter(|style| style.has_eml)
    .map(|style| style.id)
    .collect();
    let mut hasher = Sha256::new();
    StyleReader {
        transaction: hasura_transaction,
        tenant_id,
        election_event_id,
    }
    .read_emls(&ids, &mut |_, ballot_eml| {
        // Not JSON: left out, as in the diff.
        if let Ok(style) = deserialize_str::<Value>(ballot_eml) {
            // JSON text holds no line break of its own, so one ends a style.
            hasher.update(canonical_text(&style).as_bytes());
            hasher.update(b"\n");
        }
        Ok(())
    })
    .await?;
    Ok(hasher.finalize().into())
}

/// What the ballots and contests did since the publication this one
/// replaces: whether the two sides of the Review screen's diff
/// ([`crate::services::ballot_styles::ballot_publication::get_ballot_publication_diff`])
/// are the same, without holding either.
async fn ballots_change(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    publication_id: &str,
) -> Result<&'static str> {
    let publication = get_ballot_publication_by_id(
        hasura_transaction,
        tenant_id,
        election_event_id,
        publication_id,
    )
    .await?
    .context("Can't find ballot publication")?;
    let Some(previous_id) = previous_publication_id(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &publication,
    )
    .await?
    else {
        return Ok(FIRST_VERSION);
    };
    let election_id = publication.election_id.as_deref();
    let current = ballots_digest(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &publication.id,
        election_id,
    )
    .await?;
    let previous = ballots_digest(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &previous_id,
        election_id,
    )
    .await?;
    Ok(if current == previous {
        NO_CHANGES
    } else {
        CHANGED
    })
}

/// A rule's value in a `signing_rules` entry: `off`, or the signatures it needs.
fn rule_value(rule: &SigningRule) -> String {
    match rule.requirement {
        SigningRequirement::NotRequired => "off".to_owned(),
        SigningRequirement::Required => rule.required().to_string(),
    }
}

/// A `signing_rules` entry, which the portal words: `ACTION=BEFORE>AFTER`,
/// or `ACTION=AFTER` when what it was is unknown (a rule saved without a
/// logged change, e.g. imported).
pub fn rule_change(rule: &SigningRule, before: Option<&SigningRule>) -> String {
    match before {
        Some(before) => format!(
            "{}={}>{}",
            rule.action,
            rule_value(before),
            rule_value(rule)
        ),
        None => format!("{}={}", rule.action, rule_value(rule)),
    }
}

/// The digests of the report templates the event's signed configuration
/// package names (alias to [`approved_template_sha256`] of the stored
/// template), as an approval created now signs them: `None` for an event
/// imported from no package. A named template that isn't stored, or has no
/// text document, is left out, so it passes only as the package names it.
pub async fn report_template_digests(
    hasura_transaction: &Transaction<'_>,
    tenant_id: Uuid,
    election_event_id: Uuid,
) -> Result<Option<BTreeMap<String, String>>> {
    let tenant_id = tenant_id.to_string();
    let Some((manifest, _)) = manifest_of_event(
        hasura_transaction,
        &tenant_id,
        &election_event_id.to_string(),
    )
    .await?
    else {
        return Ok(None);
    };
    let aliases: BTreeSet<&str> = manifest
        .content
        .reports
        .iter()
        .filter_map(|setting| setting.template.as_deref())
        .collect();
    let mut digests = BTreeMap::new();
    for alias in aliases {
        if let Some(row) = get_template_by_alias(hasura_transaction, &tenant_id, alias).await? {
            if let Some(digest) = approved_template_sha256(&row.template) {
                digests.insert(alias.to_owned(), digest);
            }
        }
    }
    Ok(Some(digests))
}

/// The subject of publishing `publication`.
pub async fn configuration_subject(
    hasura_transaction: &Transaction<'_>,
    tenant_id: Uuid,
    election_event_id: Uuid,
    publication: &BallotPublication,
) -> Result<ConfigurationSubject> {
    let publication_id = Uuid::parse_str(&publication.id)?;
    let ballots_and_contests = ballots_change(
        hasura_transaction,
        &tenant_id.to_string(),
        &election_event_id.to_string(),
        &publication.id,
    )
    .await?
    .to_owned();
    let target = publication
        .election_id
        .as_deref()
        .map(Uuid::parse_str)
        .transpose()?;
    let since = last_published_at(hasura_transaction, tenant_id, election_event_id, target).await?;
    let before =
        signing_rules_before(hasura_transaction, tenant_id, election_event_id, since).await?;
    let signing_rules = list_signing_rules(hasura_transaction, tenant_id, election_event_id)
        .await?
        .into_iter()
        .filter(|row| since.map_or(true, |since| row.updated_at > since))
        .map(|row| {
            let was = before
                .get(&row.rule.action.to_string())
                .and_then(|old| serde_json::from_value::<SigningRule>(old.clone()).ok());
            rule_change(&row.rule, was.as_ref())
        })
        .collect();
    let scheduled_events =
        count_scheduled_events_since(hasura_transaction, tenant_id, election_event_id, since)
            .await?;
    let lifecycle =
        lifecycle_snapshot(hasura_transaction, tenant_id, election_event_id, target).await?;
    Ok(ConfigurationSubject {
        ballot_publication_id: publication.id.clone(),
        digest: publication_digest(
            hasura_transaction,
            tenant_id,
            election_event_id,
            publication_id,
        )
        .await?,
        signing_rules,
        scheduled_events,
        ballots_and_contests,
        policies: lifecycle.policies,
        open_voting: lifecycle.open_voting,
        close_voting: lifecycle.close_voting,
        schedule: lifecycle.schedule,
        initialization_report_policies: lifecycle.initialization_report_policies,
        initialization_countries: Some(
            crate::services::scheduled_outcome::capture_initialization_countries(
                hasura_transaction,
                tenant_id,
                election_event_id,
                publication_id,
                target,
            )
            .await?,
        ),
        post_channels: post_channels_of(hasura_transaction, tenant_id, election_event_id, target)
            .await?,
        report_templates: report_template_digests(hasura_transaction, tenant_id, election_event_id)
            .await?,
    })
}

/// Refuses `publication` while a request for one created later has the same
/// `scope`: a new request would cancel that one, with the signatures it already
/// has. A later publication does replace the request of an earlier one. It takes
/// the event's signing lock first.
pub(super) async fn ensure_no_newer_publication_is_being_signed(
    hasura_transaction: &Transaction<'_>,
    action: SigningAction,
    scope: &RequestScope,
    publication: &BallotPublication,
) -> SigningResult<()> {
    let (tenant_id, election_event_id) = (scope.tenant_id, scope.election_event_id);
    let scope_key = scope.scope_key();
    lock_signing_event(hasura_transaction, tenant_id, election_event_id).await?;
    let signed = find_unexecuted_signing_request(
        hasura_transaction,
        tenant_id,
        election_event_id,
        action,
        &scope_key,
    )
    .await?;
    let waiting = lock_waiting_signing_request(
        hasura_transaction,
        tenant_id,
        election_event_id,
        action,
        &scope_key,
    )
    .await?;
    for request in [signed, waiting].into_iter().flatten() {
        let is_signed = request.status == SigningRequestStatus::Completed;
        // The guard expires a request whose time is up.
        if !is_signed && is_overdue(hasura_transaction, &request).await? {
            continue;
        }
        let Some(other_id) = publication_of(&request) else {
            continue;
        };
        let other = get_ballot_publication_by_id(
            hasura_transaction,
            &tenant_id.to_string(),
            &election_event_id.to_string(),
            other_id,
        )
        .await?;
        let is_newer = other.is_some_and(|other| {
            other.deleted_at.is_none() && other.created_at > publication.created_at
        });
        if is_newer {
            return Err(SigningError::invalid(
                crate::services::signing::InvalidReason::Transition,
                if is_signed {
                    format!("Publication {other_id}, created later, is signed and about to be published.")
                } else {
                    format!("Publication {other_id}, created later, is waiting for signatures. Cancel its request before publishing this one.")
                },
            ));
        }
    }
    Ok(())
}

/// The publication a Publish or Design Publish request signs.
fn publication_of(request: &SigningRequestRow) -> Option<&str> {
    request
        .subject
        .get("ballot_publication_id")
        .and_then(Value::as_str)
}

/// Cancels (Superseded) the requests waiting to publish what can't be published
/// any more, now that a later publication is: nobody is asked to sign them. How
/// many it cancelled. It takes the event's signing lock, which comes before the
/// publication's: a transaction that publishes needs it from the start.
pub async fn cancel_unpublishable_requests(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    by: &Actor,
) -> Result<usize> {
    let Some((tenant_id, election_event_id)) = event_ids(tenant_id, election_event_id) else {
        return Ok(0);
    };
    lock_signing_event(hasura_transaction, tenant_id, election_event_id).await?;
    let waiting = list_waiting_signing_requests(
        hasura_transaction,
        tenant_id,
        election_event_id,
        SigningAction::ApproveConfiguration,
    )
    .await?;
    let mut cancelled = 0;
    for candidate in &waiting {
        let Some(publication_id) = publication_of(candidate) else {
            continue;
        };
        let newer = get_newer_published_ballot_publication(
            hasura_transaction,
            &tenant_id.to_string(),
            &election_event_id.to_string(),
            publication_id,
        )
        .await?;
        if newer.is_none() {
            continue;
        }
        if let Some(request) = lock_waiting_signing_request(
            hasura_transaction,
            tenant_id,
            election_event_id,
            SigningAction::ApproveConfiguration,
            &candidate.scope_key,
        )
        .await?
        {
            cancel_request(
                hasura_transaction,
                &request,
                CancelReason::Superseded,
                by.clone(),
                Some("A ballot publication created later was published."),
            )
            .await?;
            cancelled += 1;
        }
    }
    Ok(cancelled)
}

/// Whether publishing a ballot publication runs now; see [`super::gate`].
pub async fn gate_publication(
    hasura_transaction: &Transaction<'_>,
    caller: &SigningCaller,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
) -> SigningResult<GuardOutcome> {
    let Some((tenant_id, election_event_id)) = event_ids(tenant_id, election_event_id) else {
        return Ok(GuardOutcome::Proceed);
    };
    let Ok(publication_uuid) = Uuid::parse_str(ballot_publication_id) else {
        return Ok(GuardOutcome::Proceed);
    };
    // The signing lock, then the publication row: what is read below stays
    // as read until the route publishes in this transaction.
    lock_signing_event(hasura_transaction, tenant_id, election_event_id).await?;
    hasura_transaction
        .query_opt(
            "SELECT id FROM sequent_backend.ballot_publication
             WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3 FOR UPDATE",
            &[&tenant_id, &election_event_id, &publication_uuid],
        )
        .await
        .map_err(anyhow::Error::from)?;
    // An unknown or published publication fails or publishes again as today.
    let Some(publication) = get_ballot_publication_by_id(
        hasura_transaction,
        &tenant_id.to_string(),
        &election_event_id.to_string(),
        ballot_publication_id,
    )
    .await?
    .filter(|publication| publication.published_at.is_none()) else {
        return Ok(GuardOutcome::Proceed);
    };
    gate(
        hasura_transaction,
        caller,
        SigningAction::ApproveConfiguration,
        tenant_id,
        election_event_id,
        || async move {
            // Nobody is asked to sign a publication that would then be refused. It
            // goes first: publishing a later one retired this one, and that is why.
            ensure_no_newer_publication_is_published(hasura_transaction, &publication)
                .await
                .map_err(
                    |error| match error.downcast::<BallotPublicationValidationError>() {
                        Ok(refusal) => SigningError::invalid(
                            crate::services::signing::InvalidReason::Transition,
                            refusal.reasons.join("\n"),
                        ),
                        Err(error) => SigningError::from(error),
                    },
                )?;
            if !publication.is_generated.unwrap_or(false) || publication.deleted_at.is_some() {
                return Err(SigningError::invalid(
                    crate::services::signing::InvalidReason::Transition,
                    "Only a generated, current ballot publication can be published.",
                ));
            }
            let scope = scope(
                tenant_id,
                election_event_id,
                publication.election_id.as_deref(),
            );
            ensure_no_newer_publication_is_being_signed(
                hasura_transaction,
                SigningAction::ApproveConfiguration,
                &scope,
                &publication,
            )
            .await?;
            let subject = configuration_subject(
                hasura_transaction,
                tenant_id,
                election_event_id,
                &publication,
            )
            .await?;
            // The version publishing it makes: an event-level publication
            // is the next one; a Post's joins the one in force.
            let published = count_published_configuration_versions(
                hasura_transaction,
                tenant_id,
                election_event_id,
            )
            .await?;
            let version = match publication.election_id {
                None => published + 1,
                Some(_) => published,
            };
            let subject_json = serde_json::to_value(subject).map_err(anyhow::Error::from)?;
            #[cfg(feature = "comelec-demo-direct-hsm")]
            let subject_json = {
                let mut subject_json = subject_json;
                if let Some(files_root) =
                    crate::services::signing::direct_multi_event::configuration_files_root(
                        hasura_transaction,
                        tenant_id,
                        election_event_id,
                        publication_uuid,
                    )
                    .await?
                {
                    subject_json["ballot_files_root"] = Value::String(files_root);
                }
                subject_json
            };
            Ok(GuardRequest {
                action: SigningAction::ApproveConfiguration,
                scope,
                subject: subject_json,
                document: None,
                config_revision: Some(version.to_string()),
            })
        },
    )
    .await
}

/// Cancels the requests a new publication supersedes (PayloadChanged): the
/// configuration version waiting for its target and the initializations
/// waiting for its Post, or, for an event-level publication, every one of
/// them waiting. A new configuration version changes what initializing a
/// Post would start from, so its initialization starts again. It takes the
/// event's signing lock first, so call it before the route takes the
/// publication lock. How many it cancelled.
pub async fn cancel_for_new_publication(
    hasura_transaction: &Transaction<'_>,
    caller: &SigningCaller,
    tenant_id: &str,
    election_event_id: &str,
    election_id: Option<&str>,
) -> SigningResult<usize> {
    let Some((tenant_id, election_event_id)) = event_ids(tenant_id, election_event_id) else {
        return Ok(0);
    };
    lock_signing_event(hasura_transaction, tenant_id, election_event_id).await?;
    let waiting = list_waiting_signing_requests(
        hasura_transaction,
        tenant_id,
        election_event_id,
        SigningAction::ApproveConfiguration,
    )
    .await?;
    let post = election_id.map(Uuid::parse_str).transpose().ok().flatten();
    let initializations = list_waiting_signing_requests(
        hasura_transaction,
        tenant_id,
        election_event_id,
        SigningAction::InitializeVoting,
    )
    .await?;
    // A Design Publish signs the publication's design: a new publication of
    // its Post supersedes it, as it does that Post's Publish.
    let designs = list_waiting_signing_requests(
        hasura_transaction,
        tenant_id,
        election_event_id,
        SigningAction::PublishDesign,
    )
    .await?;
    let superseded = waiting
        .iter()
        .filter(|candidate| {
            election_id.is_none() || is_target_scope_key(&candidate.scope_key, election_id)
        })
        .map(|candidate| (SigningAction::ApproveConfiguration, candidate))
        .chain(
            initializations
                .iter()
                .filter(|candidate| election_id.is_none() || candidate.election_id == post)
                .map(|candidate| (SigningAction::InitializeVoting, candidate)),
        )
        .chain(
            designs
                .iter()
                .filter(|candidate| election_id.is_none() || candidate.election_id == post)
                .map(|candidate| (SigningAction::PublishDesign, candidate)),
        );
    let mut cancelled = 0;
    for (action, candidate) in superseded {
        if let Some(request) = lock_waiting_signing_request(
            hasura_transaction,
            tenant_id,
            election_event_id,
            action,
            &candidate.scope_key,
        )
        .await?
        {
            cancel_request(
                hasura_transaction,
                &request,
                CancelReason::PayloadChanged,
                caller.actor(),
                Some("A new ballot publication was generated."),
            )
            .await?;
            cancelled += 1;
        }
    }
    Ok(cancelled)
}

/// The effect of a signed configuration version: the publication is
/// published, once what it writes is still what was signed.
pub async fn publish(
    hasura_transaction: &Transaction<'_>,
    request: &SigningRequestRow,
    progress: &EffectProgress,
) -> Result<Value> {
    let signed: ConfigurationSubject = subject_of(request)?;
    let tenant_id = request.tenant_id.to_string();
    let election_event_id = request.election_event_id.to_string();
    let publication = get_ballot_publication_by_id(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &signed.ballot_publication_id,
    )
    .await?
    .ok_or_else(|| {
        refuse(
            "publication-missing",
            "The ballot publication no longer exists.",
        )
    })?;
    if publication.published_at.is_some() {
        // Published meanwhile, not by this request: the request would count
        // as executed without keeping what it signed. It fails instead.
        return Err(refuse(
            "payload-changed",
            format!(
                "The ballot publication was published before signing request {} ran.",
                request.code
            ),
        ));
    }
    if publication.deleted_at.is_some() || !publication.is_generated.unwrap_or(false) {
        return Err(refuse(
            "publication-superseded",
            "The ballot publication is no longer the one to publish.",
        ));
    }
    let digest = publication_digest(
        hasura_transaction,
        request.tenant_id,
        request.election_event_id,
        Uuid::parse_str(&publication.id)?,
    )
    .await?;
    if digest != signed.digest {
        return Err(refuse(
            "payload-changed",
            format!(
                "What publishing writes changed since signing request {} started.",
                request.code
            ),
        ));
    }
    // The report templates it covers are still the ones signed: a template
    // edited since would pass under an approval that never saw it.
    if signed.report_templates.is_some() {
        let current = report_template_digests(
            hasura_transaction,
            request.tenant_id,
            request.election_event_id,
        )
        .await?;
        if current != signed.report_templates {
            return Err(refuse(
                "report-templates-changed",
                format!(
                    "A report template changed since signing request {} started; \
                     generate the publication again and sign the new request.",
                    request.code
                ),
            ));
        }
    }
    #[cfg(feature = "comelec-demo-direct-hsm")]
    if let Some(files_root) =
        crate::services::signing::direct_multi_event::configuration_files_root(
            hasura_transaction,
            request.tenant_id,
            request.election_event_id,
            Uuid::parse_str(&publication.id)?,
        )
        .await?
    {
        if request
            .subject
            .get("ballot_files_root")
            .and_then(Value::as_str)
            != Some(files_root.as_str())
        {
            return Err(refuse(
                "payload-changed",
                "The generated ballot files no longer match the signed request.",
            ));
        }
    }
    // Publishing writes the voter files and posts to the bulletin board.
    progress.reach_outside();
    // The published copy is what the signers authorized, even if a rule or
    // the schedule changed since the request started. A request from before
    // these fields signed no lifecycle: the previous signed copy stays.
    let lifecycle = if request.subject.get("policies").is_some() {
        PublicationLifecycle::Signed {
            request_id: request.id,
            snapshot: signed.lifecycle(),
        }
    } else {
        PublicationLifecycle::KeepPrevious
    };
    update_publish_ballot(
        hasura_transaction,
        request.requested_by.clone(),
        request.requested_by_username.clone(),
        tenant_id,
        election_event_id,
        signed.ballot_publication_id.clone(),
        &lifecycle,
    )
    .await
    .map_err(publication_refusal)?;
    Ok(json!({
        "ballot_publication_id": signed.ballot_publication_id,
        "digest": signed.digest,
    }))
}

/// A publication its validation refused, as a refusal that shows people the
/// validation's reasons; any other error as it is.
pub(super) fn publication_refusal(error: anyhow::Error) -> anyhow::Error {
    match error.downcast_ref::<BallotPublicationValidationError>() {
        Some(invalid) => refuse_with_reasons(
            "publication-invalid",
            invalid.to_string(),
            invalid.reasons.clone(),
        ),
        None => error,
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    #[test]
    fn a_posts_publication_waits_under_its_post() {
        let post = Uuid::new_v4().to_string();
        let posted = scope(Uuid::nil(), Uuid::nil(), Some(&post));
        assert_eq!(
            posted.election_id.map(|id| id.to_string()),
            Some(post.clone())
        );
        assert_eq!(posted.scope_key(), format!("{post}|||{post}"));
        assert_eq!(target_scope_key(Some(&post)), posted.scope_key());
        assert!(is_target_scope_key(&posted.scope_key(), Some(&post)));
        // Requests from before the Post was carried still match their Post.
        assert!(is_target_scope_key(&format!("|||{post}"), Some(&post)));
        assert!(!is_target_scope_key(&format!("|||{post}"), None));
        assert!(!is_target_scope_key("|||event", Some(&post)));
    }

    #[test]
    fn an_event_publication_waits_under_the_event() {
        let event = scope(Uuid::nil(), Uuid::nil(), None);
        assert_eq!(event.election_id, None);
        assert_eq!(event.scope_key(), "|||event");
        assert_eq!(target_scope_key(None), event.scope_key());
    }
}
