// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::report_variables::configuration_stamp;
use super::template_renderer::{
    GenerateReportMode, ReportOriginatedFrom, ReportOrigins, TemplateRenderer,
};
use super::template_time::{event_presentation, zone_or_utc};
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::reports::ReportType;
use crate::services::temp_path::PUBLIC_ASSETS_LOGO_IMG;
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use chrono::{DateTime, Datelike, TimeZone, Utc};
use deadpool_postgres::Transaction;
use sequent_core::election_config::manifest::ConfigurationStamp;
use sequent_core::services::keycloak::{
    get_event_realm, get_realm_attributes, KeycloakAdminClient,
};
use sequent_core::services::pdf;
use sequent_core::services::reports::fill_pattern;
use sequent_core::services::s3::get_minio_url;
use sequent_core::time_zones::primary_time_zone;
use sequent_core::types::keycloak::{
    CredentialInputPolicy, REALM_ATTR_CREDENTIAL_INPUT_PATTERN, REALM_ATTR_CREDENTIAL_INPUT_POLICY,
};
use sequent_core::util::temp_path::get_public_assets_path_env_var;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::env;
use std::fmt::{Debug, Formatter};
use std::str::FromStr;
use tracing::instrument;

#[derive(Serialize, Deserialize, Clone)]
pub struct UserData {
    pub election_event_name: String,
    pub issue_date: String,
    pub voter_first_name: String,
    pub voter_last_name: String,
    pub voter_full_name: String,
    pub username: String,
    pub password: String,
    pub voting_portal_url: String,
    pub logo_url: String,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct SystemData {
    pub rendered_user_template: String,
    pub file_logo: String,
}

pub struct VoterInformationLetterTemplate {
    ids: ReportOrigins,
    credential: String,
    may_read_secret_attributes: bool,
}

impl Debug for VoterInformationLetterTemplate {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("VoterInformationLetterTemplate")
            .field("ids", &self.ids)
            .field("credential", &"[REDACTED]")
            .finish()
    }
}

impl VoterInformationLetterTemplate {
    pub fn new(
        tenant_id: String,
        election_event_id: String,
        voter_id: String,
        credential: String,
        may_read_secret_attributes: bool,
    ) -> Self {
        Self {
            ids: ReportOrigins {
                tenant_id,
                election_event_id,
                election_id: None,
                template_alias: None,
                voter_id: Some(voter_id),
                report_origin: ReportOriginatedFrom::ExportFunction,
                executer_username: None,
                tally_session_id: None,
            },
            credential,
            may_read_secret_attributes,
        }
    }

    pub fn new_preview(ids: ReportOrigins) -> Self {
        Self {
            ids,
            credential: String::new(),
            may_read_secret_attributes: false,
        }
    }

    /// The letter's PDF and, for an event imported from a signed
    /// configuration, the stamp it was drawn with.
    #[instrument(skip_all, err)]
    pub async fn render_pdf(
        &self,
        hasura_transaction: &Transaction<'_>,
        keycloak_transaction: &Transaction<'_>,
    ) -> Result<(Vec<u8>, Option<ConfigurationStamp>)> {
        let (user_template, extra_config, declared_secret_names) = self
            .user_tpl_and_extra_cfg_provider(hasura_transaction)
            .await
            .with_context(|| "Failed to load Voter Information Letter template")?;
        let stamp = configuration_stamp(
            hasura_transaction,
            &self.get_tenant_id(),
            &self.get_election_event_id(),
            self.get_election_id().as_deref(),
            &self.get_report_type(),
            &user_template,
        )
        .await?;
        let html = self
            .generate_report_inner(
                GenerateReportMode::REAL,
                hasura_transaction,
                keycloak_transaction,
                &user_template,
                &declared_secret_names,
                self.may_read_secret_attributes,
                stamp.as_ref(),
            )
            .await
            .with_context(|| "Failed to render Voter Information Letter template")?;

        let pdf = pdf::PdfRenderer::render_pdf_with_sensitivity(
            html,
            Some(extra_config.pdf_options.to_print_to_pdf_options()),
            self.contains_sensitive_data(),
        )
        .await
        .with_context(|| "Failed to render Voter Information Letter PDF")?;
        Ok((pdf, stamp))
    }
}

fn default_language_code(presentation: Option<&Value>) -> &str {
    presentation
        .and_then(|presentation| presentation.get("language_conf"))
        .and_then(|configuration| configuration.get("default_language_code"))
        .and_then(Value::as_str)
        .unwrap_or("en")
}

