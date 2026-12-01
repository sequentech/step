// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Report definitions, as they appear in an import bundle.
//!
//! Moved here from `windmill::postgres::reports` and
//! `windmill::services::reports::template_renderer` so that the tools which
//! *write* an import describe reports the same way the importer reads them.
//! windmill re-exports these, so its own call sites are unchanged.
//!
//! The database mapping (`ReportWrapper`, `TryFrom<Row>`) deliberately stays in
//! windmill: it needs `tokio_postgres`, which has no place in a module that has
//! to compile to WASM.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use strum_macros::{Display, EnumString, IntoStaticStr};

/// How a generated report document is protected.
///
/// Serialized `snake_case`. There are exactly two: a report is either readable
/// or encrypted with a password configured alongside it.
#[allow(non_camel_case_types)]
#[derive(
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    IntoStaticStr,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum EReportEncryption {
    Unencrypted,
    ConfiguredPassword,
}

/// Schedule for a report that regenerates itself and mails the result.
///
/// Every field defaults, because a report without a cron config is the normal
/// case and an absent key must not fail deserialization.
#[derive(Serialize, Deserialize, Eq, PartialEq, Debug, Clone, Default)]
pub struct ReportCronConfig {
    #[serde(default)]
    pub is_active: bool,
    #[serde(default)]
    pub last_document_produced: Option<String>,
    #[serde(default)]
    pub cron_expression: String,
    #[serde(default)]
    pub email_recipients: Vec<String>,
    #[serde(default)]
    pub executer_username: String,
}

/// One report definition.
///
/// `permission_label` is a list here, unlike `Election::permission_label`, which
/// is a single string. Both are matched against the administrator's
/// `permission_labels` attribute, and an entity carrying a label nobody holds is
/// invisible in the Admin Portal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub id: String,
    pub election_event_id: String,
    pub tenant_id: String,
    pub election_id: Option<String>,
    pub report_type: String,
    pub template_alias: Option<String>,
    pub encryption_policy: EReportEncryption,
    pub cron_config: Option<ReportCronConfig>,
    pub created_at: DateTime<Utc>,
    pub permission_label: Option<Vec<String>>,
    /// How many copies each generation prints. Absent means the type's
    /// default, `ReportType::default_copies`.
    #[serde(default)]
    pub copies: Option<u32>,
    /// The formats each generation writes. Absent means the platform's
    /// default for the type.
    #[serde(default)]
    pub output_formats: Option<Vec<ReportFormat>>,
}

/// A format a report can be generated in.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    Display,
    EnumString,
)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase")]
pub enum ReportFormat {
    Pdf,
    Csv,
    Xml,
    Sql,
}

/// The `copies` cell of a reports CSV: empty or absent is `None`.
pub fn parse_copies(cell: Option<&str>) -> Result<Option<u32>, String> {
    match cell.map(str::trim).filter(|cell| !cell.is_empty()) {
        None => Ok(None),
        Some(text) => match text.parse::<u32>() {
            Ok(count) if count > 0 => Ok(Some(count)),
            _ => Err(format!(
                "copies must be a whole number of at least 1, not '{text}'"
            )),
        },
    }
}

