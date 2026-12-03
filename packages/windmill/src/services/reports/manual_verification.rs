// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::template_renderer::*;
use crate::postgres::reports::{Report, ReportType};
use crate::services::signing::actions::manual_verification::RenderPermit;
use crate::services::temp_path::*;
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use deadpool_postgres::Transaction;
use keycloak::KeycloakTokenSupplier;
use sequent_core::services::keycloak::KeycloakAdminClient;
use sequent_core::services::pdf;
use sequent_core::services::s3::get_minio_url;
use sequent_core::util::temp_path::*;
use serde::{Deserialize, Serialize};
use std::env;
use tracing::instrument;

/// Struct returned by the API call for manual verification URL
#[derive(Serialize, Deserialize)]
pub struct ManualVerificationOutput {
    pub link: String,
}

/// Struct for User Data
#[derive(Serialize, Deserialize, Clone)]
pub struct UserData {
    pub manual_verification_url: String,
    pub qrcode: String,
    pub logo: String,
}

impl std::fmt::Debug for UserData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ManualVerificationUserData([redacted])")
    }
}

/// Struct for System Data
#[derive(Serialize, Deserialize, Clone)]
pub struct SystemData {
    pub rendered_user_template: String,
    pub file_logo: String,
    pub file_qrcode_lib: String,
}

impl std::fmt::Debug for SystemData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ManualVerificationSystemData([redacted])")
    }
}

/// Implementation of TemplateRenderer for Manual Verification
pub struct ManualVerificationTemplate {
    ids: ReportOrigins,
    permit: Option<RenderPermit>,
}

impl std::fmt::Debug for ManualVerificationTemplate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ManualVerificationTemplate")
    }
}

impl ManualVerificationTemplate {
    pub fn new(ids: ReportOrigins) -> Self {
        ManualVerificationTemplate { ids, permit: None }
    }

    pub fn for_issuance(ids: ReportOrigins, permit: RenderPermit) -> Self {
        Self {
            ids,
            permit: Some(permit),
        }
    }
}

#[async_trait]
impl TemplateRenderer for ManualVerificationTemplate {
    type UserData = UserData;
    type SystemData = SystemData;

    fn is_signed_manual_verification(&self) -> bool {
        self.permit.as_ref().is_some_and(|p| p.signed)
    }

    fn get_report_type(&self) -> ReportType {
        ReportType::MANUAL_VERIFICATION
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

    fn get_voter_id(&self) -> Option<String> {
        self.ids.voter_id.clone()
    }

    fn should_send_email(&self, is_scheduled_task: bool) -> bool {
        // An issuance produces a private, one-use document for its
        // initiator to download. Its voter ID selects the rendering target,
        // not an email recipient.
        self.permit.is_none() && (is_scheduled_task || self.get_voter_id().is_some())
    }

    fn base_name(&self) -> String {
        "manual_verification".to_string()
    }

    fn prefix(&self) -> String {
        format!(
            "manual_verification_{}",
            self.ids.voter_id.clone().unwrap_or_default()
        )
    }

    #[instrument(err, skip_all)]
    async fn prepare_user_data(
        &self,
        hasura_transaction: &Transaction<'_>,
        keycloak_transaction: &Transaction<'_>,
    ) -> Result<Self::UserData> {
        let manual_verification_url = get_manual_verification_url(
            &self.ids.tenant_id,
            &self.ids.election_event_id,
            self.ids
                .voter_id
                .as_deref()
                .context("Missing verification target")?,
            self.permit
                .as_ref()
                .context("Missing manual verification authorization")?,
        )
        .await
        .with_context(|| "Error getting manual verification URL")?;

        Ok(UserData {
            manual_verification_url,
            qrcode: QR_CODE_TEMPLATE.to_string(),
            logo: LOGO_TEMPLATE.to_string(),
        })
    }

    #[instrument(err, skip_all)]
    async fn prepare_system_data(
        &self,
        rendered_user_template: String,
    ) -> Result<Self::SystemData> {
        let public_asset_path = get_public_assets_path_env_var()?;
        let minio_endpoint_base =
            get_minio_url().with_context(|| "Error getting minio endpoint")?;
        if pdf::doc_renderer_backend() == pdf::DocRendererBackend::InPlace {
            Ok(SystemData {
                rendered_user_template,
                file_logo: format!(
                    "{}/{}/{}",
                    minio_endpoint_base, public_asset_path, PUBLIC_ASSETS_LOGO_IMG
                ),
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
                file_logo: format!(
                    "{}/{}/{}",
                    minio_endpoint_base, public_asset_path, PUBLIC_ASSETS_LOGO_IMG
                ),
                file_qrcode_lib: "/assets/qrcode.min.js".to_string(),
            })
        }
    }
}

/// Function to get the manual verification URL
#[instrument(skip_all, err)]
async fn get_manual_verification_url(
    tenant_id: &str,
    election_event_id: &str,
    voter_id: &str,
    permit: &RenderPermit,
) -> Result<String> {
    let keycloak_url =
        env::var("KEYCLOAK_URL").map_err(|_| anyhow!("KEYCLOAK_URL env var missing"))?;
    let base_url = std::env::var("VOTING_PORTAL_URL")
        .map_err(|_| anyhow!("VOTING_PORTAL_URL env var missing"))?;
    let keycloak_public_url = env::var("KEYCLOAK_PUBLIC_URL").ok();

    // Redirect to login
    let login_url = manual_verification_login_url(&base_url, tenant_id, election_event_id)?;

    let generate_token_url = format!(
        "{}/realms/tenant-{tenant_id}-event-{election_event_id}/manual-verification/generate-link",
        keycloak_url.trim().trim_end_matches('/')
    );

    let keycloak = KeycloakAdminClient::pub_new().await?;
    let service_token = keycloak.token_supplier.get(&keycloak_url).await?;
    // The issuer receives a one-time proof in a custom header. Never
    // forward it to a redirect destination (including another origin).
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(5))
        .timeout(std::time::Duration::from_secs(30))
        .build()?;

