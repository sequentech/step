// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::postgres::tally_provenance::{LegacyTallyFilePolicy, LEGACY_TALLY_FILE_POLICY};
use crate::services::signing::operational_policy::{
    direct_hsm_approval_build, signing_mode, OperationalSigningMode,
};
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::hasura::core::{Document, DocumentAnnotations, SupportMaterial};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use tokio_postgres::row::Row;
use tracing::{info, instrument};
use uuid::Uuid;

pub struct DocumentWrapper(pub Document);

/// Snapshot of documents allowed in the event archive. Secret documents require
/// the worker's validated task-bound grant and password-protected archive.
/// Unknown/uncommitted documents are not allowlisted, including reports being uploaded.
#[instrument(skip_all, err)]
pub async fn get_exportable_document_ids(
    transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    include_voter_secrets: bool,
) -> Result<std::collections::HashSet<String>> {
    let tenant = parse_uuid_v4(tenant_id)?;
    let event = parse_uuid_v4(election_event_id)?;
    // A signed manual-verification PDF is left out by its issuance ledger
    // binding as well as by its editable `purpose` (checked below).
    // The direct-HSM build registers MIRU output on a legacy-p12 tenant; its
    // exclusions are that event's registered artifacts (never NULL there).
    let query = if signing_mode(transaction, tenant).await? == OperationalSigningMode::HsmRequired
        || direct_hsm_approval_build()
    {
        // One READ COMMITTED statement and one classification snapshot:
        // neither a just-committed object nor its registry membership can
        // appear in only half of the export decision.
        "WITH gate AS MATERIALIZED (
             SELECT sequent_backend.operational_miru_export_exclusions($1,$2) AS withheld
         )
         SELECT gate.withheld IS NOT NULL AS inventory_ready, doc.id, doc.annotations
         FROM gate LEFT JOIN LATERAL (
             SELECT d.id,d.annotations FROM sequent_backend.document d
             WHERE d.tenant_id=$1 AND d.election_event_id=$2 AND NOT (d.id=ANY(gate.withheld))
               AND NOT EXISTS(SELECT FROM sequent_backend.manual_verification_issuance i
                              WHERE i.document_id=d.id AND i.request_id IS NOT NULL)
         ) doc ON true"
    } else {
        "SELECT true AS inventory_ready, d.id, d.annotations FROM sequent_backend.document d
         WHERE d.tenant_id=$1 AND d.election_event_id=$2
           AND NOT EXISTS(SELECT FROM sequent_backend.manual_verification_issuance i
                          WHERE i.document_id=d.id AND i.request_id IS NOT NULL)"
    };
    let rows = transaction.query(query, &[&tenant, &event]).await?;
    let mut ids = std::collections::HashSet::new();
    for row in rows {
        if !row.try_get::<_, bool>("inventory_ready")? {
            return Err(anyhow!(
                "Operational MIRU export inventory not yet verified"
            ));
        }
        let Some(id) = row.try_get::<_, Option<Uuid>>("id")? else {
            continue;
        };
        let annotations: Option<serde_json::Value> = row.try_get("annotations")?;
        let access = annotations
            .map(serde_json::from_value::<DocumentAnnotations>)
            .transpose()?;
        // A signed manual-verification document contains a bearer credential for
        // the initiating operator. Not even a secret-inclusive archive transfers it.
        if access.as_ref().and_then(|a| a.purpose)
            == Some(sequent_core::types::hasura::core::DocumentPurpose::SignedManualVerification)
        {
            continue;
        }
        // An archive carrying integration secrets never travels inside
        // another export: its download is gated by `integration-secret-read`.
        if access
            .as_ref()
            .is_some_and(DocumentAnnotations::requires_integration_secret_read)
        {
            continue;
        }
        if include_voter_secrets
            || !access.is_some_and(|value| value.requires_voter_secret_attribute_read())
        {
            ids.insert(id.to_string());
        }
    }
    Ok(ids)
}

impl TryFrom<Row> for DocumentWrapper {
    type Error = anyhow::Error;

    fn try_from(item: Row) -> Result<Self> {
        Ok(DocumentWrapper(Document {
            id: item.try_get::<_, Uuid>("id")?.to_string(),
            tenant_id: item
                .try_get::<_, Option<Uuid>>("tenant_id")?
                .map(|val| val.to_string()),
            election_event_id: item
                .try_get::<_, Option<Uuid>>("election_event_id")?
                .map(|val| val.to_string()),
            name: item.try_get("name")?,
            media_type: item.try_get("media_type")?,
            size: item.try_get("size")?,
            labels: item.try_get("labels")?,
            annotations: item.try_get("annotations")?,
            created_at: item.get("created_at"),
            last_updated_at: item.get("last_updated_at"),
            is_public: item.try_get("is_public")?,
        }))
    }
}

pub struct SupportMaterialDocumentWrapper {
    pub support_material: SupportMaterial,
    pub document: Document,
}

impl TryFrom<Row> for SupportMaterialDocumentWrapper {
    type Error = anyhow::Error;