/// The `output_formats` cell of a reports CSV, `|`-separated: empty or
/// absent is `None`.
pub fn parse_output_formats(
    cell: Option<&str>,
) -> Result<Option<Vec<ReportFormat>>, String> {
    match cell.map(str::trim).filter(|cell| !cell.is_empty()) {
        None => Ok(None),
        Some(text) => text
            .split(super::emit::MULTI_VALUE_SEPARATOR)
            .map(|name| {
                ReportFormat::from_str(name.trim())
                    .map_err(|_| format!("'{name}' is not a report format"))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
    }
}

impl ReportType {
    /// Every report type, in the order a screen lists them.
    pub const ALL: [ReportType; 10] = [
        ReportType::ELECTORAL_RESULTS,
        ReportType::PARTICIPATION_REPORT,
        ReportType::ACTIVITY_LOGS,
        ReportType::INITIALIZATION_REPORT,
        ReportType::BALLOT_IMAGES,
        ReportType::BALLOT_RECEIPT,
        ReportType::MANUAL_VERIFICATION,
        ReportType::CREDENTIALS,
        ReportType::TRANSMISSION_REPORT,
        ReportType::OV_WHO_VOTED,
    ];

    /// The formats a report of this type can be generated in, the first
    /// being its default: PDF and XML for the election returns, PDF, CSV
    /// and SQL for the activity logs, PDF and CSV for the list of voters
    /// who voted, and PDF for the rest.
    pub fn formats(&self) -> &'static [ReportFormat] {
        match self {
            ReportType::ELECTORAL_RESULTS => {
                &[ReportFormat::Pdf, ReportFormat::Xml]
            }
            ReportType::ACTIVITY_LOGS => {
                &[ReportFormat::Pdf, ReportFormat::Csv, ReportFormat::Sql]
            }
            ReportType::OV_WHO_VOTED => &[ReportFormat::Pdf, ReportFormat::Csv],
            ReportType::INITIALIZATION_REPORT
            | ReportType::BALLOT_IMAGES
            | ReportType::BALLOT_RECEIPT
            | ReportType::MANUAL_VERIFICATION
            | ReportType::PARTICIPATION_REPORT
            | ReportType::CREDENTIALS
            | ReportType::TRANSMISSION_REPORT => &[ReportFormat::Pdf],
        }
    }

    /// The copies a report of this type prints when its row sets none:
    /// COMELEC's ten of the initialization report and of the election
    /// returns, and one of every other report. A row's own copies win.
    pub fn default_copies(&self) -> u32 {
        match self {
            ReportType::INITIALIZATION_REPORT
            | ReportType::ELECTORAL_RESULTS => 10,
            ReportType::PARTICIPATION_REPORT
            | ReportType::ACTIVITY_LOGS
            | ReportType::BALLOT_IMAGES
            | ReportType::BALLOT_RECEIPT
            | ReportType::MANUAL_VERIFICATION
            | ReportType::CREDENTIALS
            | ReportType::TRANSMISSION_REPORT
            | ReportType::OV_WHO_VOTED => 1,
        }
    }

    /// The default copies of the report type named `name`, as a report row
    /// stores it: one for a name that is no report type.
    pub fn default_copies_of(name: &str) -> u32 {
        ReportType::from_str(name.trim())
            .map(|kind| kind.default_copies())
            .unwrap_or(1)
    }

    /// The formats a generation of this report writes itself. The election
    /// returns' XML is not one of them: the transmission package writes it.
    pub fn generated_formats(&self) -> Vec<ReportFormat> {
        self.formats()
            .iter()
            .copied()
            .filter(|format| {
                !(*self == ReportType::ELECTORAL_RESULTS
                    && *format == ReportFormat::Xml)
            })
            .collect()
    }

    /// The formats a generation writes for a report that asks for none: the
    /// first it writes, and for the list of voters who voted its PDF and its
    /// CSV, which list the same voters.
    pub fn default_formats(&self) -> Vec<ReportFormat> {
        let generated = self.generated_formats();
        match self {
            ReportType::OV_WHO_VOTED => generated,
            _ => generated.into_iter().take(1).collect(),
        }
    }

    /// The formats one generation writes for a report that asks for
    /// `requested`: each once, in the order asked, or the type's default
    /// when it asks for none or only for formats written elsewhere. A format
    /// the type does not support is refused.
    pub fn generation_formats(
        &self,
        requested: Option<&[ReportFormat]>,
    ) -> Result<Vec<ReportFormat>, String> {
        let supported = self.formats();
        let generated = self.generated_formats();
        let mut formats: Vec<ReportFormat> = Vec::new();
        for format in requested.unwrap_or_default() {
            if !supported.contains(format) {
                let supported: Vec<String> =
                    supported.iter().map(ToString::to_string).collect();
                return Err(format!(
                    "the {self} report cannot be generated in {format}: it \
                     supports {}",
                    supported.join(", ")
                ));
            }
            if generated.contains(format) && !formats.contains(format) {
                formats.push(*format);
            }
        }
        if formats.is_empty() {
            formats.extend(self.default_formats());
        }
        Ok(formats)
    }
}

impl ReportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            ReportFormat::Pdf => "pdf",
            ReportFormat::Csv => "csv",
            ReportFormat::Xml => "xml",
            ReportFormat::Sql => "sql",
        }
    }

    pub fn media_type(self) -> &'static str {
        match self {
            ReportFormat::Pdf => "application/pdf",
            ReportFormat::Csv => "text/csv",
            ReportFormat::Xml => "application/xml",
            ReportFormat::Sql => "application/sql",
        }
    }
}

impl Report {
    /// How many copies each generation prints: the report's own, or its
    /// type's default when it sets none.
    pub fn copy_count(&self) -> u32 {
        self.copies
            .unwrap_or_else(|| ReportType::default_copies_of(&self.report_type))
            .max(1)
    }
}

