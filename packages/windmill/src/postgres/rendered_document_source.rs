// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The document a rendered PDF was made from, and the tally session a
//! render is bound to, read and written only by the server
//! (`sequent_backend.rendered_document_source`, which Hasura does not
//! track). A PDF is a document of its source's Posts; its editable name,
//! labels, annotations and media type never decide that.

use crate::postgres::document::get_document_election_ids;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use std::fmt;
use tracing::instrument;
use uuid::Uuid;

/// Why a render's requested tally session is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TallyBindingError {
    /// The requested id is not a UUID.
    InvalidId,
    /// No server row binds the document to the requested tally session.
    NotTheDocuments(String),
}

impl fmt::Display for TallyBindingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TallyBindingError::InvalidId => write!(f, "Invalid tally session id"),
            TallyBindingError::NotTheDocuments(id) => {
                write!(f, "Tally session {id} is not the document's")
            }
        }
    }
}

impl std::error::Error for TallyBindingError {}

/// The tally session a render may use: none when none is requested, else
/// the requested one only when it is among the sessions the server's rows
/// bind the document to (`derived`), as those rows spell it.
pub fn bound_tally_session(
    requested: Option<&str>,
    derived: &[String],
) -> Result<Option<String>, TallyBindingError> {
    let Some(requested) = requested else {
        return Ok(None);
    };
    let id = Uuid::parse_str(requested).map_err(|_| TallyBindingError::InvalidId)?;
    derived
        .iter()
        .find(|session| Uuid::parse_str(session).ok() == Some(id))
        .cloned()
        .map(Some)
        .ok_or_else(|| TallyBindingError::NotTheDocuments(id.to_string()))
}

/// The tally sessions whose results list `document_id`, read from the rows
/// that only the server writes: the results events that list it (directly,
/// through a Post's, country's or contest's results row, a held tally
/// report or a released one), the executions of those results events or
/// whose own files list it, and the initialization record that names it.
/// A rendered PDF has its source's sessions. Every row is of `tenant_id`
/// and `election_event_id`, the document's own. Empty for a document that
/// no tally lists.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_document_tally_session_ids(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    document_id: &str,
) -> Result<Vec<String>> {
    let tenant = Uuid::parse_str(tenant_id).context("Error parsing tenant_id as UUID")?;
    let event =
        Uuid::parse_str(election_event_id).context("Error parsing election_event_id as UUID")?;
    let document = Uuid::parse_str(document_id).context("Error parsing document_id as UUID")?;
    let statement = hasura_transaction
        .prepare(
            r#"
            WITH subject AS (
                SELECT $3::uuid AS id
                UNION
                SELECT rs.source_document_id
                FROM sequent_backend.rendered_document_source rs
                WHERE rs.tenant_id = $1 AND rs.election_event_id = $2
                    AND rs.document_id = $3
            ),
            subject_text AS (SELECT s.id::text AS id FROM subject s),
            listed AS (
                SELECT r.results_event_id, r.documents
                FROM sequent_backend.results_election r
                WHERE r.tenant_id = $1 AND r.election_event_id = $2
                UNION ALL
                SELECT r.results_event_id, r.documents
                FROM sequent_backend.results_election_area r
                WHERE r.tenant_id = $1 AND r.election_event_id = $2
                UNION ALL
                SELECT r.results_event_id, r.documents
                FROM sequent_backend.results_contest r
                WHERE r.tenant_id = $1 AND r.election_event_id = $2
                UNION ALL
                SELECT r.results_event_id, r.documents
                FROM sequent_backend.results_area_contest r
                WHERE r.tenant_id = $1 AND r.election_event_id = $2
                UNION ALL
                SELECT e.id, e.documents
                FROM sequent_backend.results_event e
                WHERE e.tenant_id = $1 AND e.election_event_id = $2
            ),
            results_events AS (
                SELECT l.results_event_id AS id
                FROM listed l
                WHERE EXISTS (
                    SELECT 1
                    FROM jsonb_each_text(
                        CASE WHEN jsonb_typeof(l.documents) = 'object'
                            THEN l.documents ELSE '{}'::jsonb END
                    ) f
                    WHERE f.value IN (SELECT t.id FROM subject_text t)
                )
                UNION
                SELECT h.results_event_id
                FROM sequent_backend.signing_tally_hold h
                WHERE h.tenant_id = $1 AND h.election_event_id = $2
                    AND h.base_document_id IN (SELECT s.id FROM subject s)
                UNION
                SELECT rr.results_event_id
                FROM sequent_backend.signing_report_release rr
                WHERE rr.tenant_id = $1 AND rr.election_event_id = $2
                    AND rr.results_event_id IS NOT NULL
                    AND (
                        rr.document_id IN (SELECT s.id FROM subject s)
                        OR rr.released_document_id IN (SELECT s.id FROM subject s)
                    )
            )
            SELECT DISTINCT found.tally_session_id
            FROM (
                SELECT x.tally_session_id
                FROM sequent_backend.tally_session_execution x
                WHERE x.tenant_id = $1 AND x.election_event_id = $2
                    AND (
                        x.results_event_id IN (SELECT r.id FROM results_events r)
                        OR EXISTS (
                            SELECT 1
                            FROM jsonb_each_text(
                                CASE WHEN jsonb_typeof(x.documents) = 'object'
                                    THEN x.documents ELSE '{}'::jsonb END
                            ) f
                            WHERE f.value IN (SELECT t.id FROM subject_text t)
                        )
                    )
                UNION ALL
                SELECT i.tally_session_id
                FROM sequent_backend.election_initialization i
                WHERE i.tenant_id = $1 AND i.election_event_id = $2
                    AND i.document_id IN (SELECT s.id FROM subject s)
                UNION ALL
                SELECT rs.tally_session_id
                FROM sequent_backend.rendered_document_source rs
                WHERE rs.tenant_id = $1 AND rs.election_event_id = $2
                    AND rs.document_id = $3
            ) found
            WHERE found.tally_session_id IS NOT NULL
            "#,
        )
        .await?;
    let rows = hasura_transaction
        .query(&statement, &[&tenant, &event, &document])
        .await
        .map_err(|err| anyhow!("Error reading the document's tally sessions: {err}"))?;
    rows.into_iter()
        .map(|row| -> Result<String> {
            let tally_session_id: Uuid = row.try_get("tally_session_id")?;
            Ok(tally_session_id.to_string())
        })
        .collect()
}

