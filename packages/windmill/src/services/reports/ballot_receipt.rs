// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::ballot_tracker_url::{build_ballot_tracker_url, BallotTrackerPath};
use super::document_visibility::report_document_purpose;
use super::generation::report_copies;
use super::pdf_copies::merge_pdfs;
use super::template_renderer::*;
use crate::postgres::reports::ReportType;
use crate::services::ballot_box_reads::get_event_ballot_box;
use crate::services::temp_path::*;

use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use deadpool_postgres::Transaction;
use electoral_log::adapters::ballot_box_reads::{BallotIdMatch, StoredBallot};
use sequent_core::ballot_receipt::normalize_ballot_id;
use sequent_core::election_config::manifest::ConfigurationStamp;
use sequent_core::types::hasura::core::DocumentPurpose;
use sequent_core::types::templates::PrintToPdfOptionsLocal;
use sequent_core::util::temp_path::*;
use serde_json::{Map, Value};

use sequent_core::services::pdf;
use sequent_core::services::s3::get_minio_url;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::util::date_time::get_date_and_time;
use serde::{Deserialize, Serialize};
use tracing::instrument;
use uuid::Uuid;

/// Wrapper struct for data specific to the ballot and the voter
/// which won't be needed in the preview mode.
#[derive(Serialize, Deserialize, Debug)]
pub struct BallotData {
    pub area_id: String,
    pub voter_id: String,
    pub ballot_id: String,
    pub ballot_tracker_url: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct UserData {
    pub ballot_id: String,
    pub ballot_tracker_url: String,
    pub qrcode: String,
    pub logo: String,
    pub timestamp: String,
    /// The receipts of a Post, printed together after its tally: each is
    /// drawn with the receipt template, one after another in one PDF.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub receipts: Vec<PostReceipt>,
}

/// One counted ballot's receipt in the Post's receipts: its Ballot ID and
/// tracker link, and nothing about its voter.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct PostReceipt {
    pub ballot_id: String,
    pub ballot_tracker_url: String,
}

/// The data each receipt of a Post's receipts is drawn with: the shared
/// data with the receipt's Ballot ID and link.
pub fn receipt_pages(
    user_data_map: &Map<String, Value>,
) -> Result<Option<Vec<Map<String, Value>>>> {
    let Some(receipts) = user_data_map.get("receipts") else {
        return Ok(None);
    };
    let receipts: Vec<PostReceipt> =
        serde_json::from_value(receipts.clone()).context("Error reading the Post's receipts")?;
    if receipts.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        receipts
            .into_iter()
            .map(|receipt| {
                let mut page = user_data_map.clone();
                page.remove("receipts");
                page.insert("ballot_id".into(), Value::String(receipt.ballot_id));
                page.insert(
                    "ballot_tracker_url".into(),
                    Value::String(receipt.ballot_tracker_url),
                );
                page
            })
            .collect(),
    ))
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SystemData {
    pub rendered_user_template: String,
    pub title: String,
    pub file_logo: String,
    pub file_qrcode_lib: String,
}

#[derive(Debug)]
pub struct BallotTemplate {
    ids: ReportOrigins,
    pub ballot_data: Option<BallotData>,
}

impl BallotTemplate {
    pub fn new(ids: ReportOrigins, ballot_data: Option<BallotData>) -> Self {
        BallotTemplate { ids, ballot_data }
    }

    /// Generated for a Post from the Reports tab: the receipts of all its
    /// counted ballots, not one voter's receipt.
    fn is_post_receipts(&self) -> bool {
        self.ballot_data.is_none()
    }

    fn tracker_url(&self, election_id: &str, ballot_id: &str, client_url: &str) -> Result<String> {
        let kiosk_base = match std::env::var("KIOSK_VOTING_PORTAL_URL") {
            Err(std::env::VarError::NotPresent) => None,
            kiosk_base => Some(kiosk_base.context("Invalid KIOSK_VOTING_PORTAL_URL env var")?),
        };
        build_ballot_tracker_url(
            &std::env::var("VOTING_PORTAL_URL").context("VOTING_PORTAL_URL env var missing")?,
            kiosk_base.as_deref(),
            client_url,
            BallotTrackerPath {
                tenant_id: &self.ids.tenant_id,
                election_event_id: &self.ids.election_event_id,
                election_id,
                ballot_id,
            },
        )
    }

