// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use crate::{Check, Driver, Failure, Observed, OUT};
use anyhow::Result;
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    path::{Component, Path},
};
use tempfile::NamedTempFile;

const ARCHIVE_LIMIT: u64 = 32 * 1024 * 1024;
const REPORT_LIMIT: u64 = 2 * 1024 * 1024;

fn report_failure(reason: Observed) -> Failure {
    Failure::new(Check::TallyReport, reason)
}

pub fn stage_tally_report(driver: &Driver, tally_id: &str) -> Result<()> {
    let dir = driver
        .scratch
        .path()
        .to_str()
        .ok_or_else(|| report_failure(Observed::ReportWriteFailed))?;
    driver
        .step(&[
            "download-tally-results",
            "--tally-id",
            tally_id,
            "--election-event-id",
            &driver.event,
            "--output-dir",
            dir,
        ])
        .map_err(|_| report_failure(Observed::RequestFailed))?;
    let archive = File::open(driver.scratch.path().join("tally.tar.gz")).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            report_failure(Observed::Missing)
        } else {
            report_failure(Observed::ReportArchiveUnreadable)
        }
    })?;
    let size = archive
        .metadata()
        .map_err(|_| report_failure(Observed::ReportArchiveUnreadable))?
        .len();
    if size > ARCHIVE_LIMIT {
        return Err(report_failure(Observed::ReportArchiveTooLarge).into());
    }
    let report = aggregate_report(BufReader::new(archive), &driver.election)?;
    (|| -> Result<()> {
        let mut download = NamedTempFile::new_in(OUT)?;
        download.write_all(&report)?;
        download.persist_noclobber(Path::new(OUT).join("tally-report.html"))?;
        Ok(())
    })()
    .map_err(|_| report_failure(Observed::ReportWriteFailed).into())
}

fn validate_html(bytes: &[u8]) -> Result<()> {
    let html = std::str::from_utf8(bytes).map_err(|_| report_failure(Observed::ReportNotUtf8))?;
    if !html.contains("<title>Electoral Results</title>") {
        return Err(report_failure(Observed::ReportWrongTitle).into());
    }
    if !crate::fixture::CANDIDATES
        .iter()
        .all(|name| html.contains(*name))
    {
        return Err(report_failure(Observed::ReportMissingCandidates).into());
    }
    Ok(())
}

fn aggregate_report(mut source: impl BufRead, election: &str) -> Result<Vec<u8>> {
    let unreadable = || report_failure(Observed::ReportArchiveUnreadable);
    // Windmill 10.1 may write an uncompressed TAR to this filename. Do
    // not extract the workspace or publish arbitrary archive members.
    let tar_stream: Box<dyn Read> = if source
        .fill_buf()
        .map_err(|_| unreadable())?
        .starts_with(&[0x1f, 0x8b])
    {
        Box::new(flate2::read::GzDecoder::new(source))
    } else {
        Box::new(source)
    };
    let mut archive = tar::Archive::new(tar_stream.take(ARCHIVE_LIMIT));
    let mut report = None;
    for entry in archive.entries().map_err(|_| unreadable())? {
        let entry = entry.map_err(|_| unreadable())?;
        if !is_aggregate_path(entry.path().map_err(|_| unreadable())?.as_ref(), election) {
            continue;
        }
        if report.is_some() {
            return Err(report_failure(Observed::Duplicate).into());
        }
        if !entry.header().entry_type().is_file() {
            return Err(report_failure(Observed::ReportEntryUnsafe).into());
        }
        let size = entry.size();
        if size == 0 || size > REPORT_LIMIT {
            return Err(report_failure(Observed::ReportEntryInvalidSize).into());
        }
        let mut bytes = Vec::new();
        entry
            .take(REPORT_LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| report_failure(Observed::ReportEntryInvalidSize))?;
        if bytes.len() as u64 != size {
            return Err(report_failure(Observed::ReportEntryInvalidSize).into());
        }
        validate_html(&bytes)?;
        report = Some(bytes);
    }
    report.ok_or_else(|| report_failure(Observed::Missing).into())
}

fn is_aggregate_path(path: &Path, election: &str) -> bool {
    let mut parts = path.components().peekable();
    if parts.peek() == Some(&Component::CurDir) {
        parts.next();
    }
    let (
        Some(Component::Normal(output)),
        Some(Component::Normal(reports)),
        Some(Component::Normal(folder)),
        Some(Component::Normal(file)),
        None,
    ) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    )
    else {
        return false;
    };
    // Windmill archives the full tally workspace, not the reports directory.
    output == "output"
        && reports == "velvet-generate-reports"
        && file == "report.html"
        && (folder == format!("election__{election}").as_str()
            || folder == format!("election__City_council__{election}").as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ELECTION: &str = "6613b8ad-9700-4ef2-85a5-d0b72597f575";
    const GOOD: &[u8] = b"<html><title>Electoral Results</title>Alice, Bob, Carol</html>";
    const RENAMED: &str =
        "output/velvet-generate-reports/election__City_council__6613b8ad-9700-4ef2-85a5-d0b72597f575/report.html";

    fn tar_with(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, data) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o600);
            header.set_cksum();
            builder.append_data(&mut header, name, *data).unwrap();
        }
        builder.into_inner().unwrap()
    }

    #[test]
    fn uses_only_the_elections_original_aggregate_bytes() {
        let bytes = tar_with(&[
            (
                "output/velvet-generate-reports/election__other/report.html",
                b"not this election",
            ),
            (
                "election__City_council__6613b8ad-9700-4ef2-85a5-d0b72597f575/report.html",
                b"not the product path",
            ),
            ("area__district/report.html", b"not aggregate"),
            (RENAMED, GOOD),
            ("results.db", b"not a report"),
        ]);
        assert_eq!(aggregate_report(bytes.as_slice(), ELECTION).unwrap(), GOOD);
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gzip.write_all(&bytes).unwrap();
        let compressed = gzip.finish().unwrap();
        assert_eq!(
            aggregate_report(compressed.as_slice(), ELECTION).unwrap(),
            GOOD
        );
    }

    #[test]
    fn reports_only_allowlisted_reasons() {
        let reason = |value: &[u8]| {
            let error = validate_html(value).unwrap_err();
            error.downcast_ref::<Failure>().unwrap().actual.to_string()
        };
        assert_eq!(
            reason(b"not a title"),
            "report does not have the expected electoral results title"
        );
        assert_eq!(
            reason(b"<title>Electoral Results</title>Alice"),
            "report does not contain all three fixture candidates"
        );
        assert_eq!(reason(&[0xff]), "report is not UTF-8 HTML");
        let input = tar_with(&[(RENAMED, &[])]);
        let error = aggregate_report(input.as_slice(), ELECTION).unwrap_err();
        assert_eq!(
            error.downcast_ref::<Failure>().unwrap().actual.to_string(),
            "matching report is empty, oversized, or truncated"
        );
    }

    #[test]
    fn refuses_ambiguous_malformed_and_wrong_election_reports() {
        for files in [
            vec![(RENAMED, GOOD), (RENAMED, GOOD)],
            vec![(RENAMED, b"not a product report".as_slice())],
            vec![("election__other/report.html", GOOD)],
        ] {
            assert!(aggregate_report(tar_with(&files).as_slice(), ELECTION).is_err());
        }
        assert!(!is_aggregate_path(
            Path::new("/outside").join(RENAMED).as_path(),
            ELECTION
        ));
        assert!(!is_aggregate_path(
            Path::new("../outside").join(RENAMED).as_path(),
            ELECTION
        ));
    }
}