fn translated_event_name(presentation: Option<&Value>) -> Option<String> {
    let presentation = presentation?;
    let language = presentation
        .get("language_conf")
        .and_then(|configuration| configuration.get("default_language_code"))
        .and_then(Value::as_str)
        .unwrap_or("en");
    let i18n = presentation.get("i18n")?;

    i18n.get(language)
        .and_then(|translation| translation.get("name"))
        .and_then(Value::as_str)
        .or_else(|| {
            i18n.as_object().and_then(|translations| {
                translations
                    .values()
                    .find_map(|translation| translation.get("name").and_then(Value::as_str))
            })
        })
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

fn localized_issue_date<Tz>(date: DateTime<Tz>, language: &str) -> String
where
    Tz: TimeZone,
{
    let language = language
        .split(['-', '_'])
        .next()
        .unwrap_or("en")
        .to_ascii_lowercase();
    let month_index = date.month0() as usize;
    let day = date.day();
    let year = date.year();

    match language.as_str() {
        "es" => format!(
            "{day} de {} de {year}",
            [
                "enero",
                "febrero",
                "marzo",
                "abril",
                "mayo",
                "junio",
                "julio",
                "agosto",
                "septiembre",
                "octubre",
                "noviembre",
                "diciembre",
            ][month_index]
        ),
        "cat" => {
            let month = [
                "gener", "febrer", "març", "abril", "maig", "juny", "juliol", "agost", "setembre",
                "octubre", "novembre", "desembre",
            ][month_index];
            let preposition = if matches!(month_index, 3 | 7 | 9) {
                "d'"
            } else {
                "de "
            };
            format!("{day} {preposition}{month} de {year}")
        }
        "eu" => format!(
            "{year}ko {} {day}a",
            [
                "urtarrilaren",
                "otsailaren",
                "martxoaren",
                "apirilaren",
                "maiatzaren",
                "ekainaren",
                "uztailaren",
                "abuztuaren",
                "irailaren",
                "urriaren",
                "azaroaren",
                "abenduaren",
            ][month_index]
        ),
        "fr" => format!(
            "{day} {} {year}",
            [
                "janvier",
                "février",
                "mars",
                "avril",
                "mai",
                "juin",
                "juillet",
                "août",
                "septembre",
                "octobre",
                "novembre",
                "décembre",
            ][month_index]
        ),
        "gl" => format!(
            "{day} de {} de {year}",
            [
                "xaneiro", "febreiro", "marzo", "abril", "maio", "xuño", "xullo", "agosto",
                "setembro", "outubro", "novembro", "decembro",
            ][month_index]
        ),
        "nl" => format!(
            "{day} {} {year}",
            [
                "januari",
                "februari",
                "maart",
                "april",
                "mei",
                "juni",
                "juli",
                "augustus",
                "september",
                "oktober",
                "november",
                "december",
            ][month_index]
        ),
        "tl" => format!(
            "{} {day}, {year}",
            [
                "Enero",
                "Pebrero",
                "Marso",
                "Abril",
                "Mayo",
                "Hunyo",
                "Hulyo",
                "Agosto",
                "Setyembre",
                "Oktubre",
                "Nobyembre",
                "Disyembre",
            ][month_index]
        ),
        _ => format!(
            "{} {day}, {year}",
            [
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ][month_index]
        ),
    }
}

fn apply_structured_pattern(credential: &str, pattern: &str) -> Option<String> {
    if credential.is_empty()
        || !credential.bytes().all(|byte| byte.is_ascii_digit())
        || !pattern.bytes().all(|token| matches!(token, b'd' | b'-'))
    {
        return None;
    }

    fill_pattern(credential.chars(), pattern, 'd')
}

fn credential_for_presentation(
    credential: &str,
    input_policy: Option<&str>,
    input_pattern: Option<&str>,
) -> String {
    let is_structured = input_policy.and_then(|value| CredentialInputPolicy::from_str(value).ok())
        == Some(CredentialInputPolicy::STRUCTURED);
    if !is_structured {
        return credential.to_string();
    }

    input_pattern
        .and_then(|pattern| apply_structured_pattern(credential, pattern))
        .unwrap_or_else(|| credential.to_string())
}

#[async_trait]
impl TemplateRenderer for VoterInformationLetterTemplate {
    type UserData = UserData;
    type SystemData = SystemData;

    fn page_header_footer(&self) -> bool {
        false
    }

    fn base_name(&self) -> String {
        "credentials".to_string()
    }

    fn get_report_type(&self) -> ReportType {
        ReportType::CREDENTIALS
    }

    fn prefix(&self) -> String {
        format!(
            "voter_information_letter_{}",
            self.ids.voter_id.clone().unwrap_or_default()
        )
    }

    fn get_tenant_id(&self) -> String {
        self.ids.tenant_id.clone()
    }

    fn get_election_event_id(&self) -> String {
        self.ids.election_event_id.clone()
    }

    fn get_report_origin(&self) -> ReportOriginatedFrom {
        self.ids.report_origin
    }

    fn get_initial_template_alias(&self) -> Option<String> {
        self.ids.template_alias.clone()
    }

    fn get_voter_id(&self) -> Option<String> {
        self.ids.voter_id.clone()
    }

    fn contains_sensitive_data(&self) -> bool {
        true
    }

    #[instrument(skip_all, err)]
    async fn prepare_user_data(
        &self,
        hasura_transaction: &Transaction<'_>,
        _keycloak_transaction: &Transaction<'_>,
    ) -> Result<Self::UserData> {
        let voter_id = self
            .ids
            .voter_id
            .as_deref()
            .ok_or_else(|| anyhow!("Missing voter id"))?;
        let event = get_election_event_by_id(
            hasura_transaction,
            &self.ids.tenant_id,
            &self.ids.election_event_id,
        )
        .await?;
        let language = default_language_code(event.presentation.as_ref()).to_string();
        // The letter is dated in the event's primary zone, never the server's.
        let issue_zone = zone_or_utc(&primary_time_zone(Some(&event_presentation(
            event.presentation.as_ref(),
        ))));
        let realm = get_event_realm(&self.ids.tenant_id, &self.ids.election_event_id);
        let voter = KeycloakAdminClient::new()
            .await?
            .get_user(&realm, voter_id)
            .await?;
        let realm_attributes =
            get_realm_attributes(&self.ids.tenant_id, &self.ids.election_event_id)
                .await
                .with_context(|| "Failed to load election event credential presentation")?;
        let password = credential_for_presentation(
            &self.credential,
            realm_attributes
                .get(REALM_ATTR_CREDENTIAL_INPUT_POLICY)
                .map(String::as_str),
            realm_attributes
                .get(REALM_ATTR_CREDENTIAL_INPUT_PATTERN)
                .map(String::as_str),
        );

        let first_name = voter.first_name.unwrap_or_default();
        let last_name = voter.last_name.unwrap_or_default();
        let username = voter
            .username
            .ok_or_else(|| anyhow!("Voter does not have a username"))?;
        let portal_base = env::var("VOTING_PORTAL_URL")
            .map_err(|_| anyhow!("VOTING_PORTAL_URL env var missing"))?;

        Ok(UserData {
            election_event_name: translated_event_name(event.presentation.as_ref())
                .or(event.description)
                .unwrap_or_else(|| "Election".to_string()),
            issue_date: localized_issue_date(Utc::now().with_timezone(&issue_zone), &language),
            voter_full_name: format!("{} {}", first_name, last_name).trim().to_string(),
            voter_first_name: first_name,
            voter_last_name: last_name,
            username,
            password,
            voting_portal_url: format!(
                "{}/tenant/{}/event/{}/login",
                portal_base.trim_end_matches('/'),
                self.ids.tenant_id,
                self.ids.election_event_id
            ),
            logo_url: format!(
                "{}/{}/{}",
                get_minio_url()?,
                get_public_assets_path_env_var()?,
                PUBLIC_ASSETS_LOGO_IMG
            ),
        })
    }

    #[instrument(skip_all, err)]
    async fn prepare_system_data(
        &self,
        rendered_user_template: String,
    ) -> Result<Self::SystemData> {
        Ok(SystemData {
            rendered_user_template,
            file_logo: format!(
                "{}/{}/{}",
                get_minio_url()?,
                get_public_assets_path_env_var()?,
                PUBLIC_ASSETS_LOGO_IMG
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{credential_for_presentation, localized_issue_date, UserData};
    use crate::services::voter_template_variables::voter_template_variables;
    use chrono::{FixedOffset, TimeZone, Utc};
    use sequent_core::services::reports::render_template_text;
    use sequent_core::types::keycloak::User;
    use sequent_core::types::to_map::ToMap;
    use std::collections::{HashMap, HashSet};

    #[test]
    fn formats_matching_structured_credentials() {
        assert_eq!(
            credential_for_presentation(
                "1234567890123456",
                Some("structured"),
                Some("dddd-dddd-dddd-dddd"),
            ),
            "1234-5678-9012-3456",
        );
    }

    #[test]
    fn leaves_standard_credentials_unchanged() {
        assert_eq!(
            credential_for_presentation(
                "1234567890123456",
                Some("standard"),
                Some("dddd-dddd-dddd-dddd"),
            ),
            "1234567890123456",
        );
    }

    #[test]
    fn pattern_alias_uses_the_same_credential_formatting() {
        assert_eq!(
            credential_for_presentation("12345678", Some("pattern"), Some("dddd-dddd")),
            "1234-5678"
        );
    }

    #[test]
    fn leaves_credentials_unchanged_without_a_pattern() {
        assert_eq!(
            credential_for_presentation("1234567890123456", Some("structured"), None),
            "1234567890123456",
        );
    }

    #[test]
    fn leaves_credentials_unchanged_when_the_pattern_does_not_match() {
        assert_eq!(
            credential_for_presentation(
                "12345678",
                Some("structured"),
                Some("dddd-dddd-dddd-dddd"),
            ),
            "12345678",
        );
    }

    #[test]
    fn leaves_credentials_unchanged_when_the_pattern_has_unsupported_characters() {
        assert_eq!(
            credential_for_presentation("12345678", Some("structured"), Some("dddd dddd")),
            "12345678",
        );
    }

    #[test]
    fn localizes_the_issue_date_using_the_event_language() {
        let date = FixedOffset::east_opt(8 * 60 * 60)
            .unwrap()
            .with_ymd_and_hms(2026, 8, 3, 6, 30, 0)
            .unwrap();

        assert_eq!("August 3, 2026", localized_issue_date(date, "en"));
        assert_eq!("3 de agosto de 2026", localized_issue_date(date, "es"));
        assert_eq!("Agosto 3, 2026", localized_issue_date(date, "tl"));
    }

    #[test]
    fn issue_date_uses_the_supplied_timezone_instead_of_utc() {
        let utc = Utc.with_ymd_and_hms(2026, 8, 3, 2, 30, 0).unwrap();
        let bogota = utc.with_timezone(&FixedOffset::west_opt(5 * 60 * 60).unwrap());
        let manila = utc.with_timezone(&FixedOffset::east_opt(8 * 60 * 60).unwrap());

        assert_eq!("2 de agosto de 2026", localized_issue_date(bogota, "es"));
        assert_eq!("Agosto 3, 2026", localized_issue_date(manila, "tl"));
    }

    #[test]
    fn fixed_fields_render_alongside_voter_variables() {
        let user_data = UserData {
            election_event_name: "Municipal Election".to_string(),
            issue_date: "August 3, 2026".to_string(),
            voter_first_name: "Jane".to_string(),
            voter_last_name: "Doe".to_string(),
            voter_full_name: "Jane Doe".to_string(),
            username: "jane.doe".to_string(),
            password: "1234-5678".to_string(),
            voting_portal_url: "https://vote.example/login".to_string(),
            logo_url: "https://assets.example/logo.png".to_string(),
        };
        let voter = User {
            first_name: Some("Jane".to_string()),
            last_name: Some("Doe".to_string()),
            username: Some("jane.doe".to_string()),
            attributes: Some(HashMap::from([
                ("middle_names".to_string(), vec![String::new()]),
                ("ward".to_string(), vec!["Ward 2".to_string()]),
                ("corr_postal_code".to_string(), vec!["K0H1L0".to_string()]),
            ])),
            ..User::default()
        };
        let mut variables = user_data.to_map().expect("user data should convert");
        variables.insert(
            "user".to_string(),
            voter_template_variables(&voter, &HashSet::new(), &HashSet::new()),
        );

        let rendered = render_template_text(
            "{{election_event_name}}|{{issue_date}}|{{voter_full_name}}|{{username}}|{{password}}|{{voting_portal_url}}|{{concat user.first_name user.middle_names user.last_name}}|{{user.ward}}|{{format_pattern user.corr_postal_code \"### ###\"}}",
            variables,
        )
        .expect("template should render");

        assert_eq!(
            rendered,
            "Municipal Election|August 3, 2026|Jane Doe|jane.doe|1234-5678|https://vote.example/login|Jane Doe|Ward 2|K0H 1L0"
        );
    }
}
