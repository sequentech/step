// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use sequent_core::{
    election_config::manifest::ConfigurationStamp,
    signatures::ecies_encrypt::EciesKeyPair,
    types::templates::{PrintToPdfOptionsLocal, ReportOptions},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use tracing::instrument;

#[derive(Serialize, Deserialize, Debug)]
pub struct PipeConfigBallotImages {
    pub template: String,
    pub system_template: String,
    pub extra_data: Value,
    pub enable_pdfs: bool,
    pub pdf_options: Option<PrintToPdfOptionsLocal>,
    pub report_options: Option<ReportOptions>,
    pub execution_annotations: Option<HashMap<String, String>>,
    pub acm_key: Option<EciesKeyPair>,
    /// The signed configuration the event was imported from. Each folder of
    /// ballot images then gets `report-manifest.json`, the hash manifest of
    /// its files.
    #[serde(default)]
    pub configuration: Option<ConfigurationStamp>,
}

pub const DEFAULT_MCBALLOT_TITLE: &str = "Ballot images";
pub const DEFAULT_VVPAT_TITLE: &str = "VVPAT";
/// The default Voter Verified Paper Audit Trail template: the second type of
/// ballot images (sequentech/meta#15669), one paper trail record per ballot,
/// rendered by the same ballot-images pipe and data.
pub const DEFAULT_VVPAT_TEMPLATE: &str = include_str!("../resources/vvpat_user.hbs");

/// The VVPAT's default PDF: A4 like the other reports, several slips a
/// page: six slips in a 2 x 3 grid, laid out by the template.
pub fn default_vvpat_pdf_options() -> PrintToPdfOptionsLocal {
    PrintToPdfOptionsLocal {
        landscape: Some(false),
        print_background: Some(true),
        scale: Some(1.0),
        display_header_footer: Some(true),
        paper_width: Some(8.27),
        paper_height: Some(11.69),
        margin_top: Some(0.6),
        margin_bottom: Some(0.6),
        margin_left: Some(0.5),
        margin_right: Some(0.5),
        prefer_css_page_size: Some(false),
        ..Default::default()
    }
}

impl PipeConfigBallotImages {
    #[instrument(skip_all, name = "PipeConfigBallotImages::new")]
    pub fn new() -> Self {
        Self::default()
    }

    #[instrument(skip_all, name = "PipeConfigBallotImages::mcballot")]
    pub fn mcballot() -> Self {
        let html: &str = include_str!("../resources/ballot_images_user.hbs");
        let system_html = include_str!("../resources/ballot_images_system.hbs");

        Self {
            template: html.to_string(),
            system_template: system_html.to_string(),
            extra_data: json!({
                "title": DEFAULT_MCBALLOT_TITLE,
                "file_logo": "http://minio:9000/public/public-assets/sequent-logo.svg",
                "file_qrcode_lib": "http://minio:9000/public/public-assets/qrcode.min.js"
            }),
            enable_pdfs: true,
            pdf_options: None,
            report_options: None,
            execution_annotations: None,
            acm_key: None,
            configuration: None,
        }
    }
}

impl PipeConfigBallotImages {
    /// The ballot-images pipe with the default VVPAT template.
    #[instrument(skip_all, name = "PipeConfigBallotImages::vvpat")]
    pub fn vvpat() -> Self {
        let mut config = Self::mcballot();
        config.template = DEFAULT_VVPAT_TEMPLATE.to_string();
        config.pdf_options = Some(default_vvpat_pdf_options());
        if let Value::Object(ref mut extra) = config.extra_data {
            extra.insert("title".to_string(), json!(DEFAULT_VVPAT_TITLE));
        }
        config
    }
}

impl Default for PipeConfigBallotImages {
    #[instrument(skip_all, name = "PipeConfigBallotImages::default")]
    fn default() -> Self {
        let html: &str = include_str!("../resources/ballot_images_user.hbs");
        let system_html = include_str!("../resources/ballot_images_system.hbs");

        Self {
            template: html.to_string(),
            system_template: system_html.to_string(),
            extra_data: json!("{}"),
            enable_pdfs: true,
            pdf_options: None,
            report_options: None,
            execution_annotations: None,
            acm_key: None,
            configuration: None,
        }
    }
}
