// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::validate_keycloak_path_segment;
use crate::serialization::deserialize_with_path::deserialize_str;
use crate::services::{
    keycloak::KeycloakAdminClient, replace_uuids::replace_uuids,
};
use crate::types::keycloak::{Role, TENANT_ID_ATTR_NAME};
use anyhow::{anyhow, Context, Result};
use keycloak::types::{
    AuthenticationExecutionInfoRepresentation, ClientRepresentation,
    GroupRepresentation, RealmRepresentation, RoleRepresentation,
};
use keycloak::{
    KeycloakAdmin, KeycloakAdminToken, KeycloakError, KeycloakTokenSupplier,
};
use rand::distributions::Alphanumeric;
use rand::Rng;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::env;
use std::hash::RandomState;
use tracing::{error, info, instrument};
use uuid::Uuid;

use super::PubKeycloakAdmin;

const VOTING_PORTAL_CLIENT_ID: &str = "voting-portal";
const KIOSK_VOTING_PORTAL_CLIENT_ID: &str = "voting-portal-kiosk";
const ONSITE_VOTING_PORTAL_CLIENT_ID: &str = "onsite-voting-portal";
const RESULTS_PORTAL_CLIENT_ID: &str = "results-portal";
const ADMIN_PORTAL_CLIENT_ID: &str = "admin-portal";
const CLI_ACCOUNT_ADMIN_CLIENT_ID: &str = "cli-account-admin";
const API_KEY_CLIENT_ID: &str = "api-key-client";
/// Key of the browser flow in a client's authentication flow overrides.
const BROWSER_FLOW_BINDING: &str = "browser";
const ACCOUNT_CONSOLE_CLIENT_ID: &str = "account-console";
const CONDITIONAL_CLIENT_ID: &str = "conditional-client";
const ADMIN_PORTAL_URL_ENV_VAR: &str = "ADMIN_PORTAL_URL";
const PKCE_CODE_CHALLENGE_METHOD_ATTR: &str = "pkce.code.challenge.method";
const PKCE_S256_METHOD: &str = "S256";
const POST_LOGOUT_REDIRECT_URIS_ATTR: &str = "post.logout.redirect.uris";
const REQUEST_URIS_ATTR: &str = "request.uris";
const SAME_AS_REDIRECT_URIS: &str = "+";
const AUTH_BASE_URL: &str = "${authBaseUrl}";

fn kiosk_voting_portal_url(
    voting_portal_url: &str,
    configured_kiosk_url: Option<String>,
) -> String {
    configured_kiosk_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| voting_portal_url.to_string())
}

fn voting_portal_redirect_uris(ballot_verifier_url: &str) -> Vec<String> {
    vec![
        "/*".to_string(),
        format!("{}/*", ballot_verifier_url.trim_end_matches('/')),
    ]
}

fn results_portal_redirect_uris(results_portal_url: &str) -> Vec<String> {
    vec![format!("{}/*", results_portal_url.trim_end_matches('/'))]
}

fn admin_portal_redirect_uris(admin_portal_url: &str) -> Vec<String> {
    vec![format!("{}/*", admin_portal_url.trim_end_matches('/'))]
}

fn account_console_redirect_uris(realm_name: &str) -> Vec<String> {
    vec![format!("/realms/{realm_name}/account/*")]
}

/// Returns the configured admin portal URL for a tenant realm, where it is
/// required, and `None` for any other realm.
fn admin_portal_url_for_realm(
    realm_name: &str,
    configured_url: Option<String>,
) -> Result<Option<String>> {
    let Some((_, None)) = parse_realm(realm_name) else {
        return Ok(None);
    };
    configured_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map(|url| Some(url.to_string()))
        .ok_or_else(|| {
            anyhow!("Error fetching {ADMIN_PORTAL_URL_ENV_VAR} env var")
        })
}

fn set_client_attributes(
    client: &mut ClientRepresentation,
    attributes_to_set: &[(&str, &str)],
    attributes_to_remove: &[&str],
) {
    let attributes = client.attributes.get_or_insert_with(HashMap::new);
    for (name, value) in attributes_to_set {
        attributes.insert(name.to_string(), value.to_string());
    }
    for name in attributes_to_remove {
        attributes.remove(*name);
    }
}

/// Protocol mapper setting the Hasura role of requests that name none.
const HASURA_DEFAULT_ROLE_MAPPER: &str = "x-hasura-default-role";

/// Public clients that browsers log in to. A public client cannot keep a
/// secret, so it may only use the authorization code flow with PKCE: the
/// password (direct access) grant would skip the browser flow's OTP step, and
/// the implicit flow hands tokens out in the URL.
const PUBLIC_BROWSER_CLIENT_IDS: [&str; 5] = [
    VOTING_PORTAL_CLIENT_ID,
    ONSITE_VOTING_PORTAL_CLIENT_ID,
    KIOSK_VOTING_PORTAL_CLIENT_ID,
    RESULTS_PORTAL_CLIENT_ID,
    ADMIN_PORTAL_CLIENT_ID,
];

/// Voter clients whose Finish button logs out to the event's finish URL
/// (`redirect_finish_url`, `kiosk_redirect_finish_url`), which can be outside
/// their redirect URIs. Their post-logout redirect URIs are left as they are.
const FINISH_URL_CLIENT_IDS: [&str; 3] = [
    VOTING_PORTAL_CLIENT_ID,
    ONSITE_VOTING_PORTAL_CLIENT_ID,
    KIOSK_VOTING_PORTAL_CLIENT_ID,
];

/// Restricts a public browser client to the code flow with PKCE S256 and its
/// CORS origins to its own redirect URIs, and drops its request URIs. Its
/// post-logout redirects are limited to its redirect URIs too, unless it logs
/// out to a finish URL.
fn harden_public_browser_client(client: &mut ClientRepresentation) {
    client.direct_access_grants_enabled = Some(false);
    client.implicit_flow_enabled = Some(false);
    client.web_origins = Some(vec![SAME_AS_REDIRECT_URIS.into()]);
    set_client_attributes(
        client,
        &[(PKCE_CODE_CHALLENGE_METHOD_ATTR, PKCE_S256_METHOD)],
        &[REQUEST_URIS_ATTR],
    );
    let logs_out_to_finish_url = client
        .client_id
        .as_deref()
        .is_some_and(|id| FINISH_URL_CLIENT_IDS.contains(&id));
    if !logs_out_to_finish_url {
        set_client_attributes(
            client,
            &[(POST_LOGOUT_REDIRECT_URIS_ATTR, SAME_AS_REDIRECT_URIS)],
            &[],
        );
    }
}

/// `cli-account-admin` is for scripts and the CLI, which log in with a
/// password. It becomes a confidential client: the password grant then also
/// needs its secret, and it no longer takes browser logins.
fn make_cli_client_confidential(client: &mut ClientRepresentation) {
    client.public_client = Some(false);
    client.client_authenticator_type = Some("client-secret".to_string());
    if client.secret.as_deref().map_or(true, str::is_empty) {
        client.secret = Some(generate_client_secret());
    }
    client.direct_access_grants_enabled = Some(true);
    client.standard_flow_enabled = Some(false);
    client.implicit_flow_enabled = Some(false);
    client.redirect_uris = Some(vec![]);
    client.web_origins = Some(vec![]);
    set_client_attributes(client, &[], &[REQUEST_URIS_ATTR]);
}

