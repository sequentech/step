// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! What a tally wrote, recorded by the tally worker itself
//! (`sequent_backend.tally_results_provenance` and
//! `sequent_backend.tally_document_provenance`, which Hasura does not track
//! and which are never updated): the tally session a results event was
//! created for, the Posts it counted, and the tally files that no results
//! row lists (an execution's SQLite and the XLSX made from it).
//!
//! `tally_session` and `tally_session_execution` are editable by admin-user
//! (their elections, results event and files included), so they never
//! decide a document's Posts or the tally session a render is bound to:
//! those come from these rows, the results rows and the signing and
//! initialization records, which only the server writes.

use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use std::collections::BTreeSet;
use std::fmt;
use tracing::instrument;
use uuid::Uuid;

fn parse(id: &str, what: &str) -> Result<Uuid> {
    Uuid::parse_str(id).with_context(|| format!("Error parsing {what} as UUID"))
}

/// The Posts a tally counted, from its own results, sorted and once each.
pub fn tallied_election_ids<'a, I>(election_ids: I) -> Result<Vec<Uuid>>
where
    I: IntoIterator<Item = &'a str>,
{
    let ids = election_ids
        .into_iter()
        .map(|id| parse(id, "election_id"))
        .collect::<Result<BTreeSet<Uuid>>>()?;
    Ok(ids.into_iter().collect())
}

/// Records that results event `results_event_id` was created by a tally of
/// `tally_session_id` that counted `election_ids`. The tally worker calls it
/// in the transaction that inserts the results event, with its task's
/// session and its results' Posts: never with what a tally session or
/// execution row says. Fails, rolling the tally back, when the results
/// event is not of `tenant_id` and `election_event_id`, when it counts no
/// Post, or when it was already recorded.
#[instrument(err, skip(hasura_transaction, election_ids))]
pub async fn record_tally_results_provenance(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
    tally_session_id: &str,
    election_ids: &[String],
) -> Result<()> {
    let tenant = parse(tenant_id, "tenant_id")?;
    let event = parse(election_event_id, "election_event_id")?;
    let results = parse(results_event_id, "results_event_id")?;
    let session = parse(tally_session_id, "tally_session_id")?;
    let posts = tallied_election_ids(election_ids.iter().map(String::as_str))?;
    if posts.is_empty() {
        return Err(anyhow!("Results event {results_event_id} counts no Post"));
    }
    let recorded = hasura_transaction
        .query_opt(
            r#"
            INSERT INTO sequent_backend.tally_results_provenance
                (tenant_id, election_event_id, results_event_id,
                 tally_session_id, election_ids)
            SELECT e.tenant_id, e.election_event_id, e.id, $4::uuid, $5::uuid[]
            FROM sequent_backend.results_event e
            WHERE e.tenant_id = $1 AND e.election_event_id = $2 AND e.id = $3
            RETURNING results_event_id
            "#,
            &[&tenant, &event, &results, &session, &posts],
        )
        .await
        .context("Error recording the tally's results")?;
    match recorded {
        Some(_) => Ok(()),
        None => Err(anyhow!("Results event {results_event_id} is not of the tally's event")),
    }
}

/// Whether the tally worker recorded any results event for the tally
/// session: a session with none is a legacy one.
async fn session_has_recorded_results(
    hasura_transaction: &Transaction<'_>,
    tenant: &Uuid,
    event: &Uuid,
    session: &Uuid,
) -> Result<bool> {
    let row = hasura_transaction
        .query_opt(
            r#"
            SELECT 1
            FROM sequent_backend.tally_results_provenance
            WHERE tenant_id = $1 AND election_event_id = $2
                AND tally_session_id = $3
            LIMIT 1
            "#,
            &[tenant, event, session],
        )
        .await
        .context("Error reading the tally session's results")?;
    Ok(row.is_some())
}

