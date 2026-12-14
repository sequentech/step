// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use crate::{Check, Driver, Failure, Observed, OUT, S3};
use anyhow::Result;
use reqwest::Url;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};
use tempfile::NamedTempFile;
use uuid::Uuid;

const REPORT_LIMIT: u64 = 2 * 1024 * 1024;
// Windmill uses the system template seeded in the test MinIO, not Velvet’s fallback template.
const REPORT_TITLE: &str = "<title>Election Results</title>";
const FIND_REPORT: &str = "query ($tenant:uuid!,$event:uuid!,$election:uuid!,$result:uuid!) {
  results: sequent_backend_results_election(where:{tenant_id:{_eq:$tenant},
    election_event_id:{_eq:$event},election_id:{_eq:$election},results_event_id:{_eq:$result}},limit:2) {
    documents
  }
}";
const FETCH_REPORT: &str = "query ($event:String!,$doc:String!) {
  fetchDocument(election_event_id:$event,document_id:$doc){url}
}";

#[derive(Deserialize)]
struct CliSession {
    auth_token: String,
}

fn fail(reason: Observed) -> Failure {
    Failure::new(Check::TallyReport, reason)
}

fn report_id(value: &Value) -> Result<Uuid> {
    let rows = value["results"]
        .as_array()
        .ok_or_else(|| fail(Observed::InvalidResponse))?;
    let report = match rows.as_slice() {
        [] => return Err(fail(Observed::Missing).into()),
        [report] => report,
        _ => return Err(fail(Observed::Duplicate).into()),
    };
    Uuid::parse_str(
        report["documents"]["html"]
            .as_str()
            .ok_or_else(|| fail(Observed::Missing))?,
    )
    .map_err(|_| fail(Observed::InvalidResponse).into())
}

fn report_url(value: &Value, tenant: &str, event: &str, doc: Uuid) -> Result<Url> {
    let raw = value["fetchDocument"]["url"]
        .as_str()
        .ok_or_else(|| fail(Observed::Missing))?;
    let url = Url::parse(raw).map_err(|_| fail(Observed::InvalidResponse))?;
    let s3 = Url::parse(S3).map_err(|_| fail(Observed::InvalidResponse))?;
    let path = format!("/tenant-{tenant}/event-{event}/document-{doc}/report.html");
    if url.origin() != s3.origin()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !url.path().ends_with(&path)
    {
        return Err(fail(Observed::InvalidResponse).into());
    }
    Ok(url)
}

fn validate_html(bytes: &[u8]) -> Result<()> {
    let html = std::str::from_utf8(bytes).map_err(|_| fail(Observed::ReportNotUtf8))?;
    if !html.contains(REPORT_TITLE) {
        return Err(fail(Observed::ReportWrongTitle).into());
    }
    if !crate::fixture::CANDIDATES
        .iter()
        .all(|name| html.contains(*name))
    {
        return Err(fail(Observed::ReportMissingCandidates).into());
    }
    Ok(())
}

pub fn stage_tally_report(driver: &Driver, result_id: &str) -> Result<()> {
    // Windmill registers the real aggregate HTML separately from the complete
    // workspace archive. Request that one event-scoped document just as the
    // Admin Portal does. Never download or extract an archive of ballot data.
    let results = driver.query(None, FIND_REPORT, json!({
        "tenant":driver.tenant, "event":driver.event, "election":driver.election, "result":result_id
    }))?;
    let doc = report_id(&results)?;
    // Reuse the synthetic administrator session the Step CLI created in this
    // private scratch directory. Never return or log the session or signed URL.
    let session = File::open(driver.scratch.path().join("config/configuration.json"))
        .ok()
        .and_then(|file| serde_json::from_reader::<_, CliSession>(file).ok())
        .filter(|session| !session.auth_token.is_empty())
        .ok_or_else(|| fail(Observed::ReportSessionMissing))?;
    let result = driver.query(
        Some(&session.auth_token),
        FETCH_REPORT,
        json!({"event":driver.event,"doc":doc.to_string()}),
    )?;
    let url = report_url(&result, &driver.tenant, &driver.event, doc)?;
    // Driver disallows redirects and proxies. The signature stays with the
    // one verified MinIO origin; there is no authorization header on this GET.
    let response = driver.http.get(url).send().map_err(|err| {
        fail(if err.is_timeout() {
            Observed::Timeout
        } else {
            Observed::RequestFailed
        })
    })?;
    if !response.status().is_success() {
        return Err(fail(Observed::HttpStatus(response.status().as_u16())).into());
    }
    let mut bytes = Vec::new();
    response
        .take(REPORT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| fail(Observed::RequestFailed))?;
    if bytes.is_empty() || bytes.len() as u64 > REPORT_LIMIT {
        return Err(fail(Observed::ReportEntryInvalidSize).into());
    }
    validate_html(&bytes)?;
    (|| -> Result<()> {
        let mut download = NamedTempFile::new_in(OUT)?;
        download.write_all(&bytes)?;
        download.persist_noclobber(Path::new(OUT).join("tally-report.html"))?;
        Ok(())
    })()
    .map_err(|_| fail(Observed::ReportWriteFailed).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    const DOC: &str = "6613b8ad-9700-4ef2-85a5-d0b72597f575";

    #[test]
    fn uses_only_one_completed_election_document() {
        let result = |html| json!({"documents":{"html":html}});
        let row = result(DOC);
        let id = report_id(&json!({"results":[row]})).unwrap();
        assert_eq!(id.to_string(), DOC);
        assert!(report_id(&json!({"results":[row.clone(),row]})).is_err());
        assert!(report_id(&json!({"results":[result("not a UUID")]})).is_err());
        assert!(report_id(&json!({"results":[]})).is_err());
    }

    #[test]
    fn signed_url_must_stay_on_the_fixture_origin_and_exact_event_and_document() {
        let id = Uuid::parse_str(DOC).unwrap();
        let url =
            format!("{S3}/bucket/tenant-t/event-e/document-{id}/report.html?signature=fixture");
        let parse = |value: &str| report_url(&json!({"fetchDocument":{"url":value}}), "t", "e", id);
        assert_eq!(parse(&url).unwrap().as_str(), url);
        for bad in [
            url.replace("minio", "elsewhere"),
            url.replace("event-e", "event-f"),
            url.replace("report.html", "ballots.tar"),
            format!("{url}#fragment"),
        ] {
            let error = parse(&bad).unwrap_err();
            assert!(!error.to_string().contains("signature"));
        }
    }

    #[test]
    fn validates_exact_html_without_rewriting_the_published_bytes() {
        let system_template = include_str!(
            "../../../../.devcontainer/minio/public-assets/electoral_results_system.hbs"
        );
        assert!(system_template.contains(REPORT_TITLE));
        assert!(validate_html(
            b"<title>Electoral Results</title>Alice, Bob, Carol"
        ).is_err());
        assert!(validate_html(
            b"<!DOCTYPE html><html><title>Election Results</title>Alice, Bob, Carol</html>"
        )
        .is_ok());
        for (bytes, reason) in [
            (
                b"not a title".as_slice(),
                "report does not have the expected electoral results title",
            ),
            (
                b"<title>Election Results</title>Alice".as_slice(),
                "report does not contain all three fixture candidates",
            ),
            (&[0xff], "report is not UTF-8 HTML"),
        ] {
            assert_eq!(
                validate_html(bytes)
                    .unwrap_err()
                    .downcast_ref::<Failure>()
                    .unwrap()
                    .actual
                    .to_string(),
                reason
            );
        }
    }
}