/// Records that `document_id` was rendered from `source_document_id` under
/// `tally_session_id` (already bound with [`bound_tally_session`]), with the
/// Posts the source is a document of now, so the rendering keeps them even
/// once the source is gone. Both documents must be of `tenant_id` and
/// `election_event_id`; otherwise nothing is written and it fails, which
/// rolls the rendering back with the caller's transaction.
#[instrument(err, skip(hasura_transaction))]
pub async fn record_rendered_document_source(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    document_id: &str,
    source_document_id: &str,
    tally_session_id: Option<&str>,
) -> Result<()> {
    let tenant = Uuid::parse_str(tenant_id).context("Error parsing tenant_id as UUID")?;
    let event =
        Uuid::parse_str(election_event_id).context("Error parsing election_event_id as UUID")?;
    let document = Uuid::parse_str(document_id).context("Error parsing document_id as UUID")?;
    let source = Uuid::parse_str(source_document_id)
        .context("Error parsing source_document_id as UUID")?;
    let tally_session = tally_session_id
        .map(Uuid::parse_str)
        .transpose()
        .context("Error parsing tally_session_id as UUID")?;
    let election_ids = get_document_election_ids(
        hasura_transaction,
        tenant_id,
        election_event_id,
        source_document_id,
    )
    .await?
    .iter()
    .map(|id| Uuid::parse_str(id).context("Error parsing election_id as UUID"))
    .collect::<Result<Vec<Uuid>>>()?;

    let recorded = hasura_transaction
        .query_opt(
            r#"
            INSERT INTO sequent_backend.rendered_document_source
                (document_id, tenant_id, election_event_id, source_document_id,
                 tally_session_id, election_ids)
            SELECT o.id, o.tenant_id, o.election_event_id, s.id, $5::uuid, $6::uuid[]
            FROM sequent_backend.document o
            JOIN sequent_backend.document s
                ON s.tenant_id = o.tenant_id
                AND s.election_event_id = o.election_event_id
                AND s.id = $4
            WHERE o.tenant_id = $1 AND o.election_event_id = $2 AND o.id = $3
            RETURNING document_id
            "#,
            &[
                &tenant,
                &event,
                &document,
                &source,
                &tally_session,
                &election_ids,
            ],
        )
        .await
        .context("Error recording the rendered document's source")?;
    match recorded {
        Some(_) => Ok(()),
        None => Err(anyhow!(
            "The rendered document and its source are not of the same event"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION: &str = "6f1c1b5e-8f0a-4d1e-9a51-0c3f6a2b7d10";
    const OTHER: &str = "0b7e3c2a-5d4f-4e8a-b1c9-7f2d6e5a4b30";

    #[test]
    fn no_requested_session_renders_without_one() {
        assert_eq!(bound_tally_session(None, &[]), Ok(None));
        assert_eq!(bound_tally_session(None, &[SESSION.to_string()]), Ok(None));
    }

    #[test]
    fn the_documents_own_session_is_bound_as_the_server_spells_it() {
        let derived = vec![OTHER.to_string(), SESSION.to_string()];
        assert_eq!(
            bound_tally_session(Some(SESSION), &derived),
            Ok(Some(SESSION.to_string()))
        );
        assert_eq!(
            bound_tally_session(Some(&SESSION.to_uppercase()), &derived),
            Ok(Some(SESSION.to_string()))
        );
    }

    #[test]
    fn a_session_that_is_not_the_documents_is_refused() {
        assert_eq!(
            bound_tally_session(Some(OTHER), &[SESSION.to_string()]),
            Err(TallyBindingError::NotTheDocuments(OTHER.to_string()))
        );
        assert_eq!(
            bound_tally_session(Some(SESSION), &[]),
            Err(TallyBindingError::NotTheDocuments(SESSION.to_string()))
        );
    }

    #[test]
    fn a_session_id_that_is_no_uuid_is_refused() {
        for requested in ["tally-session", "", "not-a-uuid"] {
            assert_eq!(
                bound_tally_session(Some(requested), &[SESSION.to_string()]),
                Err(TallyBindingError::InvalidId),
                "{requested}"
            );
        }
    }

    #[test]
    fn the_refusals_read_as_the_route_answers_them() {
        assert_eq!(
            TallyBindingError::InvalidId.to_string(),
            "Invalid tally session id"
        );
        assert_eq!(
            TallyBindingError::NotTheDocuments(SESSION.to_string()).to_string(),
            format!("Tally session {SESSION} is not the document's")
        );
    }
}