/// Keep browser logins out of this confidential API client while preserving
/// direct access grants, service accounts, credentials and other flow bindings.
fn restrict_api_key_client(client: &mut ClientRepresentation) {
    client.standard_flow_enabled = Some(false);
    client.implicit_flow_enabled = Some(false);
    if let Some(overrides) =
        client.authentication_flow_binding_overrides.as_mut()
    {
        overrides.remove(BROWSER_FLOW_BINDING);
    }
}

fn has_browser_override(client: &ClientRepresentation) -> bool {
    client
        .authentication_flow_binding_overrides
        .as_ref()
        .is_some_and(|overrides| overrides.contains_key(BROWSER_FLOW_BINDING))
}

fn api_key_client_is_restricted(client: &ClientRepresentation) -> bool {
    client.standard_flow_enabled == Some(false)
        && client.implicit_flow_enabled == Some(false)
        && !has_browser_override(client)
}

/// Adds to `cli` the protocol mappers of `admin_portal` it lacks, so a CLI
/// token carries the same Hasura claims as an admin portal one. The default
/// role is overwritten too: requests that name no role run as it, and Hasura
/// grants nothing to the client's own `cli-account-admin`.
fn copy_admin_portal_mappers(
    cli: &mut ClientRepresentation,
    admin_portal: &ClientRepresentation,
) {
    let mappers = cli.protocol_mappers.get_or_insert_with(Vec::new);
    for mapper in admin_portal.protocol_mappers.iter().flatten() {
        match mappers
            .iter_mut()
            .find(|existing| existing.name == mapper.name)
        {
            Some(existing)
                if mapper.name.as_deref()
                    == Some(HASURA_DEFAULT_ROLE_MAPPER) =>
            {
                existing.config = mapper.config.clone();
            }
            Some(_) => {}
            None => {
                let mut mapper = mapper.clone();
                mapper.id = None;
                mappers.push(mapper);
            }
        }
    }
}

/// Hardens the public browser clients of any realm, limits the account
/// console to the realm's account pages, makes `cli-account-admin`
/// confidential and keeps browser logins out of `api-key-client`. The tenant
/// realm redirect URIs are set by
/// [`scope_tenant_realm_clients`].
fn harden_realm_clients(clients: &mut [ClientRepresentation], realm: &str) {
    let admin_portal = clients
        .iter()
        .find(|client| {
            client.client_id.as_deref() == Some(ADMIN_PORTAL_CLIENT_ID)
        })
        .cloned();
    for client in clients {
        let Some(client_id) = client.client_id.clone() else {
            continue;
        };
        match client_id.as_str() {
            ACCOUNT_CONSOLE_CLIENT_ID => {
                client.redirect_uris =
                    Some(account_console_redirect_uris(realm));
                harden_public_browser_client(client);
            }
            CLI_ACCOUNT_ADMIN_CLIENT_ID => {
                make_cli_client_confidential(client);
                if let Some(admin_portal) = admin_portal.as_ref() {
                    copy_admin_portal_mappers(client, admin_portal);
                }
            }
            API_KEY_CLIENT_ID => restrict_api_key_client(client),
            id if PUBLIC_BROWSER_CLIENT_IDS.contains(&id) => {
                harden_public_browser_client(client)
            }
            _ => {}
        }
    }
}

/// Limits the browser redirects of the tenant realm clients that issue tokens
/// for the user: `admin-portal` to the admin portal, `account-console` to the
/// realm's account console, and `cli-account-admin`, which is only used for
/// direct access grants, to none.
fn scope_tenant_realm_clients(
    clients: &mut [ClientRepresentation],
    realm_name: &str,
    admin_portal_url: &str,
) {
    for client in clients {
        match client.client_id.as_deref() {
            Some(ADMIN_PORTAL_CLIENT_ID) => {
                client.root_url = Some(admin_portal_url.to_string());
                client.base_url = Some(admin_portal_url.to_string());
                client.redirect_uris =
                    Some(admin_portal_redirect_uris(admin_portal_url));
                client.web_origins = Some(vec![SAME_AS_REDIRECT_URIS.into()]);
                set_client_attributes(
                    client,
                    &[
                        (PKCE_CODE_CHALLENGE_METHOD_ATTR, PKCE_S256_METHOD),
                        (POST_LOGOUT_REDIRECT_URIS_ATTR, SAME_AS_REDIRECT_URIS),
                    ],
                    &[REQUEST_URIS_ATTR],
                );
            }
            Some(ACCOUNT_CONSOLE_CLIENT_ID) => {
                client.root_url = Some(AUTH_BASE_URL.to_string());
                client.redirect_uris =
                    Some(account_console_redirect_uris(realm_name));
                client.web_origins = Some(vec![SAME_AS_REDIRECT_URIS.into()]);
                set_client_attributes(
                    client,
                    &[
                        (PKCE_CODE_CHALLENGE_METHOD_ATTR, PKCE_S256_METHOD),
                        (POST_LOGOUT_REDIRECT_URIS_ATTR, SAME_AS_REDIRECT_URIS),
                    ],
                    &[REQUEST_URIS_ATTR],
                );
            }
            Some(CLI_ACCOUNT_ADMIN_CLIENT_ID) => {
                client.redirect_uris = Some(vec![]);
                client.web_origins = Some(vec![]);
                set_client_attributes(
                    client,
                    &[(POST_LOGOUT_REDIRECT_URIS_ATTR, SAME_AS_REDIRECT_URIS)],
                    &[REQUEST_URIS_ATTR],
                );
            }
            _ => {}
        }
    }
}