/// A results event as the tally worker recorded it: the Posts it counted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedTallyResults {
    pub results_event_id: String,
    pub election_ids: Vec<String>,
}

/// The newest results event the tally worker recorded for
/// `tally_session_id`, with the Posts it counted; `None` for a session with
/// no recorded results (a legacy one). Never read from the tally session or
/// execution rows.
#[instrument(err, skip(hasura_transaction))]
pub async fn latest_session_results_event(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
) -> Result<Option<RecordedTallyResults>> {
    let tenant = parse(tenant_id, "tenant_id")?;
    let event = parse(election_event_id, "election_event_id")?;
    let session = parse(tally_session_id, "tally_session_id")?;
    let row = hasura_transaction
        .query_opt(
            r#"
            SELECT results_event_id, election_ids
            FROM sequent_backend.tally_results_provenance
            WHERE tenant_id = $1 AND election_event_id = $2
                AND tally_session_id = $3
            ORDER BY created_at DESC, results_event_id
            LIMIT 1
            "#,
            &[&tenant, &event, &session],
        )
        .await
        .context("Error reading the tally session's latest results")?;
    let Some(row) = row else {
        return Ok(None);
    };
    let results_event_id: Uuid = row.try_get("results_event_id")?;
    let election_ids: Vec<Uuid> = row.try_get("election_ids")?;
    Ok(Some(RecordedTallyResults {
        results_event_id: results_event_id.to_string(),
        election_ids: election_ids.iter().map(Uuid::to_string).collect(),
    }))
}

/// The results event a tally run that created none goes on with (its
/// SQLite is recorded as that results event's file).
///
/// A session with recorded results goes on with the newest of them,
/// `recorded`, whatever its last execution (`execution_results_event_id`,
/// editable by admin-user) says: an execution that names another results
/// event fails, and so does a run whose Posts (`tallied`, when the run has
/// results) are not all counted by that results event. Only a session with
/// no recorded results (a legacy one) goes on with the execution's.
pub fn fallback_results_event(
    recorded: Option<&RecordedTallyResults>,
    execution_results_event_id: Option<&str>,
    tallied: Option<&[String]>,
) -> Result<Option<String>> {
    let Some(recorded) = recorded else {
        return Ok(execution_results_event_id.map(str::to_string));
    };
    let latest = parse(&recorded.results_event_id, "results_event_id")?;
    if let Some(named) = execution_results_event_id {
        if Uuid::parse_str(named).ok() != Some(latest) {
            return Err(anyhow!(
                "The tally execution names results event {named}, not the session's \
                 latest recorded one {latest}"
            ));
        }
    }
    if let Some(tallied) = tallied {
        let counted = tallied_election_ids(recorded.election_ids.iter().map(String::as_str))?;
        let run = tallied_election_ids(tallied.iter().map(String::as_str))?;
        if let Some(post) = run.iter().find(|post| !counted.contains(post)) {
            return Err(anyhow!(
                "The tally counted Post {post}, which results event {latest} did not"
            ));
        }
    }
    Ok(Some(latest.to_string()))
}

/// Whether a tally file was recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TallyDocumentProvenance {
    /// The file is recorded as a file of its results event, and so of that
    /// results event's Posts and tally session.
    Recorded,
    /// Its results event (or the file it was made from) has no provenance:
    /// it predates these rows or was imported. Nothing is recorded, and the
    /// file has only the Posts that the server-written rows give it (see
    /// [`LegacyTallyPolicy`]).
    Legacy,
}