    let response = client
        .get(generate_token_url)
        .query(&[("userId", voter_id), ("redirectUri", login_url.as_str())])
        .header(
            "X-Sequent-Verification-Initiation",
            permit.initiation.to_string(),
        )
        .header("X-Sequent-Verification-Proof", permit.proof.to_string())
        .bearer_auth(service_token)
        .send()
        .await
        .map_err(|_| anyhow!("Manual verification issuer unavailable"))?;

    if response.status() != reqwest::StatusCode::OK {
        return Err(anyhow!(
            "Error during generate_token_url: HTTP {}",
            response.status()
        ));
    }
    let response_body: ManualVerificationOutput = response
        .json()
        .await
        .map_err(|_| anyhow!("Invalid manual verification issuer response"))?;

    checked_manual_verification_link(
        &response_body.link,
        &keycloak_url,
        keycloak_public_url.as_deref(),
    )
}

/// The login page the verified voter lands on. Uses URL path segments so a
/// trailing slash or sub-path in `VOTING_PORTAL_URL` and the IDs cannot
/// produce a different (or unregistered) redirect URI.
fn manual_verification_login_url(
    portal_base: &str,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<String> {
    let mut url = super::ballot_tracker_url::portal_base_url(portal_base, "VOTING_PORTAL_URL")?;
    url.path_segments_mut()
        .map_err(|_| anyhow!("Voting portal URL must support hierarchical paths"))?
        .pop_if_empty()
        .extend(["tenant", tenant_id, "event", election_event_id, "login"]);
    Ok(url.into())
}

// The link is embedded in the QR script as a raw JavaScript string literal,
// so every byte outside this set is percent-encoded.
const QR_LINK_BYTES: &[u8] = b"-._~:/%[]?=";

/// Accepts only the Keycloak action-token link shape: an HTTP(S) URL without
/// credentials or fragment, ending in `/login-actions/action-token`, whose
/// only query parameter is the single `key`. A link on the internal
/// `KEYCLOAK_URL` origin is refused when a distinct public Keycloak URL is
/// configured, since a scanning device cannot reach it.
fn checked_manual_verification_link(
    link: &str,
    keycloak_internal: &str,
    keycloak_public: Option<&str>,
) -> Result<String> {
    use reqwest::Url;
    let invalid = || anyhow!("Invalid manual verification link");
    let url = Url::parse(link.trim()).map_err(|_| invalid())?;
    let mut query = url.query_pairs();
    let has_single_key = matches!(query.next(), Some((k, v)) if k == "key" && !v.is_empty())
        && query.next().is_none();
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !url.path().ends_with("/login-actions/action-token")
        || !has_single_key
    {
        return Err(invalid());
    }
    let public_origin = keycloak_public
        .map(str::trim)
        .filter(|public| !public.is_empty())
        .and_then(|public| Url::parse(public).ok())
        .map(|public| public.origin());
    let internal_origin = Url::parse(keycloak_internal.trim())
        .ok()
        .map(|internal| internal.origin());
    if let (Some(public), Some(internal)) = (public_origin, internal_origin) {
        if public != internal && url.origin() == internal {
            return Err(anyhow!(
                "Manual verification link uses the internal Keycloak URL; configure the Keycloak frontend hostname"
            ));
        }
    }

    let mut safe = String::with_capacity(url.as_str().len());
    for byte in url.as_str().bytes() {
        if byte.is_ascii_alphanumeric() || QR_LINK_BYTES.contains(&byte) {
            safe.push(char::from(byte));
        } else {
            use std::fmt::Write;
            write!(&mut safe, "%{byte:02X}")?;
        }
    }
    Ok(safe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn origins(voter_id: Option<&str>) -> ReportOrigins {
        ReportOrigins {
            tenant_id: "tenant".to_owned(),
            election_event_id: "event".to_owned(),
            election_id: None,
            template_alias: None,
            voter_id: voter_id.map(str::to_owned),
            report_origin: ReportOriginatedFrom::ExportFunction,
            executer_username: None,
            tally_session_id: None,
        }
    }

    #[test]
    fn a_private_issuance_uses_the_voter_for_rendering_but_never_for_email() {
        for signed in [true, false] {
            let report = ManualVerificationTemplate::for_issuance(
                origins(Some("voter")),
                RenderPermit {
                    initiation: Uuid::nil(),
                    proof: Uuid::nil(),
                    signed,
                },
            );
            assert_eq!(report.get_voter_id().as_deref(), Some("voter"));
            assert_eq!(report.is_signed_manual_verification(), signed);
            assert!(!report.should_send_email(false));
            assert!(!report.should_send_email(true));
        }
    }

    const TOKEN: &str = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJzeW50aGV0aWMifQ.c2lnbmF0dXJl";

    #[test]
    fn login_redirect_is_built_from_path_segments() {
        for base in [
            "https://voting.example.test",
            "https://voting.example.test/",
            " https://voting.example.test/ ",
        ] {
            assert_eq!(
                manual_verification_login_url(base, "tenant-1", "event-1").unwrap(),
                "https://voting.example.test/tenant/tenant-1/event/event-1/login"
            );
        }
        // Offline EMS / LAN portal with a port and sub-path.
        assert_eq!(
            manual_verification_login_url("http://10.0.0.5:3000/portal/", "t", "e").unwrap(),
            "http://10.0.0.5:3000/portal/tenant/t/event/e/login"
        );
        assert_eq!(
            manual_verification_login_url("https://voting.example.test", "t/../x", "e?a#b")
                .unwrap(),
            "https://voting.example.test/tenant/t%2F..%2Fx/event/e%3Fa%23b/login"
        );
        for bad in [
            "voting.example.test",
            "https://user:pw@voting.example.test",
            "https://voting.example.test/?x=1",
            "javascript:alert(1)",
        ] {
            assert!(manual_verification_login_url(bad, "t", "e").is_err(), "{bad}");
        }
    }

    #[test]
    fn issued_link_keeps_the_frontend_origin_and_only_the_token() {
        for (link, internal, public) in [
            // Online: Keycloak frontend is the public hostname.
            (
                format!("https://login.example.test/realms/tenant-t-event-e/login-actions/action-token?key={TOKEN}"),
                "http://keycloak:8090",
                Some("https://login.example.test"),
            ),
            // Offline EMS / LAN: frontend is the LAN address, no public URL.
            (
                format!("http://192.168.10.2:8090/realms/tenant-t-event-e/login-actions/action-token?key={TOKEN}"),
                "http://keycloak:8090",
                None,
            ),
            // Single-origin deployment.
            (
                format!("http://keycloak:8090/realms/r/login-actions/action-token?key={TOKEN}"),
                "http://keycloak:8090/",
                Some("http://keycloak:8090"),
            ),
        ] {
            assert_eq!(
                checked_manual_verification_link(&link, internal, public).unwrap(),
                link
            );
        }
    }

    #[test]
    fn issued_link_rejects_unreachable_hosts_extra_data_and_script_breakouts() {
        let path = "/realms/r/login-actions/action-token";
        for link in [
            format!("http://keycloak:8090{path}?key={TOKEN}"),
            format!("https://login.example.test{path}?key={TOKEN}&proof=secret"),
            format!("https://login.example.test{path}?key={TOKEN}&key=other"),
            format!("https://login.example.test{path}?key="),
            format!("https://login.example.test{path}?key={TOKEN}#frag"),
            format!("https://u:p@login.example.test{path}?key={TOKEN}"),
            format!("https://login.example.test/realms/r/account?key={TOKEN}"),
            format!("javascript:alert(1)//{path}?key={TOKEN}"),
            "not a url".to_string(),
        ] {
            assert!(
                checked_manual_verification_link(
                    &link,
                    "http://keycloak:8090",
                    Some("https://login.example.test")
                )
                .is_err(),
                "{link}"
            );
        }
        let encoded = checked_manual_verification_link(
            &format!("https://login.example.test/realms/r'\"`/login-actions/action-token?key=a\"};x"),
            "http://keycloak:8090",
            None,
        )
        .unwrap();
        assert!(!encoded.contains(['\'', '"', '`', '<', '>', '{', '}', ';', '&', ' ']));
    }

    #[test]
    fn non_issuance_and_scheduled_report_delivery_policy_is_unchanged() {
        let voter_report = ManualVerificationTemplate::new(origins(Some("voter")));
        assert!(voter_report.should_send_email(false));
        let event_report = ManualVerificationTemplate::new(origins(None));
        assert!(!event_report.should_send_email(false));
        assert!(event_report.should_send_email(true));
    }
}
