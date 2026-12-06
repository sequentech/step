// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The EMS-OV Configuration Report (`CONFIGURATION_REPORT`, meta#15660 item
//! 5): a print of the signed configuration package an election event was
//! imported from, as a PDF and a CSV of the same rows. It names the
//! configuration, its revision and manifest SHA-256, and lists the ballot
//! designs, the report settings with their template digests, the approvals
//! and every file of the package with its hash, and how many rows each of
//! these sections has.
//!
//! Read-only: it reads the stored manifest and touches no digest. An event
//! not imported from a package has nothing to print and is refused.

use super::generation::GeneratedFile;
use super::report_variables::{
    get_app_hash, get_app_version, get_date_and_time, get_report_hash, ExecutionAnnotations,
};
use super::template_renderer::*;
use super::utils::defuse_formula;
use crate::postgres::configuration_packages::manifest_of_event;
use crate::postgres::reports::{ReportFormat, ReportType};
use crate::services::reports::activity_log::csv_export_writer;
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use deadpool_postgres::Transaction;
use sequent_core::election_config::manifest::{ConfigurationStamp, FileEntry, Manifest};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tokio::sync::OnceCell;
use tracing::instrument;

const NONE: &str = "-";

/// The columns of the CSV, in order.
pub const CSV_COLUMNS: [&str; 6] = [
    "configuration",
    "revision",
    "manifest_sha256",
    "section",
    "item",
    "detail",
];

/// One line of the print.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigurationRow {
    pub section: String,
    pub item: String,
    pub detail: String,
}

