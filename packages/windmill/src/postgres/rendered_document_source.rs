// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The document a rendered PDF was made from, and the tally a render was
//! bound to, read and written only by the server
//! (`sequent_backend.rendered_document_source`, which Hasura does not
//! track). A PDF is a document of its source's Posts; its editable name,
//! labels, annotations and media type never decide that. The tally a render
//! is bound to is read with `tally_provenance::get_document_tally_bindings`.

use crate::postgres::document::{get_document_post_scope, DocumentPostScope};
use crate::postgres::tally_provenance::TallyBinding;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use tracing::instrument;
use uuid::Uuid;

/// Records that `document_id` was rendered from `source_document_id` with
/// `tally` (already bound with
/// [`bound_tally`](crate::postgres::tally_provenance::bound_tally)), with the
/// Posts the source is a document of now, so the rendering keeps them even
/// once the source is gone. The rows that list the source are read by tenant
/// and id, in every event, and must all be of `election_event_id`. Both
/// documents must be of `tenant_id` and `election_event_id`, and `tally`
/// must be a results event the tally worker recorded for its session;
/// otherwise nothing is written and it fails, which rolls the rendering back
/// with the caller's transaction.
#[instrument(err, skip(hasura_transaction))]
pub async fn record_rendered_document_source(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    document_id: &str,
    source_document_id: &str,
    tally: Option<&TallyBinding>,
) -> Result<()> {
    let tenant = Uuid::parse_str(tenant_id).context("Error parsing tenant_id as UUID")?;
    let event =
        Uuid::parse_str(election_event_id).context("Error parsing election_event_id as UUID")?;
    let document = Uuid::parse_str(document_id).context("Error parsing document_id as UUID")?;
    let source = Uuid::parse_str(source_document_id)
        .context("Error parsing source_document_id as UUID")?;
    let tally_session = tally
        .map(|tally| Uuid::parse_str(&tally.tally_session_id))
        .transpose()
        .context("Error parsing tally_session_id as UUID")?;
    let results_event = tally
        .map(|tally| Uuid::parse_str(&tally.results_event_id))
        .transpose()
        .context("Error parsing results_event_id as UUID")?;
    let source_posts = match get_document_post_scope(
        hasura_transaction,
        tenant_id,
        source_document_id,
        Some(election_event_id),
    )
    .await??
    {
        DocumentPostScope::Unlisted => Vec::new(),
        DocumentPostScope::Posts(election_ids) => election_ids,
        // A legacy tally file has no Posts to copy. Its PDF stays event-wide
        // while a tally row references the source, as the source does.
        DocumentPostScope::EventWide => Vec::new(),
    };
    let election_ids = source_posts
        .iter()
        .map(|id| Uuid::parse_str(id).context("Error parsing election_id as UUID"))
        .collect::<Result<Vec<Uuid>>>()?;

    let recorded = hasura_transaction
        .query_opt(
            r#"
            INSERT INTO sequent_backend.rendered_document_source
                (document_id, tenant_id, election_event_id, source_document_id,
                 tally_session_id, results_event_id, election_ids)
            SELECT o.id, o.tenant_id, o.election_event_id, s.id, $5::uuid,
                $6::uuid, $7::uuid[]
            FROM sequent_backend.document o
            JOIN sequent_backend.document s
                ON s.tenant_id = o.tenant_id
                AND s.election_event_id = o.election_event_id
                AND s.id = $4
            WHERE o.tenant_id = $1 AND o.election_event_id = $2 AND o.id = $3
                AND (
                    ($5::uuid IS NULL AND $6::uuid IS NULL)
                    OR EXISTS (
                        SELECT 1
                        FROM sequent_backend.tally_results_provenance p
                        WHERE p.tenant_id = o.tenant_id
                            AND p.election_event_id = o.election_event_id
                            AND p.results_event_id = $6::uuid
                            AND p.tally_session_id = $5::uuid
                    )
                )
            RETURNING document_id
            "#,
            &[
                &tenant,
                &event,
                &document,
                &source,
                &tally_session,
                &results_event,
                &election_ids,
            ],
        )
        .await
        .context("Error recording the rendered document's source")?;
    match recorded {
        Some(_) => Ok(()),
        None => Err(anyhow!(
            "The rendered document, its source and its tally are not of the same event"
        )),
    }
}
