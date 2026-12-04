// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! VVPAT, the second type of ballot images (sequentech/meta#15669): the
//! ballot images' pipe, data, system template and options, with the
//! VVPAT user template (`VVPAT` report rows, else Velvet's default).
use super::ballot_images::{BallotImagesTemplate, SystemData, UserData};
use super::template_renderer::*;
use crate::postgres::reports::ReportType;
use anyhow::Result;
use async_trait::async_trait;
use deadpool_postgres::Transaction;
use sequent_core::types::templates::ReportExtraConfig;
use tracing::instrument;
use velvet::config::ballot_images_config::{default_vvpat_pdf_options, DEFAULT_VVPAT_TEMPLATE};

#[derive(Debug)]
pub struct VvpatTemplate {
    ids: ReportOrigins,
    images: BallotImagesTemplate,
}

impl VvpatTemplate {
    pub fn new(ids: ReportOrigins) -> Self {
        VvpatTemplate {
            images: BallotImagesTemplate::new(ids.clone()),
            ids,
        }
    }
}

#[async_trait]
impl TemplateRenderer for VvpatTemplate {
    type UserData = UserData;
    type SystemData = SystemData;

    fn page_header_footer(&self) -> bool {
        false
    }

    fn get_report_type(&self) -> ReportType {
        ReportType::VVPAT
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
        "vvpat".to_string()
    }

    fn prefix(&self) -> String {
        format!(
            "{base_name}_{election_event_id}_{election_id:?}",
            base_name = self.base_name(),
            election_event_id = self.ids.election_event_id,
            election_id = self.ids.election_id,
        )
    }

    /// Velvet's default VVPAT template: it ships with the code, so no
    /// public asset is needed.
    #[instrument(err, skip(self))]
    async fn get_default_user_template(&self) -> Result<String> {
        Ok(DEFAULT_VVPAT_TEMPLATE.to_string())
    }

    /// The ballot images' wrapper (QR library, page styles).
    #[instrument(err, skip(self))]
    async fn get_system_template(&self) -> Result<String> {
        self.images.get_system_template().await
    }

    #[instrument(err, skip(self))]
    async fn get_default_extra_config_file(&self) -> Result<String> {
        self.images.get_default_extra_config_file().await
    }

    /// The ballot images' defaults with the VVPAT's A4 PDF options.
    #[instrument(err, skip(self))]
    async fn get_default_extra_config(&self) -> Result<ReportExtraConfig> {
        let mut config = self.images.get_default_extra_config().await?;
        config.pdf_options = default_vvpat_pdf_options();
        Ok(config)
    }

    #[instrument(err, skip(self))]
    async fn get_preview_data_file(&self) -> Result<String> {
        self.images.get_preview_data_file().await
    }

    #[instrument(err, skip_all)]
    async fn prepare_user_data(
        &self,
        _hasura_transaction: &Transaction<'_>,
        _keycloak_transaction: &Transaction<'_>,
    ) -> Result<Self::UserData> {
        Err(anyhow::anyhow!("Unimplemented"))
    }

    #[instrument(err, skip_all)]
    async fn prepare_system_data(
        &self,
        rendered_user_template: String,
    ) -> Result<Self::SystemData> {
        let mut data = self
            .images
            .prepare_system_data(rendered_user_template)
            .await?;
        data.title = "VVPAT - Sequentech".to_string();
        Ok(data)
    }
}