    /// The receipts of the Post's counted ballots, in Ballot ID order.
    async fn post_receipts(
        &self,
        hasura_transaction: &Transaction<'_>,
        election_id: &str,
    ) -> Result<UserData> {
        let election_id = parse_uuid_v4(election_id)
            .map_err(|err| anyhow!("Error parsing election id: {:?}", err))?
            .to_string();
        let store = get_event_ballot_box(
            hasura_transaction,
            &self.ids.tenant_id,
            &self.ids.election_event_id,
        )
        .await?
        .store;
        let ballot_ids = store
            .counted_receipt_ballot_ids(&self.ids.election_event_id, &election_id)
            .await?;
        if ballot_ids.is_empty() {
            return Err(anyhow!("No ballot of this Post has been counted"));
        }
        let receipts = ballot_ids
            .into_iter()
            .map(|ballot_id| {
                Ok(PostReceipt {
                    ballot_tracker_url: self.tracker_url(&election_id, &ballot_id, "")?,
                    ballot_id,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(UserData {
            ballot_id: receipts[0].ballot_id.clone(),
            ballot_tracker_url: receipts[0].ballot_tracker_url.clone(),
            qrcode: QR_CODE_TEMPLATE.to_string(),
            logo: LOGO_TEMPLATE.to_string(),
            timestamp: get_date_and_time(),
            receipts,
        })
    }
}

#[async_trait]
impl TemplateRenderer for BallotTemplate {
    type UserData = UserData;
    type SystemData = SystemData;

    fn get_report_type(&self) -> ReportType {
        ReportType::BALLOT_RECEIPT
    }

    fn base_name(&self) -> String {
        "ballot_receipt".to_string()
    }

    fn prefix(&self) -> String {
        if self.is_post_receipts() {
            // Not a voter's receipt: an administrator downloads it.
            format!(
                "post_vote_receipts_{}_{}",
                self.ids.election_event_id,
                self.ids.election_id.as_deref().unwrap_or_default()
            )
        } else {
            format!("ballot_receipt_{}", self.ids.election_event_id,)
        }
    }

    /// A Post's receipts are not a voter's receipt: an administrator
    /// downloads them from the Reports tab.
    fn document_purpose(&self, is_real: bool) -> Option<DocumentPurpose> {
        if self.is_post_receipts() {
            None
        } else {
            report_document_purpose(&self.get_report_type(), is_real)
        }
    }

    /// A Post's receipts: each receipt drawn on its own pages, one PDF.
    #[instrument(err, skip_all)]
    async fn render_report_pdf(
        &self,
        user_tpl_document: &str,
        user_data_map: Map<String, Value>,
        stamp: Option<&ConfigurationStamp>,
        copies: u32,
        pdf_options: &PrintToPdfOptionsLocal,
        sensitive: bool,
    ) -> Result<Vec<u8>> {
        let pages = receipt_pages(&user_data_map)?.unwrap_or_else(|| vec![user_data_map]);
        let mut rendered: Vec<Vec<u8>> = Vec::new();
        for page in pages {
            for copy in report_copies(copies) {
                let html = self
                    .render_report_data(user_tpl_document, page.clone(), stamp, copy)
                    .await?;
                rendered.push(
                    pdf::PdfRenderer::render_pdf_with_sensitivity(
                        html,
                        Some(pdf_options.to_print_to_pdf_options()),
                        sensitive,
                    )
                    .await
                    .map_err(|err| anyhow!("Error rendering report to pdf: {err:?}"))?,
                );
            }
        }
        merge_pdfs(&rendered)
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

    #[instrument(err, skip_all)]
    async fn prepare_user_data(
        &self,
        hasura_transaction: &Transaction<'_>,
        _keycloak_transaction: &Transaction<'_>,
    ) -> Result<Self::UserData> {
        let Some(election_id) = &self.ids.election_id else {
            return Err(anyhow!("Empty election_id"));
        };

        if self.is_post_receipts() {
            return self.post_receipts(hasura_transaction, election_id).await;
        }
        let (area_id, voter_id, ballot_id, ballot_tracker_url) = match &self.ballot_data {
            Some(ballot_data) => (
                ballot_data.area_id.as_str(),
                ballot_data.voter_id.as_str(),
                ballot_data.ballot_id.as_str(),
                ballot_data.ballot_tracker_url.as_str(),
            ),
            None => {
                return Err(anyhow!(
                    "Cannot verify ballot id becasue Ballot data is missing"
                ));
            }
        };

        let tennant_uuid = parse_uuid_v4(self.get_tenant_id().as_str())
            .map_err(|err| anyhow!("Error parsing tenant id: {:?}", err))?;
        let election_event_uuid = parse_uuid_v4(self.get_election_event_id().as_str())
            .map_err(|err| anyhow!("Error parsing election event id: {:?}", err))?;

        let ballot_uui = parse_uuid_v4(election_id.as_str())
            .map_err(|err| anyhow!("Error parsing election id: {:?}", err))?;

        let store = get_event_ballot_box(
            hasura_transaction,
            &tennant_uuid.to_string(),
            &election_event_uuid.to_string(),
        )
        .await?
        .store;
        let (event, election) = (election_event_uuid.to_string(), ballot_uui.to_string());
        // The authenticated receipt route resolves privacy identities before
        // queueing this task, so its payload never carries the real voter ID.
        let in_box =
            |ballot: &StoredBallot| ballot.area_id == area_id && ballot.election_id == election;
        // A ballot cast with a signed receipt goes by the receipt's Ballot ID.
        let cast = match normalize_ballot_id(ballot_id) {
            Some(receipt_ballot_id) => store
                .received_cast_ballots(
                    &event,
                    voter_id,
                    &election,
                    BallotIdMatch::Exact(&receipt_ballot_id),
                )
                .await?
                .iter()
                .any(|cast| in_box(&cast.ballot.ballot)),
            None => store
                .voter_ballots(&event, voter_id)
                .await?
                .iter()
                .any(|ballot| ballot.ballot_id == ballot_id && in_box(ballot)),
        };

        // Verify that the vote has been casted
        if !cast {
            return Err(anyhow!(
                "The ballot was not found in this voter's cast votes"
            ));
        }

        Ok(UserData {
            ballot_id: ballot_id.to_string(),
            ballot_tracker_url: self.tracker_url(election_id, ballot_id, ballot_tracker_url)?,
            qrcode: QR_CODE_TEMPLATE.to_string(),
            logo: LOGO_TEMPLATE.to_string(),
            // A UTC instant: the template prints it in the election's zone.
            timestamp: get_date_and_time(),
            receipts: vec![],
        })
    }

    #[instrument(err, skip_all)]
    async fn prepare_system_data(
        &self,
        rendered_user_template: String,
    ) -> Result<Self::SystemData> {
        let public_assets_path = get_public_assets_path_env_var()?;
        let minio_endpoint_base =
            get_minio_url().with_context(|| "Error getting minio endpoint")?;

        if pdf::doc_renderer_backend() == pdf::DocRendererBackend::InPlace {
            Ok(SystemData {
                rendered_user_template,
                file_logo: format!(
                    "{}/{}/{}",
                    minio_endpoint_base, public_assets_path, PUBLIC_ASSETS_LOGO_IMG
                ),
                file_qrcode_lib: format!(
                    "{}/{}/{}",
                    minio_endpoint_base, public_assets_path, PUBLIC_ASSETS_QRCODE_LIB
                ),
                title: "Ballot receipt - Sequentech".to_string(),
            })
        } else {
            // If we are rendering with a lambda, the QRCode lib is
            // already included in the lambda container image.
            Ok(SystemData {
                rendered_user_template,
                file_logo: format!(
                    "{}/{}/{}",
                    minio_endpoint_base, public_assets_path, PUBLIC_ASSETS_LOGO_IMG
                ),
                file_qrcode_lib: "/assets/qrcode.min.js".to_string(),
                title: "Ballot receipt - Sequentech".to_string(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D.5 5.2: a Post's receipts are each drawn with the receipt template,
    /// with only their Ballot ID and tracker link: no voter.
    #[test]
    fn each_receipt_of_a_post_is_drawn_with_its_ballot_id_only() {
        let data = UserData {
            ballot_id: "AAAA-1111".into(),
            ballot_tracker_url: "https://vote.example/a".into(),
            qrcode: QR_CODE_TEMPLATE.to_string(),
            logo: LOGO_TEMPLATE.to_string(),
            timestamp: "2028-05-09T10:00:00+00:00".into(),
            receipts: vec![
                PostReceipt {
                    ballot_id: "AAAA-1111".into(),
                    ballot_tracker_url: "https://vote.example/a".into(),
                },
                PostReceipt {
                    ballot_id: "BBBB-2222".into(),
                    ballot_tracker_url: "https://vote.example/b".into(),
                },
            ],
        };
        let map = match serde_json::to_value(&data).unwrap() {
            Value::Object(map) => map,
            _ => unreachable!(),
        };
        let pages = receipt_pages(&map).unwrap().unwrap();
        assert_eq!(pages.len(), 2);
        let template = include_str!(
            "../../../../../.devcontainer/minio/public-assets/ballot_receipt_user.hbs"
        );
        for (page, (id, url)) in pages.into_iter().zip([
            ("AAAA-1111", "https://vote.example/a"),
            ("BBBB-2222", "https://vote.example/b"),
        ]) {
            assert!(!page.contains_key("receipts"));
            assert!(!page.contains_key("voter_id"));
            let rendered =
                sequent_core::services::reports::render_template_text(template, page).unwrap();
            assert!(rendered.contains(id));
            assert!(rendered.contains(url));
        }

        // A voter's own receipt is drawn as before.
        let single = UserData {
            receipts: vec![],
            ..data
        };
        let map = match serde_json::to_value(&single).unwrap() {
            Value::Object(map) => map,
            _ => unreachable!(),
        };
        assert!(!map.contains_key("receipts"));
        assert!(receipt_pages(&map).unwrap().is_none());
    }
}
