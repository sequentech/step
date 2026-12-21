// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::tally_report_data::tally_report_template_data;
use super::template_renderer::*;
use crate::postgres::reports::ReportType;
use crate::services::temp_path::*;
use anyhow::{Context, Result};
use async_trait::async_trait;
use chrono::{Local, TimeZone};
use deadpool_postgres::{Client as DbClient, Transaction};
use sequent_core::services::pdf;
use sequent_core::services::s3::get_minio_url;
use sequent_core::types::ceremonies::TallyType;
use sequent_core::util::temp_path::*;
use serde::{Deserialize, Serialize};
use tracing::{info, instrument};
use velvet::pipes::generate_reports::TemplateData;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct SystemData {
    pub rendered_user_template: String,
    pub file_qrcode_lib: String,
}

/// The execution annotation the template takes its title from.
pub const REPORT_TITLE: &str = "report_title";

/// Names the report with the template's `report_options.report_title`, e.g.
/// "Election Return"; the template keeps its own title when unset.
pub fn with_report_title(data: &mut TemplateData, report_title: Option<&str>) {
    insert_report_title(&mut data.execution_annotations, report_title);
}

/// Adds the `report_title` annotation when a non-blank title is set; leaves
/// the annotations untouched otherwise, so untitled reports (and their
/// hashes) stay byte-identical.
pub fn insert_report_title(
    execution_annotations: &mut std::collections::HashMap<String, String>,
    report_title: Option<&str>,
) {
    if let Some(title) = report_title
        .map(str::trim)
        .filter(|title| !title.is_empty())
    {
        execution_annotations.insert(REPORT_TITLE.to_string(), title.to_string());
    }
}

#[derive(Debug)]
pub struct ElectoralResults {
    ids: ReportOrigins,
}

impl ElectoralResults {
    /// The tally whose results the report is generated from.
    pub const TALLY_TYPE: TallyType = TallyType::ELECTORAL_RESULTS;

    pub fn new(ids: ReportOrigins) -> Self {
        ElectoralResults { ids }
    }
}

#[async_trait]
impl TemplateRenderer for ElectoralResults {
    type UserData = TemplateData;
    type SystemData = SystemData;

    fn get_report_type(&self) -> ReportType {
        ReportType::ELECTORAL_RESULTS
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

    fn base_name(&self) -> String {
        "electoral_results".to_string()
    }

    fn prefix(&self) -> String {
        format!(
            "{base_name}_{election_event_id}_{election_id:?}",
            base_name = self.base_name(),
            election_event_id = self.ids.election_event_id,
            election_id = self.ids.election_id,
        )
    }

    #[instrument(err, skip_all)]
    async fn prepare_user_data(
        &self,
        hasura_transaction: &Transaction<'_>,
        keycloak_transaction: &Transaction<'_>,
    ) -> Result<Self::UserData> {
        // The data the tally rendered the report from (meta#15611).
        let mut data = tally_report_template_data(
            hasura_transaction,
            &self.ids.tenant_id,
            &self.ids.election_event_id,
            self.ids.election_id.as_deref(),
            Self::TALLY_TYPE,
        )
        .await?;
        let report_title = self
            .user_tpl_and_extra_cfg_provider(hasura_transaction)
            .await?
            .1
            .report_options
            .report_title;
        with_report_title(&mut data, report_title.as_deref());
        Ok(data)
    }

    #[instrument(err, skip_all)]
    async fn prepare_system_data(
        &self,
        rendered_user_template: String,
    ) -> Result<Self::SystemData> {
        if pdf::doc_renderer_backend() == pdf::DocRendererBackend::InPlace {
            let public_asset_path = get_public_assets_path_env_var()?;
            let minio_endpoint_base =
                get_minio_url().with_context(|| "Error getting minio endpoint")?;

            Ok(SystemData {
                rendered_user_template,
                file_qrcode_lib: format!(
                    "{}/{}/{}",
                    minio_endpoint_base, public_asset_path, PUBLIC_ASSETS_QRCODE_LIB
                ),
            })
        } else {
            // If we are rendering with a lambda, the QRCode lib is
            // already included in the lambda container image.
            Ok(SystemData {
                rendered_user_template,
                file_qrcode_lib: "/assets/qrcode.min.js".to_string(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::reports::report_variables::{
        get_app_hash, get_app_version, platform_template_data,
    };
    use crate::services::reports::tally_report_data::{
        template_data_from_tally_reports, StoredTallyReport,
    };
    use sequent_core::services::reports::render_template_text;
    use sequent_core::types::to_map::ToMap;

    fn ids() -> ReportOrigins {
        ReportOrigins {
            tenant_id: "t".into(),
            election_event_id: "e".into(),
            election_id: Some("p".into()),
            template_alias: None,
            voter_id: None,
            report_origin: ReportOriginatedFrom::ReportsTab,
            executer_username: None,
            tally_session_id: None,
        }
    }

    /// The Reports tab generates the report from the data its tally stored,
    /// rendered as the generate path does: with the tally's results hash and
    /// the platform's software version and system hash (meta#15611).
    #[test]
    fn the_reports_tab_generates_it_from_its_tallys_data() {
        let report = ElectoralResults::new(ids());
        assert_eq!(report.get_report_type(), ReportType::ELECTORAL_RESULTS);
        assert_eq!(ElectoralResults::TALLY_TYPE, TallyType::ELECTORAL_RESULTS);

        let tally_json = r#"{"execution_annotations":{"date_printed":"today"},"reports":[]}"#;
        let data = template_data_from_tally_reports(vec![StoredTallyReport {
            results_hash: Some("tally-hash".into()),
            json: tally_json.into(),
        }])
        .unwrap();
        let mut map = data.to_map().unwrap();
        platform_template_data(&mut map);
        let rendered = render_template_text(
            "{{execution_annotations.date_printed}}|{{execution_annotations.results_hash}}|\
             {{execution_annotations.software_version}}|{{execution_annotations.app_hash}}",
            map,
        )
        .unwrap();
        assert_eq!(
            rendered,
            format!("today|tally-hash|{}|{}", get_app_version(), get_app_hash())
        );
    }

    fn titled(report_title: Option<&str>) -> String {
        let template = include_str!(
            "../../../../../.devcontainer/minio/public-assets/electoral_results_user.hbs"
        );
        let title_line = template
            .lines()
            .find(|line| line.contains("class=\"title\""))
            .unwrap();
        let mut data = template_data_from_tally_reports(vec![StoredTallyReport {
            results_hash: Some("hash".into()),
            json: r#"{"execution_annotations":{},"reports":[]}"#.into(),
        }])
        .unwrap();
        with_report_title(&mut data, report_title);
        let mut map = data.to_map().unwrap();
        map.insert(
            "reports".into(),
            serde_json::json!([{"election_name": "Overseas 2028"}]),
        );
        render_template_text(title_line, map).unwrap()
    }

    #[test]
    fn the_title_is_election_results_unless_the_report_names_another() {
        assert!(titled(None).contains(r#"Election Results "Overseas 2028""#));
        assert!(titled(Some("  ")).contains(r#"Election Results "Overseas 2028""#));
        let titled = titled(Some("Election Return"));
        assert!(
            titled.contains(r#"Election Return "Overseas 2028""#),
            "{titled}"
        );
        assert!(!titled.contains("Election Results"));
    }
}
