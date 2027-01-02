// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::tenant::{get_tenant_by_id, remove_tenant_setting};
use crate::services::vault::{read_secret, replace_secret};
use deadpool_postgres::Transaction;
use google_calendar3::{
    api::{ConferenceData, ConferenceSolutionKey, CreateConferenceRequest, Event, EventDateTime},
    hyper_rustls, hyper_util,
    yup_oauth2::ServiceAccountAuthenticator,
    yup_oauth2::ServiceAccountKey,
    CalendarHub,
};
use reqwest::Url;
use rustls;
use sequent_core::serialization::deserialize_with_path::deserialize_value;
use sequent_core::services::date::ISO8601;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use strum_macros::EnumString;
use tracing::{error, info, instrument};

pub const SERVICE_ACCOUNT_KEY_SETTING: &str = "gapi_key";
const SERVICE_ACCOUNT_KEY_SECRET_PREFIX: &str = "google_service_account_key";
const TOKEN_URI_SCHEME: &str = "https";
const TOKEN_URI_HOSTS: [&str; 2] = ["oauth2.googleapis.com", "accounts.google.com"];

/// The vault key of a tenant's service account key. Vault keys are unique
/// across tenants, so the tenant is part of the name.
pub fn service_account_key_secret_name(tenant_id: &str) -> String {
    format!("{SERVICE_ACCOUNT_KEY_SECRET_PREFIX}-{tenant_id}")
}

#[derive(Deserialize, Debug, Clone)]
pub struct GenerateGoogleMeetBody {
    pub summary: String,
    pub description: String,
    pub start_date_time: String,
    pub end_date_time: String,
    pub time_zone: String,
    pub attendee_emails: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct GenerateGoogleMeetResponse {
    pub meet_link: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, EnumString)]
pub enum GoogleMeetError {
    ClientSecret(String),
    Json(String),
    OAuth2(String),
    GoogleApi(String),
    Http(String),
    DateTime(String),
    TokenUri(String),
    CalendarNotFound,
    MeetLinkNotFound,
    Other(String),
}

impl std::fmt::Display for GoogleMeetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GoogleMeetError::ClientSecret(msg) => write!(f, "Client Secret not found: {}", msg),
            GoogleMeetError::Json(msg) => write!(f, "Json error: {}", msg),
            GoogleMeetError::OAuth2(msg) => write!(f, "OAuth2 error: {}", msg),
            GoogleMeetError::GoogleApi(msg) => write!(f, "Google API error: {}", msg),
            GoogleMeetError::Http(msg) => write!(f, "Http error: {}", msg),
            GoogleMeetError::DateTime(msg) => write!(f, "Date error: {}", msg),
            GoogleMeetError::TokenUri(uri) => write!(f, "Token URI not allowed: {}", uri),
            GoogleMeetError::CalendarNotFound => write!(f, "Calendar not found"),
            GoogleMeetError::MeetLinkNotFound => write!(f, "Meet link not found"),
            GoogleMeetError::Other(msg) => write!(f, "Other error: {}", msg),
        }
    }
}