/// The kinds of report the platform can generate.
///
/// `Report::report_type` is a `String` rather than this enum because the column
/// is free text in the database; this is the set a writer should choose from.
#[allow(non_camel_case_types)]
#[derive(
    Display, Serialize, Deserialize, Debug, PartialEq, Eq, Clone, EnumString,
)]
pub enum ReportType {
    INITIALIZATION_REPORT,
    ELECTORAL_RESULTS,
    BALLOT_IMAGES,
    BALLOT_RECEIPT,
    ACTIVITY_LOGS,
    MANUAL_VERIFICATION,
    PARTICIPATION_REPORT,
    CREDENTIALS,
    TRANSMISSION_REPORT,
    /// The list of voters who cast an accepted ballot, per Post and area.
    /// The name is the one release/9.0 stored, so its report rows import.
    OV_WHO_VOTED,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn every_report_type_is_listed_once() {
        let names: std::collections::BTreeSet<String> =
            ReportType::ALL.iter().map(ToString::to_string).collect();
        assert_eq!(names.len(), ReportType::ALL.len());
        for name in &names {
            assert!(ReportType::from_str(name).is_ok());
        }
    }

    #[test]
    fn each_report_type_offers_its_formats_default_first() {
        assert_eq!(
            ReportType::ELECTORAL_RESULTS.formats(),
            &[ReportFormat::Pdf, ReportFormat::Xml]
        );
        assert_eq!(
            ReportType::ACTIVITY_LOGS.formats(),
            &[ReportFormat::Pdf, ReportFormat::Csv, ReportFormat::Sql]
        );
        assert_eq!(ReportType::BALLOT_RECEIPT.formats(), &[ReportFormat::Pdf]);
        assert_eq!(
            ReportType::TRANSMISSION_REPORT.formats(),
            &[ReportFormat::Pdf]
        );
    }

    fn report_of(report_type: &str, copies: Option<u32>) -> Report {
        Report {
            id: "report".to_string(),
            election_event_id: "event".to_string(),
            tenant_id: "tenant".to_string(),
            election_id: None,
            report_type: report_type.to_string(),
            template_alias: None,
            encryption_policy: EReportEncryption::Unencrypted,
            cron_config: None,
            created_at: Utc::now(),
            permission_label: None,
            copies,
            output_formats: None,
        }
    }

    #[test]
    fn the_initialization_report_and_the_returns_print_ten_copies_by_default() {
        for kind in ReportType::ALL {
            let expected = match kind {
                ReportType::INITIALIZATION_REPORT
                | ReportType::ELECTORAL_RESULTS => 10,
                _ => 1,
            };
            assert_eq!(kind.default_copies(), expected, "{kind}");
            assert_eq!(
                report_of(&kind.to_string(), None).copy_count(),
                expected,
                "{kind}"
            );
        }
    }

    #[test]
    fn a_report_that_sets_its_copies_prints_those() {
        for kind in [
            ReportType::INITIALIZATION_REPORT,
            ReportType::ELECTORAL_RESULTS,
            ReportType::ACTIVITY_LOGS,
        ] {
            assert_eq!(report_of(&kind.to_string(), Some(1)).copy_count(), 1);
            assert_eq!(report_of(&kind.to_string(), Some(3)).copy_count(), 3);
        }
        assert_eq!(report_of("NOT_A_REPORT_TYPE", None).copy_count(), 1);
        assert_eq!(ReportType::default_copies_of(" ELECTORAL_RESULTS "), 10);
        assert_eq!(ReportType::default_copies_of("NOT_A_REPORT_TYPE"), 1);
    }

    #[test]
    fn the_transmission_report_is_listed_among_the_report_types() {
        assert!(ReportType::ALL.contains(&ReportType::TRANSMISSION_REPORT));
        assert_eq!(
            ReportType::from_str("TRANSMISSION_REPORT"),
            Ok(ReportType::TRANSMISSION_REPORT)
        );
    }