/// How many rows of the print a section has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionCount {
    pub section: String,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigurationPrint {
    pub configuration: String,
    pub configuration_name: String,
    pub revision: u64,
    pub manifest_sha256: String,
    pub content_sha256: String,
    pub previous_revision: Option<u64>,
    pub previous_manifest_sha256: Option<String>,
    pub produced_at: String,
    pub rows: Vec<ConfigurationRow>,
    /// Each section's row count, in the order the rows list the sections.
    #[serde(default)]
    pub sections: Vec<SectionCount>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserData {
    #[serde(flatten)]
    pub print: ConfigurationPrint,
    pub execution_annotations: ExecutionAnnotations,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemData {
    pub rendered_user_template: String,
}

fn row(section: &str, item: impl Into<String>, detail: impl Into<String>) -> ConfigurationRow {
    ConfigurationRow {
        section: section.to_string(),
        item: item.into(),
        detail: detail.into(),
    }
}

fn file_rows(prefix: &str, files: &[FileEntry], rows: &mut Vec<ConfigurationRow>) {
    for file in files {
        let path = if prefix.is_empty() {
            file.path.clone()
        } else {
            format!("{prefix}/{}", file.path)
        };
        rows.push(row(
            "File",
            path.clone(),
            format!("sha256 {} ({} bytes)", file.sha256, file.size),
        ));
        file_rows(&path, &file.members, rows);
    }
}

/// Each section's row count, in the order the rows list the sections.
pub fn section_counts(rows: &[ConfigurationRow]) -> Vec<SectionCount> {
    let mut sections: Vec<SectionCount> = Vec::new();
    for line in rows {
        match sections
            .iter_mut()
            .find(|section| section.section == line.section)
        {
            Some(section) => section.count += 1,
            None => sections.push(SectionCount {
                section: line.section.clone(),
                count: 1,
            }),
        }
    }
    sections
}

/// The print of a manifest whose digest is `manifest_sha256`.
pub fn print(manifest: &Manifest, manifest_sha256: &str) -> ConfigurationPrint {
    let content = &manifest.content;
    let mut rows = Vec::new();
    for design in &content.ballot_designs {
        rows.push(row(
            "Ballot design",
            format!("{} / {}", design.election, design.area),
            format!("version {}, sha256 {}", design.version, design.sha256),
        ));
    }
    for setting in &content.reports {
        let formats: Vec<String> = setting.formats.iter().map(ToString::to_string).collect();
        rows.push(row(
            "Report",
            setting.report_type.clone(),
            format!(
                "formats {}, copies {}, template {}, template sha256 {}",
                if formats.is_empty() {
                    NONE.to_string()
                } else {
                    formats.join(" ")
                },
                setting.copies,
                setting.template.as_deref().unwrap_or(NONE),
                setting.template_sha256.as_deref().unwrap_or(NONE),
            ),
        ));
    }
    for companion in &content.companion_events {
        rows.push(row(
            "Companion event",
            serde_json::to_string(companion).unwrap_or_default(),
            "",
        ));
    }
    for approval in &manifest.approvals {
        rows.push(row(
            "Approval",
            format!("{} ({})", approval.name, approval.role),
            format!("signed at {}", approval.signed_at),
        ));
    }
    file_rows("", &content.files, &mut rows);
    ConfigurationPrint {
        configuration: manifest.configuration.external_id.clone(),
        configuration_name: manifest.configuration.name.clone(),
        revision: manifest.configuration.revision,
        manifest_sha256: manifest_sha256.to_string(),
        content_sha256: manifest.content_sha256.clone(),
        previous_revision: manifest.configuration.previous.as_ref().map(|p| p.revision),
        previous_manifest_sha256: manifest
            .configuration
            .previous
            .as_ref()
            .map(|p| p.manifest_sha256.clone()),
        produced_at: manifest.produced.at.clone(),
        sections: section_counts(&rows),
        rows,
    }
}

pub fn write_csv<W: std::io::Write>(
    print: &ConfigurationPrint,
    writer: W,
    stamp: Option<&ConfigurationStamp>,
) -> Result<W> {
    let mut csv = csv_export_writer(writer, stamp)?;
    csv.write_record(CSV_COLUMNS)
        .context("Error writing the CSV header")?;
    for line in &print.rows {
        let record = [
            print.configuration.clone(),
            print.revision.to_string(),
            print.manifest_sha256.clone(),
            line.section.clone(),
            line.item.clone(),
            line.detail.clone(),
        ]
        .map(|cell| defuse_formula(&cell));
        csv.write_record(&record)
            .context("Error writing a CSV row")?;
    }
    csv.into_inner()
        .map_err(|error| anyhow!("Error finishing the CSV: {error}"))
}

#[derive(Debug)]
pub struct ConfigurationReportTemplate {
    ids: ReportOrigins,
    print: OnceCell<ConfigurationPrint>,
}

impl ConfigurationReportTemplate {
    pub fn new(ids: ReportOrigins) -> Self {
        ConfigurationReportTemplate {
            ids,
            print: OnceCell::new(),
        }
    }

    async fn print(&self, hasura_transaction: &Transaction<'_>) -> Result<&ConfigurationPrint> {
        self.print
            .get_or_try_init(|| async {
                let (manifest, sha256) = manifest_of_event(
                    hasura_transaction,
                    &self.ids.tenant_id,
                    &self.ids.election_event_id,
                )
                .await?
                .ok_or_else(|| {
                    anyhow!(
                        "The election event was not imported from a configuration package: \
                         there is no configuration to print"
                    )
                })?;
                Ok(print(&manifest, &sha256))
            })
            .await
    }
}

#[async_trait]
impl TemplateRenderer for ConfigurationReportTemplate {
    type UserData = UserData;
    type SystemData = SystemData;

    fn get_report_type(&self) -> ReportType {
        ReportType::CONFIGURATION_REPORT
    }

    fn get_tenant_id(&self) -> String {
        self.ids.tenant_id.clone()
    }

    fn get_election_event_id(&self) -> String {
        self.ids.election_event_id.clone()
    }

    fn get_initial_template_alias(&self) -> Option<String> {
        self.ids.template_alias.clone()
    }

    fn get_report_origin(&self) -> ReportOriginatedFrom {
        self.ids.report_origin
    }

    fn get_election_id(&self) -> Option<String> {
        self.ids.election_id.clone()
    }

    fn requested_by(&self) -> Option<String> {
        self.ids.executer_username.clone()
    }

    fn base_name(&self) -> String {
        "configuration_report".to_string()
    }

    fn prefix(&self) -> String {
        format!("configuration_report_{}", self.ids.election_event_id)
    }

    #[instrument(err, skip_all)]
    async fn prepare_user_data(
        &self,
        hasura_transaction: &Transaction<'_>,
        _keycloak_transaction: &Transaction<'_>,
    ) -> Result<Self::UserData> {
        let print = self.print(hasura_transaction).await?.clone();
        let app_version = get_app_version();
        Ok(UserData {
            print,
            execution_annotations: ExecutionAnnotations {
                date_printed: get_date_and_time(),
                report_hash: get_report_hash(&ReportType::CONFIGURATION_REPORT.to_string())
                    .await
                    .unwrap_or_else(|_| NONE.to_string()),
                software_version: app_version.clone(),
                app_version,
                app_hash: get_app_hash(),
                executer_username: self.ids.executer_username.clone(),
                results_hash: None,
            },
        })
    }

    #[instrument(err, skip_all)]
    async fn prepare_system_data(
        &self,
        rendered_user_template: String,
    ) -> Result<Self::SystemData> {
        Ok(SystemData {
            rendered_user_template,
        })
    }

    #[instrument(err, skip_all)]
    async fn write_format(
        &self,
        format: ReportFormat,
        hasura_transaction: &Transaction<'_>,
        _keycloak_transaction: &Transaction<'_>,
        stamp: Option<&ConfigurationStamp>,
        directory: &Path,
    ) -> Result<Option<GeneratedFile>> {
        if format != ReportFormat::Csv {
            return Ok(None);
        }
        let print = self.print(hasura_transaction).await?;
        let name = format!("{}.{}", self.prefix(), format.extension());
        let path = directory.join(&name);
        let file =
            std::fs::File::create(&path).with_context(|| format!("Error creating {name}"))?;
        let mut file = write_csv(print, std::io::BufWriter::new(file), stamp)?;
        std::io::Write::flush(&mut file).with_context(|| format!("Error writing {name}"))?;
        Ok(Some(GeneratedFile {
            name,
            path: path.to_string_lossy().to_string(),
            media_type: format.media_type().to_string(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn manifest() -> Manifest {
        serde_json::from_value(json!({
            "format": "sequent.configuration-manifest/1",
            "configuration": {"external_id": "ovcs-2028", "name": "OV 2028", "revision": 7,
                              "previous": {"revision": 6, "manifest_sha256": "prev"}},
            "content_sha256": "content",
            "content": {
                "files": [{"path": "event.zip", "size": 10, "sha256": "aaa",
                           "members": [{"path": "elections.json", "size": 4, "sha256": "bbb"}]}],
                "ballot_designs": [{"area": "Thailand", "election": "P1", "version": 2, "sha256": "ccc"}],
                "reports": [{"report_type": "ENROLLMENT_STATUS", "formats": ["pdf", "csv"],
                             "copies": 1, "template": "enroll", "template_sha256": "ddd"}]
            },
            "approvals": [],
            "produced": {"at": "2026-12-01T00:00:00Z", "custodian": "c", "key_label": "k", "producer": {}}
        }))
        .unwrap()
    }

    #[test]
    fn the_print_names_the_revision_and_the_manifest_hash() {
        let print = print(&manifest(), "manifest-sha");
        assert_eq!(print.configuration, "ovcs-2028");
        assert_eq!(print.revision, 7);
        assert_eq!(print.manifest_sha256, "manifest-sha");
        assert_eq!(print.previous_revision, Some(6));
        let sections: Vec<&str> = print.rows.iter().map(|row| row.section.as_str()).collect();
        assert_eq!(sections, vec!["Ballot design", "Report", "File", "File"]);
        assert_eq!(print.rows[3].item, "event.zip/elections.json");
        assert!(print.rows[1].detail.contains("template sha256 ddd"));
    }

    #[test]
    fn each_section_counts_its_rows_in_the_order_the_rows_list_them() {
        let counts: Vec<(String, usize)> = print(&manifest(), "manifest-sha")
            .sections
            .into_iter()
            .map(|section| (section.section, section.count))
            .collect();
        assert_eq!(
            counts,
            vec![
                ("Ballot design".to_string(), 1),
                ("Report".to_string(), 1),
                ("File".to_string(), 2),
            ]
        );
        let interleaved = [
            row("File", "a", ""),
            row("Report", "b", ""),
            row("File", "c", ""),
        ];
        assert_eq!(
            section_counts(&interleaved),
            vec![
                SectionCount {
                    section: "File".into(),
                    count: 2
                },
                SectionCount {
                    section: "Report".into(),
                    count: 1
                },
            ]
        );
        assert!(section_counts(&[]).is_empty());
    }

    #[test]
    fn a_print_stored_without_section_counts_still_reads() {
        let mut stored = serde_json::to_value(print(&manifest(), "manifest-sha")).unwrap();
        stored.as_object_mut().unwrap().remove("sections");
        let read: ConfigurationPrint = serde_json::from_value(stored).unwrap();
        assert!(read.sections.is_empty());
        assert_eq!(read.rows.len(), 4);
    }

    #[test]
    fn every_csv_row_carries_the_revision_and_the_manifest_hash() {
        let print = print(&manifest(), "manifest-sha");
        let text = String::from_utf8(write_csv(&print, Vec::new(), None).unwrap()).unwrap();
        let lines: Vec<&str> = text.lines().filter(|line| !line.starts_with('#')).collect();
        assert_eq!(lines[0], CSV_COLUMNS.join(","));
        assert_eq!(lines.len(), 5);
        assert!(lines[1..]
            .iter()
            .all(|line| line.starts_with("ovcs-2028,7,manifest-sha,")));
    }

    #[test]
    fn the_default_template_draws_the_preview() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.devcontainer/minio/public-assets");
        let template = std::fs::read_to_string(root.join("configuration_report_user.hbs")).unwrap();
        let data: UserData = serde_json::from_str(
            &std::fs::read_to_string(root.join("configuration_report.json")).unwrap(),
        )
        .unwrap();
        let rendered = handlebars::Handlebars::new()
            .render_template(&template, &data)
            .unwrap();
        assert!(rendered.contains("Revision 7"));
        assert!(rendered.contains("manifest-sha"));
        assert!(rendered.contains(r#"<td class="key">File</td><td class="value">1</td>"#));
    }
}
