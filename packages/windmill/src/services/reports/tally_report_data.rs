// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The data of a report the tally produces (the Initialization report, the
//! Electoral Results report), for generating it again from the Reports tab.
//!
//! The tally renders these reports from the `report.json` velvet writes for
//! each Post (the computed results, as [`TemplateData`]) and stores it among
//! the Post's result documents, with its hash in the results' `results_hash`
//! annotation. Generating the report on demand reads back the data of the
//! newest results of a tally of the report's type, so it renders the same as
//! the tally's; the renderer adds the platform's software version and system
//! hash and the configuration stamp as it does for every report.

use crate::postgres::document::get_document;
use crate::services::documents::get_document_as_temp_file;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use sequent_core::types::ceremonies::TallyType;
use sequent_core::types::results::ResultDocuments;
use serde_json::Value;
use std::io::{Read, Seek};
use tracing::{info, instrument};
use uuid::Uuid;
use velvet::pipes::generate_reports::TemplateData;
use voting_crypto::hash::hash_b64;

/// The execution annotation the tally names the results' hash with.
pub const RESULTS_HASH: &str = "results_hash";

/// One Post's report data as the tally stored it: the `report.json` velvet
/// wrote, and the hash the tally recorded for it.
#[derive(Debug, Clone)]
pub struct StoredTallyReport {
    pub results_hash: Option<String>,
    pub json: String,
}

/// The template data of the stored reports, as the tally rendered them:
/// each report's computed results, under the execution annotations velvet
/// gave them and the `results_hash` the tally inserted. Reports of several
/// Posts (an event-wide report) are printed one after the other; their
/// results hash is only named when there is a single one.
pub fn template_data_from_tally_reports(stored: Vec<StoredTallyReport>) -> Result<TemplateData> {
    if stored.is_empty() {
        return Err(anyhow!(
            "No tally has produced this report's results yet: run its tally first"
        ));
    }
    let single = stored.len() == 1;
    let mut merged: Option<TemplateData> = None;
    for report in stored {
        let mut data: TemplateData = serde_json::from_str(&report.json)
            .context("Error reading the report data the tally stored")?;
        if single {
            // Velvet hashes the exact bytes it writes (unless the tally names
            // the election's hash, which it records as the annotation).
            let results_hash = match report.results_hash {
                Some(hash) => hash,
                None => hash_b64(report.json.as_bytes())
                    .map_err(|err| anyhow!("Error hashing the report data: {err:?}"))?,
            };
            data.execution_annotations
                .insert(RESULTS_HASH.to_string(), results_hash);
        }
        match merged.as_mut() {
            None => merged = Some(data),
            Some(merged) => merged.reports.extend(data.reports),
        }
    }
    merged.ok_or_else(|| anyhow!("No report data"))
}

/// The newest results of a tally of `tally_type` covering the Post (or any
/// Post of the event when there is none): each Post's stored report data
/// document and recorded hash.
#[instrument(skip(hasura_transaction), err)]
async fn newest_tally_report_documents(
    hasura_transaction: &Transaction<'_>,
    tenant_id: Uuid,
    election_event_id: Uuid,
    election_id: Option<Uuid>,
    tally_type: &TallyType,
) -> Result<Vec<(Option<Value>, Option<Value>)>> {
    let rows = hasura_transaction
        .query(
            "WITH newest AS (
                 SELECT execution.results_event_id
                 FROM sequent_backend.tally_session session
                 JOIN sequent_backend.tally_session_execution execution
                     ON execution.tenant_id = session.tenant_id
                     AND execution.election_event_id = session.election_event_id
                     AND execution.tally_session_id = session.id
                 WHERE session.tenant_id = $1 AND session.election_event_id = $2
                     AND COALESCE(session.tally_type, $5) = $4
                     AND execution.results_event_id IS NOT NULL
                     AND ($3::uuid IS NULL OR $3::uuid = ANY(session.election_ids))
                 ORDER BY execution.created_at DESC NULLS LAST
                 LIMIT 1
             )
             SELECT results.annotations, results.documents
             FROM sequent_backend.results_election results
             JOIN newest ON results.results_event_id = newest.results_event_id
             WHERE results.tenant_id = $1 AND results.election_event_id = $2
                 AND ($3::uuid IS NULL OR results.election_id = $3::uuid)
             ORDER BY results.name NULLS LAST, results.election_id",
            &[
                &tenant_id,
                &election_event_id,
                &election_id,
                &tally_type.to_string(),
                &TallyType::default().to_string(),
            ],
        )
        .await
        .context("Error finding the newest tally results of the report")?;
    Ok(rows
        .into_iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect())
}