/// Implementation function for generating Google Meet links
/// Creates a calendar event with Google Meet integration using service account credentials
#[instrument(skip(hasura_transaction), err)]
pub async fn generate_google_meet_link_impl(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    meeting_data: &GenerateGoogleMeetBody,
) -> Result<String, GoogleMeetError> {
    // Get service account credentials from settings
    let settings = get_tenant_by_id(hasura_transaction, tenant_id)
        .await
        .map_err(|e| GoogleMeetError::ClientSecret(e.to_string()))?
        .settings
        .ok_or(GoogleMeetError::ClientSecret(
            "Tenant settings is null".to_string(),
        ))?;

    let gapi_email = settings
        .clone()
        .get("gapi_email")
        .ok_or(GoogleMeetError::ClientSecret(
            "gapi_email is null. Field must be named gapi_email".to_string(),
        ))?
        .clone();

    let stored_key = read_secret(
        hasura_transaction,
        tenant_id,
        None,
        &service_account_key_secret_name(tenant_id),
    )
    .await
    .map_err(|e| GoogleMeetError::ClientSecret(e.to_string()))?;
    let service_account_key = resolve_service_account_key(stored_key, &settings)?;

    let gapi_email_string: String = match deserialize_value(gapi_email) {
        Ok(key) => key,
        Err(e) => {
            error!("Failed to parse gapi_email: {e:?}");
            return Err(GoogleMeetError::Json(
                "Failed to parse gapi_email".to_string(),
            ));
        }
    };

    // Create authenticator with user impersonation
    // The service account must impersonate a Google Workspace user to create Google Meet conferences
    let auth = match ServiceAccountAuthenticator::builder(service_account_key)
        .subject(&gapi_email_string) // Impersonate the attendee (must be a Google Workspace user)
        .build()
        .await
    {
        Ok(auth) => auth,
        Err(e) => {
            error!("Failed to create authenticator: {e:?}");
            return Err(GoogleMeetError::OAuth2(
                "Failed to create authenticator".to_string(),
            ));
        }
    };

    let _ = rustls::crypto::ring::default_provider().install_default();

    // Create client and calendar hub
    let client = hyper_util::client::legacy::Client::builder(hyper_util::rt::TokioExecutor::new())
        .build(
            hyper_rustls::HttpsConnectorBuilder::new()
                .with_webpki_roots()
                .https_only()
                .enable_http1()
                .build(),
        );
    let hub = CalendarHub::new(client, auth);

    let conference_data = ConferenceData {
        create_request: Some(CreateConferenceRequest {
            request_id: Some(uuid::Uuid::new_v4().to_string()),
            conference_solution_key: Some(ConferenceSolutionKey {
                type_: Some("hangoutsMeet".to_string()),
            }),
            ..Default::default()
        }),
        ..Default::default()
    };

    let start_datetime = parse_datetime(&meeting_data.start_date_time, &meeting_data.time_zone)?;
    let end_datetime = parse_datetime(&meeting_data.end_date_time, &meeting_data.time_zone)?;
    let event = Event {
        summary: Some(meeting_data.summary.clone()),
        description: Some(meeting_data.description.clone()),
        start: Some(start_datetime),
        end: Some(end_datetime),
        conference_data: Some(conference_data),
        attendees: Some(
            meeting_data
                .attendee_emails
                .iter()
                .map(|email| google_calendar3::api::EventAttendee {
                    email: Some(email.clone()),
                    ..Default::default()
                })
                .collect(),
        ),
        ..Default::default()
    };

    // Insert the event into the calendar
    info!("Creating calendar event with Google Meet link");
    let result = hub
        .events()
        .insert(event, "primary")
        .conference_data_version(1) // Required for conference data
        .send_updates("all")
        .add_scope(google_calendar3::api::Scope::Event)
        .doit()
        .await;

    match result {
        Ok((_, created_event)) => {
            info!("Calendar event created successfully");

            // Extract Meet link from the response
            if let Some(conference_data) = created_event.conference_data {
                if let Some(entry_points) = conference_data.entry_points {
                    for entry_point in entry_points {
                        if entry_point.entry_point_type == Some("video".to_string()) {
                            if let Some(uri) = entry_point.uri {
                                info!("Google Meet link generated successfully.");
                                return Ok(uri);
                            }
                        }
                    }
                }
            }

            error!("Meet link not found in calendar event response");
            Err(GoogleMeetError::MeetLinkNotFound)
        }
        Err(e) => {
            error!("Failed to create calendar event: {e:?}");
            Err(GoogleMeetError::GoogleApi(
                "Failed to create calendar event".to_string(),
            ))
        }
    }
}