    fn try_from(row: Row) -> Result<Self> {
        Ok(SupportMaterialDocumentWrapper {
            support_material: SupportMaterial {
                id: row.try_get::<_, Uuid>("support_material_id")?.to_string(),
                created_at: row.get("sm_created_at"),
                last_updated_at: row.get("sm_last_updated_at"),
                kind: row.try_get("kind")?,
                data: row.try_get("data")?,
                tenant_id: row.try_get::<_, Uuid>("tenant_id")?.to_string(),
                election_event_id: row.try_get::<_, Uuid>("election_event_id")?.to_string(),
                labels: row.try_get("sm_labels")?,
                annotations: row.try_get("sm_annotations")?,
                document_id: Some(row.try_get::<_, Uuid>("document_id")?.to_string()),
                is_hidden: row.try_get("is_hidden")?,
            },
            document: Document {
                id: row.try_get::<_, Uuid>("document_id")?.to_string(),
                tenant_id: Some(row.try_get::<_, Uuid>("tenant_id")?.to_string()),
                election_event_id: Some(row.try_get::<_, Uuid>("election_event_id")?.to_string()),
                name: row.try_get("name")?,
                media_type: row.try_get("media_type")?,
                size: row.try_get("size")?,
                labels: row.try_get("doc_labels")?,
                annotations: row.try_get("doc_annotations")?,
                created_at: row.try_get("doc_created_at")?,
                last_updated_at: row.try_get("doc_last_updated_at")?,
                is_public: row.try_get("is_public")?,
            },
        })
    }
}

#[instrument(err, skip(hasura_transaction))]
pub async fn get_document(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: Option<String>,
    document_id: &str,
) -> Result<Option<Document>> {
    let tenant_uuid: uuid::Uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let election_event_uuid: Option<uuid::Uuid> = match election_event_id {
        Some(ref id) if !id.is_empty() => {
            Some(parse_uuid_v4(id).with_context(|| "Error parsing election_event_id as UUID")?)
        }
        _ => None,
    };
    let document_uuid: uuid::Uuid =
        parse_uuid_v4(document_id).with_context(|| "Error parsing document_id as UUID")?;

    let document_statement = hasura_transaction
        .prepare(
            r#"
            SELECT
                *
            FROM "sequent_backend".document
            WHERE
                tenant_id = $1
                AND (election_event_id = $2 OR $2 IS NULL)
                AND id = $3
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &document_statement,
            &[&tenant_uuid, &election_event_uuid, &document_uuid],
        )
        .await
        .map_err(|err| anyhow!("Error running the document query: {err}"))?;

    let documents: Vec<Document> = rows
        .into_iter()
        .map(|row| -> Result<Document> {
            row.try_into()
                .map(|res: DocumentWrapper| -> Document { res.0 })
        })
        .collect::<Result<Vec<Document>>>()
        .with_context(|| "Error converting rows into documents")?;

    Ok(documents.get(0).cloned())
}

/// One server-written row that lists a document: the event it is of, and the
/// election (Post) it names, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentListing {
    pub election_event_id: Uuid,
    pub election_id: Option<Uuid>,
}

/// How the server-written rows classify a document for the Post check.
///
/// LEGACY: [`DocumentPostScope::Unlisted`] is the only class the Post check
/// leaves as it was before it existed. It means that no server-written row
/// of the tenant lists the document id and no tally row references it (a
/// document no tally, Post, signing or initialization record produced, such
/// as an event export, or a tenant document). A lookup error, a listing in
/// another event than the document row's, or a missing tally provenance row
/// never makes a document `Unlisted`: the first two are errors, a listed
/// document with no provenance keeps the Posts its other rows give it, and a
/// tally file no server-written row gives a Post follows
/// [`LEGACY_TALLY_FILE_POLICY`]. `tally_provenance::LegacyTallyPolicy`
/// changes only a render's PDF options, never this class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentPostScope {
    /// No server-written row of the tenant lists the document id, and no
    /// tally row references it.
    Unlisted,
    /// Server-written rows list the document, all of them in the document
    /// row's own event. These are the Posts they name, sorted and once each;
    /// empty when they name none (a PDF of an unlisted report) and the
    /// document is no tally file.
    Posts(Vec<String>),
    /// A legacy tally file ([`LegacyTallyFilePolicy::Restrict`]): a tally
    /// row references it, no server-written row gives it a Post, and its row
    /// is of an event. Only callers who may see every election of the
    /// document row's event get it.
    EventWide,
}

/// Whether a tally row references a document (see
/// [`get_tally_file_reference`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TallyFileReference {
    /// No tally row references the document.
    Unreferenced,
    /// An execution of the tenant, or a results event with no recorded
    /// tally, references the document, and every such row is of the
    /// document row's event.
    Referenced,
    /// A row of another event than the document row's (or any row, when the
    /// document row is of no event) references the document. The document
    /// row's event is editable by admin-user, so this is denied: moving a
    /// legacy file to another event must not change who may read it.
    ReferencedFromAnotherEvent,
}

/// Why the server-written rows that list a document give it no consistent
/// scope. The access check denies the document (403): the document row's
/// event is editable by admin-user, and a document id can be reused in
/// another event, so this is a state a caller can reach, not a server fault.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentScopeError {
    /// The rows that list the document are of more than one event.
    ManyEvents,
    /// The rows that list the document are of one event, and the document
    /// row is of another one, or of none.
    NotTheDocumentsEvent,
    /// A legacy tally file whose document row is of no event.
    TallyFileWithoutEvent,
}

impl std::fmt::Display for DocumentScopeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DocumentScopeError::ManyEvents => {
                write!(f, "The document is listed in more than one election event")
            }
            DocumentScopeError::NotTheDocumentsEvent => {
                write!(f, "The document is not of the election event that lists it")
            }
            DocumentScopeError::TallyFileWithoutEvent => {
                write!(f, "The tally file is of no election event")
            }
        }
    }
}

impl std::error::Error for DocumentScopeError {}

