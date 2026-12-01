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
/// The policy changes only the PDF options of a render, never who may
/// download or render a document: that is decided by
/// `document::DocumentPostScope`, from the rows the server writes (the
/// results rows, the signing and initialization records, the rendered
/// source), so a legacy file that only an execution or a tally session lists
/// is unlisted, and a listed report whose results event has no provenance
/// keeps the Posts its rows give it. Editable tally metadata never adds or
/// removes a Post.
///
/// The policy decides what a render request that names a tally session gets
/// for a document that no results event lists, or whose one results event
/// has no recorded tally session.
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

/// A results event that lists a document, as the server-written rows say:
/// the event it is of, and the tally session the tally worker recorded for
/// it in `tally_results_provenance` (`None` for a legacy results event).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedResultsEvent {
    pub election_event_id: Uuid,
    pub results_event_id: Uuid,
    pub tally_session_id: Option<Uuid>,
}

/// Why a render is refused its tally.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TallyBindingError {
    /// The requested id is not a UUID.
    InvalidId,
    /// The results event that lists the document was not recorded for the
    /// requested tally session.
    NotTheDocuments(String),
    /// A results event that lists the document is of another event than the
    /// document row, or the document row is of no event.
    NotTheDocumentsEvent,
    /// More than one results event lists the document, so which tally made
    /// it is not known.
    ManyResultsEvents,
}

impl fmt::Display for TallyBindingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TallyBindingError::InvalidId => write!(f, "Invalid tally session id"),
            TallyBindingError::NotTheDocuments(id) => {
                write!(f, "Tally session {id} is not the document's")
            }
            TallyBindingError::NotTheDocumentsEvent => {
                write!(f, "The document's results are not of its election event")
            }
            TallyBindingError::ManyResultsEvents => {
                write!(f, "The document is listed by more than one results event")
            }
        }
    }
}

impl std::error::Error for TallyBindingError {}

/// The tally a render of a document of `document_event_id` may use, given
/// `listed`, the results events that list it (see
/// [`get_document_tally_bindings`]).
///
/// They must all be of the document row's event, and there must be at most
/// one, whether or not a session is requested: a document that two results
/// events list is refused, as its PDF options are not known. With no
/// requested session it renders without one. A requested session must be
/// the one the tally worker recorded for that exact results event, and the
/// binding names that results event, never the session's newest one. A
/// document that no results event lists, or whose results event has no
/// recorded session, gets what `legacy` says.
pub fn bound_tally(
    requested: Option<&str>,
    document_event_id: Option<&str>,
    listed: &[ListedResultsEvent],
    legacy: LegacyTallyPolicy,
) -> Result<Option<TallyBinding>, TallyBindingError> {
    let document_event = document_event_id.and_then(|id| Uuid::parse_str(id).ok());
    if listed
        .iter()
        .any(|results| Some(results.election_event_id) != document_event)
    {
        return Err(TallyBindingError::NotTheDocumentsEvent);
    }
    let distinct: BTreeSet<(Uuid, Option<Uuid>)> = listed
        .iter()
        .map(|results| (results.results_event_id, results.tally_session_id))
        .collect();
    if distinct.len() > 1 {
        return Err(TallyBindingError::ManyResultsEvents);
    }
    let Some(requested) = requested else {
        return Ok(None);
    };
    let id = Uuid::parse_str(requested).map_err(|_| TallyBindingError::InvalidId)?;
    let (results_event_id, session) = match distinct.into_iter().next() {
        Some((results_event_id, Some(session))) => (results_event_id, session),
        None | Some((_, None)) => {
            return match legacy {
                LegacyTallyPolicy::DefaultPdfOptions => Ok(None),
                LegacyTallyPolicy::RefuseRequestedSession => {
                    Err(TallyBindingError::NotTheDocuments(id.to_string()))
                }
            };
        }
    };
    if session != id {
        return Err(TallyBindingError::NotTheDocuments(id.to_string()));
    }
    Ok(Some(TallyBinding {
        tally_session_id: session.to_string(),
        results_event_id: results_event_id.to_string(),
    }))
}

