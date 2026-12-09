// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The report templates the newest executed configuration approvals cover
//! (meta#15657).
//!
//! A configuration approval signs the digest of every report template the
//! event's package names (`ConfigurationSubject::report_templates`). A report
//! passes with a template the package names, or one the newest executed
//! approval covering it signed:
//!
//! - a report of one Post: the newest executed approval of that Post, or of
//!   the event;
//! - a report of the whole event: the newest executed approval of the event
//!   only, so the signers of one Post can't approve a template another Post's
//!   report uses.
//!
//! The digests are read from the signed subject, never from a kept copy, as
//! `scheduled_outcome::decode_stored_snapshot` reads lifecycle authority. An
//! approval from before the field covers no template: the package decides.

use crate::services::signing::actions::configuration::{is_target_scope_key, ConfigurationSubject};
use anyhow::{Context, Result};
use deadpool_postgres::Transaction;
use serde_json::Value;
use std::collections::BTreeMap;
use tracing::instrument;
use uuid::Uuid;

/// One executed configuration approval as stored: its scope key, code and
/// signed subject.
#[derive(Debug, Clone)]
pub struct ExecutedApproval {
    pub scope_key: String,
    pub code: String,
    pub subject: Value,
}

/// The targets whose newest approval covers a report of `election_id`: the
/// event, and the Post when the report is one Post's.
fn targets(election_id: Option<&str>) -> Vec<Option<&str>> {
    match election_id {
        Some(post) => vec![Some(post), None],
        None => vec![None],
    }
}

/// From `approvals`, newest first: for each target covering a report of
/// `election_id`, the newest one's signed template digests, by alias. A
/// subject that doesn't read is an error, never "no templates".
pub fn approved_templates_of(
    approvals: &[ExecutedApproval],
    election_id: Option<&str>,
) -> Result<BTreeMap<String, Vec<String>>> {
    let mut by_alias: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for target in targets(election_id) {
        let Some(newest) = approvals
            .iter()
            .find(|approval| is_target_scope_key(&approval.scope_key, target))
        else {
            continue;
        };
        let subject: ConfigurationSubject = serde_json::from_value(newest.subject.clone())
            .with_context(|| {
                format!(
                    "The signed subject of configuration approval {} doesn't read",
                    newest.code
                )
            })?;
        for (alias, digest) in subject.report_templates.unwrap_or_default() {
            let digests = by_alias.entry(alias).or_default();
            if !digests.contains(&digest) {
                digests.push(digest);
            }
        }
    }
    Ok(by_alias)
}

/// The event's executed configuration approvals, newest first.
#[instrument(skip(hasura_transaction), err)]
pub async fn executed_approvals(
    hasura_transaction: &Transaction<'_>,
    tenant_id: Uuid,
    election_event_id: Uuid,
) -> Result<Vec<ExecutedApproval>> {
    let rows = hasura_transaction
        .query(
            "SELECT scope_key, code, subject
             FROM sequent_backend.signing_request
             WHERE tenant_id = $1 AND election_event_id = $2
                 AND action = 'approve-configuration'
                 AND status = 'executed' AND executed_at IS NOT NULL
             ORDER BY executed_at DESC, created_at DESC, id DESC",
            &[&tenant_id, &election_event_id],
        )
        .await
        .context("Error reading the executed configuration approvals")?;
    rows.into_iter()
        .map(|row| {
            Ok(ExecutedApproval {
                scope_key: row.try_get("scope_key")?,
                code: row.try_get("code")?,
                subject: row.try_get("subject")?,
            })
        })
        .collect()
}

/// The template digests, by alias, the newest executed approvals covering a
/// report of `election_id` (`None`: the whole event) signed.
#[instrument(skip(hasura_transaction), err)]
pub async fn approved_templates_for(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_id: Option<&str>,
) -> Result<BTreeMap<String, Vec<String>>> {
    let (Ok(tenant_id), Ok(election_event_id)) = (
        Uuid::parse_str(tenant_id),
        Uuid::parse_str(election_event_id),
    ) else {
        return Ok(BTreeMap::new());
    };
    let approvals = executed_approvals(hasura_transaction, tenant_id, election_event_id).await?;
    approved_templates_of(&approvals, election_id)
}

#[cfg(test)]
#[path = "approved_templates_tests.rs"]
mod tests;