/// The scope of a document whose row is of `document_event_id`, that
/// `listings` list (see [`get_document_listings`]) and that a tally row may
/// reference (`tally_file`): the Posts of the listings, which must all be of
/// the document row's event. A tally file the listings give no Post follows
/// `legacy`; any other document no row lists is `Unlisted`. The tally
/// reference only ever restricts: it never removes a listing's Post.
pub fn document_post_scope(
    document_event_id: Option<&str>,
    listings: &[DocumentListing],
    tally_file: TallyFileReference,
    legacy: LegacyTallyFilePolicy,
) -> std::result::Result<DocumentPostScope, DocumentScopeError> {
    let scope = listed_post_scope(document_event_id, listings)?;
    if tally_file == TallyFileReference::ReferencedFromAnotherEvent {
        return Err(DocumentScopeError::NotTheDocumentsEvent);
    }
    let has_posts = matches!(&scope, DocumentPostScope::Posts(posts) if !posts.is_empty());
    if has_posts || tally_file == TallyFileReference::Unreferenced {
        return Ok(scope);
    }
    match legacy {
        LegacyTallyFilePolicy::Restrict => document_event_id
            .and_then(|id| Uuid::parse_str(id).ok())
            .map(|_| DocumentPostScope::EventWide)
            .ok_or(DocumentScopeError::TallyFileWithoutEvent),
    }
}

/// [`document_post_scope`] from the listings alone.
fn listed_post_scope(
    document_event_id: Option<&str>,
    listings: &[DocumentListing],
) -> std::result::Result<DocumentPostScope, DocumentScopeError> {
    let Some(first) = listings.first() else {
        return Ok(DocumentPostScope::Unlisted);
    };
    let event = first.election_event_id;
    if listings
        .iter()
        .any(|listing| listing.election_event_id != event)
    {
        return Err(DocumentScopeError::ManyEvents);
    }
    let document_event = document_event_id.and_then(|id| Uuid::parse_str(id).ok());
    if document_event != Some(event) {
        return Err(DocumentScopeError::NotTheDocumentsEvent);
    }
    let posts: BTreeSet<Uuid> = listings
        .iter()
        .filter_map(|listing| listing.election_id)
        .collect();
    Ok(DocumentPostScope::Posts(
        posts.iter().map(Uuid::to_string).collect(),
    ))
}

/// The rows that only the server writes and that list `document_id`, in
/// every event of `tenant_id`: the document row's editable event never
/// decides which rows are read. They are the results of a Post (and of its
/// countries and contests), the signing requests and their PDF revisions,
/// released and held reports, and the initialization record. A tally's
/// archive (`results_event.documents`, such as `tar_gz_pdfs`) and the
/// tally's own files (its SQLite and XLSX) hold every Post of that tally, so
/// they list the Posts of its results and those the tally worker recorded it
/// counted (`tally_results_provenance`); they list the document even when
/// they name no Post. The tally and post-tally record each file they store
/// in `tally_document_provenance` (never updated): a file of the whole tally
/// (no `election_id`) is listed with the tally's recorded Posts, and a
/// Post's file with that Post, whatever its results row says later.
///
/// A PDF rendered from a document (`rendered_document_source`, which only
/// the render worker writes) is listed by that row, with the Posts its source
/// was a document of when it was rendered, and by the rows that list its
/// source now.
///
/// The document's editable name, labels and annotations never count, nor
/// does any tally session or execution row: an admin may change them.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_document_listings(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    document_id: &str,
) -> Result<Vec<DocumentListing>> {
    let tenant = Uuid::parse_str(tenant_id).context("Error parsing tenant_id as UUID")?;
    let document = Uuid::parse_str(document_id).context("Error parsing document_id as UUID")?;
    // A results row lists its files as {"pdf": id, "html": id, ...}; any key
    // counts, so a new kind of file is covered too. `documents` that is not
    // an object lists nothing instead of failing the statement.
    let statement = hasura_transaction
        .prepare(
            r#"
            WITH subject AS (
                SELECT $2::uuid AS id
                UNION
                SELECT rs.source_document_id
                FROM sequent_backend.rendered_document_source rs
                WHERE rs.tenant_id = $1 AND rs.document_id = $2
            ),
            subject_text AS (SELECT s.id::text AS id FROM subject s),
            listed AS (
                SELECT r.election_event_id, r.election_id, r.documents
                FROM sequent_backend.results_election r
                WHERE r.tenant_id = $1
                UNION ALL
                SELECT r.election_event_id, r.election_id, r.documents
                FROM sequent_backend.results_election_area r
                WHERE r.tenant_id = $1
                UNION ALL
                SELECT r.election_event_id, r.election_id, r.documents
                FROM sequent_backend.results_contest r
                WHERE r.tenant_id = $1
                UNION ALL
                SELECT r.election_event_id, r.election_id, r.documents
                FROM sequent_backend.results_area_contest r
                WHERE r.tenant_id = $1
            ),
            tally AS (
                SELECT e.election_event_id, e.id AS results_event_id
                FROM sequent_backend.results_event e
                WHERE e.tenant_id = $1
                    AND EXISTS (
                        SELECT 1
                        FROM jsonb_each_text(
                            CASE WHEN jsonb_typeof(e.documents) = 'object'
                                THEN e.documents ELSE '{}'::jsonb END
                        ) f
                        WHERE f.value IN (SELECT t.id FROM subject_text t)
                    )
                UNION
                SELECT d.election_event_id, d.results_event_id
                FROM sequent_backend.tally_document_provenance d
                WHERE d.tenant_id = $1
                    AND d.election_id IS NULL
                    AND d.document_id IN (SELECT s.id FROM subject s)
            )
            SELECT DISTINCT found.election_event_id, found.election_id
            FROM (
                SELECT l.election_event_id, l.election_id
                FROM listed l
                WHERE EXISTS (
                    SELECT 1
                    FROM jsonb_each_text(
                        CASE WHEN jsonb_typeof(l.documents) = 'object'
                            THEN l.documents ELSE '{}'::jsonb END
                    ) f
                    WHERE f.value IN (SELECT t.id FROM subject_text t)
                )
                UNION ALL
                SELECT q.election_event_id, q.election_id
                FROM sequent_backend.signing_request q
                WHERE q.tenant_id = $1
                    AND q.document_id IN (SELECT s.id FROM subject s)
                UNION ALL
                SELECT v.election_event_id, q.election_id
                FROM sequent_backend.signing_document_revision v
                JOIN sequent_backend.signing_request q
                    ON q.tenant_id = v.tenant_id
                    AND q.election_event_id = v.election_event_id
                    AND q.id = v.request_id
                WHERE v.tenant_id = $1
                    AND v.document_id IN (SELECT s.id FROM subject s)
                UNION ALL
                SELECT rr.election_event_id, COALESCE(rr.election_id, q.election_id)
                FROM sequent_backend.signing_report_release rr
                JOIN sequent_backend.signing_request q
                    ON q.tenant_id = rr.tenant_id
                    AND q.election_event_id = rr.election_event_id
                    AND q.id = rr.request_id
                WHERE rr.tenant_id = $1
                    AND (
                        rr.document_id IN (SELECT s.id FROM subject s)
                        OR rr.released_document_id IN (SELECT s.id FROM subject s)
                    )
                UNION ALL
                SELECT h.election_event_id, h.election_id
                FROM sequent_backend.signing_tally_hold h
                WHERE h.tenant_id = $1
                    AND h.base_document_id IN (SELECT s.id FROM subject s)
                UNION ALL
                SELECT i.election_event_id, i.election_id
                FROM sequent_backend.election_initialization i
                WHERE i.tenant_id = $1
                    AND i.document_id IN (SELECT s.id FROM subject s)
                UNION ALL
                SELECT d.election_event_id, d.election_id
                FROM sequent_backend.tally_document_provenance d
                WHERE d.tenant_id = $1
                    AND d.election_id IS NOT NULL
                    AND d.document_id IN (SELECT s.id FROM subject s)
                UNION ALL
                SELECT t.election_event_id, NULL::uuid
                FROM tally t
                UNION ALL
                SELECT r.election_event_id, r.election_id
                FROM sequent_backend.results_election r
                JOIN tally t
                    ON r.election_event_id = t.election_event_id
                    AND r.results_event_id = t.results_event_id
                WHERE r.tenant_id = $1
                UNION ALL
                SELECT p.election_event_id, unnest(p.election_ids)
                FROM sequent_backend.tally_results_provenance p
                JOIN tally t
                    ON p.election_event_id = t.election_event_id
                    AND p.results_event_id = t.results_event_id
                WHERE p.tenant_id = $1
                UNION ALL
                SELECT rs.election_event_id, NULL::uuid
                FROM sequent_backend.rendered_document_source rs
                WHERE rs.tenant_id = $1 AND rs.document_id = $2
                UNION ALL
                SELECT rs.election_event_id, unnest(rs.election_ids)
                FROM sequent_backend.rendered_document_source rs
                WHERE rs.tenant_id = $1 AND rs.document_id = $2
            ) AS found (election_event_id, election_id)
            ORDER BY found.election_event_id, found.election_id
            "#,
        )
        .await?;
    let rows = hasura_transaction
        .query(&statement, &[&tenant, &document])
        .await
        .map_err(|err| anyhow!("Error reading the document's elections: {err}"))?;
    rows.into_iter()
        .map(|row| -> Result<DocumentListing> {
            Ok(DocumentListing {
                election_event_id: row.try_get("election_event_id")?,
                election_id: row.try_get("election_id")?,
            })
        })
        .collect()
}