/// Records that `document_id` is a file of results event `results_event_id`
/// (an execution's SQLite). The results event must have been recorded for
/// `tally_session_id`, the tally task's own; one recorded for another
/// session fails. A results event with no provenance records nothing
/// ([`TallyDocumentProvenance::Legacy`]) only when the tally session has no
/// recorded results at all (a tally started before these rows existed);
/// in a session with recorded results it fails, so a file is never left
/// unrecorded because an editable execution named another results event.
/// The document must be of `tenant_id` and `election_event_id`.
#[instrument(err, skip(hasura_transaction))]
pub async fn record_tally_document_provenance(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    document_id: &str,
    results_event_id: &str,
    tally_session_id: &str,
) -> Result<TallyDocumentProvenance> {
    let tenant = parse(tenant_id, "tenant_id")?;
    let event = parse(election_event_id, "election_event_id")?;
    let document = parse(document_id, "document_id")?;
    let results = parse(results_event_id, "results_event_id")?;
    let session = parse(tally_session_id, "tally_session_id")?;
    let recorded_results = hasura_transaction
        .query_opt(
            r#"
            SELECT tally_session_id
            FROM sequent_backend.tally_results_provenance
            WHERE tenant_id = $1 AND election_event_id = $2
                AND results_event_id = $3
            "#,
            &[&tenant, &event, &results],
        )
        .await
        .context("Error reading the tally's results")?;
    let Some(row) = recorded_results else {
        if session_has_recorded_results(hasura_transaction, &tenant, &event, &session).await? {
            return Err(anyhow!(
                "Results event {results_event_id} is not recorded for tally session \
                 {tally_session_id}, which has recorded results"
            ));
        }
        return Ok(TallyDocumentProvenance::Legacy);
    };
    let of_session: Uuid = row.try_get("tally_session_id")?;
    if of_session != session {
        return Err(anyhow!(
            "Results event {results_event_id} is not of tally session {tally_session_id}"
        ));
    }
    let recorded = hasura_transaction
        .query_opt(
            r#"
            INSERT INTO sequent_backend.tally_document_provenance
                (document_id, tenant_id, election_event_id, results_event_id)
            SELECT o.id, o.tenant_id, o.election_event_id, $4::uuid
            FROM sequent_backend.document o
            WHERE o.tenant_id = $1 AND o.election_event_id = $2 AND o.id = $3
            RETURNING document_id
            "#,
            &[&tenant, &event, &document, &results],
        )
        .await
        .context("Error recording the tally's file")?;
    match recorded {
        Some(_) => Ok(TallyDocumentProvenance::Recorded),
        None => Err(anyhow!("Document {document_id} is not of the tally's event")),
    }
}

/// Records that `document_id` was made from the tally file
/// `source_document_id` (an XLSX of a SQLite, or the SQLite that post-tally
/// rewrites), so it is a file of the same results event. A source recorded
/// for another tally session than `tally_session_id`, or in another event,
/// fails; a source with no provenance records nothing.
#[instrument(err, skip(hasura_transaction))]
pub async fn record_derived_tally_document_provenance(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    document_id: &str,
    source_document_id: &str,
    tally_session_id: &str,
) -> Result<TallyDocumentProvenance> {
    let tenant = parse(tenant_id, "tenant_id")?;
    let event = parse(election_event_id, "election_event_id")?;
    let source = parse(source_document_id, "source_document_id")?;
    let source_row = hasura_transaction
        .query_opt(
            r#"
            SELECT tenant_id, election_event_id, results_event_id
            FROM sequent_backend.tally_document_provenance
            WHERE document_id = $1
            "#,
            &[&source],
        )
        .await
        .context("Error reading the source tally file")?;
    let Some(row) = source_row else {
        return Ok(TallyDocumentProvenance::Legacy);
    };
    let of_tenant: Uuid = row.try_get("tenant_id")?;
    let of_event: Uuid = row.try_get("election_event_id")?;
    let results: Uuid = row.try_get("results_event_id")?;
    if of_tenant != tenant || of_event != event {
        return Err(anyhow!("Tally file {source_document_id} is not of the tally's event"));
    }
    record_tally_document_provenance(
        hasura_transaction,
        tenant_id,
        election_event_id,
        document_id,
        &results.to_string(),
        tally_session_id,
    )
    .await
}