/// Stores the tenant's Google service account key in the vault, replacing
/// any previous one, and removes the copy kept in the tenant settings by
/// earlier versions.
#[instrument(skip(hasura_transaction, service_account_key), err)]
pub async fn store_service_account_key(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    service_account_key: Value,
) -> Result<ServiceAccountKey, GoogleMeetError> {
    let stored_key = service_account_key.to_string();
    let key = parse_service_account_key(service_account_key)?;

    replace_secret(
        hasura_transaction,
        tenant_id,
        &service_account_key_secret_name(tenant_id),
        &stored_key,
    )
    .await
    .map_err(|e| GoogleMeetError::Other(e.to_string()))?;
    remove_tenant_setting(hasura_transaction, tenant_id, SERVICE_ACCOUNT_KEY_SETTING)
        .await
        .map_err(|e| GoogleMeetError::Other(e.to_string()))?;

    Ok(key)
}

/// Removes the service account key from tenant settings and returns it.
pub fn take_service_account_key(settings: &mut Value) -> Option<Value> {
    settings
        .as_object_mut()?
        .remove(SERVICE_ACCOUNT_KEY_SETTING)
        .filter(|value| !value.is_null())
}

/// The key stored in the vault wins; the one in the tenant settings is only
/// read for tenants configured by earlier versions.
fn resolve_service_account_key(
    stored_key: Option<String>,
    settings: &Value,
) -> Result<ServiceAccountKey, GoogleMeetError> {
    let value = match stored_key {
        Some(stored_key) => serde_json::from_str(&stored_key).map_err(|_| {
            GoogleMeetError::Json("Failed to parse stored service account key".to_string())
        })?,
        None => settings
            .get(SERVICE_ACCOUNT_KEY_SETTING)
            .filter(|value| !value.is_null())
            .cloned()
            .ok_or(GoogleMeetError::ClientSecret(
                "No Google service account key is configured".to_string(),
            ))?,
    };

    parse_service_account_key(value)
}

fn parse_service_account_key(value: Value) -> Result<ServiceAccountKey, GoogleMeetError> {
    let key: ServiceAccountKey = match deserialize_value(value) {
        Ok(key) => key,
        Err(e) => {
            error!(
                "Failed to parse service account key: {}",
                describe_parse_error(&e)
            );
            return Err(GoogleMeetError::Json(
                "Failed to parse service account key".to_string(),
            ));
        }
    };
    check_token_uri(&key.token_uri)?;

    Ok(key)
}

/// Describes a key parse error without the rejected value. serde's message
/// quotes that value, and a key sent as a JSON string would put the whole
/// private key in the logs.
fn describe_parse_error(error: &serde_path_to_error::Error<serde_json::Error>) -> String {
    format!("{:?} error at {}", error.inner().classify(), error.path())
}

fn check_token_uri(token_uri: &str) -> Result<(), GoogleMeetError> {
    let allowed = Url::parse(token_uri).is_ok_and(|url| {
        url.scheme() == TOKEN_URI_SCHEME
            && url
                .host_str()
                .is_some_and(|host| TOKEN_URI_HOSTS.contains(&host))
    });

    if allowed {
        Ok(())
    } else {
        Err(GoogleMeetError::TokenUri(token_uri.to_string()))
    }
}