/// Whether a tally row of `tenant_id` references `document_id`, or the
/// document a PDF of that id was rendered from (`rendered_document_source`):
/// a value of an execution's `documents`, under any key and at any depth,
/// or of the `documents` of a results event the tally worker never recorded
/// (no `tally_results_provenance`). The execution rows are editable by
/// admin-user, so this is read only to restrict a document (see
/// [`LegacyTallyFilePolicy`]), never to open one or to give it a Post. A
/// reference from a row of another event than `document_event_id` (the
/// document row's, also editable) is reported apart, and denies.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_tally_file_reference(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    document_id: &str,
    document_event_id: Option<&str>,
) -> Result<TallyFileReference> {
    let tenant = Uuid::parse_str(tenant_id).context("Error parsing tenant_id as UUID")?;
    let document = Uuid::parse_str(document_id).context("Error parsing document_id as UUID")?;
    // An event that is no UUID matches no row's event: any reference is then
    // from another event, and denies.
    let document_event: Option<Uuid> = document_event_id.and_then(|id| Uuid::parse_str(id).ok());
    // Values are compared in lower case: matching more only restricts more.
    let statement = hasura_transaction
        .prepare(
            r#"
            WITH subject AS (
                SELECT $2::uuid AS id
                UNION
                SELECT rs.source_document_id
                FROM sequent_backend.rendered_document_source rs
                WHERE rs.tenant_id = $1 AND rs.document_id = $2
            ),
            subject_text AS (SELECT s.id::text AS id FROM subject s),
            referencing AS (
                SELECT x.election_event_id
                FROM sequent_backend.tally_session_execution x
                CROSS JOIN LATERAL jsonb_path_query(x.documents, 'strict $.**') v
                WHERE x.tenant_id = $1
                    AND jsonb_typeof(v) = 'string'
                    AND lower(v #>> '{}') IN (SELECT t.id FROM subject_text t)
                UNION ALL
                SELECT e.election_event_id
                FROM sequent_backend.results_event e
                CROSS JOIN LATERAL jsonb_path_query(e.documents, 'strict $.**') v
                WHERE e.tenant_id = $1
                    AND jsonb_typeof(v) = 'string'
                    AND lower(v #>> '{}') IN (SELECT t.id FROM subject_text t)
                    AND NOT EXISTS (
                        SELECT 1
                        FROM sequent_backend.tally_results_provenance p
                        WHERE p.tenant_id = e.tenant_id
                            AND p.election_event_id = e.election_event_id
                            AND p.results_event_id = e.id
                    )
            )
            SELECT
                EXISTS (SELECT 1 FROM referencing) AS referenced,
                EXISTS (
                    SELECT 1
                    FROM referencing r
                    WHERE r.election_event_id IS DISTINCT FROM $3::uuid
                ) AS from_another_event
            "#,
        )
        .await?;
    let row = hasura_transaction
        .query_one(&statement, &[&tenant, &document, &document_event])
        .await
        .map_err(|err| anyhow!("Error reading the document's tally references: {err}"))?;
    let referenced: bool = row.try_get("referenced")?;
    let from_another_event: bool = row.try_get("from_another_event")?;
    Ok(match (referenced, from_another_event) {
        (_, true) => TallyFileReference::ReferencedFromAnotherEvent,
        (true, false) => TallyFileReference::Referenced,
        (false, false) => TallyFileReference::Unreferenced,
    })
}

/// The scope of `document_id`, whose row is of `document_event_id`: the
/// rows that list it are read by tenant and id, in every event of the
/// tenant, and then must all be of the document row's event, and a tally
/// file they give no Post follows [`LEGACY_TALLY_FILE_POLICY`] (see
/// [`document_post_scope`]). The outer error is a failed lookup; the inner
/// one, rows that give the document no consistent scope.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_document_post_scope(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    document_id: &str,
    document_event_id: Option<&str>,
) -> Result<std::result::Result<DocumentPostScope, DocumentScopeError>> {
    let listings = get_document_listings(hasura_transaction, tenant_id, document_id).await?;
    let tally_file = get_tally_file_reference(
        hasura_transaction,
        tenant_id,
        document_id,
        document_event_id,
    )
    .await?;
    Ok(document_post_scope(
        document_event_id,
        &listings,
        tally_file,
        LEGACY_TALLY_FILE_POLICY,
    ))
}

/// The file names of `document_ids`, by id, among the event's documents and
/// the tenant's own, which belong to no event (a candidate's imported image
/// is one of those). A document of another event, and one without a name,
/// is left out.
#[instrument(err, skip(hasura_transaction, document_ids))]
pub async fn get_event_or_tenant_document_names(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    document_ids: &[String],
) -> Result<HashMap<String, String>> {
    let tenant_uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let election_event_uuid = parse_uuid_v4(election_event_id)
        .with_context(|| "Error parsing election_event_id as UUID")?;
    let document_uuids = document_ids
        .iter()
        .map(|id| parse_uuid_v4(id).with_context(|| "Error parsing document_id as UUID"))
        .collect::<Result<Vec<Uuid>>>()?;

    let rows = hasura_transaction
        .query(
            r#"
            SELECT id, name
            FROM "sequent_backend".document
            WHERE
                tenant_id = $1
                AND (election_event_id = $2 OR election_event_id IS NULL)
                AND id = ANY($3)
                AND name IS NOT NULL
            "#,
            &[&tenant_uuid, &election_event_uuid, &document_uuids],
        )
        .await
        .map_err(|err| anyhow!("Error running the document names query: {err}"))?;

    Ok(rows
        .into_iter()
        .map(|row| (row.get::<_, Uuid>(0).to_string(), row.get(1)))
        .collect())
}

#[instrument(err, skip(hasura_transaction, document_ids))]
pub async fn delete_documents(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    document_ids: &[String],
) -> Result<u64> {
    if document_ids.is_empty() {
        return Ok(0);
    }

    let document_ids = document_ids
        .iter()
        .map(|id| parse_uuid_v4(id))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let statement = hasura_transaction
        .prepare(
            r#"
                DELETE FROM sequent_backend.document
                WHERE tenant_id = $1
                  AND election_event_id = $2
                  AND id = ANY($3::uuid[]);
            "#,
        )
        .await?;

    Ok(hasura_transaction
        .execute(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &document_ids,
            ],
        )
        .await?)
}