/// What a legacy tally document (one whose tally wrote no provenance: a
/// tally run before these rows existed, or an imported one) gets.
///
/// Its Posts never depend on this policy: they are read only from the rows
/// the server writes (the results rows, the signing and initialization
/// records, the rendered source), so a legacy file that only an execution
/// or a tally session lists is a document of no Post, as it was before
/// tally files were checked. Editable tally metadata never adds or removes
/// a Post.
///
/// The policy decides what a render request that names a tally session for
/// such a document gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyTallyPolicy {
    /// Render with the default PDF options, ignoring the requested session.
    /// Nothing a tally session or execution says is read, and the admin
    /// portal, which always names the session, keeps rendering legacy
    /// reports.
    DefaultPdfOptions,
    /// Refuse the request (400), as for a session that is not the
    /// document's.
    RefuseRequestedSession,
}

/// The policy the render route and the render worker apply.
pub const LEGACY_TALLY_POLICY: LegacyTallyPolicy = LegacyTallyPolicy::DefaultPdfOptions;

/// A tally session a document is bound to, with the results event (of that
/// session) whose archive gives a render its PDF options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TallyBinding {
    pub tally_session_id: String,
    pub results_event_id: String,
}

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

/// The tally a render may use: none when no session is requested; else the
/// first of `derived` (the document's bindings, newest first) of the
/// requested session, as the server spells it. A document with no binding
/// at all is a legacy one and gets what `legacy` says; a document bound to
/// other sessions only is refused.
pub fn bound_tally(
    requested: Option<&str>,
    derived: &[TallyBinding],
    legacy: LegacyTallyPolicy,
) -> Result<Option<TallyBinding>, TallyBindingError> {
    let Some(requested) = requested else {
        return Ok(None);
    };
    let id = Uuid::parse_str(requested).map_err(|_| TallyBindingError::InvalidId)?;
    if derived.is_empty() {
        return match legacy {
            LegacyTallyPolicy::DefaultPdfOptions => Ok(None),
            LegacyTallyPolicy::RefuseRequestedSession => {
                Err(TallyBindingError::NotTheDocuments(id.to_string()))
            }
        };
    }
    derived
        .iter()
        .find(|binding| Uuid::parse_str(&binding.tally_session_id).ok() == Some(id))
        .cloned()
        .map(Some)
        .ok_or_else(|| TallyBindingError::NotTheDocuments(id.to_string()))
}