/// The results events that list `document_id`, read by tenant and id in
/// every event of `tenant_id` (the document row's editable event never
/// decides which rows are read): those whose Post's, country's or contest's
/// results rows or own files list it, those of a held or released tally
/// report of it, of the tally's own file record, of its initialization
/// record, and the one a rendered PDF was rendered with; a rendered PDF has
/// its source's too. Each comes with its event and the tally session the
/// tally worker recorded for it, if any. No tally session or execution row
/// is read. [`bound_tally`] then checks them against the document row.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_document_tally_bindings(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    document_id: &str,
) -> Result<Vec<ListedResultsEvent>> {
    let tenant = parse(tenant_id, "tenant_id")?;
    let document = parse(document_id, "document_id")?;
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
                SELECT r.election_event_id, r.results_event_id, r.documents
                FROM sequent_backend.results_election r
                WHERE r.tenant_id = $1
                UNION ALL
                SELECT r.election_event_id, r.results_event_id, r.documents
                FROM sequent_backend.results_election_area r
                WHERE r.tenant_id = $1
                UNION ALL
                SELECT r.election_event_id, r.results_event_id, r.documents
                FROM sequent_backend.results_contest r
                WHERE r.tenant_id = $1
                UNION ALL
                SELECT r.election_event_id, r.results_event_id, r.documents
                FROM sequent_backend.results_area_contest r
                WHERE r.tenant_id = $1
                UNION ALL
                SELECT e.election_event_id, e.id, e.documents
                FROM sequent_backend.results_event e
                WHERE e.tenant_id = $1
            ),
            results_events AS (
                SELECT l.election_event_id, l.results_event_id
                FROM listed l
                WHERE l.results_event_id IS NOT NULL
                    AND EXISTS (
                        SELECT 1
                        FROM jsonb_each_text(
                            CASE WHEN jsonb_typeof(l.documents) = 'object'
                                THEN l.documents ELSE '{}'::jsonb END
                        ) f
                        WHERE f.value IN (SELECT t.id FROM subject_text t)
                    )
                UNION
                SELECT h.election_event_id, h.results_event_id
                FROM sequent_backend.signing_tally_hold h
                WHERE h.tenant_id = $1
                    AND h.base_document_id IN (SELECT s.id FROM subject s)
                UNION
                SELECT rr.election_event_id, rr.results_event_id
                FROM sequent_backend.signing_report_release rr
                WHERE rr.tenant_id = $1
                    AND rr.results_event_id IS NOT NULL
                    AND (
                        rr.document_id IN (SELECT s.id FROM subject s)
                        OR rr.released_document_id IN (SELECT s.id FROM subject s)
                    )
                UNION
                SELECT d.election_event_id, d.results_event_id
                FROM sequent_backend.tally_document_provenance d
                WHERE d.tenant_id = $1
                    AND d.document_id IN (SELECT s.id FROM subject s)
                UNION
                SELECT i.election_event_id, i.results_event_id
                FROM sequent_backend.election_initialization i
                WHERE i.tenant_id = $1
                    AND i.results_event_id IS NOT NULL
                    AND i.document_id IN (SELECT s.id FROM subject s)
                UNION
                SELECT rs.election_event_id, rs.results_event_id
                FROM sequent_backend.rendered_document_source rs
                WHERE rs.tenant_id = $1 AND rs.document_id = $2
                    AND rs.results_event_id IS NOT NULL
            )
            SELECT r.election_event_id, r.results_event_id, p.tally_session_id
            FROM results_events r
            LEFT JOIN sequent_backend.tally_results_provenance p
                ON p.tenant_id = $1
                AND p.election_event_id = r.election_event_id
                AND p.results_event_id = r.results_event_id
            ORDER BY r.election_event_id, r.results_event_id
            "#,
        )
        .await?;
    let rows = hasura_transaction
        .query(&statement, &[&tenant, &document])
        .await
        .map_err(|err| anyhow!("Error reading the document's tallies: {err}"))?;
    rows.into_iter()
        .map(|row| -> Result<ListedResultsEvent> {
            Ok(ListedResultsEvent {
                election_event_id: row.try_get("election_event_id")?,
                results_event_id: row.try_get("results_event_id")?,
                tally_session_id: row.try_get("tally_session_id")?,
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
    const EVENT: &str = "8c2e4a61-3b5d-4f7a-9e1c-2d4b6a8f0c50";
    const OTHER_EVENT: &str = "1d3f5b72-4c6e-4a8b-8f2d-3e5c7b9a1d60";

    fn uuid(id: &str) -> Uuid {
        Uuid::parse_str(id).expect("a UUID")
    }

    fn binding(session: &str, results: &str) -> TallyBinding {
        TallyBinding {
            tally_session_id: session.to_string(),
            results_event_id: results.to_string(),
        }
    }

    /// A results event of EVENT that lists the document, recorded for
    /// `session` (none for a legacy one).
    fn listed(results: &str, session: Option<&str>) -> ListedResultsEvent {
        listed_in(EVENT, results, session)
    }

    fn listed_in(event: &str, results: &str, session: Option<&str>) -> ListedResultsEvent {
        ListedResultsEvent {
            election_event_id: uuid(event),
            results_event_id: uuid(results),
            tally_session_id: session.map(uuid),
        }
    }

    const POLICIES: [LegacyTallyPolicy; 2] = [
        LegacyTallyPolicy::DefaultPdfOptions,
        LegacyTallyPolicy::RefuseRequestedSession,
    ];

    #[test]
    fn no_requested_session_renders_without_one() {
        for policy in POLICIES {
            assert_eq!(bound_tally(None, Some(EVENT), &[], policy), Ok(None));
            assert_eq!(bound_tally(None, None, &[], policy), Ok(None));
            let own = [listed(RESULTS, Some(SESSION))];
            assert_eq!(bound_tally(None, Some(EVENT), &own, policy), Ok(None));
        }
    }

    #[test]
    fn the_documents_own_session_is_bound_with_its_own_results() {
        // The same results event, listed by several rows, agrees.
        let own = vec![listed(RESULTS, Some(SESSION)); 2];
        for requested in [SESSION.to_string(), SESSION.to_uppercase()] {
            assert_eq!(
                bound_tally(
                    Some(requested.as_str()),
                    Some(EVENT),
                    &own,
                    LEGACY_TALLY_POLICY
                ),
                Ok(Some(binding(SESSION, RESULTS)))
            );
        }
    }

    #[test]
    fn a_session_that_is_not_the_documents_is_refused() {
        let own = [listed(RESULTS, Some(SESSION))];
        for policy in POLICIES {
            assert_eq!(
                bound_tally(Some(OTHER), Some(EVENT), &own, policy),
                Err(TallyBindingError::NotTheDocuments(OTHER.to_string()))
            );
        }
    }

    #[test]
    fn a_document_two_results_events_list_is_refused() {
        // Two results events of one session, or of two sessions, and one
        // listed both with and without its session.
        let own = listed(RESULTS, Some(SESSION));
        for listed_twice in [
            [own.clone(), listed(OLDER, Some(SESSION))],
            [own.clone(), listed(OLDER, Some(OTHER))],
            [own.clone(), listed(UNRECORDED, None)],
        ] {
            for requested in [None, Some(SESSION), Some(OTHER)] {
                for policy in POLICIES {
                    assert_eq!(
                        bound_tally(requested, Some(EVENT), &listed_twice, policy),
                        Err(TallyBindingError::ManyResultsEvents),
                        "{requested:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn results_outside_the_documents_event_are_refused() {
        let own = [listed(RESULTS, Some(SESSION))];
        let elsewhere = [listed_in(OTHER_EVENT, RESULTS, Some(SESSION))];
        let both = [
            listed(RESULTS, Some(SESSION)),
            listed_in(OTHER_EVENT, RESULTS, Some(SESSION)),
        ];
        for (document_event, rows) in [
            (Some(EVENT), &elsewhere[..]),
            (None, &elsewhere[..]),
            (None, &own[..]),
            (Some("not-a-uuid"), &own[..]),
            (Some(EVENT), &both[..]),
        ] {
            for requested in [None, Some(SESSION)] {
                assert_eq!(
                    bound_tally(requested, document_event, rows, LEGACY_TALLY_POLICY),
                    Err(TallyBindingError::NotTheDocumentsEvent),
                    "{document_event:?}"
                );
            }
        }
    }

    #[test]
    fn a_legacy_document_follows_the_policy() {
        assert_eq!(LEGACY_TALLY_POLICY, LegacyTallyPolicy::DefaultPdfOptions);
        // No results event lists it, or the one that does has no recorded
        // tally session.
        for legacy in [vec![], vec![listed(UNRECORDED, None)]] {
            assert_eq!(
                bound_tally(
                    Some(SESSION),
                    Some(EVENT),
                    &legacy,
                    LegacyTallyPolicy::DefaultPdfOptions
                ),
                Ok(None)
            );
            assert_eq!(
                bound_tally(
                    Some(SESSION),
                    Some(EVENT),
                    &legacy,
                    LegacyTallyPolicy::RefuseRequestedSession
                ),
                Err(TallyBindingError::NotTheDocuments(SESSION.to_string()))
            );
        }
    }

    #[test]
    fn a_session_id_that_is_no_uuid_is_refused() {
        for requested in ["tally-session", "", "not-a-uuid"] {
            for rows in [vec![], vec![listed(RESULTS, Some(SESSION))]] {
                assert_eq!(
                    bound_tally(Some(requested), Some(EVENT), &rows, LEGACY_TALLY_POLICY),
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
        assert_eq!(
            TallyBindingError::NotTheDocumentsEvent.to_string(),
            "The document's results are not of its election event"
        );
        assert_eq!(
            TallyBindingError::ManyResultsEvents.to_string(),
            "The document is listed by more than one results event"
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