/// Returns a vector of tuples of the (SupportMaterial, Document)s
/// associated with a given election event.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_support_material_documents(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Option<Vec<(SupportMaterial, Document)>>> {
    let tenant_uuid: uuid::Uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let election_event_uuid: uuid::Uuid = parse_uuid_v4(election_event_id)
        .with_context(|| "Error parsing election_event_id as UUID")?;

    let document_statement = hasura_transaction
        .prepare(
            r#"
            SELECT
                sm.id AS support_material_id,
                sm.kind,
                sm.data,
                sm.labels AS sm_labels,
                sm.annotations AS sm_annotations,
                sm.is_hidden,
                sm.created_at AS sm_created_at,
                sm.last_updated_at AS sm_last_updated_at,
                d.id AS document_id,
                d.tenant_id AS tenant_id,
                d.election_event_id AS election_event_id,
                d.name,
                d.media_type,
                d.size,
                d.labels AS doc_labels,
                d.annotations AS doc_annotations,
                d.is_public,
                d.created_at AS doc_created_at,
                d.last_updated_at AS doc_last_updated_at
            FROM
                "sequent_backend".support_material sm
            JOIN
                "sequent_backend".document d
            ON
                sm.document_id::uuid = d.id
            WHERE
                sm.tenant_id = $1
                AND sm.election_event_id = $2
                AND sm.is_hidden = false
                AND d.tenant_id = sm.tenant_id
                AND d.election_event_id = sm.election_event_id;
            "#,
        )
        .await
        .with_context(|| "Error preparing the get_support_material_documents query")?;

    let rows: Vec<Row> = hasura_transaction
        .query(&document_statement, &[&tenant_uuid, &election_event_uuid])
        .await
        .map_err(|err| anyhow!("Error running the get_support_material_documents query: {err}"))?;
    let documents: Vec<(SupportMaterial, Document)> = rows
        .into_iter()
        .map(|row| -> Result<(SupportMaterial, Document)> {
            row.try_into()
                .map(|res: SupportMaterialDocumentWrapper| (res.support_material, res.document))
        })
        .collect::<Result<Vec<(SupportMaterial, Document)>>>()
        .with_context(|| "Error converting rows into (SupportMaterial, Document)")?;

    Ok(Some(documents))
}

