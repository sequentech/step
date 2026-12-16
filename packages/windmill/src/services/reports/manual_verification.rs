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
use sequent_core::services::keycloak::{get_event_realm, KeycloakAdminClient};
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
    // Resolve the browser-facing destination before any token is issued.
    let expected_link = manual_verification_action_token_url(
        &keycloak_url,
        keycloak_public_url.as_deref(),
        tenant_id,
        election_event_id,
    )?;

    let generate_token_url = format!(
        "{}/realms/{}/manual-verification/generate-link",
        keycloak_url.trim().trim_end_matches('/'),
        get_event_realm(tenant_id, election_event_id)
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

    checked_manual_verification_link(&response_body.link, &expected_link)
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

/// The browser-facing action-token route for this event's realm. The QR is
/// scanned outside the cluster, so the base is the configured public Keycloak
/// frontend (`KEYCLOAK_PUBLIC_URL`), falling back to `KEYCLOAK_URL` only for
/// single-origin deployments that leave it unset. Path prefixes such as
/// `/auth` on offline hosts are kept. Keycloak builds the issued link from its
/// own frontend (`KC_HOSTNAME`, or the realm `frontendUrl` attribute) or, when
/// set, its `MANUAL_VERIFICATION_KEYCLOAK_PUBLIC_URL`, so that must name the
/// same origin and prefix, or issuance fails closed.
fn manual_verification_action_token_url(
    keycloak_internal: &str,
    keycloak_public: Option<&str>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<reqwest::Url> {
    use super::ballot_tracker_url::portal_base_url;
    let mut url = match keycloak_public.filter(|public| !public.trim().is_empty()) {
        Some(public) => portal_base_url(public, "KEYCLOAK_PUBLIC_URL")?,
        None => portal_base_url(keycloak_internal, "KEYCLOAK_URL")?,
    };
    let realm = get_event_realm(tenant_id, election_event_id);
    url.path_segments_mut()
        .map_err(|_| anyhow!("Keycloak URL must support hierarchical paths"))?
        .pop_if_empty()
        .extend(["realms", realm.as_str(), "login-actions", "action-token"]);
    Ok(url)
}

// The link is embedded in the QR script as a raw JavaScript string literal,
// so every byte outside this set is percent-encoded.
const QR_LINK_BYTES: &[u8] = b"-._~:/%[]?=+";

/// Accepts only this event realm's action-token link on the configured public
/// frontend: the same scheme, host, port and path as `expected`, without
/// credentials or fragment, whose only query parameter is a single non-empty
/// `key`. Returns the link rebuilt from `expected` and that key.
fn checked_manual_verification_link(link: &str, expected: &reqwest::Url) -> Result<String> {
    use reqwest::Url;
    let invalid = || anyhow!("Invalid manual verification link");
    let url = Url::parse(link.trim()).map_err(|_| invalid())?;
    let mut query = url.query_pairs();
    let key = match (query.next(), query.next()) {
        (Some((name, value)), None) if name == "key" && !value.is_empty() => value.into_owned(),
        _ => return Err(invalid()),
    };
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err(invalid());
    }
    if url.origin() != expected.origin() || url.path() != expected.path() {
        return Err(anyhow!(
            "Manual verification link is not this event's action-token route on the public Keycloak frontend; check the Keycloak hostname and KEYCLOAK_PUBLIC_URL"
        ));
    }
    let mut canonical = expected.clone();
    canonical.query_pairs_mut().append_pair("key", &key);

    let mut safe = String::with_capacity(canonical.as_str().len());
    for byte in canonical.as_str().bytes() {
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
            assert!(
                manual_verification_login_url(bad, "t", "e").is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn action_token_route_uses_the_public_frontend_and_event_realm() {
        for (internal, public, expected) in [
            // Online: the public frontend, not the internal service name.
            (
                "http://keycloak:8090",
                Some(" https://login.example.test/ "),
                "https://login.example.test/realms/tenant-t-event-e/login-actions/action-token",
            ),
            // Offline EMS / LAN host with a path prefix.
            (
                "http://keycloak:8090",
                Some("http://192.168.10.2:8090/auth"),
                "http://192.168.10.2:8090/auth/realms/tenant-t-event-e/login-actions/action-token",
            ),
            // Single-origin deployment without a separate public URL.
            (
                "http://keycloak:8090/",
                Some(""),
                "http://keycloak:8090/realms/tenant-t-event-e/login-actions/action-token",
            ),
            (
                "http://keycloak:8090",
                None,
                "http://keycloak:8090/realms/tenant-t-event-e/login-actions/action-token",
            ),
        ] {
            assert_eq!(
                manual_verification_action_token_url(internal, public, "t", "e")
                    .unwrap()
                    .as_str(),
                expected
            );
        }
    }

    fn public_route(public: &str) -> Result<reqwest::Url> {
        manual_verification_action_token_url("http://keycloak:8090", Some(public), "t", "e")
    }

    #[test]
    fn invalid_public_frontend_configuration_is_rejected() {
        for public in [
            "login.example.test",
            "ftp://login.example.test",
            "https://u:p@login.example.test",
            "https://login.example.test/?realm=x",
            "https://login.example.test/#x",
            "javascript:alert(1)",
        ] {
            assert!(public_route(public).is_err(), "{public}");
        }
        // The single-origin fallback is validated the same way.
        assert!(manual_verification_action_token_url("not a url", None, "t", "e").is_err());
    }

    #[test]
    fn issued_link_is_rebuilt_on_the_expected_route() {
        for public in [
            "https://login.example.test",
            "http://192.168.10.2:8090/auth/",
        ] {
            let expected = public_route(public).unwrap();
            let link = format!("{expected}?key={TOKEN}");
            assert_eq!(
                checked_manual_verification_link(&format!(" {link} "), &expected).unwrap(),
                link
            );
        }
    }

    #[test]
    fn issued_link_rejects_other_hosts_routes_realms_and_extra_data() {
        let expected = public_route("http://192.168.10.2:8090/auth").unwrap();
        let path = "/auth/realms/tenant-t-event-e/login-actions/action-token";
        for link in [
            // Internal hostname, other hosts, schemes and ports.
            format!("http://keycloak:8090{path}?key={TOKEN}"),
            format!("http://keycloak:8090/realms/tenant-t-event-e/login-actions/action-token?key={TOKEN}"),
            format!("http://192.168.10.3:8090{path}?key={TOKEN}"),
            format!("https://192.168.10.2:8090{path}?key={TOKEN}"),
            format!("http://192.168.10.2{path}?key={TOKEN}"),
            // Missing prefix, other realm or event, other route.
            format!("http://192.168.10.2:8090/realms/tenant-t-event-e/login-actions/action-token?key={TOKEN}"),
            format!("http://192.168.10.2:8090/auth/realms/tenant-t-event-x/login-actions/action-token?key={TOKEN}"),
            format!("http://192.168.10.2:8090/auth/realms/tenant-t/login-actions/action-token?key={TOKEN}"),
            format!("http://192.168.10.2:8090/x/auth/realms/tenant-t-event-e/login-actions/action-token?key={TOKEN}"),
            format!("http://192.168.10.2:8090/auth/realms/tenant-t-event-e/account?key={TOKEN}"),
            format!("http://192.168.10.2:8090{path}/x?key={TOKEN}"),
            // Extra data.
            format!("http://192.168.10.2:8090{path}?key={TOKEN}&proof=secret"),
            format!("http://192.168.10.2:8090{path}?key={TOKEN}&key=other"),
            format!("http://192.168.10.2:8090{path}?key="),
            format!("http://192.168.10.2:8090{path}?key={TOKEN}#frag"),
            format!("http://u:p@192.168.10.2:8090{path}?key={TOKEN}"),
            format!("javascript:alert(1)//{path}?key={TOKEN}"),
            "not a url".to_string(),
        ] {
            assert!(checked_manual_verification_link(&link, &expected).is_err(), "{link}");
        }
        let encoded = checked_manual_verification_link(
            &format!("http://192.168.10.2:8090{path}?key=a'\"`<>%7B%7D;x%26y%20z"),
            &expected,
        )
        .unwrap();
        assert!(encoded.starts_with(&format!("http://192.168.10.2:8090{path}?key=")));
        assert!(!encoded.contains(['\'', '"', '`', '<', '>', '{', '}', ';', '&', ' ']));
    }

    /// Renders the shipped user template with the production registry and
    /// checks the QR payload is exactly the link the "Login Link" anchor opens.
    #[test]
    fn template_qr_encodes_exactly_the_anchor_link() {
        // Handlebars' attribute escaping, as a browser decodes it.
        const ENTITIES: [(&str, &str); 7] = [
            ("&#x3D;", "="),
            ("&#x27;", "'"),
            ("&#x60;", "`"),
            ("&quot;", "\""),
            ("&lt;", "<"),
            ("&gt;", ">"),
            ("&amp;", "&"),
        ];
        let template = include_str!(
            "../../../../../.devcontainer/minio/public-assets/manual_verification_user.hbs"
        );
        for public in [
            "https://login.example.test",
            "http://192.168.10.2:8090/auth/",
        ] {
            let expected = public_route(public).unwrap();
            let link = checked_manual_verification_link(
                &format!("{expected}?key={TOKEN}+%2F%3D%3D"),
                &expected,
            )
            .unwrap();
            let data = serde_json::json!({
                "manual_verification_url": link,
                "qrcode": QR_CODE_TEMPLATE,
                "logo": LOGO_TEMPLATE,
            });
            let html = sequent_core::services::reports::render_template_text(
                template,
                data.as_object().unwrap().clone(),
            )
            .unwrap();
            let between = |start: &str, end: &str| -> Vec<String> {
                html.match_indices(start)
                    .map(|(i, _)| {
                        let rest = &html[i + start.len()..];
                        rest[..rest.find(end).unwrap()].to_owned()
                    })
                    .collect()
            };
            let anchors: Vec<String> = between("<a href=\"", "\"")
                .into_iter()
                .map(|href| {
                    ENTITIES
                        .iter()
                        .fold(href, |s, (from, to)| s.replace(from, to))
                })
                .collect();
            let qr_texts = between("text: \"", "\"");
            assert_eq!(anchors, [link.clone()], "{html}");
            assert_eq!(qr_texts, [link.clone()], "{html}");
            assert!(link.starts_with(&format!("{expected}?key=")));
            assert_eq!(html.matches("<script>").count(), 1);
        }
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