/// The template data of the report the tally of `tally_type` produced for
/// the Post (or, with none, for every Post of the event), read from its
/// newest results.
#[instrument(skip(hasura_transaction), err)]
pub async fn tally_report_template_data(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_id: Option<&str>,
    tally_type: TallyType,
) -> Result<TemplateData> {
    let parse = |value: &str, what: &str| {
        Uuid::parse_str(value).with_context(|| format!("Invalid {what}: {value}"))
    };
    let rows = newest_tally_report_documents(
        hasura_transaction,
        parse(tenant_id, "tenant id")?,
        parse(election_event_id, "election event id")?,
        election_id.map(|id| parse(id, "election id")).transpose()?,
        &tally_type,
    )
    .await?;

    let mut stored = Vec::new();
    for (annotations, documents) in rows {
        let Some(document_id) = documents
            .and_then(|documents| serde_json::from_value::<ResultDocuments>(documents).ok())
            .and_then(|documents| documents.json)
        else {
            continue;
        };
        let results_hash = annotations
            .as_ref()
            .and_then(|annotations| annotations.get(RESULTS_HASH))
            .and_then(Value::as_str)
            .map(str::to_string);
        let document = get_document(
            hasura_transaction,
            tenant_id,
            Some(election_event_id.to_string()),
            &document_id,
        )
        .await?
        .ok_or_else(|| anyhow!("The tally's report data {document_id} is missing"))?;
        let mut file = get_document_as_temp_file(tenant_id, &document).await?;
        file.rewind()
            .context("Error reading the tally's report data")?;
        let mut json = String::new();
        file.read_to_string(&mut json)
            .context("Error reading the tally's report data")?;
        stored.push(StoredTallyReport { results_hash, json });
    }
    info!(
        "Read {} report(s) from the newest {tally_type} tally results",
        stored.len()
    );
    template_data_from_tally_reports(stored).map_err(|err| {
        anyhow!("Can't generate the report from the tally's results ({tally_type}): {err}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn stored(annotations: &[(&str, &str)], results_hash: Option<&str>) -> StoredTallyReport {
        let data = TemplateData {
            execution_annotations: annotations
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect::<HashMap<_, _>>(),
            reports: vec![],
        };
        StoredTallyReport {
            results_hash: results_hash.map(str::to_string),
            json: serde_json::to_string(&data).unwrap(),
        }
    }

    #[test]
    fn no_tally_results_is_a_clear_error() {
        let err = template_data_from_tally_reports(vec![]).unwrap_err();
        assert!(err.to_string().contains("run its tally first"), "{err}");
    }

    #[test]
    fn a_posts_report_keeps_its_annotations_and_the_recorded_hash() {
        let data =
            template_data_from_tally_reports(vec![stored(&[("date_printed", "x")], Some("H"))])
                .unwrap();
        assert_eq!(data.execution_annotations["date_printed"], "x");
        assert_eq!(data.execution_annotations[RESULTS_HASH], "H");
    }

    #[test]
    fn without_a_recorded_hash_it_hashes_the_bytes_as_velvet_does() {
        let report = stored(&[], None);
        let expected = hash_b64(report.json.as_bytes()).unwrap();
        let data = template_data_from_tally_reports(vec![report]).unwrap();
        assert_eq!(data.execution_annotations[RESULTS_HASH], expected);
    }

    #[test]
    fn several_posts_names_no_single_results_hash() {
        let data = template_data_from_tally_reports(vec![
            stored(&[("a", "1")], Some("H1")),
            stored(&[("a", "2")], Some("H2")),
        ])
        .unwrap();
        assert_eq!(data.execution_annotations["a"], "1");
        assert!(!data.execution_annotations.contains_key(RESULTS_HASH));
    }
}