/// Every support material row of an election event, hidden ones included.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_support_materials(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Vec<SupportMaterial>> {
    let tenant_uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let election_event_uuid = parse_uuid_v4(election_event_id)
        .with_context(|| "Error parsing election_event_id as UUID")?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            r#"
            SELECT
                id, created_at, last_updated_at, kind, data, tenant_id,
                election_event_id, labels, annotations, document_id, is_hidden
            FROM "sequent_backend".support_material
            WHERE tenant_id = $1 AND election_event_id = $2
            ORDER BY id;
            "#,
            &[&tenant_uuid, &election_event_uuid],
        )
        .await
        .map_err(|err| anyhow!("Error running the get_support_materials query: {err}"))?;

    rows.into_iter()
        .map(|row| -> Result<SupportMaterial> {
            Ok(SupportMaterial {
                id: row.try_get::<_, Uuid>("id")?.to_string(),
                created_at: row.try_get("created_at")?,
                last_updated_at: row.try_get("last_updated_at")?,
                kind: row.try_get("kind")?,
                data: row.try_get("data")?,
                tenant_id: row.try_get::<_, Uuid>("tenant_id")?.to_string(),
                election_event_id: row.try_get::<_, Uuid>("election_event_id")?.to_string(),
                labels: row.try_get("labels")?,
                annotations: row.try_get("annotations")?,
                document_id: row.try_get("document_id")?,
                is_hidden: row.try_get("is_hidden")?,
            })
        })
        .collect::<Result<Vec<_>>>()
        .with_context(|| "Error converting rows into support materials")
}

#[instrument(err, skip(hasura_transaction))]
pub async fn insert_document(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: Option<String>,
    name: &str,
    media_type: &str,
    size: i64,
    is_public: bool,
    document_id: Option<String>,
) -> Result<Document> {
    insert_document_with_annotations(
        hasura_transaction,
        tenant_id,
        election_event_id,
        name,
        media_type,
        size,
        is_public,
        document_id,
        None,
    )
    .await
}

/// Replaces the annotations of a document of the event. Whether there was
/// such a document.
#[instrument(err, skip(hasura_transaction, annotations))]
pub async fn set_document_annotations(
    hasura_transaction: &Transaction<'_>,
    tenant_id: Uuid,
    election_event_id: Uuid,
    document_id: Uuid,
    annotations: &DocumentAnnotations,
) -> Result<bool> {
    let annotations = serde_json::to_value(annotations)?;
    let updated = hasura_transaction
        .execute(
            r#"
                UPDATE sequent_backend.document
                SET annotations = $4
                WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3
            "#,
            &[&tenant_id, &election_event_id, &document_id, &annotations],
        )
        .await
        .context("Error annotating the document")?;
    Ok(updated == 1)
}

/// A private document row to insert with [`insert_documents`].
#[derive(Debug, Clone, PartialEq)]
pub struct NewDocument {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub election_event_id: Option<Uuid>,
    pub name: String,
    pub media_type: String,
    pub size: i64,
    pub annotations: Option<DocumentAnnotations>,
}

/// Inserts private documents in one statement, as
/// [`insert_document_with_annotations`] does for each one.
#[instrument(err, skip_all, fields(count = documents.len()))]
pub async fn insert_documents(
    hasura_transaction: &Transaction<'_>,
    documents: &[NewDocument],
) -> Result<()> {
    if documents.is_empty() {
        return Ok(());
    }
    let ids: Vec<Uuid> = documents.iter().map(|document| document.id).collect();
    let tenant_ids: Vec<Uuid> = documents
        .iter()
        .map(|document| document.tenant_id)
        .collect();
    let election_event_ids: Vec<Option<Uuid>> = documents
        .iter()
        .map(|document| document.election_event_id)
        .collect();
    let names: Vec<&str> = documents
        .iter()
        .map(|document| document.name.as_str())
        .collect();
    let media_types: Vec<&str> = documents
        .iter()
        .map(|document| document.media_type.as_str())
        .collect();
    let sizes: Vec<i64> = documents.iter().map(|document| document.size).collect();
    let annotations = documents
        .iter()
        .map(|document| {
            document
                .annotations
                .as_ref()
                .map(serde_json::to_value)
                .transpose()
        })
        .collect::<std::result::Result<Vec<Option<Value>>, _>>()?;

    let inserted = hasura_transaction
        .execute(
            r#"
                INSERT INTO sequent_backend.document (
                    id,
                    tenant_id,
                    election_event_id,
                    name,
                    media_type,
                    size,
                    is_public,
                    annotations,
                    created_at
                )
                SELECT
                    id,
                    tenant_id,
                    election_event_id,
                    name,
                    media_type,
                    size,
                    FALSE,
                    annotations,
                    NOW()
                FROM UNNEST(
                    $1::uuid[],
                    $2::uuid[],
                    $3::uuid[],
                    $4::text[],
                    $5::text[],
                    $6::int8[],
                    $7::jsonb[]
                ) AS new_document(
                    id,
                    tenant_id,
                    election_event_id,
                    name,
                    media_type,
                    size,
                    annotations
                );
            "#,
            &[
                &ids,
                &tenant_ids,
                &election_event_ids,
                &names,
                &media_types,
                &sizes,
                &annotations,
            ],
        )
        .await
        .context("Error inserting the documents")?;
    if inserted != documents.len() as u64 {
        return Err(anyhow!(
            "Inserted {inserted} documents instead of {}",
            documents.len()
        ));
    }
    Ok(())
}