    #[test]
    fn the_voters_who_voted_list_is_a_pdf_and_a_csv_of_the_same_rows() {
        // Annex A D.5 asks for PDF and CSV or SQL. The SQL schema is an open
        // decision (VOTE-REPORTS D3), so only PDF and CSV are offered.
        assert!(ReportType::ALL.contains(&ReportType::OV_WHO_VOTED));
        assert_eq!(
            ReportType::from_str("OV_WHO_VOTED"),
            Ok(ReportType::OV_WHO_VOTED)
        );
        assert_eq!(
            ReportType::OV_WHO_VOTED.formats(),
            &[ReportFormat::Pdf, ReportFormat::Csv]
        );
        assert_eq!(
            ReportType::OV_WHO_VOTED.generation_formats(None),
            Ok(vec![ReportFormat::Pdf, ReportFormat::Csv]),
            "the list is a PDF and a CSV of the same voters unless its \
             report asks for one"
        );
        assert_eq!(
            ReportType::OV_WHO_VOTED
                .generation_formats(Some(&[]))
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            ReportType::OV_WHO_VOTED
                .generation_formats(Some(&[ReportFormat::Csv])),
            Ok(vec![ReportFormat::Csv])
        );
        assert_eq!(
            ReportType::OV_WHO_VOTED.generation_formats(Some(&[
                ReportFormat::Pdf,
                ReportFormat::Csv
            ])),
            Ok(vec![ReportFormat::Pdf, ReportFormat::Csv])
        );
        assert_eq!(
            ReportType::OV_WHO_VOTED
                .generation_formats(Some(&[ReportFormat::Sql])),
            Err("the OV_WHO_VOTED report cannot be generated in sql: it \
                 supports pdf, csv"
                .to_string())
        );
    }

    #[test]
    fn a_generation_writes_the_formats_its_report_asks_for() {
        let logs = ReportType::ACTIVITY_LOGS;
        assert_eq!(logs.generation_formats(None), Ok(vec![ReportFormat::Pdf]));
        assert_eq!(
            logs.generation_formats(Some(&[])),
            Ok(vec![ReportFormat::Pdf])
        );
        assert_eq!(
            logs.generation_formats(Some(&[
                ReportFormat::Sql,
                ReportFormat::Csv,
                ReportFormat::Sql,
            ])),
            Ok(vec![ReportFormat::Sql, ReportFormat::Csv])
        );
    }

    #[test]
    fn a_format_the_type_does_not_support_is_refused() {
        assert_eq!(
            ReportType::PARTICIPATION_REPORT.generation_formats(Some(&[
                ReportFormat::Pdf,
                ReportFormat::Csv
            ])),
            Err(
                "the PARTICIPATION_REPORT report cannot be generated in csv: \
                 it supports pdf"
                    .to_string()
            )
        );
        assert_eq!(
            ReportType::ACTIVITY_LOGS
                .generation_formats(Some(&[ReportFormat::Xml])),
            Err("the ACTIVITY_LOGS report cannot be generated in xml: it \
                 supports pdf, csv, sql"
                .to_string())
        );
    }

    #[test]
    fn the_returns_xml_is_left_to_the_transmission_package() {
        let returns = ReportType::ELECTORAL_RESULTS;
        assert_eq!(returns.generated_formats(), vec![ReportFormat::Pdf]);
        assert_eq!(
            returns.generation_formats(Some(&[
                ReportFormat::Pdf,
                ReportFormat::Xml
            ])),
            Ok(vec![ReportFormat::Pdf])
        );
        assert_eq!(
            returns.generation_formats(Some(&[ReportFormat::Xml])),
            Ok(vec![ReportFormat::Pdf])
        );
        for report_type in ReportType::ALL {
            let generated = report_type.generated_formats();
            assert_eq!(generated.first(), report_type.formats().first());
            assert!(generated
                .iter()
                .all(|format| report_type.formats().contains(format)));
        }
    }

    #[test]
    fn a_report_prints_its_types_default_unless_it_says_otherwise() {
        let mut report: Report = serde_json::from_value(serde_json::json!({
            "id": "r",
            "election_event_id": "e",
            "tenant_id": "t",
            "election_id": null,
            "report_type": "ELECTORAL_RESULTS",
            "template_alias": null,
            "encryption_policy": "unencrypted",
            "cron_config": null,
            "created_at": "2026-01-01T00:00:00Z",
            "permission_label": null
        }))
        .unwrap();
        assert_eq!(report.copy_count(), 10);
        report.copies = Some(0);
        assert_eq!(report.copy_count(), 1);
        report.copies = Some(1);
        assert_eq!(report.copy_count(), 1);
        report.copies = Some(7);
        assert_eq!(report.copy_count(), 7);
    }

    #[test]
    fn a_format_names_its_file() {
        assert_eq!(ReportFormat::Pdf.extension(), "pdf");
        assert_eq!(ReportFormat::Csv.media_type(), "text/csv");
        assert_eq!(ReportFormat::Sql.media_type(), "application/sql");
        assert_eq!(ReportFormat::Xml.media_type(), "application/xml");
        assert_eq!(ReportFormat::Pdf.media_type(), "application/pdf");
        assert_eq!(ReportFormat::Sql.extension(), "sql");
    }

