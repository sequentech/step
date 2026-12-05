// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! VVPAT (meta#15669): generating a tally's Voter Verified Paper Audit Trail
//! slips is a protected action. With its rule `Required` the Results →
//! Actions download waits for the signers (the inspectors; one in the
//! COMELEC profile), and the slips are generated when the last signature
//! arrives; the task offers the document to download.
use super::{gate, subject_of};
use crate::postgres::signing::SigningRequestRow;
use crate::services::signing::guard::{GuardOutcome, GuardRequest, RequestScope};
use crate::services::signing::{SigningCaller, SigningError, SigningResult};
use crate::tasks::generate_template::{generate_template_document, EGenerateTemplate};
use anyhow::Result;
use deadpool_postgres::Transaction;
use sequent_core::signing::SigningAction;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

pub const ACTION: SigningAction = SigningAction::GenerateVvpat;

/// What the signers approve: the tally and the scope of the slips. An
/// empty Post is All Posts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subject {
    pub tally_session_id: String,
    pub election_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
}

impl Subject {
    /// One waiting request per tally, Post (or All Posts) and country.
    pub fn key(&self) -> String {
        format!(
            "vvpat|{}|{}|{}",
            self.tally_session_id,
            if self.election_id.trim().is_empty() {
                "all-posts"
            } else {
                self.election_id.as_str()
            },
            self.country.as_deref().unwrap_or("")
        )
    }
}

fn parts(input: &EGenerateTemplate) -> Option<(String, Subject)> {
    match input {
        EGenerateTemplate::Vvpat {
            election_event_id,
            election_id,
            tally_session_id,
            country,
        } => Some((
            election_event_id.clone(),
            Subject {
                tally_session_id: tally_session_id.clone(),
                election_id: election_id.clone(),
                country: country.clone(),
            },
        )),
        _ => None,
    }
}

/// `Proceed` when VVPAT needs no signatures (or `input` is not VVPAT),
/// else the signing request the download waits for.
pub async fn start(
    hasura_transaction: &Transaction<'_>,
    caller: &SigningCaller,
    tenant_id: &str,
    input: &EGenerateTemplate,
) -> SigningResult<GuardOutcome> {
    let Some((election_event_id, subject)) = parts(input) else {
        return Ok(GuardOutcome::Proceed);
    };
    let (Ok(tenant_id), Ok(election_event_id)) = (
        Uuid::parse_str(tenant_id),
        Uuid::parse_str(&election_event_id),
    ) else {
        return Err(SigningError::bad_input("The event id is not a UUID."));
    };
    gate(
        hasura_transaction,
        caller,
        ACTION,
        tenant_id,
        election_event_id,
        || async move {
            Ok(GuardRequest {
                action: ACTION,
                scope: RequestScope {
                    tenant_id,
                    election_event_id,
                    election_id: None,
                    area_id: None,
                    trustee_id: None,
                    subject_key: Some(subject.key()),
                },
                subject: serde_json::to_value(&subject).map_err(anyhow::Error::from)?,
                document: None,
                config_revision: None,
            })
        },
    )
    .await
}

/// The signed action's effect: generates the slips the signers approved.
pub async fn generate(
    hasura_transaction: &Transaction<'_>,
    request: &SigningRequestRow,
) -> Result<Value> {
    let subject: Subject = subject_of(request)?;
    let document_id = Uuid::new_v4().to_string();
    let input = EGenerateTemplate::Vvpat {
        election_event_id: request.election_event_id.to_string(),
        election_id: subject.election_id,
        tally_session_id: subject.tally_session_id,
        country: subject.country,
    };
    generate_template_document(
        hasura_transaction,
        &request.tenant_id.to_string(),
        &document_id,
        &input,
    )
    .await?;
    Ok(json!({ "document_id": document_id, "protected": false }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_subject_names_the_scope() {
        let post = Subject {
            tally_session_id: "t".into(),
            election_id: "p".into(),
            country: None,
        };
        let all = Subject {
            election_id: "".into(),
            ..post.clone()
        };
        let country = Subject {
            country: Some("Japan".into()),
            ..all.clone()
        };
        assert_eq!(post.key(), "vvpat|t|p|");
        assert_eq!(all.key(), "vvpat|t|all-posts|");
        assert_eq!(country.key(), "vvpat|t|all-posts|Japan");
        // A subject without a country keeps its canonical form.
        assert_eq!(
            serde_json::to_value(&post).unwrap(),
            json!({"tally_session_id": "t", "election_id": "p"})
        );
    }

    #[test]
    fn vvpat_is_a_results_action_signed_by_its_own_permission() {
        use sequent_core::types::permissions::Permissions;
        assert_eq!(ACTION.to_string(), "generate-vvpat");
        assert_eq!(ACTION.sign_permission(), Permissions::SIGN_GENERATE_VVPAT);
        assert!(super::super::ACTIONS.contains(&ACTION));
    }
}