#[instrument(err, skip(hasura_transaction, annotations))]
pub async fn insert_document_with_annotations(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: Option<String>,
    name: &str,
    media_type: &str,
    size: i64,
    is_public: bool,
    document_id: Option<String>,
    annotations: Option<&DocumentAnnotations>,
) -> Result<Document> {
    let document_uuid: uuid::Uuid = document_id
        .map(|id| parse_uuid_v4(&id))
        .unwrap_or(Ok(Uuid::new_v4()))?;
    let election_event_uuid: Option<uuid::Uuid> =
        election_event_id.map(|id| parse_uuid_v4(&id)).transpose()?;
    let annotations = annotations.map(serde_json::to_value).transpose()?;

    let statement = hasura_transaction
        .prepare(
            r#"
                INSERT INTO
                    sequent_backend.document
                (
                    id,
                    tenant_id,
                    election_event_id,
                    name,
                    media_type,
                    size,
                    is_public,
                    annotations,
                    created_at
                )
                VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6,
                    $7,
                    $8,
                    NOW()
                )
                RETURNING
                    id,
                    tenant_id,
                    election_event_id,
                    name,
                    media_type,
                    size,
                    labels,
                    annotations,
                    created_at,
                    last_updated_at,
                    is_public;
            "#,
        )
        .await?;
    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &document_uuid,
                &parse_uuid_v4(tenant_id)?,
                &election_event_uuid,
                &name,
                &media_type,
                &size,
                &is_public,
                &annotations,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error inserting document: {}", err))?;

    let documents: Vec<Document> = rows
        .into_iter()
        .map(|row| -> Result<Document> {
            row.try_into()
                .map(|res: DocumentWrapper| -> Document { res.0 })
        })
        .collect::<Result<Vec<Document>>>()
        .with_context(|| "Error converting rows into documents")?;

    documents
        .get(0)
        .map(|val| val.clone())
        .ok_or(anyhow!("Row not inserted"))
}

/// Insert the support materials a bundle carries.
///
/// Their *files* have always imported — `export_S3_files/` members become
/// `document` rows through `process_s3_file` — and without these rows those
/// uploads are orphans: the documents exist, the tab is empty, and nothing says
/// why. See `engineering/how-a-support-material-travels-in-a-bundle` in beyond.
///
/// Ids, tenant and event have already been remapped by `replace_ids`, so they are
/// written as given. `document_id` is deliberately **not** a foreign-key insert
/// here: the document row is created later, when the archive member is processed,
/// and the column carries the identifier the replacement map guarantees will exist.
#[instrument(err, skip(hasura_transaction, materials))]
pub async fn insert_support_materials(
    hasura_transaction: &Transaction<'_>,
    materials: &[SupportMaterial],
) -> Result<()> {
    if materials.is_empty() {
        return Ok(());
    }

    let statement = hasura_transaction
        .prepare(
            r#"
                INSERT INTO
                    sequent_backend.support_material
                (
                    id,
                    tenant_id,
                    election_event_id,
                    document_id,
                    kind,
                    data,
                    labels,
                    annotations,
                    is_hidden,
                    created_at,
                    last_updated_at
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, NOW(), NOW());
            "#,
        )
        .await
        .with_context(|| "Error preparing the insert_support_materials query")?;

    for material in materials {
        let id = parse_uuid_v4(&material.id)
            .with_context(|| format!("Error parsing support material id {}", material.id))?;
        let tenant_id = parse_uuid_v4(&material.tenant_id)
            .with_context(|| "Error parsing support material tenant_id")?;
        let election_event_id = parse_uuid_v4(&material.election_event_id)
            .with_context(|| "Error parsing support material election_event_id")?;
        // The column is `text`, so the validated identifier is bound as a string.
        let document_id = material
            .document_id
            .as_deref()
            .map(|id| parse_uuid_v4(id).map(|uuid| uuid.to_string()))
            .transpose()
            .with_context(|| "Error parsing support material document_id")?;

        hasura_transaction
            .execute(
                &statement,
                &[
                    &id,
                    &tenant_id,
                    &election_event_id,
                    &document_id,
                    &material.kind,
                    &material.data,
                    &material.labels,
                    &material.annotations,
                    &material.is_hidden.unwrap_or(false),
                ],
            )
            .await
            .with_context(|| format!("Error inserting support material {}", material.id))?;
    }

    Ok(())
}

#[cfg(test)]
mod document_post_scope_tests {
    use super::*;

    const EVENT: &str = "6f1c1b5e-8f0a-4d1e-9a51-0c3f6a2b7d10";
    const OTHER_EVENT: &str = "0b7e3c2a-5d4f-4e8a-b1c9-7f2d6e5a4b30";
    const NORTH: &str = "3d2a9c41-7b6e-4f10-8c5d-2e9f1a0b6c70";
    const SOUTH: &str = "9e4b7d20-1c3a-4f5e-a6b8-5d0c2f7e9a40";

