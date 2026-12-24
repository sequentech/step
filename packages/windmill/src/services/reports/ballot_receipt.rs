// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::ballot_tracker_url::{
    build_ballot_tracker_url, build_public_ballot_tracker_url, is_public_check_published,
    BallotTrackerPath,
};
use super::template_renderer::*;
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::reports::ReportType;
use crate::postgres::{self};
use crate::services::cast_votes::CastVoteStatus;
use crate::services::temp_path::*;

use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use deadpool_postgres::Transaction;
use sequent_core::util::temp_path::*;

use sequent_core::services::pdf;
use sequent_core::services::s3::get_minio_url;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::date_time::{DateFormat, TimeZone};
use sequent_core::types::public_ballot_lookup::is_public_ballot_lookup_enabled;
use sequent_core::util::date_time::get_date_and_time;
use serde::{Deserialize, Serialize};
use tracing::instrument;
use uuid::Uuid;

/// Whether the voter cast `ballot_id` in the given election and area. A
/// receipt is only rendered for such a ballot.
#[instrument(skip(hasura_transaction), err)]
pub async fn voter_cast_ballot(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_id: &str,
    voter_id: &str,
    area_id: &str,
    ballot_id: &str,
) -> Result<bool> {
    let tenant_uuid =
        parse_uuid_v4(tenant_id).map_err(|err| anyhow!("Error parsing tenant id: {:?}", err))?;
    let election_event_uuid = parse_uuid_v4(election_event_id)
        .map_err(|err| anyhow!("Error parsing election event id: {:?}", err))?;
    let election_uuid = parse_uuid_v4(election_id)
        .map_err(|err| anyhow!("Error parsing election id: {:?}", err))?;

    let cast_votes = postgres::cast_vote::get_cast_votes(
        hasura_transaction,
        &tenant_uuid,
        &election_event_uuid,
        &election_uuid,
        voter_id,
        &[
            CastVoteStatus::InProgress,
            CastVoteStatus::Valid,
            CastVoteStatus::Discarded,
        ],
    )
    .await?;

    Ok(cast_votes.iter().any(|cv| {
        cv.ballot_id.as_deref() == Some(ballot_id) && cv.area_id.as_deref() == Some(area_id)
    }))
}

/// Wrapper struct for data specific to the ballot and the voter
/// which won't be needed in the preview mode.
#[derive(Serialize, Deserialize, Debug)]
pub struct BallotData {
    pub area_id: String,
    pub voter_id: String,
    pub ballot_id: String,
    /// The voter's token comes from the kiosk portal client.
    pub is_kiosk: bool,
    pub time_zone: Option<TimeZone>,
    pub date_format: Option<DateFormat>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct UserData {
    pub ballot_id: String,
    pub ballot_tracker_url: String,
    pub qrcode: String,
    pub logo: String,
    pub timestamp: String,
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
        format!("ballot_receipt_{}", self.ids.election_event_id,)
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

        let (area_id, voter_id, ballot_id, is_kiosk, time_zone, date_format) =
            match &self.ballot_data {
                Some(ballot_data) => (
                    ballot_data.area_id.as_str(),
                    ballot_data.voter_id.as_str(),
                    ballot_data.ballot_id.as_str(),
                    ballot_data.is_kiosk,
                    ballot_data.time_zone.clone(),
                    ballot_data.date_format.clone(),
                ),
                None => {
                    return Err(anyhow!(
                        "Cannot verify ballot id becasue Ballot data is missing"
                    ));
                }
            };

        if !voter_cast_ballot(
            hasura_transaction,
            &self.get_tenant_id(),
            &self.get_election_event_id(),
            election_id,
            voter_id,
            area_id,
            ballot_id,
        )
        .await?
        {
            return Err(anyhow!("BallotID not found in cast votes for {voter_id}"));
        }

        let kiosk_base = match std::env::var("KIOSK_VOTING_PORTAL_URL") {
            Err(std::env::VarError::NotPresent) => None,
            kiosk_base => Some(kiosk_base.context("Invalid KIOSK_VOTING_PORTAL_URL env var")?),
        };

        let portal_base =
            std::env::var("VOTING_PORTAL_URL").context("VOTING_PORTAL_URL env var missing")?;
        let tracker_path = BallotTrackerPath {
            tenant_id: &self.ids.tenant_id,
            election_event_id: &self.ids.election_event_id,
            election_id,
            ballot_id,
        };
        let election_event = get_election_event_by_id(
            hasura_transaction,
            &self.ids.tenant_id,
            &self.ids.election_event_id,
        )
        .await
        .context("Error reading the election event of the receipt")?;
        // The voting portal offers the public check only where harvest's
        // public routes are published, so the receipt follows the same setting.
        let harvest_public_url = std::env::var("HARVEST_PUBLIC_URL").ok();
        let ballot_tracker_url =
            if is_public_ballot_lookup_enabled(election_event.presentation.as_ref())
                && is_public_check_published(harvest_public_url.as_deref())
            {
                build_public_ballot_tracker_url(&portal_base, tracker_path)?
            } else {
                build_ballot_tracker_url(
                    &portal_base,
                    kiosk_base.as_deref(),
                    is_kiosk,
                    tracker_path,
                )?
            };

        Ok(UserData {
            ballot_id: ballot_id.to_string(),
            ballot_tracker_url,
            qrcode: QR_CODE_TEMPLATE.to_string(),
            logo: LOGO_TEMPLATE.to_string(),
            timestamp: get_date_and_time(),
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