/// The tallies `document_id` is bound to, newest first: the results events
/// that list it (through a Post's, country's or contest's results row, the
/// results event's own files, a held or released tally report, or the
/// tally's own file record) or whose initialization report it is, each with
/// the tally session the tally worker recorded for it. A rendered PDF has
/// its source's tallies and the one it was rendered with. Every row is of
/// `tenant_id` and `election_event_id`, the document's own. Empty for a
/// document of no recorded tally (a legacy one included): no tally session
/// or execution row is read.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_document_tally_bindings(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    document_id: &str,
) -> Result<Vec<TallyBinding>> {
    let tenant = parse(tenant_id, "tenant_id")?;
    let event = parse(election_event_id, "election_event_id")?;
    let document = parse(document_id, "document_id")?;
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
                UNION
                SELECT d.results_event_id
                FROM sequent_backend.tally_document_provenance d
                WHERE d.tenant_id = $1 AND d.election_event_id = $2
                    AND d.document_id IN (SELECT s.id FROM subject s)
            ),
            bound AS (
                SELECT p.tally_session_id, p.results_event_id, p.created_at
                FROM sequent_backend.tally_results_provenance p
                WHERE p.tenant_id = $1 AND p.election_event_id = $2
                    AND p.results_event_id IN (SELECT r.id FROM results_events r)
                UNION ALL
                SELECT p.tally_session_id, p.results_event_id, p.created_at
                FROM sequent_backend.election_initialization i
                JOIN sequent_backend.tally_results_provenance p
                    ON p.tenant_id = i.tenant_id
                    AND p.election_event_id = i.election_event_id
                    AND p.results_event_id = i.results_event_id
                    AND p.tally_session_id = i.tally_session_id
                WHERE i.tenant_id = $1 AND i.election_event_id = $2
                    AND i.document_id IN (SELECT s.id FROM subject s)
                UNION ALL
                SELECT p.tally_session_id, p.results_event_id, p.created_at
                FROM sequent_backend.rendered_document_source rs
                JOIN sequent_backend.tally_results_provenance p
                    ON p.tenant_id = rs.tenant_id
                    AND p.election_event_id = rs.election_event_id
                    AND p.results_event_id = rs.results_event_id
                    AND p.tally_session_id = rs.tally_session_id
                WHERE rs.tenant_id = $1 AND rs.election_event_id = $2
                    AND rs.document_id = $3
            )
            SELECT b.tally_session_id, b.results_event_id,
                max(b.created_at) AS created_at
            FROM bound b
            GROUP BY b.tally_session_id, b.results_event_id
            ORDER BY max(b.created_at) DESC, b.results_event_id
            "#,
        )
        .await?;
    let rows = hasura_transaction
        .query(&statement, &[&tenant, &event, &document])
        .await
        .map_err(|err| anyhow!("Error reading the document's tallies: {err}"))?;
    rows.into_iter()
        .map(|row| -> Result<TallyBinding> {
            let tally_session_id: Uuid = row.try_get("tally_session_id")?;
            let results_event_id: Uuid = row.try_get("results_event_id")?;
            Ok(TallyBinding {
                tally_session_id: tally_session_id.to_string(),
                results_event_id: results_event_id.to_string(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION: &str = "6f1c1b5e-8f0a-4d1e-9a51-0c3f6a2b7d10";
    const OTHER: &str = "0b7e3c2a-5d4f-4e8a-b1c9-7f2d6e5a4b30";
    const RESULTS: &str = "3d2a9c41-7b6e-4f10-8c5d-2e9f1a0b6c70";
    const OLDER: &str = "9e4b7d20-1c3a-4f5e-a6b8-5d0c2f7e9a40";
    const UNRECORDED: &str = "5a1f0e3d-2c4b-4a69-8d7e-6f5b4c3a2d10";

    fn binding(session: &str, results: &str) -> TallyBinding {
        TallyBinding {
            tally_session_id: session.to_string(),
            results_event_id: results.to_string(),
        }
    }

    #[test]
    fn no_requested_session_renders_without_one() {
        for policy in [
            LegacyTallyPolicy::DefaultPdfOptions,
            LegacyTallyPolicy::RefuseRequestedSession,
        ] {
            assert_eq!(bound_tally(None, &[], policy), Ok(None));
            assert_eq!(
                bound_tally(None, &[binding(SESSION, RESULTS)], policy),
                Ok(None)
            );
        }
    }

    #[test]
    fn the_documents_own_session_is_bound_with_its_newest_results() {
        let derived = vec![
            binding(OTHER, OLDER),
            binding(SESSION, RESULTS),
            binding(SESSION, OLDER),
        ];
        for requested in [SESSION.to_string(), SESSION.to_uppercase()] {
            assert_eq!(
                bound_tally(Some(requested.as_str()), &derived, LEGACY_TALLY_POLICY),
                Ok(Some(binding(SESSION, RESULTS)))
            );
        }
    }

    #[test]
    fn a_session_that_is_not_the_documents_is_refused() {
        for policy in [
            LegacyTallyPolicy::DefaultPdfOptions,
            LegacyTallyPolicy::RefuseRequestedSession,
        ] {
            assert_eq!(
                bound_tally(Some(OTHER), &[binding(SESSION, RESULTS)], policy),
                Err(TallyBindingError::NotTheDocuments(OTHER.to_string()))
            );
        }
    }

    #[test]
    fn a_legacy_document_follows_the_policy() {
        assert_eq!(LEGACY_TALLY_POLICY, LegacyTallyPolicy::DefaultPdfOptions);
        assert_eq!(
            bound_tally(Some(SESSION), &[], LegacyTallyPolicy::DefaultPdfOptions),
            Ok(None)
        );
        assert_eq!(
            bound_tally(
                Some(SESSION),
                &[],
                LegacyTallyPolicy::RefuseRequestedSession
            ),
            Err(TallyBindingError::NotTheDocuments(SESSION.to_string()))
        );
    }

    #[test]
    fn a_session_id_that_is_no_uuid_is_refused() {
        for requested in ["tally-session", "", "not-a-uuid"] {
            for derived in [vec![], vec![binding(SESSION, RESULTS)]] {
                assert_eq!(
                    bound_tally(Some(requested), &derived, LEGACY_TALLY_POLICY),
                    Err(TallyBindingError::InvalidId),
                    "{requested}"
                );
            }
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

    #[test]
    fn the_tallied_posts_are_listed_once_and_sorted() {
        let posts = tallied_election_ids([OTHER, SESSION, OTHER]).unwrap();
        assert_eq!(
            posts,
            vec![
                Uuid::parse_str(OTHER).unwrap(),
                Uuid::parse_str(SESSION).unwrap(),
            ]
        );
        assert!(tallied_election_ids(["not-a-uuid"]).is_err());
        assert!(tallied_election_ids(std::iter::empty()).unwrap().is_empty());
    }

    fn recorded(results: &str, posts: &[&str]) -> RecordedTallyResults {
        RecordedTallyResults {
            results_event_id: results.to_string(),
            election_ids: posts.iter().map(|post| post.to_string()).collect(),
        }
    }

    fn posts(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    /// The results event a run that created none goes on with, or `None`
    /// when it fails.
    fn fallback(
        recorded: Option<&RecordedTallyResults>,
        named: Option<&str>,
        tallied: Option<&[String]>,
    ) -> Option<Option<String>> {
        fallback_results_event(recorded, named, tallied).ok()
    }

    #[test]
    fn a_legacy_session_goes_on_with_its_executions_results() {
        let tallied = posts(&[SESSION]);
        assert_eq!(fallback(None, None, None), Some(None));
        assert_eq!(
            fallback(None, Some(RESULTS), Some(&tallied)),
            Some(Some(RESULTS.to_string()))
        );
    }

    #[test]
    fn a_recorded_session_goes_on_with_its_latest_recorded_results() {
        let latest = recorded(RESULTS, &[SESSION, OTHER]);
        let tallied = posts(&[OTHER]);
        for named in [
            None,
            Some(RESULTS.to_string()),
            Some(RESULTS.to_uppercase()),
        ] {
            assert_eq!(
                fallback(Some(&latest), named.as_deref(), Some(&tallied)),
                Some(Some(RESULTS.to_string()))
            );
        }
        assert_eq!(
            fallback(Some(&latest), Some(RESULTS), None),
            Some(Some(RESULTS.to_string()))
        );
    }

    #[test]
    fn an_execution_naming_other_results_of_a_recorded_session_fails() {
        let latest = recorded(RESULTS, &[SESSION]);
        let tallied = posts(&[SESSION]);
        // An older results event of the session, one of no provenance (a
        // random id) and an id that is no UUID all fail.
        for named in [OLDER, UNRECORDED, "results"] {
            assert_eq!(
                fallback(Some(&latest), Some(named), Some(&tallied)),
                None,
                "{named}"
            );
        }
    }

    #[test]
    fn a_run_counting_a_post_its_results_did_not_fails() {
        let latest = recorded(RESULTS, &[SESSION]);
        for tallied in [posts(&[SESSION, OTHER]), posts(&["post"])] {
            assert_eq!(
                fallback(Some(&latest), Some(RESULTS), Some(&tallied)),
                None
            );
        }
    }
}