    fn listing(event: &str, election: Option<&str>) -> DocumentListing {
        DocumentListing {
            election_event_id: Uuid::parse_str(event).expect("a UUID"),
            election_id: election.map(|id| Uuid::parse_str(id).expect("a UUID")),
        }
    }

    /// The scope of a document no tally row references.
    fn document_post_scope(
        event: Option<&str>,
        listings: &[DocumentListing],
    ) -> std::result::Result<DocumentPostScope, DocumentScopeError> {
        scope_of(event, listings, TallyFileReference::Unreferenced)
    }

    fn scope_of(
        document_event_id: Option<&str>,
        listings: &[DocumentListing],
        tally_file: TallyFileReference,
    ) -> std::result::Result<DocumentPostScope, DocumentScopeError> {
        super::document_post_scope(
            document_event_id,
            listings,
            tally_file,
            LegacyTallyFilePolicy::Restrict,
        )
    }

    #[test]
    fn a_document_no_row_lists_is_unlisted_in_any_event() {
        for document_event in [None, Some(EVENT), Some(OTHER_EVENT)] {
            assert_eq!(
                document_post_scope(document_event, &[]),
                Ok(DocumentPostScope::Unlisted)
            );
        }
    }

    #[test]
    fn a_listed_document_gets_its_rows_posts_once_each() {
        let listings = [
            listing(EVENT, Some(SOUTH)),
            listing(EVENT, None),
            listing(EVENT, Some(NORTH)),
            listing(EVENT, Some(SOUTH)),
        ];
        let mut posts = vec![NORTH.to_string(), SOUTH.to_string()];
        posts.sort();
        assert_eq!(
            document_post_scope(Some(EVENT), &listings),
            Ok(DocumentPostScope::Posts(posts))
        );
        let upper = EVENT.to_uppercase();
        assert_eq!(
            document_post_scope(Some(upper.as_str()), &[listing(EVENT, None)]),
            Ok(DocumentPostScope::Posts(vec![]))
        );
    }

    #[test]
    fn a_listed_document_outside_its_rows_event_is_inconsistent() {
        let listings = [listing(EVENT, Some(NORTH))];
        for document_event in [None, Some(OTHER_EVENT), Some("not-a-uuid")] {
            assert_eq!(
                document_post_scope(document_event, &listings),
                Err(DocumentScopeError::NotTheDocumentsEvent)
            );
        }
    }

    #[test]
    fn a_document_listed_in_two_events_is_inconsistent() {
        let listings = [listing(EVENT, Some(NORTH)), listing(OTHER_EVENT, None)];
        for document_event in [None, Some(EVENT), Some(OTHER_EVENT)] {
            assert_eq!(
                document_post_scope(document_event, &listings),
                Err(DocumentScopeError::ManyEvents)
            );
        }
    }

    #[test]
    fn the_legacy_tally_file_policy_restricts() {
        assert_eq!(LEGACY_TALLY_FILE_POLICY, LegacyTallyFilePolicy::Restrict);
    }

    #[test]
    fn a_tally_file_no_row_gives_a_post_is_event_wide() {
        for listings in [&[][..], &[listing(EVENT, None)][..]] {
            assert_eq!(
                scope_of(Some(EVENT), listings, TallyFileReference::Referenced),
                Ok(DocumentPostScope::EventWide)
            );
        }
    }

    #[test]
    fn a_reference_from_another_event_is_denied_whatever_the_listings() {
        // Listings consistent with the document row's event, with no Post,
        // a Post, or none at all: a reference from another event denies.
        let posts = [listing(EVENT, Some(NORTH))];
        let no_post = [listing(EVENT, None)];
        for listings in [&[][..], &no_post[..], &posts[..]] {
            assert_eq!(
                scope_of(
                    Some(EVENT),
                    listings,
                    TallyFileReference::ReferencedFromAnotherEvent
                ),
                Err(DocumentScopeError::NotTheDocumentsEvent)
            );
        }
    }

    #[test]
    fn a_tally_file_of_no_event_is_refused() {
        for document_event in [None, Some("not-a-uuid")] {
            assert_eq!(
                scope_of(document_event, &[], TallyFileReference::Referenced),
                Err(DocumentScopeError::TallyFileWithoutEvent)
            );
        }
    }

    #[test]
    fn a_tally_reference_never_removes_a_listed_post() {
        let listings = [listing(EVENT, None), listing(EVENT, Some(NORTH))];
        for reference in [
            TallyFileReference::Referenced,
            TallyFileReference::Unreferenced,
        ] {
            assert_eq!(
                scope_of(Some(EVENT), &listings, reference),
                Ok(DocumentPostScope::Posts(vec![NORTH.to_string()]))
            );
        }
    }

    #[test]
    fn a_tally_reference_never_hides_an_inconsistent_listing() {
        let referenced = TallyFileReference::Referenced;
        let listings = [listing(EVENT, Some(NORTH))];
        assert_eq!(
            scope_of(Some(OTHER_EVENT), &listings, referenced),
            Err(DocumentScopeError::NotTheDocumentsEvent)
        );
        let listings = [listing(EVENT, None), listing(OTHER_EVENT, None)];
        assert_eq!(
            scope_of(Some(EVENT), &listings, referenced),
            Err(DocumentScopeError::ManyEvents)
        );
    }

    #[test]
    fn an_unreferenced_document_keeps_its_scope() {
        assert_eq!(
            document_post_scope(Some(EVENT), &[listing(EVENT, None)]),
            Ok(DocumentPostScope::Posts(vec![]))
        );
        assert_eq!(
            document_post_scope(None, &[]),
            Ok(DocumentPostScope::Unlisted)
        );
    }
}