/// Parse datetime string with timezone into EventDateTime
#[instrument(err)]
fn parse_datetime(datetime_str: &str, timezone: &str) -> Result<EventDateTime, GoogleMeetError> {
    // The datetime should be in ISO 8601 format (e.g., "2025-09-29T12:45:00.000Z")
    let datetime_with_tz = ISO8601::to_date_utc(datetime_str)
        .map_err(|_| GoogleMeetError::DateTime(datetime_str.to_string()))?;

    Ok(EventDateTime {
        date_time: Some(datetime_with_tz),
        time_zone: Some(timezone.to_string()),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_parse_datetime() {
        let result = parse_datetime("2025-09-29T12:45:00.000Z", "Europe/London");
        assert!(result.is_ok());

        let event_datetime = result.unwrap();
        assert_eq!(
            event_datetime.date_time.map(|dt| dt.to_string()),
            Some("2025-09-29 12:45:00 UTC".to_string())
        );
        assert_eq!(event_datetime.time_zone, Some("Europe/London".to_string()));
    }

    #[test]
    fn test_parse_datetime_invalid() {
        let result = parse_datetime("invalid-date", "UTC");
        assert!(result.is_err());
    }

    fn service_account_key_value(token_uri: &str) -> Value {
        json!({
            "type": "service_account",
            "private_key": "-----BEGIN PRIVATE KEY-----\ntest\n-----END PRIVATE KEY-----\n",
            "client_email": "meet@project.iam.gserviceaccount.com",
            "token_uri": token_uri,
        })
    }

    #[test]
    fn parse_service_account_key_accepts_google_token_uri() {
        for token_uri in [
            "https://oauth2.googleapis.com/token",
            "https://accounts.google.com/o/oauth2/token",
        ] {
            let key = parse_service_account_key(service_account_key_value(token_uri));
            assert!(key.is_ok(), "{token_uri} should be accepted");
        }
    }

    #[test]
    fn parse_service_account_key_rejects_other_token_uri() {
        for token_uri in [
            "http://oauth2.googleapis.com/token",
            "https://oauth2.googleapis.com.example.org/token",
            "https://example.org/token",
            "not a url",
        ] {
            let key = parse_service_account_key(service_account_key_value(token_uri));
            assert!(key.is_err(), "{token_uri} should be rejected");
        }
    }

    #[test]
    fn parse_error_description_omits_the_rejected_value() {
        let key = service_account_key_value("https://oauth2.googleapis.com/token");
        let error = deserialize_value::<ServiceAccountKey>(Value::String(key.to_string()))
            .expect_err("a JSON string is not a service account key");

        assert!(
            error.to_string().contains("PRIVATE KEY"),
            "serde quotes the rejected value"
        );
        let description = describe_parse_error(&error);
        assert!(!description.contains("PRIVATE KEY"), "{description}");
        assert!(parse_service_account_key(Value::String(key.to_string())).is_err());
    }

    #[test]
    fn resolve_service_account_key_prefers_vault_over_settings() {
        let mut stored = service_account_key_value("https://oauth2.googleapis.com/token");
        stored["client_email"] = json!("vault@project.iam.gserviceaccount.com");
        let settings = json!({
            "gapi_key": service_account_key_value("https://oauth2.googleapis.com/token"),
        });

        let key =
            resolve_service_account_key(Some(stored.to_string()), &settings).expect("stored key");

        assert_eq!(key.client_email, "vault@project.iam.gserviceaccount.com");
    }

    #[test]
    fn resolve_service_account_key_reads_settings_without_vault_key() {
        let settings = json!({
            "gapi_key": service_account_key_value("https://oauth2.googleapis.com/token"),
        });

        let key = resolve_service_account_key(None, &settings).expect("settings key");

        assert_eq!(key.client_email, "meet@project.iam.gserviceaccount.com");
        assert!(resolve_service_account_key(None, &json!({})).is_err());
        assert!(resolve_service_account_key(None, &json!({"gapi_key": null})).is_err());
    }

    #[test]
    fn service_account_key_secret_name_is_unique_per_tenant() {
        assert_ne!(
            service_account_key_secret_name("tenant-a"),
            service_account_key_secret_name("tenant-b")
        );
        assert!(service_account_key_secret_name("tenant-a").ends_with("tenant-a"));
    }

    #[test]
    fn take_service_account_key_removes_it_from_settings() {
        let mut settings = json!({
            "gapi_key": service_account_key_value("https://oauth2.googleapis.com/token"),
            "gapi_email": "organizer@example.org",
        });

        let key = take_service_account_key(&mut settings);

        assert!(key.is_some());
        assert_eq!(settings, json!({"gapi_email": "organizer@example.org"}));
        assert!(take_service_account_key(&mut settings).is_none());
    }
}