fn include_results_portal_in_client_condition(value: &str) -> String {
    let mut client_ids = value
        .split(',')
        .map(str::trim)
        .filter(|client_id| !client_id.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
    if client_ids
        .iter()
        .any(|client_id| client_id == VOTING_PORTAL_CLIENT_ID)
        && !client_ids
            .iter()
            .any(|client_id| client_id == RESULTS_PORTAL_CLIENT_ID)
    {
        client_ids.push(RESULTS_PORTAL_CLIENT_ID.to_string());
    }
    client_ids.join(",")
}

#[derive(Debug, Clone, Copy)]
pub enum RoleAction {
    Add,
    Remove,
}

impl RoleAction {
    fn is_delete(&self) -> bool {
        matches!(self, RoleAction::Remove)
    }
}

pub fn get_event_realm(tenant_id: &str, election_event_id: &str) -> String {
    format!("tenant-{}-event-{}", tenant_id, election_event_id)
}
pub fn parse_realm(realm: &str) -> Option<(String, Option<String>)> {
    let parts: Vec<&str> = realm.split('-').collect();

    // Expected formats:
    // - Tenant realm: "tenant-{tenant_id}"
    // - Event realm: "tenant-{tenant_id}-event-{election_event_id}"

    if parts.len() >= 2 && parts[0] == "tenant" {
        // Check if this is an event realm
        if let Some(event_idx) = parts.iter().position(|&p| p == "event") {
            if event_idx > 1 && event_idx < parts.len() - 1 {
                let tenant_id = parts[1..event_idx].join("-");
                let election_event_id = parts[event_idx + 1..].join("-");
                return Some((tenant_id, Some(election_event_id)));
            }
        } else {
            // This is a tenant realm (no "event" found)
            let tenant_id = parts[1..].join("-");
            return Some((tenant_id, None));
        }
    }

    None
}

pub fn get_tenant_realm(tenant_id: &str) -> String {
    format!("tenant-{}", tenant_id)
}

/// Extracts tenant_id and election_event_id replacements from a realm config.
///
/// This function parses the realm name to extract the old tenant_id and
/// election_event_id, and compares them with the new values to determine if
/// replacements are needed.
///
/// # Arguments
/// * `realm_config` -  Realm config
/// * `new_tenant_id` - The new tenant_id to use
/// * `new_election_event_id` - Optional new election_event_id to use
///
/// # Returns
/// A tuple of:
/// * Optional (old_tenant_id, new_tenant_id) for replacement
/// * Optional (old_event_id, new_event_id) for replacement
pub fn extract_realm_replacements(
    realm_config: &RealmRepresentation,
    new_tenant_id: &str,
    new_election_event_id: &Option<String>,
) -> (Option<(String, String)>, Option<(String, String)>) {
    // Get the realm name
    let Some(realm_name) = realm_config.realm.as_ref() else {
        return (None, None);
    };

    // Parse the realm name to extract tenant_id and election_event_id
    let Some((old_tenant_id, old_election_event_id)) = parse_realm(realm_name)
    else {
        return (None, None);
    };

    // Determine tenant_id replacement if different
    let tenant_id_replacement =
        Some((old_tenant_id.clone(), new_tenant_id.to_string()));

    // Determine election_event_id replacement if applicable
    let election_event_id_replacement =
        match (old_election_event_id, new_election_event_id) {
            (Some(old_event_id), Some(new_event_id))
                if old_event_id != *new_event_id =>
            {
                Some((old_event_id, new_event_id.clone()))
            }
            _ => None,
        };

    (tenant_id_replacement, election_event_id_replacement)
}

/// Replaces UUIDs in a Keycloak realm JSON configuration while preserving
/// specific IDs.
///
/// This function processes the realm configuration and replaces most UUIDs with
/// new ones, while keeping certain IDs unchanged based on the provided `keep`
/// list. It also automatically preserves UUIDs referenced in Keycloak
/// authenticator configurations to maintain consistency of internal references.
///
/// # Arguments
/// * `json_realm_config` - The original JSON string representation of the realm
///   configuration
/// * `keep` - A list of UUID strings that should NOT be replaced with new ones
/// * `tenant_id_replacement` - Optional tuple of (old_tenant_id, new_tenant_id)
///   for explicit replacement
/// * `election_event_id_replacement` - Optional tuple of (old_event_id,
///   new_event_id) for explicit replacement
///
/// # Returns
/// A tuple containing:
/// * The modified JSON string with replaced UUIDs
/// * A HashMap mapping old UUIDs to their new replacements
#[instrument(err, skip(json_realm_config))]
pub fn replace_realm_ids(
    json_realm_config: &str,
    mut keep: Vec<String>,
    tenant_id_replacement: Option<(String, String)>,
    election_event_id_replacement: Option<(String, String)>,
) -> Result<(String, HashMap<String, String>)> {
    // Parse the realm to find UUIDs that should be preserved
    let realm: RealmRepresentation = deserialize_str(json_realm_config)?;

    // Add tenant_id to keep list if we're doing an explicit replacement
    if let Some((old_tenant_id, _)) = &tenant_id_replacement {
        keep.push(old_tenant_id.clone());
    }

    // Add election_event_id to keep list if we're doing an explicit replacement
    if let Some((old_event_id, _)) = &election_event_id_replacement {
        keep.push(old_event_id.clone());
    }

    // Find and preserve UUIDs referenced in Keycloak authenticator
    // configurations These UUIDs are references that must remain consistent
    if let Some(authenticator_configs) = realm.authenticator_config.clone() {
        for authenticator_config in authenticator_configs {
            let Some(config) = authenticator_config.config.clone() else {
                continue;
            };
            // Check each config value to see if it's a valid UUID
            for (_key, value) in config {
                if Uuid::parse_str(&value).is_ok() {
                    keep.push(value.clone());
                }
            }
        }
    }

    // Replace all UUIDs in the JSON string except those in the 'keep' list
    // Returns the modified JSON string and a map of old UUID -> new UUID
    let (mut new_data, replacement_map) =
        replace_uuids(json_realm_config, keep);

    // Apply explicit tenant_id replacement if provided
    if let Some((old_tenant_id, new_tenant_id)) = tenant_id_replacement {
        if old_tenant_id != new_tenant_id {
            new_data = new_data.replace(&old_tenant_id, &new_tenant_id);
        }
    }

    // Apply explicit election_event_id replacement if provided
    if let Some((old_event_id, new_event_id)) = election_event_id_replacement {
        new_data = new_data.replace(&old_event_id, &new_event_id);
    }

    Ok((new_data, replacement_map))
}

/// Generates a Keycloak-style client secret: a 32-character random alphanumeric
/// string matching the output of Keycloak's `SecretGenerator.randomSecret(32)`.
pub fn generate_client_secret() -> String {
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(32)
        .map(char::from)
        .collect()
}

async fn error_check(
    response: reqwest::Response,
) -> Result<reqwest::Response, KeycloakError> {
    if !response.status().is_success() {
        let status = response.status().into();
        let text = response.text().await?;
        return Err(KeycloakError::HttpFailure {
            status,
            body: serde_json::from_str(&text).ok(),
            text,
        });
    }

    Ok(response)
}

impl KeycloakAdminClient {
    pub async fn get_realm(
        self,
        client: &PubKeycloakAdmin,
        board_name: &str,
    ) -> Result<RealmRepresentation, KeycloakError> {
        validate_keycloak_path_segment(board_name)?;
        info!("get_realm: board_name={board_name:?}");
        // see https://docs.rs/keycloak/latest/src/keycloak/rest/generated_rest.rs.html#6315-6334
        let mut builder = client
            .client
            .post(&format!(
                "{}/admin/realms/{board_name}/partial-export",
                client.url
            ))
            .bearer_auth(
                client.token_supplier.get(&client.url).await.map_err(
                    |error| {
                        error!("error obtaining token: {error:?}");
                        return error;
                    },
                )?,
            );
        builder = builder.query(&[("exportClients", true)]);
        builder = builder.query(&[("exportGroupsAndRoles", true)]);
        let response = builder.send().await.map_err(|error| {
            error!("error sending built query: {error:?}");
            return error;
        })?;
        Ok(
            error_check(response)
            .await
            .map_err(|error| {
                error!("error checking response for realm name {board_name:?}: {error:?}");
                return error;
            })?
            .json()
            .await
            .map_err(|error| {
                error!("error mapping to json: {error:?}");
                return error;
            })?
        )
    }

    pub async fn get_flow_executions(
        &self,
        client: &PubKeycloakAdmin,
        board_name: &str,
        execution_name: &str,
    ) -> Result<Vec<AuthenticationExecutionInfoRepresentation>, KeycloakError>
    {
        validate_keycloak_path_segment(board_name)?;
        validate_keycloak_path_segment(execution_name)?;
        let req_url = format!(
            "{}/admin/realms/{}/authentication/flows/{}/executions",
            client.url, board_name, execution_name
        );

        // Send GET request to fetch flow executions
        let response = client
            .client
            .get(&req_url)
            .bearer_auth(client.token_supplier.get(&client.url).await?)
            .send()
            .await?;

        Ok(error_check(response).await?.json().await?)
    }

    pub async fn upsert_flow_execution(
        &self,
        client: &PubKeycloakAdmin,
        board_name: &str,
        execution_name: &str,
        json_execution_config: &str,
    ) -> Result<()> {
        validate_keycloak_path_segment(board_name)?;
        validate_keycloak_path_segment(execution_name)?;
        // Deserialize execution config
        let execution: AuthenticationExecutionInfoRepresentation =
            serde_json::from_str(json_execution_config).with_context(|| {
                "Failed to deserialize execution configuration"
            })?;

        let req_url = format!(
            "{}/admin/realms/{}/authentication/flows/{}/executions",
            client.url, board_name, execution_name
        );

        // Send PUT request to update flow execution
        let response = client
            .client
            .put(&req_url)
            .json(&execution) // Serialize execution to JSON
            .bearer_auth(client.token_supplier.get(&client.url).await?)
            .send()
            .await
            .with_context(|| {
                format!("Error sending update request to '{}'", req_url)
            })?;

        error_check(response).await?;

        Ok(())
    }

    pub async fn partial_import_realm_with_cleanup(
        &self,
        client: &PubKeycloakAdmin,
        tenant_id: &str,
        container_id: &str,
        realm_groups: Vec<GroupRepresentation>,
        realm_roles: Vec<RoleRepresentation>,
        if_resource_exists: &str,
    ) -> Result<()> {
        validate_keycloak_path_segment(tenant_id)?;
        let realm = format!("tenant-{}", tenant_id);

        // Proceed with partial import
        let req_url =
            format!("{}/admin/realms/{}/partialImport", client.url, realm);
        let payload = json!({
            "groups": realm_groups,
            "roles": {
                "realm": realm_roles,
            },
            "id": container_id,
            "ifResourceExists": if_resource_exists,
            "realm": realm,
        });

        let response = client
            .client
            .post(&req_url)
            .bearer_auth(client.token_supplier.get(&client.url).await?)
            .json(&payload)
            .send()
            .await?;

        error_check(response).await?;

        Ok(())
    }

    pub async fn realm_delete(
        &self,
        client: &PubKeycloakAdmin,
        tenant_id: &str,
        delete_by: &str,
        id: &str,
    ) -> Result<(), KeycloakError> {
        validate_keycloak_path_segment(tenant_id)?;
        validate_keycloak_path_segment(delete_by)?;
        validate_keycloak_path_segment(id)?;
        let realm = format!("tenant-{}", tenant_id);
        let req_url = format!(
            "{}/admin/realms/{}/{}/{}",
            client.url, realm, delete_by, id
        );

        let response = client
            .client
            .delete(&req_url)
            .bearer_auth(client.token_supplier.get(&client.url).await?)
            .send()
            .await?;

        error_check(response).await?;

        Ok(())
    }

    pub async fn create_new_group(
        &self,
        tenant_id: &str,
        group_name: &str,
        keycloak_client: &PubKeycloakAdmin,
    ) -> Result<Option<String>, KeycloakError> {
        validate_keycloak_path_segment(tenant_id)?;
        let realm = format!("tenant-{}", tenant_id);
        let url =
            format!("{}/admin/realms/{}/groups", keycloak_client.url, realm);

        let body = serde_json::json!({ "name": group_name });

        let response = keycloak_client
            .client
            .post(&url)
            .bearer_auth(
                keycloak_client
                    .token_supplier
                    .get(&keycloak_client.url)
                    .await?,
            )
            .json(&body)
            .send()
            .await?;

        if let Some(location_header) =
            response.headers().get(reqwest::header::LOCATION)
        {
            let location_str = location_header.to_str().map_err(|e| {
                KeycloakError::HttpFailure {
                    status: response.status().into(),
                    body: None,
                    text: e.to_string(),
                }
            })?;
            // The ID is the trailing part of the URL
            if let Some(id) = location_str.split('/').last() {
                return Ok(Some(id.to_string()));
            }
        }

        Ok(None)
    }

    pub async fn add_roles_to_group(
        &self,
        tenant_id: &str,
        keycloak_client: &PubKeycloakAdmin,
        group_id: &str,
        roles: &Vec<RoleRepresentation>,
        action: RoleAction,
    ) -> Result<(), KeycloakError> {
        validate_keycloak_path_segment(tenant_id)?;
        validate_keycloak_path_segment(group_id)?;
        let realm = format!("tenant-{}", tenant_id);
        let url = format!(
            "{}/admin/realms/{}/groups/{}/role-mappings/realm",
            keycloak_client.url, realm, group_id
        );

        // The body expects an array of role representations (id + name are
        // enough).
        let payload: Vec<_> = roles
            .iter()
            .map(|r| json!({ "id": r.id, "name": r.name }))
            .collect();
        let resp = if action.is_delete() {
            keycloak_client
                .client
                .delete(&url)
                .bearer_auth(
                    keycloak_client
                        .token_supplier
                        .get(&keycloak_client.url)
                        .await?,
                )
                .json(&payload)
                .send()
                .await?
        } else {
            keycloak_client
                .client
                .post(&url)
                .bearer_auth(
                    keycloak_client
                        .token_supplier
                        .get(&keycloak_client.url)
                        .await?,
                )
                .json(&payload)
                .send()
                .await?
        };

        error_check(resp).await?;

        Ok(())
    }

    pub async fn get_group_assigned_roles(
        &self,
        tenant_id: &str,
        group_id: &str,
        keycloak_client: &PubKeycloakAdmin,
    ) -> Result<Vec<RoleRepresentation>, Box<dyn std::error::Error>> {
        validate_keycloak_path_segment(tenant_id)?;
        validate_keycloak_path_segment(group_id)?;
        let realm = format!("tenant-{}", tenant_id);
        let url = format!(
            "{}/admin/realms/{}/groups/{}/role-mappings/realm",
            keycloak_client.url, realm, group_id
        );
        let resp = keycloak_client
            .client
            .get(&url)
            .bearer_auth(
                keycloak_client
                    .token_supplier
                    .get(&keycloak_client.url)
                    .await?,
            )
            .send()
            .await
            .context("Failed to get groups roles")?;

        let roles: Vec<RoleRepresentation> = resp.json().await?;
        Ok(roles)
    }

    pub async fn update_group(
        &self,
        tenant_id: &str,
        group: &GroupRepresentation,
    ) -> Result<()> {
        validate_keycloak_path_segment(tenant_id)?;
        let group_id =
            group.id.as_deref().context("Missing Keycloak group id")?;
        validate_keycloak_path_segment(group_id)?;
        let client = &KeycloakAdminClient::pub_new().await?;
        let realm = format!("tenant-{}", tenant_id);

        let req_url = format!(
            "{}/admin/realms/{}/groups/{}",
            client.url, realm, group_id
        );
        let response = client
            .client
            .put(&req_url)
            .bearer_auth(client.token_supplier.get(&client.url).await?)
            .json(group)
            .send()
            .await
            .context("Failed to update group")?;

        if response.status().is_success() {
            Ok(())
        } else {
            Err(anyhow!("Failed to update group"))
        }
    }

    pub async fn update_localization_texts_from_import(
        &self,
        imported_localization_texts: Option<
            HashMap<String, HashMap<String, String>>,
        >,
        keycloak_client: &PubKeycloakAdmin,
        tenant_id: &str,
    ) -> Result<()> {
        validate_keycloak_path_segment(tenant_id)?;
        let realm = format!("tenant-{}", tenant_id);

        if let Some(localization_texts) = imported_localization_texts {
            for locale in localization_texts.keys() {
                validate_keycloak_path_segment(locale)?;
            }
            for (locale, locale_texts) in localization_texts {
                println!("Processing locale: {}", locale);

                let url = format!(
                    "{}/admin/realms/{}/localization/{}",
                    keycloak_client.url, realm, locale
                );

                let response = keycloak_client
                .client
                .post(&url)
                .bearer_auth(keycloak_client.token_supplier.get(&keycloak_client.url).await?) // Use the access token for authorization
                .json(&locale_texts)
                .send()
                .await
                .context(format!("Failed to send request to update localization texts for locale '{}'", locale))?;
            }
        }

        Ok(())
    }

    /// Realm PUT ignores nested clients. Update only the live API client,
    /// even when the imported realm omits it or uses a different internal ID.
    async fn restrict_existing_api_key_client(
        &self,
        realm: &str,
    ) -> Result<()> {
        let clients = self
            .client
            .realm_clients_get(
                realm,
                Some(API_KEY_CLIENT_ID.into()),
                None,
                None,
                None,
                Some(false),
                None,
            )
            .await
            .context("Failed to look up api-key-client")?;
        let Some(client) = clients.into_iter().find(|client| {
            client.client_id.as_deref() == Some(API_KEY_CLIENT_ID)
        }) else {
            // Some realms have no API client. Never provision one on update.
            return Ok(());
        };
        let id = client.id.as_deref().context("Missing api-key-client ID")?;
        anyhow::ensure!(
            !id.trim().is_empty()
                && !matches!(id, "." | "..")
                && !id.chars().any(char::is_control),
            "Invalid api-key-client ID"
        );
        if api_key_client_is_restricted(&client) {
            return Ok(());
        }

        // Imported IDs need not be UUIDs. The SDK inserts this segment
        // verbatim, and URL parsers normalize standalone dot segments.
        let segment = urlencoding::encode(id);
        let current = self
            .client
            .realm_clients_with_client_uuid_get(realm, &segment)
            .await
            .context("Failed to read api-key-client")?;
        anyhow::ensure!(
            current.id.as_deref() == Some(id)
                && current.client_id.as_deref() == Some(API_KEY_CLIENT_ID),
            "Stored api-key-client identity changed"
        );
        if api_key_client_is_restricted(&current) {
            return Ok(());
        }

        // Never replay enabled, redirects, credentials or other unrelated
        // settings. Keycloak can remove service users or authorization on
        // omission, and 26 can derive empty origins from redirects. The
        // fresh GET limits races on these fields but PUT is unconditional.
        let update = ClientRepresentation {
            id: current.id.clone(),
            client_id: current.client_id.clone(),
            standard_flow_enabled: Some(false),
            implicit_flow_enabled: Some(false),
            service_accounts_enabled: current.service_accounts_enabled,
            authorization_services_enabled: current
                .authorization_services_enabled,
            // PUT merges bindings. Only an empty value removes the browser binding.
            authentication_flow_binding_overrides: has_browser_override(
                &current,
            )
            .then(|| {
                HashMap::from([(BROWSER_FLOW_BINDING.into(), String::new())])
            }),
            web_origins: current
                .web_origins
                .filter(|origins| origins.is_empty()),
            ..Default::default()
        };
        self.client
            .realm_clients_with_client_uuid_put(realm, &segment, update)
            .await
            .context("Failed to update api-key-client")
    }

    #[instrument(skip(self, json_realm_config), err)]
    pub async fn upsert_realm(
        self,
        board_name: &str,
        json_realm_config: &str,
        tenant_id: &str,
        replace_ids: bool,
        display_name: Option<String>,
        election_event_id: Option<String>,
    ) -> Result<()> {
        validate_keycloak_path_segment(board_name)?;
        let realm_get_result = self.client.realm_get(board_name).await;
        let replaced_ids_config = if replace_ids {
            let realm_config: RealmRepresentation =
                deserialize_str(&json_realm_config)?;
            let (tenant_id_replacement, election_event_id_replacement) =
                extract_realm_replacements(
                    &realm_config,
                    tenant_id,
                    &election_event_id,
                );

            let (result, _) = replace_realm_ids(
                json_realm_config,
                vec![],
                tenant_id_replacement,
                election_event_id_replacement,
            )?;
            result
        } else {
            json_realm_config.to_string()
        };
        let mut realm: RealmRepresentation =
            deserialize_str(&replaced_ids_config)?;

        // set realm name
        realm.realm = Some(board_name.into());

        if let Some(name) = display_name {
            realm.display_name = Some(name);
        }

        let voting_portal_url_env = env::var("VOTING_PORTAL_URL")
            .with_context(|| "Error fetching VOTING_PORTAL_URL env var")?;
        let kiosk_voting_portal_url_env = kiosk_voting_portal_url(
            &voting_portal_url_env,
            env::var("KIOSK_VOTING_PORTAL_URL").ok(),
        );
        let login_url = if let Some(election_event_id) =
            election_event_id.as_ref()
        {
            Some(format!("{voting_portal_url_env}/tenant/{tenant_id}/event/{election_event_id}/login"))
        } else {
            None
        };
        let kiosk_login_url = election_event_id.as_ref().map(|event_id| {
            format!(
                "{kiosk_voting_portal_url_env}/tenant/{tenant_id}/event/{event_id}/login?kiosk"
            )
        });
        let ballot_verifier_url = env::var("BALLOT_VERIFIER_URL")
            .with_context(|| "Error fetching BALLOT_VERIFIER_URL env var")?;
        let results_portal_url = env::var("RESULTS_PORTAL_URL").ok();
        let admin_portal_url = admin_portal_url_for_realm(
            board_name,
            env::var(ADMIN_PORTAL_URL_ENV_VAR).ok(),
        )?;

        let mut clients = realm.clients.take().unwrap_or_default();
        let voting_portal_template = clients
            .iter()
            .find(|client| {
                client.client_id.as_deref() == Some(VOTING_PORTAL_CLIENT_ID)
            })
            .cloned();
        for client in &mut clients {
            match client.client_id.as_deref() {
                Some(VOTING_PORTAL_CLIENT_ID)
                | Some(ONSITE_VOTING_PORTAL_CLIENT_ID) => {
                    client.root_url = Some(voting_portal_url_env.clone());
                    client.base_url = login_url.clone();
                    client.redirect_uris =
                        Some(voting_portal_redirect_uris(&ballot_verifier_url));
                }
                Some(KIOSK_VOTING_PORTAL_CLIENT_ID) => {
                    client.root_url = Some(kiosk_voting_portal_url_env.clone());
                    client.base_url = kiosk_login_url.clone();
                    client.redirect_uris =
                        Some(voting_portal_redirect_uris(&ballot_verifier_url));
                }
                Some(RESULTS_PORTAL_CLIENT_ID) => {
                    if let Some(results_portal_url) =
                        results_portal_url.as_ref()
                    {
                        client.root_url = Some(results_portal_url.clone());
                        client.base_url = Some(results_portal_url.clone());
                        client.redirect_uris = Some(
                            results_portal_redirect_uris(results_portal_url),
                        );
                    }
                }
                // When an Action Token expires, for example a Manual
                // Verification QR Code, the `Back to Application` link in
                // the resulting error page will redirect to the `base_url`.
                // Related: https://github.com/sequentech/meta/issues/5063
                Some("account") if login_url.is_some() => {
                    client.base_url = login_url.clone();
                }
                _ => {}
            }
        }
        if let Some(admin_portal_url) = admin_portal_url.as_deref() {
            scope_tenant_realm_clients(
                &mut clients,
                board_name,
                admin_portal_url,
            );
        }

        if let Some(results_portal_url) = results_portal_url {
            if !clients.iter().any(|client| {
                client.client_id.as_deref() == Some(RESULTS_PORTAL_CLIENT_ID)
            }) {
                let mut results_client = voting_portal_template.ok_or_else(|| {
                    anyhow!(
                        "Event realm does not contain a voting portal client template"
                    )
                })?;
                results_client.id = None;
                if let Some(protocol_mappers) =
                    results_client.protocol_mappers.as_mut()
                {
                    for protocol_mapper in protocol_mappers {
                        protocol_mapper.id = None;
                    }
                }
                results_client.client_id =
                    Some(RESULTS_PORTAL_CLIENT_ID.to_string());
                results_client.name = Some("Results Portal".to_string());
                results_client.root_url = Some(results_portal_url.clone());
                results_client.base_url = Some(results_portal_url.clone());
                results_client.redirect_uris =
                    Some(results_portal_redirect_uris(&results_portal_url));
                clients.push(results_client);
            }

            if let Some(authenticator_configs) =
                realm.authenticator_config.as_mut()
            {
                for authenticator_config in authenticator_configs {
                    if let Some(config) = authenticator_config.config.as_mut() {
                        if let Some(value) =
                            config.get_mut(CONDITIONAL_CLIENT_ID)
                        {
                            *value = include_results_portal_in_client_condition(
                                value,
                            );
                        }
                    }
                }
            }
        }
        harden_realm_clients(&mut clients, board_name);
        realm.clients = Some(clients);

        // set tenant id attribute on all users
        realm.users = Some(
            realm
                .users
                .unwrap_or_default()
                .into_iter()
                .map(|user| {
                    let mut mod_user = user.clone();
                    let mut attributes =
                        mod_user.attributes.clone().unwrap_or(HashMap::new());
                    let tenant_attribute_js: Vec<String> =
                        vec![tenant_id.to_string()];
                    attributes.insert(
                        TENANT_ID_ATTR_NAME.into(),
                        tenant_attribute_js,
                    );
                    mod_user.attributes = Some(attributes);
                    mod_user
                })
                .collect(),
        );

        match realm_get_result {
            Ok(_) => {
                self.restrict_existing_api_key_client(board_name).await?;
                realm.clients = None;
                self.client
                    .realm_put(board_name, realm)
                    .await
                    .map_err(|err| anyhow!("Keycloak error: {:?}", err))
            }
            Err(KeycloakError::HttpFailure { status: 404, .. }) => self
                .client
                .post(realm)
                .await
                .map_err(|err| anyhow!("Keycloak error: {:?}", err)),
            Err(error) => Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        admin_portal_redirect_uris, admin_portal_url_for_realm,
        harden_realm_clients, include_results_portal_in_client_condition,
        kiosk_voting_portal_url, results_portal_redirect_uris,
        scope_tenant_realm_clients, voting_portal_redirect_uris,
        ACCOUNT_CONSOLE_CLIENT_ID, ADMIN_PORTAL_CLIENT_ID, AUTH_BASE_URL,
        CLI_ACCOUNT_ADMIN_CLIENT_ID, HASURA_DEFAULT_ROLE_MAPPER,
        PKCE_CODE_CHALLENGE_METHOD_ATTR, PKCE_S256_METHOD,
        POST_LOGOUT_REDIRECT_URIS_ATTR, PUBLIC_BROWSER_CLIENT_IDS,
        REQUEST_URIS_ATTR, SAME_AS_REDIRECT_URIS,
    };
    use crate::serialization::deserialize_with_path::deserialize_str;
    use keycloak::types::{ClientRepresentation, RealmRepresentation};
    use std::collections::HashMap;

    const TENANT_REALM_TEMPLATE: &str = include_str!(
        "../../../../../.devcontainer/keycloak/import/tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5.json"
    );
    const EVENT_REALM_TEMPLATE: &str = include_str!(
        "../../../../../.devcontainer/keycloak/import/tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5-event-33f18502-a67c-4853-8333-a58630663559.json"
    );
    const TENANT_REALM: &str = "tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
    const EVENT_REALM: &str = "tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5-event-33f18502-a67c-4853-8333-a58630663559";
    const ADMIN_PORTAL_URL: &str = "https://admin.example.test";
    const ANY_URI: &str = "*";

    fn find_client<'a>(
        clients: &'a [ClientRepresentation],
        client_id: &str,
    ) -> &'a ClientRepresentation {
        clients
            .iter()
            .find(|client| client.client_id.as_deref() == Some(client_id))
            .unwrap_or_else(|| panic!("missing client {client_id}"))
    }

    fn client_accepting_any_uri(client_id: &str) -> ClientRepresentation {
        ClientRepresentation {
            client_id: Some(client_id.to_string()),
            root_url: Some("http://127.0.0.1:3002/".to_string()),
            base_url: Some("http://127.0.0.1:3002/".to_string()),
            redirect_uris: Some(vec![ANY_URI.to_string()]),
            web_origins: Some(vec![ANY_URI.to_string()]),
            attributes: Some(HashMap::from([
                (
                    POST_LOGOUT_REDIRECT_URIS_ATTR.to_string(),
                    ANY_URI.to_string(),
                ),
                (REQUEST_URIS_ATTR.to_string(), ANY_URI.to_string()),
            ])),
            ..Default::default()
        }
    }

    fn attribute<'a>(
        client: &'a ClientRepresentation,
        name: &str,
    ) -> Option<&'a str> {
        client
            .attributes
            .as_ref()
            .and_then(|attributes| attributes.get(name))
            .map(String::as_str)
    }

    #[test]
    fn admin_portal_redirect_uris_are_scoped_to_admin_portal() {
        assert_eq!(
            admin_portal_redirect_uris("https://admin.example.test/"),
            vec!["https://admin.example.test/*"]
        );
    }

    #[test]
    fn admin_portal_url_is_required_for_tenant_realms() {
        assert!(admin_portal_url_for_realm(TENANT_REALM, None).is_err());
        assert!(admin_portal_url_for_realm(
            TENANT_REALM,
            Some("  ".to_string())
        )
        .is_err());
        assert_eq!(
            admin_portal_url_for_realm(
                TENANT_REALM,
                Some(format!(" {ADMIN_PORTAL_URL} "))
            )
            .ok(),
            Some(Some(ADMIN_PORTAL_URL.to_string()))
        );
    }

    #[test]
    fn admin_portal_url_is_not_used_for_event_realms() {
        assert_eq!(
            admin_portal_url_for_realm(EVENT_REALM, None).ok(),
            Some(None)
        );
    }

    #[test]
    fn tenant_realm_admin_portal_client_is_scoped_to_admin_portal_url() {
        let mut clients =
            vec![client_accepting_any_uri(ADMIN_PORTAL_CLIENT_ID)];
        scope_tenant_realm_clients(
            &mut clients,
            TENANT_REALM,
            ADMIN_PORTAL_URL,
        );
        let admin_portal = find_client(&clients, ADMIN_PORTAL_CLIENT_ID);

        assert_eq!(admin_portal.root_url.as_deref(), Some(ADMIN_PORTAL_URL));
        assert_eq!(admin_portal.base_url.as_deref(), Some(ADMIN_PORTAL_URL));
        assert_eq!(
            admin_portal.redirect_uris,
            Some(vec![format!("{ADMIN_PORTAL_URL}/*")])
        );
        assert_eq!(
            admin_portal.web_origins,
            Some(vec![SAME_AS_REDIRECT_URIS.to_string()])
        );
        assert_eq!(
            attribute(admin_portal, PKCE_CODE_CHALLENGE_METHOD_ATTR),
            Some(PKCE_S256_METHOD)
        );
        assert_eq!(
            attribute(admin_portal, POST_LOGOUT_REDIRECT_URIS_ATTR),
            Some(SAME_AS_REDIRECT_URIS)
        );
        assert_eq!(attribute(admin_portal, REQUEST_URIS_ATTR), None);
    }

    #[test]
    fn tenant_realm_cli_client_accepts_no_browser_redirects() {
        let mut clients =
            vec![client_accepting_any_uri(CLI_ACCOUNT_ADMIN_CLIENT_ID)];
        scope_tenant_realm_clients(
            &mut clients,
            TENANT_REALM,
            ADMIN_PORTAL_URL,
        );
        let cli_client = find_client(&clients, CLI_ACCOUNT_ADMIN_CLIENT_ID);

        assert_eq!(cli_client.redirect_uris, Some(vec![]));
        assert_eq!(cli_client.web_origins, Some(vec![]));
        assert_eq!(
            attribute(cli_client, POST_LOGOUT_REDIRECT_URIS_ATTR),
            Some(SAME_AS_REDIRECT_URIS)
        );
        assert_eq!(attribute(cli_client, REQUEST_URIS_ATTR), None);
    }

    #[test]
    fn tenant_realm_account_console_is_scoped_to_the_realm_account_console() {
        let mut clients =
            vec![client_accepting_any_uri(ACCOUNT_CONSOLE_CLIENT_ID)];
        scope_tenant_realm_clients(
            &mut clients,
            TENANT_REALM,
            ADMIN_PORTAL_URL,
        );
        let account_console = find_client(&clients, ACCOUNT_CONSOLE_CLIENT_ID);

        assert_eq!(account_console.root_url.as_deref(), Some(AUTH_BASE_URL));
        assert_eq!(
            account_console.redirect_uris,
            Some(vec![format!("/realms/{TENANT_REALM}/account/*")])
        );
        assert_eq!(
            account_console.web_origins,
            Some(vec![SAME_AS_REDIRECT_URIS.to_string()])
        );
        assert_eq!(
            attribute(account_console, PKCE_CODE_CHALLENGE_METHOD_ATTR),
            Some(PKCE_S256_METHOD)
        );
        assert_eq!(
            attribute(account_console, POST_LOGOUT_REDIRECT_URIS_ATTR),
            Some(SAME_AS_REDIRECT_URIS)
        );
        assert_eq!(attribute(account_console, REQUEST_URIS_ATTR), None);
    }

    #[test]
    fn tenant_realm_scoping_leaves_other_clients_unchanged() {
        let other_client = client_accepting_any_uri("api-key-client");
        let mut clients = vec![other_client.clone()];
        scope_tenant_realm_clients(
            &mut clients,
            TENANT_REALM,
            ADMIN_PORTAL_URL,
        );

        assert_eq!(clients, vec![other_client]);
    }

    #[test]
    fn tenant_realm_template_clients_list_explicit_redirect_uris() {
        let realm: RealmRepresentation =
            deserialize_str(TENANT_REALM_TEMPLATE).expect("tenant template");
        let clients = realm.clients.unwrap_or_default();

        for client in &clients {
            let client_id = client.client_id.as_deref().unwrap_or_default();
            for uris in [&client.redirect_uris, &client.web_origins] {
                assert!(
                    !uris.iter().flatten().any(|uri| uri == ANY_URI),
                    "{client_id} lists {uris:?}"
                );
            }
            assert_ne!(
                attribute(client, POST_LOGOUT_REDIRECT_URIS_ATTR),
                Some(ANY_URI),
                "{client_id} post logout redirect URIs"
            );
            assert_eq!(
                attribute(client, REQUEST_URIS_ATTR),
                None,
                "{client_id} request URIs"
            );
        }
        for client_id in [ADMIN_PORTAL_CLIENT_ID, ACCOUNT_CONSOLE_CLIENT_ID] {
            assert_eq!(
                attribute(
                    find_client(&clients, client_id),
                    PKCE_CODE_CHALLENGE_METHOD_ATTR
                ),
                Some(PKCE_S256_METHOD),
                "{client_id} PKCE method"
            );
        }
    }

    /// The development templates must already be what `upsert_realm` makes
    /// of them: a template change that undoes the hardening fails here.
    #[test]
    fn development_realm_templates_are_already_hardened() {
        for (template, realm_name) in [
            (TENANT_REALM_TEMPLATE, TENANT_REALM),
            (EVENT_REALM_TEMPLATE, EVENT_REALM),
        ] {
            let realm: RealmRepresentation =
                deserialize_str(template).expect("realm template");
            let clients = realm.clients.unwrap_or_default();
            for client in &clients {
                let client_id = client.client_id.as_deref().unwrap_or_default();
                if PUBLIC_BROWSER_CLIENT_IDS.contains(&client_id) {
                    assert_eq!(
                        client.public_client,
                        Some(true),
                        "{realm_name}: {client_id} public"
                    );
                    assert_eq!(
                        client.standard_flow_enabled,
                        Some(true),
                        "{realm_name}: {client_id} code flow"
                    );
                }
            }
            let mut hardened = clients.clone();
            harden_realm_clients(&mut hardened, realm_name);
            assert!(
                hardened == clients,
                "{realm_name}: upsert_realm would change the template's clients"
            );
        }
    }

    #[test]
    fn voting_portal_redirect_uris_exclude_the_results_portal() {
        assert_eq!(
            voting_portal_redirect_uris("https://verifier.example.test/"),
            vec!["/*", "https://verifier.example.test/*"]
        );
    }

    #[test]
    fn results_portal_redirect_uris_are_scoped_to_results() {
        assert_eq!(
            results_portal_redirect_uris("https://results.example.test/"),
            vec!["https://results.example.test/*"]
        );
    }

    #[test]
    fn kiosk_voting_portal_url_uses_configured_url() {
        assert_eq!(
            kiosk_voting_portal_url(
                "https://voting.example.test",
                Some("https://voting-kiosk.example.test".to_string()),
            ),
            "https://voting-kiosk.example.test"
        );
    }

    #[test]
    fn kiosk_voting_portal_url_falls_back_to_voting_portal_url() {
        assert_eq!(
            kiosk_voting_portal_url(
                "https://voting.example.test",
                Some("  ".to_string()),
            ),
            "https://voting.example.test"
        );
    }

    #[test]
    fn results_portal_is_added_once_to_client_condition() {
        assert_eq!(
            include_results_portal_in_client_condition("voting-portal"),
            "voting-portal,results-portal"
        );
        assert_eq!(
            include_results_portal_in_client_condition(
                "voting-portal,results-portal"
            ),
            "voting-portal,results-portal"
        );
    }

    fn client(client_id: &str) -> ClientRepresentation {
        ClientRepresentation {
            client_id: Some(client_id.to_string()),
            public_client: Some(true),
            direct_access_grants_enabled: Some(true),
            implicit_flow_enabled: Some(true),
            standard_flow_enabled: Some(true),
            web_origins: Some(vec!["*".to_string()]),
            redirect_uris: Some(vec!["*".to_string()]),
            attributes: Some(
                [
                    ("post.logout.redirect.uris".to_string(), "*".to_string()),
                    ("request.uris".to_string(), "*".to_string()),
                ]
                .into(),
            ),
            ..Default::default()
        }
    }

    fn hardened(client_ids: &[&str]) -> Vec<ClientRepresentation> {
        let mut clients: Vec<_> =
            client_ids.iter().map(|id| client(id)).collect();
        harden_realm_clients(&mut clients, "tenant-t");
        clients
    }

    #[test]
    fn public_browser_clients_only_use_the_code_flow_with_pkce() {
        for client in hardened(&[
            "voting-portal",
            "onsite-voting-portal",
            "voting-portal-kiosk",
            "results-portal",
            "admin-portal",
        ]) {
            let id = client.client_id.clone().unwrap();
            assert_eq!(
                client.direct_access_grants_enabled,
                Some(false),
                "{id}"
            );
            assert_eq!(client.implicit_flow_enabled, Some(false), "{id}");
            assert_eq!(client.standard_flow_enabled, Some(true), "{id}");
            assert_eq!(client.web_origins, Some(vec!["+".to_string()]), "{id}");
            assert_eq!(
                attribute(&client, "pkce.code.challenge.method"),
                Some("S256")
            );
            let post_logout = match id.as_str() {
                "voting-portal"
                | "onsite-voting-portal"
                | "voting-portal-kiosk" => "*",
                _ => "+",
            };
            assert_eq!(
                attribute(&client, "post.logout.redirect.uris"),
                Some(post_logout),
                "{id}"
            );
            assert_eq!(attribute(&client, "request.uris"), None, "{id}");
        }
    }

    #[test]
    fn account_console_only_redirects_to_its_realm_account_pages() {
        let console = &hardened(&["account-console"])[0];
        assert_eq!(
            console.redirect_uris,
            Some(vec!["/realms/tenant-t/account/*".to_string()])
        );
        assert_eq!(console.web_origins, Some(vec!["+".to_string()]));
        assert_eq!(attribute(console, "post.logout.redirect.uris"), Some("+"));
        assert_eq!(attribute(console, "request.uris"), None);
    }

    #[test]
    fn cli_account_admin_becomes_a_confidential_password_grant_client() {
        let cli = &hardened(&["cli-account-admin"])[0];
        assert_eq!(cli.public_client, Some(false));
        assert_eq!(cli.direct_access_grants_enabled, Some(true));
        assert_eq!(cli.standard_flow_enabled, Some(false));
        assert_eq!(cli.redirect_uris, Some(vec![]));
        assert_eq!(attribute(cli, "request.uris"), None);
        assert!(cli
            .secret
            .as_deref()
            .is_some_and(|secret| !secret.is_empty()));
    }

    #[test]
    fn cli_account_admin_gets_the_admin_portal_claims_it_lacks() {
        let mapper =
            |name: &str| keycloak::types::ProtocolMapperRepresentation {
                id: Some(format!("{name}-id")),
                name: Some(name.to_string()),
                ..Default::default()
            };
        let mut clients = vec![
            ClientRepresentation {
                protocol_mappers: Some(vec![
                    mapper("x-hasura-user-id"),
                    mapper("x-hasura-permission-labels"),
                ]),
                ..client("admin-portal")
            },
            ClientRepresentation {
                protocol_mappers: Some(vec![mapper("x-hasura-user-id")]),
                ..client("cli-account-admin")
            },
        ];
        harden_realm_clients(&mut clients, "tenant-t");
        let mappers = clients[1].protocol_mappers.clone().unwrap();
        let names: Vec<_> =
            mappers.iter().filter_map(|m| m.name.clone()).collect();
        assert_eq!(names, ["x-hasura-user-id", "x-hasura-permission-labels"]);
        assert_eq!(mappers[0].id.as_deref(), Some("x-hasura-user-id-id"));
        assert_eq!(mappers[1].id, None);
    }

    #[test]
    fn cli_account_admin_gets_the_admin_portal_default_role() {
        let default_role =
            |role: &str| keycloak::types::ProtocolMapperRepresentation {
                id: Some(format!("{role}-id")),
                name: Some(HASURA_DEFAULT_ROLE_MAPPER.to_string()),
                config: Some(HashMap::from([(
                    "claim.value".to_string(),
                    role.to_string(),
                )])),
                ..Default::default()
            };
        let mut clients = vec![
            ClientRepresentation {
                protocol_mappers: Some(vec![default_role("admin-user")]),
                ..client("admin-portal")
            },
            ClientRepresentation {
                protocol_mappers: Some(vec![default_role("cli-account-admin")]),
                ..client("cli-account-admin")
            },
        ];
        harden_realm_clients(&mut clients, "tenant-t");
        let mappers = clients[1].protocol_mappers.clone().unwrap();
        assert_eq!(mappers.len(), 1);
        assert_eq!(mappers[0].id.as_deref(), Some("cli-account-admin-id"));
        assert_eq!(mappers[0].config, default_role("admin-user").config);
    }

    #[test]
    fn cli_account_admin_keeps_an_existing_secret() {
        let mut clients = vec![ClientRepresentation {
            secret: Some("kept".to_string()),
            ..client("cli-account-admin")
        }];
        harden_realm_clients(&mut clients, "tenant-t");
        assert_eq!(clients[0].secret.as_deref(), Some("kept"));
    }

    /// Realm templates stored before the client was restricted still turn the
    /// code flow on and replace the browser flow.
    #[test]
    fn api_key_client_restricts_browser_grants_and_preserves_api_access() {
        let overrides = |bindings: &[(&str, &str)]| {
            Some(
                bindings
                    .iter()
                    .map(|(name, flow)| (name.to_string(), flow.to_string()))
                    .collect(),
            )
        };
        let stored = ClientRepresentation {
            client_id: Some("api-key-client".to_string()),
            enabled: Some(true),
            public_client: Some(false),
            secret: Some("kept".to_string()),
            standard_flow_enabled: Some(true),
            implicit_flow_enabled: Some(true),
            service_accounts_enabled: Some(true),
            direct_access_grants_enabled: Some(true),
            authentication_flow_binding_overrides: overrides(&[
                ("browser", "flow-id"),
                ("direct_grant", "flow-id"),
            ]),
            ..Default::default()
        };
        let mut clients = vec![stored.clone()];
        harden_realm_clients(&mut clients, "tenant-t");
        assert_eq!(
            clients,
            vec![ClientRepresentation {
                standard_flow_enabled: Some(false),
                implicit_flow_enabled: Some(false),
                authentication_flow_binding_overrides: overrides(&[(
                    "direct_grant",
                    "flow-id"
                )]),
                ..stored
            }]
        );
    }

    #[test]
    fn development_tenant_template_restricts_the_api_key_client() {
        let realm: RealmRepresentation =
            deserialize_str(TENANT_REALM_TEMPLATE).expect("tenant template");
        let clients = realm.clients.unwrap_or_default();
        let client = clients
            .iter()
            .find(|client| {
                client.client_id.as_deref() == Some("api-key-client")
            })
            .expect("api-key-client");
        let overrides = client
            .authentication_flow_binding_overrides
            .clone()
            .unwrap_or_default();

        assert_eq!(client.standard_flow_enabled, Some(false));
        assert_eq!(client.direct_access_grants_enabled, Some(true));
        assert!(!overrides.contains_key("browser"));
        assert!(overrides.contains_key("direct_grant"));
    }

    #[test]
    fn other_confidential_clients_are_left_alone() {
        let mut service = ClientRepresentation {
            public_client: Some(false),
            ..client("ivr-voting")
        };
        let before = serde_json::to_value(&service).unwrap();
        harden_realm_clients(std::slice::from_mut(&mut service), "tenant-t");
        assert_eq!(serde_json::to_value(&service).unwrap(), before);
    }
}