    #[test]
    fn a_format_reads_and_writes_lowercase() {
        assert_eq!(ReportFormat::from_str("xml").unwrap(), ReportFormat::Xml);
        assert!(ReportFormat::from_str("docx").is_err());
        assert_eq!(
            serde_json::to_string(&ReportFormat::Pdf).unwrap(),
            "\"pdf\""
        );
    }

    #[test]
    fn the_csv_cells_read_back_what_the_builder_wrote() {
        assert_eq!(parse_copies(None), Ok(None));
        assert_eq!(parse_copies(Some("")), Ok(None));
        assert_eq!(parse_copies(Some("7")), Ok(Some(7)));
        assert!(parse_copies(Some("0")).is_err());
        assert!(parse_copies(Some("seven")).is_err());

        assert_eq!(parse_output_formats(Some("")), Ok(None));
        assert_eq!(
            parse_output_formats(Some("pdf|xml")),
            Ok(Some(vec![ReportFormat::Pdf, ReportFormat::Xml]))
        );
        assert!(parse_output_formats(Some("pdf|docx")).is_err());
    }

    #[test]
    fn a_report_without_copies_or_formats_still_reads() {
        let report: Report = serde_json::from_value(serde_json::json!({
            "id": "r",
            "election_event_id": "e",
            "tenant_id": "t",
            "election_id": null,
            "report_type": "ELECTORAL_RESULTS",
            "template_alias": null,
            "encryption_policy": "unencrypted",
            "cron_config": null,
            "created_at": "2026-01-01T00:00:00Z",
            "permission_label": null
        }))
        .unwrap();
        assert_eq!(report.copies, None);
        assert_eq!(report.output_formats, None);
    }

    #[test]
    fn encryption_policy_serializes_snake_case() {
        // The importer reads this straight out of a CSV column, so the wire form
        // is part of the file format rather than an implementation detail.
        assert_eq!(
            serde_json::to_string(&EReportEncryption::ConfiguredPassword)
                .unwrap(),
            "\"configured_password\""
        );
        assert_eq!(
            serde_json::to_string(&EReportEncryption::Unencrypted).unwrap(),
            "\"unencrypted\""
        );
    }

    #[test]
    fn encryption_policy_parses_from_the_csv_spelling() {
        assert_eq!(
            EReportEncryption::from_str("configured_password").unwrap(),
            EReportEncryption::ConfiguredPassword
        );
        assert!(EReportEncryption::from_str("generated_password").is_err());
    }

    #[test]
    fn cron_config_tolerates_an_empty_object() {
        // An absent key must not fail deserialization: most reports have no cron.
        let parsed: ReportCronConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, ReportCronConfig::default());
        assert!(!parsed.is_active);
    }

    #[test]
    fn cron_config_round_trips_the_shape_the_workbook_writes() {
        let source = r#"{"is_active":true,"last_document_produced":null,
            "cron_expression":"46 0 * * *","email_recipients":["ops@example.org"],
            "executer_username":"admin"}"#;
        let parsed: ReportCronConfig = serde_json::from_str(source).unwrap();
        assert!(parsed.is_active);
        assert_eq!(parsed.cron_expression, "46 0 * * *");
        assert_eq!(parsed.email_recipients, vec!["ops@example.org"]);
    }

    #[test]
    fn every_report_type_round_trips() {
        for name in [
            "INITIALIZATION_REPORT",
            "ELECTORAL_RESULTS",
            "BALLOT_IMAGES",
            "BALLOT_RECEIPT",
            "ACTIVITY_LOGS",
            "MANUAL_VERIFICATION",
            "PARTICIPATION_REPORT",
            "CREDENTIALS",
            "TRANSMISSION_REPORT",
            "OV_WHO_VOTED",
        ] {
            let parsed = ReportType::from_str(name)
                .unwrap_or_else(|_| panic!("{name} should be a ReportType"));
            assert_eq!(parsed.to_string(), name);
        }
    }

    #[test]
    fn permission_label_is_a_list() {
        // Election::permission_label is a single string; getting these the wrong
        // way round fails deserialization at import time.
        let source = r#"{"id":"a","election_event_id":"b","tenant_id":"c",
            "election_id":null,"report_type":"ACTIVITY_LOGS","template_alias":null,
            "encryption_policy":"unencrypted","cron_config":null,
            "created_at":"2026-01-01T00:00:00Z","permission_label":["x","y"]}"#;
        let parsed: Report = serde_json::from_str(source).unwrap();
        assert_eq!(parsed.permission_label, Some(vec!["x".into(), "y".into()]));
    }
}
