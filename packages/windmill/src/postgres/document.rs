// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::signing::operational_policy::{
    direct_hsm_approval_build, signing_mode, OperationalSigningMode,
};
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::hasura::core::{Document, DocumentAnnotations, SupportMaterial};
use std::collections::HashMap;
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

/// The elections (Posts) whose documents `document_id` is, read from the rows
/// that only the server writes and that reference the document: the results of
/// a Post (and of its countries and contests), the signing requests and their
/// PDF revisions, released and held reports, and the initialization record.
/// A tally's archive (`results_event.documents`, such as `tar_gz_pdfs`) and
/// the tally's own files (its SQLite and XLSX, recorded by the tally worker
/// in `tally_document_provenance`) hold every Post of that tally, so they
/// count as documents of each: the Posts of its results and those the tally
/// worker recorded it counted (`tally_results_provenance`), so a Post with
/// no results row still counts.
///
/// A PDF rendered from a document (`rendered_document_source`, which only
/// the render worker writes) is a document of its source's Posts: those the
/// source is a document of now, and those it was when it was rendered.
///
/// Every row is of `tenant_id` and `election_event_id`, which are the
/// document's own, never a request's, except the records of the document
/// itself (its tally file and rendered source rows): those count in any
/// event of the tenant, so a document moved to another event keeps Posts
/// that are no elections of it, and the check fails closed. Empty for a
/// document of the tenant, or of the event that no tally or Post lists.
/// The document's editable name, labels and annotations never count, nor
/// does any tally session or execution row: an admin may change them. A
/// legacy tally file that only those rows list is a document of no Post
/// (see `tally_provenance::LegacyTallyPolicy`).
#[instrument(err, skip(hasura_transaction))]
pub async fn get_document_election_ids(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    document_id: &str,
) -> Result<Vec<String>> {
    let tenant = Uuid::parse_str(tenant_id).context("Error parsing tenant_id as UUID")?;
    let event =
        Uuid::parse_str(election_event_id).context("Error parsing election_event_id as UUID")?;
    let document = Uuid::parse_str(document_id).context("Error parsing document_id as UUID")?;
    // A results row lists its files as {"pdf": id, "html": id, ...}; any key
    // counts, so a new kind of file is covered too. `documents` that is not
    // an object lists nothing instead of failing the statement.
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
                SELECT r.election_id, r.documents
                FROM sequent_backend.results_election r
                WHERE r.tenant_id = $1 AND r.election_event_id = $2
                UNION ALL
                SELECT r.election_id, r.documents
                FROM sequent_backend.results_election_area r
                WHERE r.tenant_id = $1 AND r.election_event_id = $2
                UNION ALL
                SELECT r.election_id, r.documents
                FROM sequent_backend.results_contest r
                WHERE r.tenant_id = $1 AND r.election_event_id = $2
                UNION ALL
                SELECT r.election_id, r.documents
                FROM sequent_backend.results_area_contest r
                WHERE r.tenant_id = $1 AND r.election_event_id = $2
            ),
            tally_archive AS (
                SELECT e.id
                FROM sequent_backend.results_event e
                WHERE e.tenant_id = $1 AND e.election_event_id = $2
                    AND EXISTS (
                        SELECT 1
                        FROM jsonb_each_text(
                            CASE WHEN jsonb_typeof(e.documents) = 'object'
                                THEN e.documents ELSE '{}'::jsonb END
                        ) f
                        WHERE f.value IN (SELECT t.id FROM subject_text t)
                    )
            ),
            tally_file AS (
                SELECT d.tenant_id, d.election_event_id, d.results_event_id
                FROM sequent_backend.tally_document_provenance d
                WHERE d.tenant_id = $1
                    AND d.document_id IN (SELECT s.id FROM subject s)
            )
            SELECT DISTINCT found.election_id
            FROM (
                SELECT l.election_id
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
                SELECT q.election_id
                FROM sequent_backend.signing_request q
                WHERE q.tenant_id = $1 AND q.election_event_id = $2
                    AND q.document_id IN (SELECT s.id FROM subject s)
                UNION ALL
                SELECT q.election_id
                FROM sequent_backend.signing_document_revision v
                JOIN sequent_backend.signing_request q
                    ON q.tenant_id = v.tenant_id
                    AND q.election_event_id = v.election_event_id
                    AND q.id = v.request_id
                WHERE v.tenant_id = $1 AND v.election_event_id = $2
                    AND v.document_id IN (SELECT s.id FROM subject s)
                UNION ALL
                SELECT COALESCE(rr.election_id, q.election_id)
                FROM sequent_backend.signing_report_release rr
                JOIN sequent_backend.signing_request q
                    ON q.tenant_id = rr.tenant_id
                    AND q.election_event_id = rr.election_event_id
                    AND q.id = rr.request_id
                WHERE rr.tenant_id = $1 AND rr.election_event_id = $2
                    AND (
                        rr.document_id IN (SELECT s.id FROM subject s)
                        OR rr.released_document_id IN (SELECT s.id FROM subject s)
                    )
                UNION ALL
                SELECT h.election_id
                FROM sequent_backend.signing_tally_hold h
                WHERE h.tenant_id = $1 AND h.election_event_id = $2
                    AND h.base_document_id IN (SELECT s.id FROM subject s)
                UNION ALL
                SELECT i.election_id
                FROM sequent_backend.election_initialization i
                WHERE i.tenant_id = $1 AND i.election_event_id = $2
                    AND i.document_id IN (SELECT s.id FROM subject s)
                UNION ALL
                SELECT r.election_id
                FROM sequent_backend.results_election r
                WHERE r.tenant_id = $1 AND r.election_event_id = $2
                    AND r.results_event_id IN (SELECT a.id FROM tally_archive a)
                UNION ALL
                SELECT r.election_id
                FROM sequent_backend.results_election r
                JOIN tally_file f
                    ON r.tenant_id = f.tenant_id
                    AND r.election_event_id = f.election_event_id
                    AND r.results_event_id = f.results_event_id
                UNION ALL
                SELECT unnest(p.election_ids) AS election_id
                FROM sequent_backend.tally_results_provenance p
                WHERE (
                        p.tenant_id = $1 AND p.election_event_id = $2
                        AND p.results_event_id IN (SELECT a.id FROM tally_archive a)
                    )
                    OR (p.tenant_id, p.election_event_id, p.results_event_id) IN (
                        SELECT f.tenant_id, f.election_event_id, f.results_event_id
                        FROM tally_file f
                    )
                UNION ALL
                SELECT unnest(rs.election_ids) AS election_id
                FROM sequent_backend.rendered_document_source rs
                WHERE rs.tenant_id = $1 AND rs.document_id = $3
            ) found
            WHERE found.election_id IS NOT NULL
            "#,
        )
        .await?;
    let rows = hasura_transaction
        .query(&statement, &[&tenant, &event, &document])
        .await
        .map_err(|err| anyhow!("Error reading the document's elections: {err}"))?;
    rows.into_iter()
        .map(|row| -> Result<String> {
            let election_id: Uuid = row.try_get("election_id")?;
            Ok(election_id.to_string())
        })
        .collect()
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
