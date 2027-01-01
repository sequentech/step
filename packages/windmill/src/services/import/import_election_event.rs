// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::application::insert_applications;
use crate::postgres::election_event::{
    election_event_id_exists, get_election_event_by_id_if_exist, lock_election_event_id,
    update_bulletin_board,
};
use crate::postgres::reports::insert_reports;
use crate::postgres::reports::Report;
use crate::postgres::trusted_write;
use crate::postgres::trustee::get_all_trustees;
use crate::services::approval_matrix::store::import_approval_matrix;
use crate::services::ceremonies::keys_ceremony::{
    ceremony_public_key_state, verify_keys_ceremony_public_key, CeremonyPublicKeyState,
};
use crate::services::electoral_log::ElectoralLogAdminContext;
use crate::services::electoral_log_board::get_event_board;
use crate::services::import::import_publications::{
    import_ballot_publications, import_election_event_config_file,
};
use crate::services::import::import_scheduled_events::import_scheduled_events;
use crate::services::import::import_tally::process_tally_file;
use crate::services::keycloak::{read_realm_config_from_s3, require_enrollment_window_checks};
use crate::services::reports::template_renderer::EReportEncryption;
use crate::services::reports_vault::get_report_key_pair;
use crate::services::tasks_execution::update_fail;
use crate::tasks::insert_election_event::{normalized_external_id, CreateElectionEventInput};
use crate::types::documents::ETallyDocuments;
use ::keycloak::types::{
    ComponentExportRepresentation, Composites, GroupRepresentation,
    IdentityProviderMapperRepresentation, ProtocolMapperRepresentation, RealmRepresentation,
    RoleRepresentation,
};
use anyhow::{anyhow, bail, ensure, Context, Result};
use chrono::format;
use chrono::{DateTime, Utc};
use deadpool_postgres::{Client as DbClient, Transaction};
use futures::future::try_join_all;
use keycloak::types::RealmEventsConfigRepresentation;
use once_cell::sync::Lazy;
use sequent_core::ballot::ElectionEventStatistics;
use sequent_core::ballot::ElectionEventStatus;
use sequent_core::ballot::ElectionStatistics;
use sequent_core::ballot::ElectionStatus;
use sequent_core::ballot::PeriodDates;
use sequent_core::ballot::VotingPeriodDates;
use sequent_core::ballot::VotingStatus;
use sequent_core::ballot::{AllowTallyStatus, LanguageDetectionPolicy};
use sequent_core::election_config::design::DesignDigestAlgorithm;
use sequent_core::serialization::deserialize_with_path::deserialize_str;
use sequent_core::serialization::deserialize_with_path::deserialize_value;
use sequent_core::services::connection;
use sequent_core::services::keycloak::{
    generate_client_secret, get_client_credentials, get_event_realm, replace_realm_ids,
    KeycloakAdminClient,
};
use sequent_core::services::replace_uuids::replace_uuids;
use sequent_core::types::hasura::core::Application;
use sequent_core::types::hasura::core::AreaContest;
use sequent_core::types::hasura::core::Document;
use sequent_core::types::hasura::core::KeysCeremony;
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::util::locale::iso_639_2t_to_bcp47;
use sequent_core::util::mime::{get_mime_types, matches_mime};
use sequent_core::util::version::{
    check_version_compatibility, major_mismatch, DEV_APP_VERSION, ENV_VAR_APP_VERSION,
    HISTORICAL_DEFAULT_VERSION, VERSION_KEY,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::fs;
use std::fs::File;
use std::fs::OpenOptions;
use std::io::Cursor;
use std::io::Seek;
use std::io::{self, BufReader, Read, Write};
use std::path::Path;
use std::str::FromStr;
use tempfile::NamedTempFile;
use tracing::{event, info, instrument, warn, Level};
use uuid::Uuid;
use zip::read::ZipArchive;

const KEYCLOAK_ELECTION_EVENT_REALM_CONFIG_S3_KEY: &str =
    "KEYCLOAK_ELECTION_EVENT_REALM_CONFIG_S3_KEY";

use super::import_users::{import_users_file, ImportUsersPrivileges};
use crate::postgres;
use crate::postgres::area::insert_areas;
use crate::postgres::area_contest::insert_area_contests;
use crate::postgres::candidate::insert_candidates;
use crate::postgres::certificate_authority::{
    insert_certificate_authority, CertificateAuthorityRecord,
};
use crate::postgres::contest::insert_contest;
use crate::postgres::election::{clear_election_keys_ceremony, insert_elections};
use crate::postgres::election_event::insert_election_event;
use crate::postgres::keys_ceremony;
use crate::postgres::scheduled_event::insert_scheduled_event;
use crate::postgres::tally_session::get_tally_sessions_by_election_event_id;
use crate::services::certificate_authority::{parse_certificate_pem, split_pem_bundle};
use crate::services::consolidation::aes_256_cbc_encrypt::decrypt_file_aes_256_cbc;
use crate::services::documents;
use crate::services::documents::upload_and_return_document;
use crate::services::election_event_board::get_election_event_board;
use crate::services::election_event_board::BoardSerializable;
use crate::services::electoral_log::ElectoralLog;
use crate::services::electoral_log_board::{
    create_protocol_manager_keys, get_election_board, get_event_databases,
    get_protocol_manager_secret_path,
};
use crate::services::electoral_log_transfer::import_electoral_log;
use crate::services::import::import_bulletin_boards::*;
use crate::services::jwks::upsert_realm_jwks;
use crate::services::signing::certificates::parse_chain;
use crate::services::signing::configuration::{import_bundle_signing, import_bundle_staff_issuers};
use crate::tasks::import_election_event::ImportElectionEventBody;
use crate::types::documents::EDocuments;
use electoral_log::ports::ElectoralLogStore;
use regex::Regex;
use sequent_core::types::hasura::core::{Area, Candidate, Contest, Election, ElectionEvent};
use sequent_core::types::keycloak::{
    CERTIFICATES_IDP_ALIAS, DEFAULT_IVR_SERVICE_CLIENT_ID, IVR_VOTING_CLIENT_ID,
};
use sequent_core::types::scheduled_event::*;
use sequent_core::util::temp_path::get_file_size;
// The bundle schema now lives in sequent_core::election_config, so that the tools
// which write an import describe it the same way this importer reads it.
// Re-exported because windmill refers to it by this path throughout.
//
// Two field types differ from the struct that used to be here, both so the module
// can compile to WASM for the browser-side tools:
//
//   tenant_id            String, not Uuid. Import replaces it with the importing
//                        request's tenant regardless, and every use here
//                        stringifies it. Its format is checked by validation.
//   keycloak_event_realm serde_json::Value, not RealmRepresentation. That type
//                        comes from the keycloak crate, which pulls reqwest.
//                        Deserialized into the typed form where it is used.
use super::configuration_package;
use super::rejection::reject;
use sequent_core::election_config;
use sequent_core::election_config::package_verify::VerifiedPackage;
use sequent_core::election_config::report::{parse_copies, parse_output_formats};
pub use sequent_core::election_config::ImportElectionEventSchema;
use sequent_core::election_config::{import_problems, Problem, Rejected};

#[instrument(err)]
pub async fn ensure_election_audit_boards(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_ids: &Vec<String>,
    dont_auto_generate_keys: bool, // avoid creating protocol manager keys
) -> Result<Value> {
    let slug = std::env::var("ENV_SLUG").with_context(|| "missing env var ENV_SLUG")?;
    let board_name = get_event_board(tenant_id, election_event_id, &slug);
    let client = get_event_databases()
        .await?
        .create_event(tenant_id, election_event_id)
        .await?;
    client.create_ballot_box(election_event_id).await?;
    let mut identities = vec![board_name.clone()];
    identities.extend(
        election_ids
            .iter()
            .map(|id| get_election_board(tenant_id, id, &slug)),
    );
    for identity in identities {
        client.create_board(&identity).await?;
        // Keys are made for any board that has none, also an existing board
        // whose earlier creation failed: a keyless board is repaired, never
        // left to be skipped.
        if !dont_auto_generate_keys
            && !crate::services::electoral_log_board::board_has_key(
                hasura_transaction,
                tenant_id,
                election_event_id,
                &identity,
            )
            .await?
        {
            create_protocol_manager_keys(
                hasura_transaction,
                tenant_id,
                election_event_id,
                &identity,
            )
            .await?;
        }
    }
    Ok(serde_json::to_value(BoardSerializable {
        id: 0,
        database_name: board_name,
        is_archived: false,
    })?)
}

#[instrument(err)]
pub async fn read_default_election_event_realm() -> Result<RealmRepresentation> {
    let mut realm = read_realm_config_from_s3(KEYCLOAK_ELECTION_EVENT_REALM_CONFIG_S3_KEY).await?;
    crate::tasks::migrate_vote_privacy_realms::prepare_event_realm(&mut realm);
    Ok(realm)
}

/// Claim namespace that Keycloak protocol mappers use to emit Hasura session
/// variables (roles and tenant). A mapper writing under this namespace decides
/// which roles and tenant a token is accepted with, so only the platform
/// template may define these on an imported event realm.
const HASURA_CLAIM_NAMESPACE: &str = "https://hasura.io/jwt/claims";
/// Protocol-mapper config key holding the claim a mapper writes.
const PROTOCOL_MAPPER_CLAIM_NAME_KEY: &str = "claim.name";
/// Protocol mappers that add or rename a token's roles without naming a claim.
const ROLE_CHANGING_MAPPERS: [&str; 2] = ["oidc-hardcoded-role-mapper", "oidc-role-name-mapper"];
/// Prefix of the per-realm composite role Keycloak generates for every realm.
const DEFAULT_REALM_ROLE_PREFIX: &str = "default-roles-";
/// How an uploaded election-event realm's token-claim authority (realm roles,
/// Hasura claim mappers and identity-provider mappers) is reconciled against
/// the platform template before the realm is applied to Keycloak. Modeled as
/// an enum so further reconciliation modes can be added without touching call
/// sites.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImportedRealmReconciliation {
    /// Keep only the token-claim authority the platform template defines and
    /// log every element removed from the uploaded realm. Platform exports
    /// contain only template elements, so they are applied unchanged.
    #[default]
    AlignWithTemplate,
    /// Reject the import when the uploaded realm carries token-claim authority
    /// the platform template does not define, instead of removing it.
    RejectForeignClaims,
}

/// True when a protocol mapper writes a Hasura session variable, runs a script
/// or changes the token's roles, i.e. it can set the roles or tenant a token
/// carries.
fn is_claim_authority_mapper(mapper: &ProtocolMapperRepresentation) -> bool {
    if mapper
        .protocol_mapper
        .as_deref()
        .is_some_and(|kind| kind.contains("script") || ROLE_CHANGING_MAPPERS.contains(&kind))
    {
        return true;
    }
    mapper
        .config
        .as_ref()
        .and_then(|config| config.get(PROTOCOL_MAPPER_CLAIM_NAME_KEY))
        // Keycloak stores the namespace with the dot escaped
        // (`https://hasura\.io/jwt/claims`); compare without backslashes.
        .is_some_and(|claim_name| {
            claim_name
                .replace('\\', "")
                .starts_with(HASURA_CLAIM_NAMESPACE)
        })
}

/// A protocol mapper compared by its effect rather than its per-realm id.
fn claim_mapper_key(
    mapper: &ProtocolMapperRepresentation,
) -> (String, String, BTreeMap<String, String>) {
    (
        mapper.name.clone().unwrap_or_default(),
        mapper.protocol_mapper.clone().unwrap_or_default(),
        mapper
            .config
            .clone()
            .map(|config| config.into_iter().collect())
            .unwrap_or_default(),
    )
}

/// A realm role is allowed on an imported realm when the platform template
/// defines it, or it is the realm's own default composite.
fn realm_role_allowed(name: &str, allowed: &HashSet<String>) -> bool {
    allowed.contains(name)
}

/// Records the members of `composites` that `allowed` doesn't have.
fn record_foreign_composites(
    composites: Option<&Composites>,
    allowed: Option<&Composites>,
    role: &str,
    discarded: &mut Vec<String>,
) {
    let Some(composites) = composites else {
        return;
    };
    let allowed_realm_roles = allowed.and_then(|allowed| allowed.realm.as_ref());
    for name in composites.realm.iter().flatten() {
        if !allowed_realm_roles.is_some_and(|roles| roles.contains(name)) {
            discarded.push(format!("realm role '{name}' composed into role '{role}'"));
        }
    }
    let allowed_client_roles = allowed.and_then(|allowed| allowed.client.as_ref());
    for (client_id, names) in composites.client.iter().flatten() {
        let allowed_names = allowed_client_roles.and_then(|clients| clients.get(client_id));
        for name in names {
            if !allowed_names.is_some_and(|roles| roles.contains(name)) {
                discarded.push(format!(
                    "client role '{name}' of client '{client_id}' composed into role '{role}'"
                ));
            }
        }
    }
}

/// The realm and client role names a realm defines.
struct DefinedRoles {
    realm: HashSet<String>,
    client: HashMap<String, HashSet<String>>,
}

impl DefinedRoles {
    fn of(realm: &RealmRepresentation) -> Self {
        let names = |roles: &Vec<RoleRepresentation>| -> HashSet<String> {
            roles.iter().filter_map(|role| role.name.clone()).collect()
        };
        let roles = realm.roles.as_ref();
        DefinedRoles {
            realm: roles
                .and_then(|roles| roles.realm.as_ref())
                .map(names)
                .unwrap_or_default(),
            client: roles
                .and_then(|roles| roles.client.as_ref())
                .map(|clients| {
                    clients
                        .iter()
                        .map(|(client_id, roles)| (client_id.clone(), names(roles)))
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    /// Keeps the members of `composites` that the realm defines. Keycloak
    /// refuses a realm whose role composes a role it doesn't define, which a
    /// template from a newer Keycloak would otherwise cause: an export from
    /// before Keycloak 26.7 has no organization roles for `realm-admin`.
    fn retain_defined(&self, composites: Option<Composites>) -> Option<Composites> {
        composites.map(|mut composites| {
            if let Some(names) = composites.realm.as_mut() {
                names.retain(|name| self.realm.contains(name));
            }
            if let Some(clients) = composites.client.as_mut() {
                clients.retain(|client_id, names| {
                    let defined = self.client.get(client_id);
                    names.retain(|name| defined.is_some_and(|defined| defined.contains(name)));
                    !names.is_empty()
                });
            }
            composites
        })
    }
}

/// Client-role assignments of a user or group, keyed by client id.
type ClientRoleAssignments = HashMap<String, Vec<String>>;

/// Keep only the client-role assignments the template gives the same subject.
fn retain_template_client_roles(
    assigned: &mut Option<ClientRoleAssignments>,
    allowed: Option<&ClientRoleAssignments>,
    subject: &str,
    discarded: &mut Vec<String>,
) {
    let Some(assigned_roles) = assigned.as_mut() else {
        return;
    };
    for (client_id, roles) in assigned_roles.iter_mut() {
        let allowed_roles = allowed.and_then(|allowed| allowed.get(client_id));
        roles.retain(|role| {
            let keep = allowed_roles.is_some_and(|allowed| allowed.contains(role));
            if !keep {
                discarded.push(format!(
                    "client role '{role}' of client '{client_id}' assigned to {subject}"
                ));
            }
            keep
        });
    }
    assigned_roles.retain(|_, roles| !roles.is_empty());
}

/// Client-role assignments of the template's groups, keyed by group name.
fn collect_group_client_roles(
    groups: &[GroupRepresentation],
    collected: &mut HashMap<String, ClientRoleAssignments>,
) {
    for group in groups {
        if let (Some(name), Some(client_roles)) = (group.name.clone(), group.client_roles.clone()) {
            collected.insert(name, client_roles);
        }
        if let Some(sub_groups) = group.sub_groups.as_ref() {
            collect_group_client_roles(sub_groups, collected);
        }
    }
}

/// Drop every realm-role and client-role reference a group (and its
/// subgroups) makes that the template does not define.
fn strip_group_roles(
    group: &mut GroupRepresentation,
    allowed: &HashSet<String>,
    template_client_roles: &HashMap<String, ClientRoleAssignments>,
    discarded: &mut Vec<String>,
) {
    let group_name = group
        .name
        .clone()
        .unwrap_or_else(|| "<unknown>".to_string());
    if let Some(roles) = group.realm_roles.as_mut() {
        roles.retain(|name| {
            let keep = realm_role_allowed(name, allowed);
            if !keep {
                discarded.push(format!(
                    "realm role '{name}' assigned to group '{group_name}'"
                ));
            }
            keep
        });
    }
    retain_template_client_roles(
        &mut group.client_roles,
        template_client_roles.get(&group_name),
        &format!("group '{group_name}'"),
        discarded,
    );
    if let Some(sub_groups) = group.sub_groups.as_mut() {
        for sub_group in sub_groups.iter_mut() {
            strip_group_roles(sub_group, allowed, template_client_roles, discarded);
        }
    }
}

/// Reconcile the claim-authority protocol mappers of one client or client
/// scope: keep those the template defines for it, restore the ones missing and
/// drop every other.
fn reconcile_claim_mappers(
    existing: Vec<ProtocolMapperRepresentation>,
    template_mappers: Option<&Vec<ProtocolMapperRepresentation>>,
    owner: &str,
    discarded: &mut Vec<String>,
) -> Vec<ProtocolMapperRepresentation> {
    let (claim_mappers, mut kept): (Vec<_>, Vec<_>) = existing
        .into_iter()
        .partition(|mapper| is_claim_authority_mapper(mapper));
    let template_mappers: Vec<&ProtocolMapperRepresentation> = template_mappers
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|mapper| is_claim_authority_mapper(mapper))
        .collect();
    let template_keys: HashSet<_> = template_mappers
        .iter()
        .map(|mapper| claim_mapper_key(mapper))
        .collect();
    let mut present_keys: HashSet<_> = HashSet::new();
    for mapper in claim_mappers {
        let key = claim_mapper_key(&mapper);
        if template_keys.contains(&key) {
            present_keys.insert(key);
            kept.push(mapper);
        } else {
            discarded.push(format!(
                "claim mapper '{}' on {owner}",
                mapper.name.as_deref().unwrap_or("<unnamed>")
            ));
        }
    }
    for template_mapper in template_mappers {
        if !present_keys.contains(&claim_mapper_key(template_mapper)) {
            let mut restored = (*template_mapper).clone();
            restored.id = None;
            kept.push(restored);
        }
    }
    kept
}

/// Key of an identity-provider mapper compared by its effect, not its id.
fn idp_mapper_key(
    mapper: &IdentityProviderMapperRepresentation,
) -> (String, String, String, BTreeMap<String, String>) {
    (
        mapper.identity_provider_alias.clone().unwrap_or_default(),
        mapper.identity_provider_mapper.clone().unwrap_or_default(),
        mapper.name.clone().unwrap_or_default(),
        mapper
            .config
            .clone()
            .map(|config| config.into_iter().collect())
            .unwrap_or_default(),
    )
}

/// Keycloak component holding a realm's declarative user profile.
const USER_PROFILE_PROVIDER_COMPONENT: &str = "org.keycloak.userprofile.UserProfileProvider";
/// Config key under which that component stores the profile as one JSON document.
const USER_PROFILE_CONFIG_KEY: &str = "kc.user.profile.config";
/// User-profile setting that lets users edit attributes the profile doesn't declare.
const UNMANAGED_ATTRIBUTE_POLICY_KEY: &str = "unmanagedAttributePolicy";

/// A realm's user-profile component, if it has one.
fn user_profile_component(realm: &RealmRepresentation) -> Option<&ComponentExportRepresentation> {
    realm
        .components
        .as_ref()?
        .get(USER_PROFILE_PROVIDER_COMPONENT)?
        .first()
}

/// The user profile a component stores, parsed. `None` when it is missing or
/// isn't a profile (no `attributes` list). Keycloak keeps it as a single value.
fn user_profile_config(component: &ComponentExportRepresentation) -> Option<serde_json::Value> {
    let raw = component
        .config
        .as_ref()?
        .get(USER_PROFILE_CONFIG_KEY)?
        .first()?;
    let profile: serde_json::Value = serde_json::from_str(raw).ok()?;
    profile.get("attributes")?.as_array()?;
    Some(profile)
}

/// Reconcile the uploaded realm's declarative user profile with the template's.
/// Token claims come from user attributes (`tenant-id`, `area-id`,
/// `authorized-election-ids`), so a profile that lets users edit them lets a
/// voter choose the tenant or elections of their own tokens. Every attribute
/// the template declares therefore gets the template's permissions, a template
/// attribute missing from the upload is restored, and the template's
/// unmanaged-attribute policy applies, since enabling it would make an
/// undeclared attribute editable. Attributes only the upload declares stay:
/// the claim mappers are already reduced to the template's, which read
/// template attributes only. A missing or unreadable profile is replaced with
/// the template's. A template without a readable profile fails the import,
/// since it is the baseline the uploaded permissions are checked against.
fn reconcile_user_profile(
    realm: &mut RealmRepresentation,
    template: &RealmRepresentation,
    discarded: &mut Vec<String>,
) -> Result<()> {
    let Some((template_component, template_profile)) = user_profile_component(template)
        .and_then(|component| Some((component, user_profile_config(component)?)))
    else {
        return Err(anyhow!(
            "The realm template has no readable user profile, so the imported realm's \
             user-profile permissions can't be checked"
        ));
    };

    let Some(mut profile) = user_profile_component(realm).and_then(user_profile_config) else {
        let mut component = template_component.clone();
        component.id = None;
        realm
            .components
            .get_or_insert_with(HashMap::new)
            .insert(USER_PROFILE_PROVIDER_COMPONENT.to_string(), vec![component]);
        discarded
            .push("user profile (missing or unreadable, replaced with the template's)".to_string());
        return Ok(());
    };

    let template_attributes: Vec<serde_json::Value> = template_profile["attributes"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut changed = false;
    if let Some(attributes) = profile
        .get_mut("attributes")
        .and_then(serde_json::Value::as_array_mut)
    {
        for template_attribute in &template_attributes {
            let Some(name) = template_attribute
                .get("name")
                .and_then(serde_json::Value::as_str)
            else {
                continue;
            };
            let template_permissions = template_attribute
                .get("permissions")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            match attributes.iter_mut().find(|attribute| {
                attribute.get("name").and_then(serde_json::Value::as_str) == Some(name)
            }) {
                Some(attribute) => {
                    if attribute
                        .get("permissions")
                        .cloned()
                        .unwrap_or(serde_json::Value::Null)
                        != template_permissions
                    {
                        attribute["permissions"] = template_permissions;
                        discarded.push(format!("user-profile permissions of attribute '{name}'"));
                        changed = true;
                    }
                }
                None => {
                    attributes.push(template_attribute.clone());
                    discarded.push(format!(
                        "user-profile attribute '{name}' missing (restored)"
                    ));
                    changed = true;
                }
            }
        }
    }

    let template_policy = template_profile
        .get(UNMANAGED_ATTRIBUTE_POLICY_KEY)
        .cloned();
    if profile.get(UNMANAGED_ATTRIBUTE_POLICY_KEY).cloned() != template_policy {
        if let Some(object) = profile.as_object_mut() {
            match template_policy {
                Some(policy) => object.insert(UNMANAGED_ATTRIBUTE_POLICY_KEY.to_string(), policy),
                None => object.remove(UNMANAGED_ATTRIBUTE_POLICY_KEY),
            };
        }
        discarded.push("user-profile unmanaged-attribute policy".to_string());
        changed = true;
    }

    if changed {
        if let Some(component) = realm
            .components
            .as_mut()
            .and_then(|components| components.get_mut(USER_PROFILE_PROVIDER_COMPONENT))
            .and_then(|components| components.first_mut())
        {
            component.config.get_or_insert_with(HashMap::new).insert(
                USER_PROFILE_CONFIG_KEY.to_string(),
                vec![profile.to_string()],
            );
        }
    }
    Ok(())
}

/// Reconcile an uploaded election-event realm against the platform template so
/// that only the template's realm roles, Hasura claim mappers and
/// identity-provider mappers survive, and its user profile doesn't let users
/// edit the attributes token claims come from. This prevents an imported realm
/// from granting roles (such as `service-account` or `admin-user`) or minting
/// Hasura claims that the platform never intended an event realm to carry.
#[instrument(skip(imported, template))]
fn sanitize_imported_event_realm(
    imported: &RealmRepresentation,
    template: &RealmRepresentation,
    reconciliation: ImportedRealmReconciliation,
) -> Result<RealmRepresentation> {
    let mut realm = imported.clone();
    let mut discarded: Vec<String> = Vec::new();

    let default_role_name = |realm: &RealmRepresentation| -> Option<String> {
        realm
            .default_role
            .as_ref()
            .and_then(|role| role.name.clone())
            .filter(|name| name.starts_with(DEFAULT_REALM_ROLE_PREFIX))
    };
    let template_default_role = template.default_role.clone();
    let imported_default_role_name = default_role_name(imported);

    let mut allowed_realm_roles: HashSet<String> = template
        .roles
        .as_ref()
        .and_then(|roles| roles.realm.as_ref())
        .map(|realm_roles| {
            realm_roles
                .iter()
                .filter_map(|role| role.name.clone())
                .collect()
        })
        .unwrap_or_default();
    allowed_realm_roles.extend(imported_default_role_name.clone());
    allowed_realm_roles.extend(default_role_name(template));

    // Role definitions come from the template, so an allowed role cannot carry
    // composites the template does not give it.
    let mut template_composites: HashMap<String, Option<_>> = template
        .roles
        .as_ref()
        .and_then(|roles| roles.realm.as_ref())
        .map(|realm_roles| {
            realm_roles
                .iter()
                .filter_map(|role| Some((role.name.clone()?, role.composites.clone())))
                .collect()
        })
        .unwrap_or_default();
    // The template's top-level default role only names it: its composites are
    // on the full definition among the realm roles.
    if let Some(name) = imported_default_role_name {
        let composites = default_role_name(template)
            .and_then(|template_name| template_composites.get(&template_name).cloned())
            .flatten()
            .or_else(|| template_default_role.and_then(|role| role.composites));
        template_composites.insert(name, composites);
    }

    let defined_roles = DefinedRoles::of(&realm);

    // 1. Realm roles: keep only the template's roles and the default composite.
    if let Some(roles) = realm.roles.as_mut() {
        if let Some(realm_roles) = roles.realm.as_mut() {
            realm_roles.retain(|role| {
                let name = role.name.as_deref().unwrap_or_default();
                let keep = realm_role_allowed(name, &allowed_realm_roles);
                if !keep {
                    discarded.push(format!("realm role '{name}'"));
                }
                keep
            });
            for role in realm_roles.iter_mut() {
                let name = role.name.clone().unwrap_or_default();
                let composites = template_composites.get(&name).cloned().flatten();
                record_foreign_composites(
                    role.composites.as_ref(),
                    composites.as_ref(),
                    &name,
                    &mut discarded,
                );
                role.composites = defined_roles.retain_defined(composites);
            }
        }
    }

    // 2. Default role composites.
    if let Some(default_role) = realm.default_role.as_mut() {
        let name = default_role.name.clone().unwrap_or_default();
        let composites = template_composites.get(&name).cloned().flatten();
        record_foreign_composites(
            default_role.composites.as_ref(),
            composites.as_ref(),
            &name,
            &mut discarded,
        );
        default_role.composites = defined_roles.retain_defined(composites);
    }

    // 3. Client role composites: an allowed role could otherwise inherit
    //    what the assignment checks below refuse to grant directly.
    let template_client_composites: HashMap<(&str, &str), &Option<Composites>> = template
        .roles
        .iter()
        .flat_map(|roles| roles.client.iter().flatten())
        .flat_map(|(client_id, roles)| {
            roles.iter().filter_map(move |role| {
                Some((
                    (client_id.as_str(), role.name.as_deref()?),
                    &role.composites,
                ))
            })
        })
        .collect();
    if let Some(client_roles) = realm.roles.as_mut().and_then(|roles| roles.client.as_mut()) {
        for (client_id, roles) in client_roles.iter_mut() {
            for role in roles.iter_mut() {
                let name = role.name.clone().unwrap_or_default();
                let composites = template_client_composites
                    .get(&(client_id.as_str(), name.as_str()))
                    .and_then(|composites| (*composites).clone());
                record_foreign_composites(
                    role.composites.as_ref(),
                    composites.as_ref(),
                    &format!("{client_id}/{name}"),
                    &mut discarded,
                );
                role.composites = defined_roles.retain_defined(composites);
            }
        }
    }

    let template_user_client_roles: HashMap<String, ClientRoleAssignments> = template
        .users
        .iter()
        .flatten()
        .filter_map(|user| Some((user.username.clone()?, user.client_roles.clone()?)))
        .collect();
    let mut template_group_client_roles = HashMap::new();
    collect_group_client_roles(
        template.groups.as_deref().unwrap_or_default(),
        &mut template_group_client_roles,
    );

    // 4. Role assignments on users.
    if let Some(users) = realm.users.as_mut() {
        for user in users.iter_mut() {
            let username = user
                .username
                .clone()
                .unwrap_or_else(|| "<unknown>".to_string());
            retain_template_client_roles(
                &mut user.client_roles,
                template_user_client_roles.get(&username),
                &format!("user '{username}'"),
                &mut discarded,
            );
            if let Some(user_roles) = user.realm_roles.as_mut() {
                user_roles.retain(|name| {
                    let keep = realm_role_allowed(name, &allowed_realm_roles);
                    if !keep {
                        discarded
                            .push(format!("realm role '{name}' assigned to user '{username}'"));
                    }
                    keep
                });
            }
        }
    }

    // 5. Role assignments on groups.
    if let Some(groups) = realm.groups.as_mut() {
        for group in groups.iter_mut() {
            strip_group_roles(
                group,
                &allowed_realm_roles,
                &template_group_client_roles,
                &mut discarded,
            );
        }
    }

    // 6. Scope mappings that reference dropped roles.
    if let Some(scope_mappings) = realm.scope_mappings.as_mut() {
        for mapping in scope_mappings.iter_mut() {
            if let Some(roles) = mapping.roles.as_mut() {
                roles.retain(|name| realm_role_allowed(name, &allowed_realm_roles));
            }
        }
    }

    // 7. Claim mappers on clients and client scopes: each keeps only the
    //    template's Hasura mappers for the client or scope of that name.
    let template_client_claim_mappers: HashMap<String, Vec<ProtocolMapperRepresentation>> =
        template
            .clients
            .iter()
            .flatten()
            .filter_map(|client| {
                Some((client.client_id.clone()?, client.protocol_mappers.clone()?))
            })
            .collect();
    let template_scope_claim_mappers: HashMap<String, Vec<ProtocolMapperRepresentation>> = template
        .client_scopes
        .iter()
        .flatten()
        .filter_map(|scope| Some((scope.name.clone()?, scope.protocol_mappers.clone()?)))
        .collect();

    if let Some(clients) = realm.clients.as_mut() {
        for client in clients.iter_mut() {
            let client_id = client.client_id.clone().unwrap_or_default();
            let existing = client.protocol_mappers.take().unwrap_or_default();
            client.protocol_mappers = Some(reconcile_claim_mappers(
                existing,
                template_client_claim_mappers.get(&client_id),
                &format!("client '{client_id}'"),
                &mut discarded,
            ));
        }
    }
    if let Some(client_scopes) = realm.client_scopes.as_mut() {
        for scope in client_scopes.iter_mut() {
            let scope_name = scope.name.clone().unwrap_or_default();
            let existing = scope.protocol_mappers.take().unwrap_or_default();
            scope.protocol_mappers = Some(reconcile_claim_mappers(
                existing,
                template_scope_claim_mappers.get(&scope_name),
                &format!("client scope '{scope_name}'"),
                &mut discarded,
            ));
        }
    }

    // 8. Identity-provider mappers: only the ones the template defines survive,
    //    as any of them can grant roles or set attributes the claims carry.
    let template_idp_mapper_keys: HashSet<_> = template
        .identity_provider_mappers
        .iter()
        .flatten()
        .map(idp_mapper_key)
        .collect();
    if let Some(idp_mappers) = realm.identity_provider_mappers.as_mut() {
        idp_mappers.retain(|mapper| {
            let keep = template_idp_mapper_keys.contains(&idp_mapper_key(mapper));
            if !keep {
                discarded.push(format!(
                    "identity-provider mapper '{}'",
                    mapper.name.as_deref().unwrap_or("<unnamed>")
                ));
            }
            keep
        });
    }

    // 9. User profile: users must not be able to edit the attributes the
    //    claims come from.
    reconcile_user_profile(&mut realm, template, &mut discarded)?;

    if !discarded.is_empty() {
        match reconciliation {
            ImportedRealmReconciliation::RejectForeignClaims => {
                return Err(anyhow!(
                    "Imported election-event realm carries token-claim \
                     elements not defined by the platform template: {}",
                    discarded.join(", ")
                ));
            }
            ImportedRealmReconciliation::AlignWithTemplate => {
                tracing::warn!(
                    "Removed {} token-claim element(s) from the imported \
                     election-event realm not defined by the platform \
                     template: {}",
                    discarded.len(),
                    discarded.join(", ")
                );
            }
        }
    }

    crate::tasks::migrate_vote_privacy_realms::prepare_event_realm(&mut realm);
    Ok(realm)
}

#[instrument(skip(realm))]
pub fn remove_keycloak_realm_secrets(realm: &RealmRepresentation) -> Result<RealmRepresentation> {
    let mut realm_copy = realm.clone();
    super::realm_user_credentials::remove_user_credentials(&mut realm_copy);
    super::realm_identity_providers::remove_demo_identity_providers(&mut realm_copy);

    // Collect well-known clients and their secrets to set.
    let keycloak_client_id = env::var("KEYCLOAK_CLIENT_ID")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .with_context(|| "KEYCLOAK_CLIENT_ID can't be empty")?;
    let keycloak_client_secret = env::var("KEYCLOAK_CLIENT_SECRET")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .with_context(|| "KEYCLOAK_CLIENT_SECRET can't be empty")?;
    let mut known_clients = vec![
        // Keycloak client is always known and required, as checked (and failed if required) above.
        (keycloak_client_id, Some(keycloak_client_secret)),
        // IVR specific clients are optional, their secrets may or may not be configured during deployment.
        // This is not considered a failure, it will be ignored, and a new secret will be generated.
        (
            env::var("KEYCLOAK_IVR_SERVICE_CLIENT_ID")
                .unwrap_or(DEFAULT_IVR_SERVICE_CLIENT_ID.to_string()),
            env::var("KEYCLOAK_IVR_SERVICE_CLIENT_SECRET").ok(),
        ),
        (
            IVR_VOTING_CLIENT_ID.to_string(),
            env::var("KEYCLOAK_IVR_VOTING_CLIENT_SECRET").ok(),
        ),
    ];

    // For each IDP that has both clientId and clientSecret configured,
    // look if it is the special CERTIFICATES_IDP_ALIAS, then generate a
    // new secret, update the IDP config, and record (clientId -> newSecret) in the known_clients so the
    // matching Keycloak client can be given the same credential in the client's loop below.
    if let Some(identity_providers) = realm_copy.identity_providers.clone() {
        let new_identity_providers = identity_providers
            .iter()
            .map(|idp| {
                let mut idp_copy = idp.clone();
                match idp_copy.config.clone() {
                    Some(config) if idp.alias.as_deref() == Some(CERTIFICATES_IDP_ALIAS) => {
                        let mut new_config = config.clone();
                        if let Some(idp_client_id) = new_config.get("clientId").cloned() {
                            if new_config.contains_key("clientSecret") {
                                let new_secret = generate_client_secret();
                                new_config.insert("clientSecret".to_string(), new_secret.clone());
                                known_clients.push((idp_client_id, Some(new_secret)));
                            }
                        }
                        idp_copy.config = Some(new_config);
                    }
                    _ => {
                        // no config, nothing to do
                    }
                }
                idp_copy
            })
            .collect();
        realm_copy.identity_providers = Some(new_identity_providers);
    }

    // For each client, assign its secret:
    // 1. The known Keycloak clients (such as service-account, or ivr clients) get the configured env var secret.
    // 2. The client that was configured in IDP CERTIFICATES_IDP_ALIAS gets the generated client secret (becomes a "known client").
    // 3. All others have their secret cleared so Keycloak regenerates it.
    realm_copy.clients = realm_copy.clients.map(|clients| {
        clients
            .iter()
            .map(|client| {
                let mut client_copy = client.clone();
                // Check if the client matches with any known client.
                // If not, we'll leave None, and Keycloak will regenerate it.
                client_copy.secret = client.client_id.as_deref().and_then(|client_id| {
                    known_clients
                        .iter()
                        .find(|(known_id, _)| client_id == known_id)
                        .and_then(|(known_id, known_secret)| {
                            // Don't accept empty values
                            let secret = known_secret.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
                            if secret.is_none() {
                                tracing::warn!("Known client '{known_id}' had no secret configured, regenerating");
                            }
                            secret
                        })
                });
                client_copy
            })
            .collect()
    });
    // remove certificates, only leaving their algorithm/priority
    let valid_keys: Vec<String> = vec!["priority".to_string(), "algorithm".to_string()];
    if let Some(components) = realm_copy.components.clone() {
        let mut newcomponents = components.clone();
        let key: &'static str = "org.keycloak.keys.KeyProvider";
        if let Some(val) = components.get(key) {
            let newval: Vec<ComponentExportRepresentation> = val
                .iter()
                .map(|el| {
                    let mut elnew = el.clone();
                    if let Some(config) = elnew.config.clone() {
                        let mut newconfig = config.clone();
                        for k in config.keys() {
                            if !valid_keys.contains(&k) {
                                info!("Removing key {} from {}", k, key);
                                newconfig.remove(k);
                            }
                        }
                        elnew.config = Some(newconfig);
                    }
                    elnew
                })
                .collect();
            newcomponents.insert(key.to_string(), newval.clone());
        }
        realm_copy.components = Some(newcomponents);
    }
    Ok(realm_copy)
}

#[instrument(err, skip(keycloak_event_realm))]
pub async fn upsert_keycloak_realm(
    tenant_id: &str,
    election_event_id: &str,
    keycloak_event_realm: Option<RealmRepresentation>,
    default_locale: Option<String>,
) -> Result<()> {
    let mut realm = if let Some(uploaded) = keycloak_event_realm.clone() {
        let template = read_default_election_event_realm().await?;
        sanitize_imported_event_realm(&uploaded, &template, ImportedRealmReconciliation::default())?
    } else {
        read_default_election_event_realm().await?
    };

    if let Some(default_language) = default_locale {
        // Keycloak uses BCP 47 locale codes; convert from ISO 639-2/T if needed
        let keycloak_locale = iso_639_2t_to_bcp47(&default_language).to_string();
        realm.default_locale = Some(keycloak_locale);
        let mut attrs = realm.attributes.clone().unwrap_or_default();
        attrs.insert(
            "language_detection_policy".to_string(),
            "force-default".to_string(),
        );
        // Store the internal locale code so the login template can set USER_LANGUAGE correctly
        attrs.insert("forced_language_code".to_string(), default_language.clone());
        realm.attributes = Some(attrs);
    }

    require_enrollment_window_checks(&mut realm)?;
    realm = remove_keycloak_realm_secrets(&realm)?;
    let client = KeycloakAdminClient::new().await?;
    let realm_name = get_event_realm(tenant_id, election_event_id);
    let registration_allowed = match realm.registration_allowed {
        Some(allowed) => allowed,
        None => match client.client.realm_get(&realm_name).await {
            Ok(existing) => {
                crate::tasks::migrate_registration_flows::registration_desire(&existing)?
            }
            Err(::keycloak::KeycloakError::HttpFailure { status: 404, .. }) => false,
            Err(error) => return Err(error.into()),
        },
    };
    // Imported partial/builtin flows remain closed until the installed
    // registration forms have been verified. Failed verification stays closed.
    realm.registration_allowed = Some(false);
    // A source realm's unfinished workflow state is not an imported policy,
    // nor are its messaging channels: they are published from the imported
    // configuration, once it validates here.
    if let Some(attributes) = realm.attributes.as_mut() {
        attributes.remove(crate::tasks::migrate_registration_flows::REGISTRATION_RESTORE_ATTRIBUTE);
        attributes.remove(sequent_core::types::messaging::REALM_ATTR_MESSAGING);
    }
    crate::tasks::migrate_registration_flows::mark_import_registration_pending(
        &mut realm,
        registration_allowed,
    );
    let realm_config = serde_json::to_string(&realm)?;
    client
        .upsert_realm(
            realm_name.as_str(),
            &realm_config,
            tenant_id,
            keycloak_event_realm.is_none(),
            None,
            Some(election_event_id.to_string()),
        )
        .await?;
    // upsert_realm consumes its administrator client.
    let client = KeycloakAdminClient::new().await?;
    let public_client = KeycloakAdminClient::pub_new().await?;
    let outcome = crate::tasks::migrate_registration_flows::migrate_realm_for_import(
        &client,
        &public_client,
        &realm_name,
    )
    .await?;
    if outcome == crate::tasks::migrate_registration_flows::FlowOutcome::NoRealm {
        return Err(anyhow!(
            "Imported event realm is missing before enrollment verification"
        ));
    }
    upsert_realm_jwks(realm_name.as_str()).await?;
    crate::tasks::migrate_registration_flows::finish_registration_setup(&client, &realm_name)
        .await?;
    Ok(())
}

/// Fails when an election event with this id already exists in any tenant, so
/// the create and import paths only ever set up new events and their realms.
/// The id stays locked until the transaction ends, so two attempts with the
/// same id cannot both pass this check.
#[instrument(skip(hasura_transaction), err)]
pub async fn ensure_new_election_event(
    hasura_transaction: &Transaction<'_>,
    election_event_id: &str,
) -> Result<()> {
    lock_election_event_id(hasura_transaction, election_event_id).await?;
    if election_event_id_exists(hasura_transaction, election_event_id).await? {
        return Err(anyhow!("Election event {election_event_id} already exists"));
    }
    Ok(())
}

/// The election event a create request stores, before its vote privacy is
/// configured. A blank external ID is stored as none, so it can be set later.
fn new_election_event(object: &CreateElectionEventInput, election_event_id: &str) -> ElectionEvent {
    ElectionEvent {
        id: election_event_id.to_string(),
        tenant_id: object.tenant_id.clone(),
        description: object.description.clone(),
        public_key: object.public_key.clone(),
        status: object.status.clone(),
        created_at: None,
        updated_at: None,
        labels: object.labels.clone(),
        annotations: object.annotations.clone(),
        presentation: object.presentation.clone(),
        bulletin_board_reference: object.bulletin_board_reference.clone(),
        is_archived: object.is_archived.unwrap_or(false),
        voting_channels: object.voting_channels.clone(),
        user_boards: object.user_boards.clone(),
        encryption_protocol: object
            .encryption_protocol
            .clone()
            .unwrap_or("WBRAID".to_string()),
        is_audit: object.is_audit.clone(),
        audit_election_event_id: object.audit_election_event_id.clone(),
        statistics: Some(json!({
            "num_emails_sent": 0,
            "num_sms_sent": 0
        })),
        external_id: normalized_external_id(object.external_id.as_deref()),
    }
}

#[instrument(skip(hasura_transaction), err)]
pub async fn insert_election_event_db(
    hasura_transaction: &Transaction<'_>,
    object: &CreateElectionEventInput,
) -> Result<()> {
    let election_event_id = object
        .id
        .clone()
        .ok_or(anyhow!("Empty election event id"))?;
    let tenant_id = object.tenant_id.clone();
    // fetch election_event
    let found_election_event = get_election_event_by_id_if_exist(
        hasura_transaction,
        &tenant_id.clone(),
        &election_event_id.clone(),
    )
    .await?;

    if found_election_event.is_some() {
        event!(
            Level::INFO,
            "Election event {} for tenant {} already exists",
            election_event_id,
            tenant_id
        );
        return Ok(());
    }

    let mut new_election_input = new_election_event(object, &election_event_id);

    crate::services::vote_privacy::configure_new_event(&mut new_election_input)?;
    insert_election_event(&hasura_transaction, &new_election_input).await?;
    Ok(())
}

/// Replaces UUIDs in the import data while preserving specific IDs that should remain unchanged.
///
/// This function is a thin wrapper around `replace_realm_ids()` that processes the election event
/// import schema and replaces most UUIDs with new ones, while keeping certain IDs unchanged
/// (like tenant_id and optionally election_event_id). `replace_realm_ids` keeps the UUIDs of a
/// top-level `authenticatorConfig` only, which an import document does not have, so the realm's
/// authenticator settings are remapped too; the Scanovate secret and endpoint are put back
/// afterwards (`restore_remapped_integration_secrets`).
///
/// # Arguments
/// * `data_str` - The original JSON string representation of the import data
/// * `original_data` - The parsed ImportElectionEventSchema structure
/// * `event_id` - Optional election event ID to use. If None, a new UUID will be generated
/// * `tenant_id` - The tenant ID to use (may differ from the original)
///
/// # Returns
/// A tuple containing:
/// * The modified ImportElectionEventSchema with replaced UUIDs
/// * A HashMap mapping old UUIDs to their new replacements
#[instrument(err, skip(data_str, original_data))]
pub fn replace_ids(
    data_str: &str,
    original_data: &ImportElectionEventSchema,
    event_id: Option<String>,
    tenant_id: String,
) -> Result<(ImportElectionEventSchema, HashMap<String, String>)> {
    // Prepare tenant_id replacement - always replace to ensure consistency
    let tenant_id_replacement = Some((original_data.tenant_id.to_string(), tenant_id.clone()));

    let election_event_id = event_id.unwrap_or_else(|| Uuid::new_v4().to_string());
    let election_event_id_replacement = Some((
        original_data.election_event.id.clone(),
        election_event_id.clone(),
    ));

    // Use replace_realm_ids which handles:
    // - Preserving UUIDs of a top-level authenticatorConfig (none in an import document)
    // - Preserving tenant_id and election_event_id in the keep list before UUID replacement
    // - Applying explicit tenant_id and election_event_id replacements after UUID replacement
    let (mut new_data, mut replacement_map) = replace_realm_ids(
        data_str,
        vec![], // Empty keep list - replace_realm_ids will populate it automatically
        tenant_id_replacement,
        election_event_id_replacement,
    )?;

    // Explicit scope replacements are applied to JSON outside replace_uuids;
    // auxiliary archive members need those same entries in their shared map.
    replacement_map.insert(original_data.tenant_id.clone(), tenant_id.clone());
    replacement_map.insert(
        original_data.election_event.id.clone(),
        election_event_id.clone(),
    );

    // Board names encode compact UUIDs; remap only outer metadata references.
    // The signed manager-message bytes and cryptographic domain IDs stay intact.
    if let Some(boards) = &original_data.protocol_boards {
        for board in boards {
            let name = if board.parent_id.is_none() {
                let id = replacement_map
                    .get(&board.keys_ceremony_id)
                    .context("missing ceremony ID replacement")?;
                protocol_board::BoardName::for_dkg(&Uuid::parse_str(id)?)
            } else {
                let session = board
                    .tally_session_id
                    .as_ref()
                    .and_then(|id| replacement_map.get(id))
                    .context("missing tally ID replacement")?;
                protocol_board::BoardName::for_tally(
                    &Uuid::parse_str(session)?,
                    board.batch.context("missing tally batch")?,
                )
            };
            new_data = new_data.replace(
                &serde_json::to_string(&board.name)?,
                &serde_json::to_string(&name.to_string())?,
            );
            replacement_map.insert(board.name.clone(), name.to_string());
        }
    }

    // Parse the modified JSON string back into the structured format
    let mut data: ImportElectionEventSchema = deserialize_str(&new_data)?;
    crate::services::export::integration_secrets::restore_remapped_integration_secrets(
        original_data.keycloak_event_realm.as_ref(),
        data.keycloak_event_realm.as_mut(),
    );
    validate_import_scope(&data, &tenant_id, &election_event_id)?;
    if let (Some(original_ceremonies), Some(imported_ceremonies), Some(boards)) = (
        &original_data.keys_ceremonies,
        &mut data.keys_ceremonies,
        &original_data.protocol_boards,
    ) {
        for original in original_ceremonies {
            let Some(board) = boards
                .iter()
                .find(|board| board.parent_id.is_none() && board.keys_ceremony_id == original.id)
            else {
                continue;
            };
            let imported_id = replacement_map
                .get(&original.id)
                .context("missing ceremony ID replacement")?;
            let imported = imported_ceremonies
                .iter_mut()
                .find(|ceremony| &ceremony.id == imported_id)
                .context("missing imported keys ceremony")?;
            crate::services::trustee_updates::preserve_imported_ceremony_origins(
                original,
                imported,
                &protocol_board::SignedConfiguration::parse(&board.manager_message)?,
            )?;
        }
    }

    // Explicit realm replacements are applied to the JSON but omitted from its
    // map. Publication imports also need these scopes, including identity maps
    // when importing back into the same tenant or keeping the event ID.
    replacement_map.insert(
        original_data.tenant_id.to_string(),
        data.tenant_id.to_string(),
    );
    replacement_map.insert(
        original_data.election_event.id.clone(),
        data.election_event.id.clone(),
    );

    // Return both the modified schema and the UUID replacement mapping
    Ok((data, replacement_map))
}

/// Id, tenant id and election event id of every row an import inserts.
fn import_row_scopes(data: &ImportElectionEventSchema) -> Vec<(&str, &str, &str)> {
    macro_rules! scopes {
        ($rows:expr) => {
            $rows.iter().map(|row| {
                (
                    row.id.as_str(),
                    row.tenant_id.as_str(),
                    row.election_event_id.as_str(),
                )
            })
        };
    }
    let keys_ceremonies = data.keys_ceremonies.as_deref().unwrap_or_default();
    let applications = data.applications.as_deref().unwrap_or_default();
    scopes!(data.elections)
        .chain(scopes!(data.contests))
        .chain(scopes!(data.candidates))
        .chain(scopes!(data.areas))
        .chain(scopes!(keys_ceremonies))
        .chain(scopes!(applications))
        .collect()
}

/// Checks that the imported election event and every row it carries belong to
/// the target tenant and election event once the ids have been replaced.
fn validate_import_scope(
    data: &ImportElectionEventSchema,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<()> {
    let tenant =
        Uuid::parse_str(tenant_id).with_context(|| format!("Invalid tenant id {tenant_id}"))?;
    let event = Uuid::parse_str(election_event_id)
        .with_context(|| format!("Invalid election event id {election_event_id}"))?;
    let in_scope = |row_tenant_id: &str, row_event_id: &str| -> Result<bool> {
        let row_tenant = Uuid::parse_str(row_tenant_id)
            .with_context(|| format!("Invalid tenant id {row_tenant_id}"))?;
        let row_event = Uuid::parse_str(row_event_id)
            .with_context(|| format!("Invalid election event id {row_event_id}"))?;
        Ok(row_tenant == tenant && row_event == event)
    };

    if Uuid::parse_str(&data.tenant_id).map_or(true, |id| id != tenant)
        || !in_scope(&data.election_event.tenant_id, &data.election_event.id)
            .context("Invalid imported election event")?
    {
        return Err(anyhow!(
            "Imported election event does not match tenant {tenant} and election event {event}"
        ));
    }

    for (id, row_tenant_id, row_event_id) in import_row_scopes(data) {
        if !in_scope(row_tenant_id, row_event_id)
            .with_context(|| format!("Invalid imported row {id}"))?
        {
            return Err(anyhow!(
                "Imported row {id} does not belong to tenant {tenant} and election event {event}"
            ));
        }
    }

    Ok(())
}

#[instrument(err, skip_all)]
pub async fn get_document(
    hasura_transaction: &Transaction<'_>,
    object: ImportElectionEventBody,
    election_event_id: Option<String>,
) -> Result<(
    NamedTempFile,
    Document,
    String,
    Option<Box<VerifiedPackage>>,
)> {
    get_document_with_package_snapshot(
        hasura_transaction,
        object,
        election_event_id,
        None,
        configuration_package::PackageMember::Standalone,
    )
    .await
}

#[instrument(err, skip_all)]
async fn get_document_with_package_snapshot(
    hasura_transaction: &Transaction<'_>,
    object: ImportElectionEventBody,
    _election_event_id: Option<String>,
    package_snapshot: Option<&[u8]>,
    member: configuration_package::PackageMember,
) -> Result<(
    NamedTempFile,
    Document,
    String,
    Option<Box<VerifiedPackage>>,
)> {
    let document = postgres::document::get_document(
        hasura_transaction,
        &object.tenant_id,
        None,
        &object.document_id,
    )
    .await?
    .ok_or(anyhow!(
        "Error trying to get document id {}: not found",
        &object.document_id
    ))?;

    let mut temp_file = if let Some(bytes) = package_snapshot {
        let mut file = NamedTempFile::new()?;
        file.write_all(bytes)?;
        file.as_file_mut().rewind()?;
        file
    } else {
        documents::get_document_as_temp_file(&object.tenant_id, &document)
            .await
            .map_err(|err| anyhow!("Error trying to get document as temporary file {err}"))?
    };

    let document_type = document
        .clone()
        .media_type
        .unwrap_or("application/ezip".to_string());

    // Only the cipher's own failure is named `file.cannot-decrypt`; a temp file
    // that cannot be written keeps its real cause.
    temp_file = decrypt_document(object.password.clone(), temp_file)
        .await
        .with_context(|| format!("error decrypting document {:?}", document.id))?;

    // Before anything in the file is read: a signed configuration package is
    // verified and replaced by its importable archive.
    let (temp_file, package) = configuration_package::admit_document_as(
        hasura_transaction,
        &object.tenant_id,
        temp_file,
        member,
    )
    .await?;

    Ok((temp_file, document, document_type, package))
}

/// Decrypts the imported file with `password` into a new temp file, removed
/// when it is dropped. Without a password the file is returned as it is.
#[instrument(err, skip_all)]
pub async fn decrypt_document(
    password: Option<String>,
    temp_file_path: NamedTempFile,
) -> Result<NamedTempFile> {
    let password = password.unwrap_or_else(|| "".to_string());
    let is_encrypted = !password.is_empty();

    if is_encrypted {
        // Native archives contain manager identities. Each request owns its
        // private plaintext file, including partial output on cipher failure.
        let directory = temp_file_path
            .path()
            .parent()
            .context("missing archive directory")?;
        let decrypted = NamedTempFile::new_in(directory)?;

        decrypt_file_aes_256_cbc(
            &temp_file_path.path().to_string_lossy().to_string(),
            &decrypted.path().to_string_lossy(),
            &password,
        )
        .map_err(|_| reject("election event file", import_problems::cannot_decrypt()))
        .context("Error generating decrypted file")?;

        return Ok(decrypted);
    }

    Ok(temp_file_path)
}

/// Get the election event schma and also:
/// - Check version compatibility
/// - Replace IDs and return a mapping of old to new IDs (for preserving references in other documents like voters)
///
/// The third value is what the read warns about without refusing: a file
/// written by a different **major** version is imported with a
/// `file.version-major-mismatch` warning (meta#14760), which each caller
/// reports through its own channel. Every other version refusal (an unreadable
/// version, `dev` on one side only, a newer minor of the same major) and every
/// check after it still refuses.
#[instrument(err, skip_all)]
pub async fn get_election_event_schema(
    data_str: &str,
    event_id: Option<String>,
    tenant_id: String,
) -> Result<(
    ImportElectionEventSchema,
    HashMap<String, String>,
    Vec<Problem>,
)> {
    let current_version = std::env::var(ENV_VAR_APP_VERSION)
        .map_err(|_| anyhow!("Environment variable {ENV_VAR_APP_VERSION} should be set"))?;
    read_election_event_schema(data_str, event_id, tenant_id, &current_version).await
}

/// [`get_election_event_schema`] against a stated platform version, rather
/// than the process's `APP_VERSION`: the same checks, testable without a
/// process-wide variable other tests also set.
async fn read_election_event_schema(
    data_str: &str,
    event_id: Option<String>,
    tenant_id: String,
    current_version: &str,
) -> Result<(
    ImportElectionEventSchema,
    HashMap<String, String>,
    Vec<Problem>,
)> {
    // Catch a version missmatch early and return a clear error message about it, rather than having it fail later on
    // with a more obscure error when trying to deserialize data that is incompatible with the current version.
    let mut raw: serde_json::Value = serde_json::from_str(data_str).map_err(|e| {
        reject("election event file", import_problems::not_json(&e))
            .context(format!("Failed to parse import data as JSON: {e}"))
    })?;
    let mut legacy = election_config::ValidationReport::default();
    let adopted = election_config::legacy_names::adopt_legacy_names(&mut raw, &mut legacy);
    for problem in legacy.warnings() {
        event!(Level::WARN, "election event import: {problem}");
    }
    let adopted_str;
    let data_str = if adopted {
        adopted_str = raw.to_string();
        adopted_str.as_str()
    } else {
        data_str
    };
    let default_ver = HISTORICAL_DEFAULT_VERSION.to_string();
    let imported_version = raw
        .get(VERSION_KEY)
        .and_then(|v| v.as_str())
        .unwrap_or(&default_ver);
    let mut warnings = Vec::new();
    if let Some(warning) = version_warning(imported_version, current_version)? {
        event!(Level::WARN, "election event import: {warning}");
        warnings.push(warning);
    }
    let mut original_data: ImportElectionEventSchema =
        deserialize_str(data_str).map_err(|err| {
            let message = err.to_string();
            reject(
                "election event file",
                import_problems::not_a_bundle(&message),
            )
            .context(message)
        })?;
    check_bundle(&original_data)?;
    for warning in drop_masked_scanovate_settings(&mut original_data) {
        event!(Level::WARN, "election event import: {warning}");
        warnings.push(warning);
    }
    reject_masked_integration_secrets(&original_data)?;
    let (schema, replacement_map) =
        replace_ids(data_str, &original_data, event_id, tenant_id.clone())?;
    Ok((schema, replacement_map, warnings))
}

/// The import's version check: `None` when the versions are compatible, the
/// `file.version-major-mismatch` warning when only the major differs (in either
/// direction; meta#14760), and the `file.version-incompatible` refusal for
/// everything else the strict check refuses: an unreadable version, `dev` on
/// one side only, a newer minor of the same major.
fn version_warning(imported_version: &str, current_version: &str) -> Result<Option<Problem>> {
    match check_version_compatibility(imported_version, current_version) {
        Ok(()) => Ok(None),
        Err(_) if major_mismatch(imported_version, current_version) => Ok(Some(
            import_problems::version_major_mismatch(imported_version, current_version),
        )),
        Err(err) => Err(reject(
            "election event file",
            import_problems::incompatible_version(imported_version, current_version),
        )
        .context(err.to_string())),
    }
}

/// Leaves out the Scanovate settings, other than the secret, that arrive as
/// Keycloak's export placeholder, and says which.
///
/// Keycloak masks a secret and also every setting the exporting server's
/// authenticator does not declare, so those settings had no effect there and
/// their values are not in the file. Installed as text they break the
/// authenticator (a masked `page-languages` stopped every capture); left out,
/// this server's defaults apply. The Scanovate settings of the imported realm
/// are taken from this data after the IDs are rewritten
/// (`restore_remapped_integration_secrets`), so it is the one place to do it.
fn drop_masked_scanovate_settings(data: &mut ImportElectionEventSchema) -> Vec<Problem> {
    let Some(realm) = data.keycloak_event_realm.as_mut() else {
        return Vec::new();
    };
    sequent_core::election_config::scanovate::drop_masked_settings(realm)
        .iter()
        .map(|(config, keys)| import_problems::masked_scanovate_settings(config, keys))
        .collect()
}

/// Refuses a bundle whose realm would install Keycloak's export placeholder
/// as a Scanovate `liveness-secret`.
///
/// An export made without integration secrets carries `**********` in their
/// place, and Keycloak stores an imported realm's authenticator settings as
/// given. The secret is not stripped or taken from elsewhere: the operator exports
/// the event again with integration secrets included. Names configurations,
/// never values. Shared provider configurations are refused too: their settings
/// cannot be preserved as opaque Scanovate data during ID remapping.
fn reject_masked_integration_secrets(data: &ImportElectionEventSchema) -> Result<()> {
    let Some(realm) = data.keycloak_event_realm.as_ref() else {
        return Ok(());
    };
    sequent_core::election_config::scanovate::validate(realm)
        .map_err(|problem| reject("election event file", problem))
}

/// Run the shared validation, refusing the import if it found anything fatal.
///
/// The same code answers in the browser before an upload, so a bundle the
/// configuration tools accepted reaches this and passes. When one does not, the
/// operator gets every problem at once rather than the first — and the same
/// wording they would have seen client-side.
///
/// Validates the bundle as written, before `replace_ids` rewrites the
/// identifiers: a problem naming an id the author never chose is not much use to
/// them.
///
/// This is deliberately additive. It does not replace the checks that follow —
/// those need the database, and this pass by design does not touch it.
#[instrument(err, skip_all)]
fn check_bundle(data: &ImportElectionEventSchema) -> Result<()> {
    let report = election_config::validate(data);

    for problem in report.warnings() {
        event!(Level::WARN, "election event import: {problem}");
    }

    if report.has_errors() {
        // Carried whole, warnings included: the operator fixing the errors is
        // the one who should hear about the rest too. `Rejected` prints the same
        // line this always did, so the task log does not change.
        return Err(anyhow::Error::new(Rejected::new(
            "election event bundle",
            report,
        )));
    }

    Ok(())
}

/// Whether `document`, a bundle as uploaded, was exported from `tenant_id`:
/// read before `replace_ids` rewrites its tenant.
fn import_tenancy(document: &str, tenant_id: &str) -> Result<super::realm_channels::ImportTenancy> {
    use super::realm_channels::ImportTenancy;
    #[derive(Deserialize)]
    struct BundleTenant {
        tenant_id: String,
    }
    let bundle: BundleTenant = serde_json::from_str(document)?;
    Ok(if bundle.tenant_id == tenant_id {
        ImportTenancy::SAME_TENANT
    } else {
        ImportTenancy::OTHER_TENANT
    })
}

/// The event's labels with `display_name_suffix` set, keeping every other
/// label. Labels that are not an object are replaced.
pub fn labeled_with_display_suffix(labels: Option<Value>, suffix: &str) -> Value {
    let mut labels = match labels {
        Some(Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    };
    labels.insert(
        DISPLAY_NAME_SUFFIX_LABEL.to_string(),
        Value::String(suffix.to_string()),
    );
    Value::Object(labels)
}

/// The event label the Admin Portal appends to the event's name.
pub const DISPLAY_NAME_SUFFIX_LABEL: &str = "display_name_suffix";

/// The event label holding, per interface language, the suffix the Admin
/// Portal appends to a companion event's alias.
pub const LOCALIZED_DISPLAY_NAME_SUFFIX_LABEL: &str = "display_name_suffix_i18n";

/// The event's labels with `display_name_suffix_i18n` set to `suffixes`,
/// keeping every other label. Setting the same suffixes again gives the same
/// labels, so a repeated import never changes them. Labels that are not an
/// object are replaced.
pub fn labeled_with_localized_display_suffixes(
    labels: Option<Value>,
    suffixes: &std::collections::BTreeMap<String, String>,
) -> Value {
    let mut labels = match labels {
        Some(Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    };
    labels.insert(
        LOCALIZED_DISPLAY_NAME_SUFFIX_LABEL.to_string(),
        Value::Object(
            suffixes
                .iter()
                .map(|(language, suffix)| (language.clone(), Value::String(suffix.clone())))
                .collect(),
        ),
    );
    Value::Object(labels)
}

#[instrument(err, skip_all)]
pub async fn process_election_event_file(
    hasura_transaction: &Transaction<'_>,
    document_type: &String,
    file_election_event_schema: &str,
    object: ImportElectionEventBody,
    election_event_id: String,
    tenant_id: String,
    is_importing_keys: bool,
    design_algorithm: DesignDigestAlgorithm,
    package_messaging: Option<&super::configuration_package_messaging::PackageMessaging>,
    stored_external_id: Option<String>,
    display_name_suffix: Option<String>,
    localized_display_suffixes: std::collections::BTreeMap<String, String>,
) -> Result<(
    ImportElectionEventSchema,
    HashMap<String, String>,
    Vec<String>,
)> {
    let mut notes = vec![];
    let (mut data, replacement_map, warnings) = get_election_event_schema(
        file_election_event_schema,
        Some(election_event_id.clone()),
        tenant_id.clone(),
    )
    .await
    // Context, not a re-formatted message: a refusal's structured problems
    // must survive to the task's annotations (`problems_of`).
    .with_context(|| format!("Error getting document for election event ID {election_event_id} and tenant ID {tenant_id}"))?;
    // In the task's log with the import's other notes, where the operator who
    // started it reads what it did not do.
    notes.extend(warnings.iter().map(ToString::to_string));
    // A TEST election carries its Post's label (meta#15602): the package
    // preview reports the same check as a blocker, and the importer refuses
    // a package that never went through it.
    let label_problems = super::configuration_package_checks::test_election_label_problems(
        &serde_json::to_value(&data).context("reading the event's elections")?,
    );
    if !label_problems.is_empty() {
        return Err(anyhow!(label_problems.join("; ")));
    }

    let election_ids: Vec<String> = data
        .elections
        .clone()
        .into_iter()
        .map(|election| election.id.clone())
        .collect();

    data.election_event.public_key = None;
    if let Some(external_id) = stored_external_id {
        data.election_event.external_id = Some(external_id.clone());
        // A companion's display name: the suffix its signed declaration
        // carries (ERT), kept in the event's labels, which no ballot style
        // and so no signed design digest reads. Never in its presentation.
        if let Some(suffix) = display_name_suffix {
            data.election_event.labels = Some(labeled_with_display_suffix(
                data.election_event.labels.take(),
                &suffix,
            ));
        }
        // And its localized suffixes (FTL and ERT, en and tl), derived from
        // its role, in the labels for the same reason.
        if !localized_display_suffixes.is_empty() {
            data.election_event.labels = Some(labeled_with_localized_display_suffixes(
                data.election_event.labels.take(),
                &localized_display_suffixes,
            ));
        }
    }
    data.election_event.statistics = Some(
        serde_json::to_value(ElectionEventStatistics::default())
            .with_context(|| "Error serializing election event statistics")?,
    );

    data.election_event.status = Some(
        serde_json::to_value(ElectionEventStatus::default())
            .with_context(|| "Error serializing election event status")?,
    );

    // Process elections
    data.elections = data
        .elections
        .into_iter()
        .map(|election| -> Result<Election> {
            let mut clone = election.clone();
            clone.statistics = Some(
                serde_json::to_value(ElectionStatistics::default())
                    .with_context(|| "Error serializing election statistics")?,
            );

            let mut status: ElectionStatus = clone
                .status
                .clone()
                .map(|value| deserialize_value::<ElectionStatus>(value))
                .transpose()
                .unwrap_or_default()
                .unwrap_or_default();

            // An imported election starts with voting not started on every
            // channel (the database refuses anything else).
            status.voting_status = VotingStatus::default();
            status.kiosk_voting_status = VotingStatus::default();
            status.early_voting_status = VotingStatus::default();
            status.telephone_voting_status = VotingStatus::default();
            status.voting_period_dates = PeriodDates::default();
            status.kiosk_voting_period_dates = PeriodDates::default();
            status.early_voting_period_dates = PeriodDates::default();
            status.telephone_voting_period_dates = PeriodDates::default();

            clone.status = Some(
                serde_json::to_value(status)
                    .with_context(|| "Error serializing election status")?,
            );
            clone.initialization_report_generated = Some(false);

            Ok(clone)
        })
        .collect::<Result<Vec<Election>>>()
        .with_context(|| "Error processing elections")?;

    let language_detection_policy = data.election_event.get_language_detection_policy();
    let mut default_language = None;
    if language_detection_policy == LanguageDetectionPolicy::FORCE_DEFAULT {
        default_language = Some(data.election_event.get_default_language());
    }

    // The bundle carries the realm opaquely; this is where it becomes typed.
    let keycloak_event_realm: Option<RealmRepresentation> = data
        .keycloak_event_realm
        .clone()
        .map(deserialize_value)
        .transpose()
        .with_context(|| "Error deserializing keycloak_event_realm")?;
    // The realm's published channels, which the realm import drops and the
    // channels' own import below publishes again.
    let exported_channels: Option<String> = keycloak_event_realm
        .as_ref()
        .and_then(|realm| realm.attributes.as_ref())
        .and_then(|attributes| {
            attributes
                .get(sequent_core::types::messaging::REALM_ATTR_MESSAGING)
                .cloned()
        });

    crate::postgres::scheduled_event::lock_scheduling_event(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
    )
    .await?;

    ensure_new_election_event(hasura_transaction, &election_event_id).await?;

    // This is a server-owned projection, not replacement bytes for the
    // signed event. Apply receipt validation runs under the import's own
    // transaction; old UUID accounts never enter the portable-only path.
    let resolved_ids = HashMap::new();
    let mut messaging_readiness = crate::services::messaging::config::ProviderReadiness::REQUIRED;
    let config_replacements = if let Some(portable) = package_messaging {
        let config = data
            .messaging_config
            .as_ref()
            .context("The signed event has no messaging references for its declared accounts")?;
        let prepared = portable
            .import_event(
                hasura_transaction,
                Uuid::parse_str(&tenant_id).context("Error parsing the tenant id")?,
                config,
                &replacement_map,
                &election_ids,
            )
            .await?;
        if !prepared.pending.is_empty() {
            notes.push(super::configuration_package_messaging::pending_note(
                &prepared.pending,
            ));
        }
        data.messaging_config = Some(prepared.config);
        messaging_readiness = prepared.readiness;
        &resolved_ids
    } else {
        &replacement_map
    };

    if design_algorithm == DesignDigestAlgorithm::V2 {
        if let Some(config) = data.messaging_config.as_ref() {
            // Refuse bad or out-of-tenant bindings before external writes.
            // The actual save still enforces all ordinary checks.
            crate::services::messaging::config::preflight_import_event_messaging_config(
                hasura_transaction,
                &Uuid::parse_str(&tenant_id).context("Error parsing the tenant id")?,
                &election_ids,
                config,
                config_replacements,
                object.messaging_config_permission,
                &messaging_readiness,
            )
            .await?;
        }
    }

    upsert_keycloak_realm(
        tenant_id.as_str(),
        &election_event_id,
        keycloak_event_realm,
        default_language
    )
    .await
    .with_context(|| format!("Error upserting Keycloak realm for tenant ID {tenant_id} and election event ID {election_event_id}"))?;

    // The import keeps an exported lockdown, which only the server may set.
    trusted_write(hasura_transaction).await?;
    insert_election_event(hasura_transaction, &data.election_event)
        .await
        .with_context(|| "Error inserting election event")?;

    manage_dates(&data, hasura_transaction)
        .await
        .with_context(|| "Error managing dates")?;

    // Upsert immutable board
    let board = ensure_election_audit_boards(hasura_transaction, tenant_id.as_str(), &election_event_id, &election_ids, is_importing_keys)
        .await
        .with_context(|| format!("Error upserting b3 board for tenant ID {tenant_id} and election event ID {election_event_id}"))?;

    update_bulletin_board(
        hasura_transaction,
        tenant_id.as_str(),
        election_event_id.as_str(),
        &board,
    )
    .await
    .with_context(|| {
        format!(
            "Error updating bulletin board reference for tenant ID {} and election event ID {}",
            tenant_id, election_event_id
        )
    })?;

    if let Some(keys_ceremonies) = data.keys_ceremonies.clone() {
        let trustees = get_all_trustees(&hasura_transaction, &tenant_id).await?;

        let trustee_map: HashMap<String, String> = trustees
            .into_iter()
            .map(|trustee| (trustee.name.clone().unwrap_or_default(), trustee.id.clone()))
            .collect();

        try_join_all(
            keys_ceremonies
                .into_iter()
                .map(|keys_ceremony| {
                    let trustee_ids = keys_ceremony
                        .trustee_ids
                        .into_iter()
                        .map(|trustee_id| trustee_map.get(&trustee_id).cloned().unwrap_or_default())
                        .collect();

                    keys_ceremony::insert_keys_ceremony(
                        hasura_transaction,
                        keys_ceremony.id,
                        keys_ceremony.tenant_id,
                        keys_ceremony.election_event_id,
                        trustee_ids,
                        /* threshold */ keys_ceremony.threshold as i32,
                        /* status */ keys_ceremony.status,
                        /* execution_status */ keys_ceremony.execution_status,
                        keys_ceremony.name,
                        keys_ceremony.settings,
                        keys_ceremony.is_default.clone().unwrap_or_default(),
                        keys_ceremony.permission_label.unwrap_or_default(),
                    )
                })
                .collect::<Vec<_>>(),
        )
        .await?;
        for ceremony in data.keys_ceremonies.as_deref().unwrap_or_default() {
            if let Some(annotations) = &ceremony.annotations {
                hasura_transaction
                    .execute(
                        "UPDATE sequent_backend.keys_ceremony SET annotations=$4 WHERE id=$1 AND tenant_id=$2 AND election_event_id=$3",
                        &[
                            &Uuid::parse_str(&ceremony.id)?,
                            &Uuid::parse_str(&ceremony.tenant_id)?,
                            &Uuid::parse_str(&ceremony.election_event_id)?,
                            annotations,
                        ],
                    )
                    .await?;
            }
        }
    }

    insert_elections(hasura_transaction, &data)
        .await
        .with_context(|| "Error inserting election")?;

    insert_contest(hasura_transaction, &data)
        .await
        .with_context(|| "Error inserting contest")?;

    insert_candidates(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &data.candidates,
    )
    .await
    .with_context(|| "Error inserting candidates")?;

    insert_areas(hasura_transaction, &data.areas)
        .await
        .with_context(|| "Error inserting areas")?;

    insert_area_contests(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &data.area_contests,
    )
    .await
    .with_context(|| "Error inserting area contests")?;

    // After the areas, whose `miru:area-threshold` may imply the
    // transmit-results rule.
    import_bundle_signing(
        hasura_transaction,
        Uuid::parse_str(&tenant_id).with_context(|| "Error parsing the tenant id")?,
        Uuid::parse_str(&election_event_id)
            .with_context(|| "Error parsing the election event id")?,
        &data,
        object.importer.as_ref(),
    )
    .await
    .with_context(|| "Error importing the signing configuration")?;

    if let Some(matrix) = data.approval_matrix.as_ref() {
        import_approval_matrix(hasura_transaction, &tenant_id, &election_event_id, matrix)
            .await
            .with_context(|| "Error importing the approval matrix")?;
    }

    // Only as `update_event_messaging_config` would store it: with the
    // importer's messaging-config-write and once it validates against this
    // tenant's accounts and the new elections. Otherwise the import goes on
    // without it and its log says why.
    if let Some(config) = data.messaging_config.as_ref() {
        use crate::services::messaging::config::{import_event_messaging_config, ImportOutcome};
        let outcome = import_event_messaging_config(
            hasura_transaction,
            &Uuid::parse_str(&tenant_id).with_context(|| "Error parsing the tenant id")?,
            &Uuid::parse_str(&election_event_id)
                .with_context(|| "Error parsing the election event id")?,
            config,
            config_replacements,
            object.messaging_config_permission,
            &messaging_readiness,
        )
        .await
        .with_context(|| "Error importing the messaging configuration")?;
        match outcome {
            ImportOutcome::Imported(projection) => {
                sequent_core::services::keycloak::update_realm_attributes(
                    &tenant_id,
                    &election_event_id,
                    HashMap::from([(
                        sequent_core::types::messaging::REALM_ATTR_MESSAGING.to_string(),
                        serde_json::to_string(&projection)?,
                    )]),
                )
                .await
                .with_context(|| "Error publishing the messaging channels to the event's realm")?;
            }
            ImportOutcome::NotImported(reason) => {
                // V2 omits these settings from the *ballot* digest, not
                // from package validation. Refuse a signed V2 import that
                // cannot store its declared settings in the target tenant,
                // rather than proceeding with an unconfigured event.
                ensure!(design_algorithm == DesignDigestAlgorithm::V1, "{reason}");
                warn!(%tenant_id, %election_event_id, "{reason}");
                notes.push(reason);
            }
        }
    }

    // An event whose channels exist only in its realm exports no messaging
    // configuration: its channels are published as exported, for whoever may
    // save a configuration, or the import says why not.
    {
        use super::realm_channels::{
            imported_realm_channels, needing_configuration, ImportTenancy, ImportedRealmChannels,
            RealmChannelsAdjustment, REALM_CHANNELS_NOT_IMPORTED, REALM_CHANNELS_PUBLISHED,
        };
        use crate::services::messaging::config::{account_summary, MessagingConfigPermission};
        use sequent_core::types::messaging::{MessageChannel, MessengerPage};
        // The importing tenant's own accounts, never the bundle's, read only
        // when realm-only channels may be published.
        let publishes_realm_channels = exported_channels.is_some()
            && data.messaging_config.is_none()
            && object.messaging_config_permission == MessagingConfigPermission::PERMITTED;
        let tenancy = if publishes_realm_channels {
            import_tenancy(file_election_event_schema, &tenant_id)
                .with_context(|| "Error reading the bundle's tenant")?
        } else {
            ImportTenancy::SAME_TENANT
        };
        let tenant_pages: Vec<MessengerPage> = if !publishes_realm_channels {
            vec![]
        } else {
            crate::postgres::messaging::list_messaging_accounts(
                hasura_transaction,
                &Uuid::parse_str(&tenant_id).with_context(|| "Error parsing the tenant id")?,
            )
            .await?
            .iter()
            .map(account_summary)
            .filter(|account| account.channel == MessageChannel::MESSENGER)
            .filter_map(|account| account.messenger_page)
            .collect()
        };
        match imported_realm_channels(
            exported_channels.as_deref(),
            data.messaging_config.as_ref(),
            &election_ids,
            tenancy,
            &tenant_pages,
        ) {
            ImportedRealmChannels::REALM_ONLY(projection, adjustments)
                if object.messaging_config_permission == MessagingConfigPermission::PERMITTED =>
            {
                sequent_core::services::keycloak::update_realm_attributes(
                    &tenant_id,
                    &election_event_id,
                    HashMap::from([(
                        sequent_core::types::messaging::REALM_ATTR_MESSAGING.to_string(),
                        serde_json::to_string(&projection)?,
                    )]),
                )
                .await
                .with_context(|| "Error publishing the exported realm's messaging channels")?;
                let mut warnings = vec![format!(
                    "{REALM_CHANNELS_PUBLISHED}: the bundle has no messaging configuration, so the channels its realm offered are offered as exported"
                )];
                let unconfigured = needing_configuration(&projection);
                if !unconfigured.is_empty() {
                    warnings.push(format!(
                        "{REALM_CHANNELS_PUBLISHED}: voters are offered {} as exported, but the event has no messaging configuration, so codes and notices on them are refused until one is saved; email and SMS use the deployment's configured providers, as for events without one",
                        unconfigured
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
                for adjustment in adjustments {
                    warnings.push(match adjustment {
                        RealmChannelsAdjustment::SENDER_NAMES_REMOVED => format!(
                            "{REALM_CHANNELS_PUBLISHED}: without the source tenant's sender names"
                        ),
                        RealmChannelsAdjustment::MESSENGER_PAGE_REMOVED => format!(
                            "{REALM_CHANNELS_PUBLISHED}: without the exported Messenger Page, which none of this tenant's Messenger accounts sends from"
                        ),
                    });
                }
                for warning in warnings {
                    warn!(%tenant_id, %election_event_id, "{warning}");
                    notes.push(warning);
                }
            }
            ImportedRealmChannels::REALM_ONLY(..) => {
                let reason = format!(
                    "{REALM_CHANNELS_NOT_IMPORTED}: importing them needs the messaging-config-write permission"
                );
                warn!(%tenant_id, %election_event_id, "{reason}");
                notes.push(reason);
            }
            ImportedRealmChannels::NOT_IMPORTED(reason) => {
                warn!(%tenant_id, %election_event_id, "{reason}");
                notes.push(reason);
            }
            ImportedRealmChannels::NONE | ImportedRealmChannels::FROM_CONFIGURATION => {}
        }
    }

    if let Some(applications) = data.applications.clone() {
        insert_applications(hasura_transaction, &applications)
            .await
            .with_context(|| "Error inserting applications")?;
    }

    // Before the archive members are walked, so the row exists by the time
    // `process_s3_file` creates the document it points at.
    if let Some(materials) = data.support_materials.clone() {
        crate::postgres::document::insert_support_materials(hasura_transaction, &materials)
            .await
            .with_context(|| "Error inserting support materials")?;
    }

    Ok((data, replacement_map, notes))
}

#[instrument(err, skip(hasura_transaction, temp_file))]
async fn process_voters_file(
    hasura_transaction: &Transaction<'_>,
    temp_file: &NamedTempFile,
    file_name: &String,
    election_event_id: Option<String>,
    tenant_id: String,
    is_admin: bool,
    may_write_secret_attributes: bool,
    secret_write_initiator: Option<&ElectoralLogAdminContext>,
    privileges: ImportUsersPrivileges,
) -> Result<super::import_users::ImportedUsersSummary> {
    let separator = if file_name.ends_with(".tsv") {
        b'\t'
    } else {
        b','
    };

    import_users_file(
        hasura_transaction,
        temp_file,
        separator,
        election_event_id,
        tenant_id,
        is_admin,
        may_write_secret_attributes,
        secret_write_initiator,
        privileges,
    )
    .await
    .map_err(|err| anyhow!("Error importing users file: {err}"))
}

/// The certified receipt of a census imported from a package member.
pub fn package_census_receipt(
    document_id: &str,
    file_name: &str,
    sha256: String,
    declared_sha256: Option<String>,
    counts_by_area: std::collections::BTreeMap<String, u64>,
) -> sequent_core::types::voter_import::VotersImportedEvidence {
    sequent_core::types::voter_import::VotersImportedEvidence {
        import_id: String::new(),
        document_id: document_id.to_string(),
        file_name: file_name.to_string(),
        sha256,
        declared_sha256,
        counts_by_area,
        imported_at: chrono::Utc::now().to_rfc3339(),
    }
}

/// A census the event import read from a verified package's event zip.
pub struct PackageCensus<'a> {
    pub member: configuration_package::PackageMember,
    pub manifest: &'a sequent_core::election_config::manifest::Manifest,
    pub manifest_sha256: &'a str,
    pub document_id: &'a str,
    pub file_name: &'a str,
    /// The SHA-256 of the census bytes read.
    pub sha256: String,
    pub counts_by_area: BTreeMap<String, u64>,
}

/// Certifies the census an event import loaded from a verified package,
/// with the signed package's declared SHA-256 of that census. Called only
/// after the Keycloak transaction committed, as `record_voter_import`.
///
/// The official event, its final test and a package imported on its own get
/// the receipt a voter import task writes, which readiness reads as the
/// event's certified census. The ERT companion's is rehearsal-only, bound in
/// the signed statement to the event, its class, the exact package and the
/// roster read: only the read-only Official vs ERT rehearsal reads it.
pub async fn certify_package_census(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    actor: Option<&crate::services::audit_log::AuditActor>,
    census: PackageCensus<'_>,
) -> Result<sequent_core::types::voter_import::VotersImportedEvidence> {
    use configuration_package::PackageMember;
    use sequent_core::election_config::companion::CompanionRole;
    let declared_sha256 = configuration_package::declared_census_sha256(
        census.member,
        census.manifest,
        census.file_name,
    );
    let rehearsal = match census.member {
        PackageMember::Companion(CompanionRole::Rehearsal) => {
            Some(crate::services::readiness::rehearsal_receipt_scope(
                election_event_id,
                census.manifest_sha256,
                census.file_name,
                declared_sha256.as_deref().unwrap_or_default(),
            ))
        }
        PackageMember::Standalone
        | PackageMember::Official
        | PackageMember::Companion(CompanionRole::FinalTest) => None,
    };
    crate::postgres::voter_import::stage_voter_import_receipt(
        hasura_transaction,
        tenant_id,
        election_event_id,
        actor,
        rehearsal.as_ref(),
        package_census_receipt(
            census.document_id,
            census.file_name,
            census.sha256,
            declared_sha256,
            census.counts_by_area,
        ),
    )
    .await
}

#[instrument(err, skip_all)]
pub async fn process_reports_file(
    hasura_transaction: &Transaction<'_>,
    temp_file: &NamedTempFile,
    tenant_id: String,
    election_event_id: Option<String>,
    replacement_map: &HashMap<String, String>,
) -> Result<()> {
    let file = File::open(temp_file)?;
    let mut rdr = csv::Reader::from_reader(file);

    let election_event_id =
        election_event_id.ok_or_else(|| anyhow!("Missing election event ID"))?;

    let mut reports = Vec::new();

    for result in rdr.records() {
        let record = result.map_err(|e| anyhow!("Error reading CSV record: {e:?}"))?;

        let report = Report {
            id: Uuid::new_v4().to_string(),
            election_event_id: election_event_id.clone(),
            tenant_id: tenant_id.clone(),
            election_id: match record.get(1) {
                None => None,
                Some(election_id) if election_id.is_empty() => None,
                Some(election_id) => Some(
                    replacement_map
                        .get(election_id)
                        .ok_or_else(|| {
                            anyhow!("Can't find election_id={election_id:?} in replacement map")
                        })?
                        .clone(),
                ),
            },
            report_type: record
                .get(2)
                .ok_or_else(|| anyhow!("Missing Report Type"))?
                .to_string(),
            template_alias: record
                .get(3)
                .map(|s| s.to_string())
                .filter(|s| !s.is_empty()),
            cron_config: match record.get(4) {
                None => None,
                Some(cron_config_str) if cron_config_str.is_empty() => None,
                Some(cron_config_str) => deserialize_str(&cron_config_str).map_err(|err| {
                    anyhow!("Error parsing cron_config: {err:?}\nThe string: {cron_config_str}")
                })?,
            },
            encryption_policy: EReportEncryption::from_str(
                record
                    .get(5)
                    .ok_or_else(|| anyhow!("Missing encryption policy"))?,
            )
            .map_err(|err| anyhow!("Error parsing encryption_policy: {err:?}"))?,
            created_at: Utc::now(),
            permission_label: record.get(7).and_then(|permission_labels| {
                if permission_labels.is_empty() {
                    None
                } else {
                    Some(
                        permission_labels
                            .split("|")
                            .map(|label| label.to_string())
                            .collect(),
                    )
                }
            }),
            // Absent from a file written before these columns existed.
            copies: parse_copies(record.get(8)).map_err(|err| anyhow!(err))?,
            output_formats: parse_output_formats(record.get(9)).map_err(|err| anyhow!(err))?,
        };

        if let Some(password) = record
            .get(6)
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
        {
            let cloned_report = report.clone();
            get_report_key_pair(
                hasura_transaction,
                cloned_report.tenant_id,
                cloned_report.election_event_id,
                Some(cloned_report.id),
                password,
            )
            .await
            .with_context(|| "Error creating secret for encrypted report")?;
        }

        reports.push(report);
    }

    insert_reports(
        hasura_transaction,
        tenant_id.as_str(),
        election_event_id.as_str(),
        &reports,
    )
    .await
    .with_context(|| "Error inserting reports into the database")?;

    Ok(())
}

#[instrument(err, skip(temp_file))]
async fn process_activity_logs_file(
    hasura_transaction: &Transaction<'_>,
    temp_file: &NamedTempFile,
    election_event_id: &str,
    tenant_id: &str,
) -> Result<()> {
    let slug = std::env::var("ENV_SLUG").with_context(|| "missing env var ENV_SLUG")?;
    let board_name = get_event_board(tenant_id, election_event_id, &slug);

    let electoral_log = ElectoralLog::new(
        hasura_transaction,
        &tenant_id,
        Some(&election_event_id),
        board_name.as_str(),
    )
    .await?;
    electoral_log.import_from_csv(temp_file).await?;

    Ok(())
}

/// Store an exported event's electoral logs, with their roots, in the new event's
/// database, and start the new event's board with a record that continues them.
#[instrument(err, skip(hasura_transaction, manifest, records))]
async fn process_electoral_log_files(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    manifest: &[u8],
    records: &NamedTempFile,
) -> Result<()> {
    let slug = std::env::var("ENV_SLUG").with_context(|| "missing env var ENV_SLUG")?;
    let board_name = get_event_board(tenant_id, election_event_id, &slug);
    let imported = import_electoral_log(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &board_name,
        manifest,
        BufReader::new(records.reopen()?),
    )
    .await?;
    for log in &imported.logs {
        info!(
            "Imported electoral log {} ({}): {} records, root {}, checked against {} \
             published checkpoints",
            log.checkpoint.log_name,
            log.checkpoint.log_uid,
            log.checkpoint.tree_size,
            hex::encode(&log.checkpoint.root),
            log.verified_checkpoints
        );
    }
    Ok(())
}

async fn extract_document_uuid(filename: &str) -> Result<Option<&str>> {
    // Regex to match the UUID after "document_"
    let re = Regex::new(
        r"document_([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12})",
    )
    .ok()
    .ok_or_else(|| anyhow!("Invalid regex"))?;

    let uuid = re
        .captures(filename)
        .and_then(|caps| caps.get(1).map(|m| m.as_str()));
    Ok(uuid)
}

async fn extract_document_name(filename: &str) -> Result<Option<&str>> {
    let re = Regex::new(
        r"document_[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}_(.+)"
    )
    .ok()
    .ok_or_else(|| anyhow!("Invalid regex"))?;

    let name = re
        .captures(filename)
        .and_then(|caps| caps.get(1).map(|m| m.as_str()));
    Ok(name)
}

static UUID_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b").unwrap()
});

pub fn replace_ids_in_filename(
    file_name: &str,
    replacement_map: &HashMap<String, String>,
) -> String {
    UUID_RE
        .replace_all(file_name, |caps: &regex::Captures| {
            let id = caps.get(0).unwrap().as_str();
            replacement_map
                .get(id)
                .map(String::as_str)
                .unwrap_or(id)
                .to_owned()
        })
        .into_owned()
}

fn stage_import_asset(
    file_name: &str,
    data: &mut impl Read,
) -> Result<(NamedTempFile, &'static str)> {
    let extension = Path::new(file_name)
        .extension()
        .and_then(|extension| extension.to_str())
        .context("Imported asset is missing its file extension")?;

    // Archive members can have long names. Use the original only for metadata
    // and let tempfile choose a short, unique filesystem name.
    let mut temp_file =
        NamedTempFile::new().context("Failed to create temporary file for imported asset")?;
    io::copy(data, &mut temp_file).context("Failed to copy imported asset to temporary file")?;

    Ok((temp_file, get_mime_types(extension)[0]))
}

#[instrument(err, skip(hasura_transaction, data, replacement_map))]
pub async fn process_s3_file(
    hasura_transaction: &Transaction<'_>,
    data: &mut impl Read,
    file_name: &str,
    election_event_id: Option<String>,
    tenant_id: String,
    replacement_map: HashMap<String, String>,
    is_public: bool,
) -> Result<()> {
    let (temp_file, document_type) = stage_import_asset(file_name, data)?;
    let file_path_string = temp_file.path().to_string_lossy().to_string();

    let file_size = get_file_size(file_path_string.as_str())
        .with_context(|| format!("Error obtaining file size for {}", file_path_string))?;

    let document_uuid = extract_document_uuid(file_name)
        .await
        .map_err(|e| anyhow!("Error extracting document UUID from filename: {e}"))?
        .ok_or_else(|| anyhow!("Error extracting document UUID as str"))?;

    let new_document_id = replacement_map
        .get(document_uuid)
        .ok_or_else(|| anyhow!("Error finding document UUID in replacement map"))?;

    let file_name = extract_document_name(file_name)
        .await
        .map_err(|e| anyhow!("Error extracting document name from filename: {e}"))?
        .ok_or_else(|| anyhow!("Error getting document name as str"))?;

    let new_file_name = replace_ids_in_filename(&file_name, &replacement_map);
    // Upload the file and return the document
    let _document = upload_and_return_document(
        hasura_transaction,
        &file_path_string.clone(),
        file_size,
        &document_type,
        &tenant_id,
        election_event_id,
        &new_file_name,
        Some(new_document_id.to_string()),
        is_public.clone(),
    )
    .await?;

    Ok(())
}

/// Files of an export that grow with the event's electoral log. An import extracts them
/// to disk instead of reading them into memory.
const SPOOLED_DOCUMENTS: [EDocuments; 2] =
    [EDocuments::ELECTORAL_LOG_RECORDS, EDocuments::ACTIVITY_LOGS];

/// What an imported ZIP holds: its files but the election event's JSON, by name and in
/// import order, listing those extracted to disk without their contents; the files
/// extracted to disk, by name; and the election event's JSON.
pub type ZipEntries = (
    Vec<(String, Vec<u8>)>,
    HashMap<String, NamedTempFile>,
    String,
);

// return zip entries, and the original string of the json schema
#[instrument(err, skip(temp_file_path))]
pub async fn get_zip_entries(
    temp_file_path: NamedTempFile,
    document_type: &str,
) -> Result<ZipEntries> {
    let (mut zip_entries, spooled, election_event_schema) =
        if document_type == "application/ezip" || matches_mime("zip", document_type) {
            tokio::task::spawn_blocking(move || -> Result<ZipEntries> {
                let file = File::open(&temp_file_path)?;
                // Any failure reading the archive's members is the archive being
                // unreadable, and says why.
                let unreadable = |err: &dyn std::fmt::Display| {
                    reject(
                        "election event file",
                        import_problems::unreadable_archive(err),
                    )
                };
                let mut zip = ZipArchive::new(file).map_err(|err| unreadable(&err))?;
                let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
                let mut spooled: HashMap<String, NamedTempFile> = HashMap::new();

                let mut election_event_schema: Option<String> = None;
                for i in 0..zip.len() {
                    let mut file = zip.by_index(i).map_err(|err| unreadable(&err))?;
                    let file_name = file.name().to_string();
                    if file_name.contains(EDocuments::ELECTION_EVENT.to_file_name())
                        && file_name.ends_with(".json")
                    {
                        // Regular JSON document processing
                        let mut file_str = String::new();
                        file.read_to_string(&mut file_str)
                            .map_err(|err| unreadable(&err))
                            .with_context(|| format!("reading {file_name}"))?;
                        election_event_schema = Some(file_str);
                    } else if SPOOLED_DOCUMENTS
                        .iter()
                        .any(|document| file_name.contains(document.to_file_name()))
                    {
                        let mut extracted = NamedTempFile::new()?;
                        io::copy(&mut file, &mut extracted)?;
                        extracted.as_file_mut().rewind()?;
                        entries.push((file_name.clone(), Vec::new()));
                        spooled.insert(file_name, extracted);
                    } else {
                        let mut file_contents = Vec::new();
                        file.read_to_end(&mut file_contents)
                            .map_err(|err| unreadable(&err))
                            .with_context(|| format!("reading {file_name}"))?;
                        entries.push((file_name, file_contents));
                    }
                }
                if let Some(schema_str) = election_event_schema {
                    Ok((entries, spooled, schema_str))
                } else {
                    Err(reject(
                        "election event file",
                        import_problems::unreadable_archive(
                            "no election event document (.json) was found in it",
                        ),
                    )
                    .context("No JSON file found in ZIP"))
                }
            })
            .await??
        } else {
            // Regular JSON document processing
            let mut file = File::open(temp_file_path)?;
            let mut data_str = String::new();
            // Bytes that are not text are not a JSON election event either.
            file.read_to_string(&mut data_str).map_err(|err| {
                if err.kind() == std::io::ErrorKind::InvalidData {
                    reject("election event file", import_problems::not_json(&err))
                } else {
                    anyhow::Error::new(err)
                }
            })?;
            (vec![], HashMap::new(), data_str)
        };

    // Sort the ZIP entries by importance:
    // 1. Protocol Manager keys are imported first (rank 0)
    // 2. Regular files come next (rank 1)
    // 3. Inside the TALLY directory:
    //    - TALLY_SESSION and RESULTS_EVENT files are imported just before others (rank 2)
    //    - All other TALLY files come last (rank 3)
    zip_entries.sort_by_key(|(file_name, _)| {
        let rank = if file_name.contains(EDocuments::PROTOCOL_MANAGER_KEYS.to_file_name()) {
            0
        } else if file_name.contains(EDocuments::TALLY.to_file_name()) {
            if file_name.contains(ETallyDocuments::TALLY_SESSION.to_file_name())
                || file_name.contains(ETallyDocuments::RESULTS_EVENT.to_file_name())
            {
                2
            } else {
                3
            }
        } else {
            1
        };

        (rank, file_name.clone()) // rank first, then alphabetically within rank
    });

    Ok((zip_entries, spooled, election_event_schema))
}

/// Include tally UUID references in valid JSON so one replacement map covers
/// both the event and its CSV members. The temporary field is ignored by the
/// typed event schema and never becomes stored event data.
fn schema_with_tally_references(schema: &str, entries: &[(String, Vec<u8>)]) -> Result<String> {
    let tally_prefix = format!("{}/", EDocuments::TALLY.to_file_name());
    let references = entries
        .iter()
        .filter(|(name, _)| name.starts_with(&tally_prefix) && name.ends_with(".csv"))
        .map(|(_, bytes)| std::str::from_utf8(bytes))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if references.is_empty() {
        return Ok(schema.to_owned());
    }
    let mut document: Value = serde_json::from_str(schema)
        .map_err(|err| reject("election event file", import_problems::not_json(&err)))?;
    document
        .as_object_mut()
        .context("archive election event schema must be an object")?
        .insert(
            "_tally_archive_references".into(),
            serde_json::to_value(references)?,
        );
    Ok(serde_json::to_string(&document)?)
}

/// The rows an election event's import created, for its audit entry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ImportedCounts {
    pub elections: usize,
    pub contests: usize,
    pub candidates: usize,
    pub areas: usize,
    pub area_contests: usize,
}

impl ImportedCounts {
    pub fn of(schema: &ImportElectionEventSchema) -> Self {
        ImportedCounts {
            elections: schema.elections.len(),
            contests: schema.contests.len(),
            candidates: schema.candidates.len(),
            areas: schema.areas.len(),
            area_contests: schema.area_contests.len(),
        }
    }
}

/// What an election event's import read and did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportedElectionEvent {
    /// What the import left out, each with its reason, for the task's log.
    pub notes: Vec<String>,
    /// The SHA-256 of the archive imported: the upload once decrypted, the
    /// file the importer's checksum is checked against.
    pub file_sha256: String,
    /// The checksum the importer declared, where it has something to check:
    /// a signed configuration package is checked against its manifest.
    pub declared_sha256: Option<String>,
    pub counts: ImportedCounts,
}

/// Imports the document. Returns what the import left out, each with its
/// reason, for the task's log, and what its audit entry records.
#[instrument(err, skip_all)]
pub async fn process_document(
    hasura_transaction: &Transaction<'_>,
    object: ImportElectionEventBody,
    election_event_id: String,
    tenant_id: String,
    package_snapshot: Option<&[u8]>,
    package_messaging: Option<&super::configuration_package_messaging::PackageMessaging>,
    member: configuration_package::PackageMember,
) -> Result<ImportedElectionEvent> {
    let importer = object.importer.clone();
    let importer_actor = importer.as_ref().map(ElectoralLogAdminContext::audit_actor);
    let package_document_id = object.document_id.clone();
    let verified_cast_key =
        crate::services::cast_vote_seal::verified_publication::selected(&tenant_id)?;
    if verified_cast_key {
        anyhow::ensure!(
            object.tenant_id == tenant_id,
            "The verified cast vote receiver does not match the import destination"
        );
    }
    let (mut temp_file_path, document, document_type, package) =
        get_document_with_package_snapshot(
            hasura_transaction,
            object.clone(),
            Some(election_event_id.clone()),
            package_snapshot,
            member,
        )
        .await
        .map_err(|err| {
            let message = format!("Failed to get document: {err}");
            err.context(message)
        })?;
    let stored_external_id = package
        .as_deref()
        .map(|verified| member.stored_external_id(&verified.manifest))
        .transpose()
        .map_err(|problem| reject("configuration package", problem))?
        .flatten();
    let display_name_suffix = package.as_deref().and_then(|verified| {
        configuration_package::display_name_suffix(member, &verified.manifest)
    });
    let localized_display_suffixes = if package.is_some() {
        configuration_package::localized_display_name_suffixes(member)
    } else {
        Default::default()
    };
    let file_sha256 = crate::services::task_audit::file_sha256(temp_file_path.as_file_mut())?;
    let declared_sha256 =
        configuration_package::typed_checksum(object.sha256.clone(), package.as_ref());
    if verified_cast_key {
        anyhow::ensure!(
            package
                .as_deref()
                .is_some_and(sequent_core::election_config::webauthn_package::is_browser_verified),
            "This receiver provisions cast vote keys only from a verified security-key package"
        );
    }
    let design_algorithm = package
        .as_ref()
        .map(|verified| verified.manifest.content.ballot_design_digest_algorithm)
        .unwrap_or_default();

    ensure!(
        package_messaging.is_none()
            || (package.is_some() && design_algorithm == DesignDigestAlgorithm::V2),
        "portable messaging requires the same verified V2 package at event import"
    );

    let (zip_entries, spooled_entries, file_election_event_schema) =
        get_zip_entries(temp_file_path, &document_type).await?;

    let file_election_event_schema = configuration_package::project_parameters(
        file_election_event_schema,
        &zip_entries,
        package
            .as_ref()
            .map(|verified| verified.manifest.content.companion_events.as_slice()),
        member,
    )?;

    let is_importing_keys = zip_entries.iter().any(|(file_name, _)| {
        file_name.contains(&format!(
            "{}",
            EDocuments::PROTOCOL_MANAGER_KEYS.to_file_name()
        ))
    });

    // Regular exports with protocol-manager keys keep their old parsing path.
    // A scoped archive needs its inline dates checked before any event is created.
    let has_inline_schedule = if !is_importing_keys
        || zip_entries.iter().any(|(name, _)| {
            sequent_core::election_config::schedule_scope::ScheduleTarget::from_member_name(name)
                .is_some()
        }) {
        let schema: ImportElectionEventSchema = deserialize_str(&file_election_event_schema)?;
        if !is_importing_keys {
            ensure!(
                schema
                    .protocol_boards
                    .as_deref()
                    .unwrap_or_default()
                    .is_empty(),
                "Native protocol board import requires protocol manager keys"
            );
        }
        !schema
            .scheduled_events
            .as_deref()
            .unwrap_or_default()
            .is_empty()
    } else {
        false
    };
    let schedule_member = member
        .schedule_member(
            zip_entries.iter().map(|(name, _)| name.as_str()),
            package.is_some(),
            has_inline_schedule,
        )
        .map_err(configuration_package::schedule_rejection)?;

    let election_event_id_clone = election_event_id.clone();

    let file_election_event_schema =
        schema_with_tally_references(&file_election_event_schema, &zip_entries)?;

    let may_write_secret_attributes = object.may_write_secret_attributes;
    let secret_write_initiator = object.secret_write_initiator.clone();
    let privileges = object.privileges;
    let (election_event_schema, replacement_map, notes) = process_election_event_file(
        hasura_transaction,
        &document_type,
        &file_election_event_schema,
        object,
        election_event_id.clone(),
        tenant_id.clone(),
        is_importing_keys,
        design_algorithm,
        package_messaging,
        stored_external_id,
        display_name_suffix,
        localized_display_suffixes,
    )
    .await
    .map_err(|err| {
        // `context`, not `anyhow!`, so a rejection further down stays in the
        // chain for whoever reports the failure.
        let message = format!("Error processing election event file: {err}");
        err.context(message)
    })?;

    // Exports that carry the electoral logs with their identities replace the activity
    // logs file, which older exports carry alone.
    let electoral_log_files = (
        zip_entries
            .iter()
            .find(|(name, _)| name.contains(EDocuments::ELECTORAL_LOG_MANIFEST.to_file_name()))
            .map(|(_, contents)| contents),
        spooled_entries
            .iter()
            .find(|(name, _)| name.contains(EDocuments::ELECTORAL_LOG_RECORDS.to_file_name()))
            .map(|(_, file)| file),
    );
    let imports_electoral_log = match electoral_log_files {
        (Some(_), Some(_)) => true,
        (None, None) => false,
        // Only together do they replace the activity logs, so one alone is incomplete.
        (Some(_), None) => bail!("The export has the electoral-log manifest but not its records"),
        (None, Some(_)) => bail!("The export has the electoral-log records but not their manifest"),
    };

    // The census member the ERT companion's signed declaration names, if any.
    let declared_ert_census: Option<String> = package
        .as_deref()
        .and_then(|verified| configuration_package::declared_ert_census(&verified.manifest))
        .map(str::to_string);
    let mut census_imported = false;
    let mut publication_entries = Vec::new();
    // Zip file processing
    if document_type == "application/ezip" || matches_mime("zip", &document_type) {
        for (file_name, file_contents) in &zip_entries {
            info!("Importing file: {:?}", file_name);

            let mut cursor = Cursor::new(&file_contents[..]);

            if file_name.contains(EDocuments::ELECTORAL_LOG_MANIFEST.to_file_name()) {
                if let (Some(manifest), Some(records)) = electoral_log_files {
                    process_electoral_log_files(
                        hasura_transaction,
                        &tenant_id,
                        &election_event_id,
                        manifest,
                        records,
                    )
                    .await
                    .context("Failed to import the electoral log")?;
                }
            }

            if file_name.contains(&format!("{}", EDocuments::ACTIVITY_LOGS.to_file_name()))
                && !imports_electoral_log
            {
                let temp_file = spooled_entries
                    .get(file_name)
                    .with_context(|| format!("The activity logs {file_name} were not extracted"))?;
                process_activity_logs_file(
                    hasura_transaction,
                    temp_file,
                    &election_event_id,
                    &tenant_id,
                )
                .await
                .context("Failed to import activity logs")?;
            }

            // Each member reads only its own census: the official one for the
            // official event and its final test, the signed ERT census member
            // for the ERT event. Never the other's.
            if configuration_package::is_census_for(
                member,
                file_name,
                declared_ert_census.as_deref(),
            ) {
                census_imported = true;
                let mut temp_file = NamedTempFile::new()
                    .context("Failed to create activity logs temporary file")?;
                io::copy(&mut cursor, &mut temp_file)
                    .context("Failed to copy contents of activity logs to temporary file")?;
                temp_file.as_file_mut().rewind()?;
                let computed_sha256 =
                    crate::services::task_audit::file_sha256(temp_file.as_file_mut())?;
                temp_file.as_file_mut().rewind()?;

                // Keycloak commits inside, before it returns.
                let summary = process_voters_file(
                    &hasura_transaction,
                    &temp_file,
                    &file_name,
                    Some(election_event_schema.election_event.id.clone()),
                    election_event_schema.tenant_id.to_string(),
                    false,
                    may_write_secret_attributes,
                    secret_write_initiator.as_ref(),
                    privileges,
                )
                .await
                .context("Failed to import voters")?;

                if let Some(verified) = package.as_deref() {
                    certify_package_census(
                        hasura_transaction,
                        &election_event_schema.tenant_id.to_string(),
                        &election_event_schema.election_event.id,
                        importer_actor.as_ref(),
                        PackageCensus {
                            member,
                            manifest: &verified.manifest,
                            manifest_sha256: &verified.manifest_sha256,
                            document_id: &package_document_id,
                            file_name,
                            sha256: computed_sha256,
                            counts_by_area: summary.counts_by_area,
                        },
                    )
                    .await
                    .context("Failed to record the census receipt")?;
                }
            }

            if file_name.contains(&format!("{}", EDocuments::REPORTS.to_file_name())) {
                let mut temp_file =
                    NamedTempFile::new().context("Failed to create reports temporary file")?;
                io::copy(&mut cursor, &mut temp_file)
                    .context("Failed to copy contents of reports to temporary file")?;
                temp_file.as_file_mut().rewind()?;

                // Process the reports file
                process_reports_file(
                    &hasura_transaction,
                    &temp_file,
                    election_event_schema.tenant_id.to_string(),
                    Some(election_event_schema.election_event.id.clone()),
                    &replacement_map,
                )
                .await
                .context("Failed to import reports")?;
            }

            if file_name.contains(&format!("{}/", EDocuments::S3_FILES.to_file_name())) {
                let folder_path: Vec<_> = file_name.split("/").collect();
                // Skips the OS created files
                if folder_path[1] == EDocuments::VOTERS.to_file_name() {
                    continue;
                }

                process_s3_file(
                    &hasura_transaction,
                    &mut cursor,
                    &file_name,
                    Some(election_event_schema.election_event.id.clone()),
                    election_event_schema.tenant_id.to_string(),
                    replacement_map.clone(),
                    false,
                )
                .await
                .context("Failed to import S3 files")?;
            }
            if file_name.contains(&format!("{}/", EDocuments::IMAGES.to_file_name())) {
                process_s3_file(
                    &hasura_transaction,
                    &mut cursor,
                    &file_name,
                    None,
                    election_event_schema.tenant_id.to_string(),
                    replacement_map.clone(),
                    true,
                )
                .await
                .context("Failed to import S3 files")?;
            }

            if file_name.contains(&format!("{}", EDocuments::BULLETIN_BOARDS.to_file_name())) {
                let mut temp_file = NamedTempFile::new()
                    .context("Failed to create bulletin boards temporary file")?;

                io::copy(&mut cursor, &mut temp_file)
                    .context("Failed to copy contents of bulletin boards file to temporary file")?;
                temp_file.as_file_mut().rewind()?;
                import_bulletin_boards(
                    &election_event_schema.tenant_id.to_string(),
                    &election_event_schema.election_event.id,
                    temp_file,
                    replacement_map.clone(),
                    election_event_schema
                        .protocol_boards
                        .as_deref()
                        .unwrap_or_default(),
                )
                .await
                .context("Failed to import bulletin boards")?;
            }

            if schedule_member == Some(file_name.as_str()) {
                let mut temp_file = NamedTempFile::new()
                    .context("Failed to create scheduled events temporary file")?;

                io::copy(&mut cursor, &mut temp_file).context(
                    "Failed to copy contents of scheduled events file to temporary file",
                )?;
                temp_file.as_file_mut().rewind()?;

                import_scheduled_events(
                    hasura_transaction,
                    &election_event_schema.tenant_id.to_string(),
                    &election_event_schema.election_event.id,
                    temp_file,
                    replacement_map.clone(),
                )
                .await
                .with_context(|| "Error managing dates")?;
            }

            if file_name.contains(&format!("{}", EDocuments::PUBLICATIONS.to_file_name())) {
                publication_entries.push(file_contents);
            }
            if file_name.contains(&format!(
                "{}",
                EDocuments::ELECTION_EVENT_CONFIG.to_file_name()
            )) {
                let mut temp_file = NamedTempFile::new()
                    .context("Failed to create election event config temporary file")?;

                io::copy(&mut cursor, &mut temp_file).context(
                    "Failed to copy contents of election event config file to temporary file",
                )?;
                temp_file.as_file_mut().rewind()?;

                import_election_event_config_file(
                    hasura_transaction,
                    &election_event_schema.tenant_id.to_string(),
                    &election_event_schema.election_event.id,
                    temp_file,
                    replacement_map.clone(),
                )
                .await
                .with_context(|| "Error importing election event config file")?;
            }

            if file_name.contains(&format!(
                "{}",
                EDocuments::PROTOCOL_MANAGER_KEYS.to_file_name()
            )) {
                let mut temp_file = NamedTempFile::new()
                    .context("Failed to create protocol manager keys temporary file")?;

                io::copy(&mut cursor, &mut temp_file).context(
                    "Failed to copy contents of protocol manager keys file to temporary file",
                )?;
                temp_file.as_file_mut().rewind()?;
                import_protocol_manager_keys(
                    hasura_transaction,
                    &election_event_schema.tenant_id.to_string(),
                    &election_event_schema.election_event.id,
                    temp_file,
                    replacement_map.clone(),
                    election_event_schema
                        .protocol_boards
                        .as_deref()
                        .unwrap_or_default(),
                )
                .await
                // Keep the actionable cause when the import task records a
                // string error instead of the original anyhow chain.
                .map_err(|error| anyhow!("Failed to import protocol manager keys: {error:#}"))?;
            }

            if file_name.contains(&format!("{}/", EDocuments::TALLY.to_file_name())) {
                let mut temp_file = NamedTempFile::new()
                    .context("Failed to create ballot publications temporary file")?;

                io::copy(&mut cursor, &mut temp_file).context(
                    "Failed to copy contents of ballot publications file to temporary file",
                )?;
                temp_file.as_file_mut().rewind()?;
                let tally_file_name = file_name
                    .split("/")
                    .last()
                    .ok_or(anyhow!("Unexpected, tally without filename"))?
                    .split(".")
                    .next()
                    .ok_or(anyhow!("Unexpected tally without extension"))?;

                process_tally_file(
                    hasura_transaction,
                    &temp_file,
                    tally_file_name.to_string(),
                    &election_event_schema.tenant_id.to_string(),
                    &election_event_schema.election_event.id,
                    replacement_map.clone(),
                )
                .await
                .context("Failed to import tally_file")?;
            }

            let staff_issuers = file_name.contains(EDocuments::STAFF_ISSUERS.to_file_name());
            if staff_issuers || file_name.contains(EDocuments::CERTIFICATES.to_file_name()) {
                let pem_content = String::from_utf8(file_contents.clone())
                    .context("Failed to decode certificates PEM as UTF-8")?;
                let tenant_uuid = Uuid::parse_str(&election_event_schema.tenant_id)
                    .context("Invalid tenant_id in the imported bundle")?;
                let election_event_uuid = Uuid::parse_str(&election_event_schema.election_event.id)
                    .context("Failed to parse election event UUID")?;
                let pem_chunks = split_pem_bundle(&pem_content);
                if staff_issuers {
                    // Checked and logged as the Certificates settings import them.
                    let certificates =
                        parse_chain(&pem_chunks).context("Failed to parse the staff issuers")?;
                    let import = import_bundle_staff_issuers(
                        hasura_transaction,
                        tenant_uuid,
                        election_event_uuid,
                        &certificates,
                        importer.as_ref(),
                        Utc::now(),
                    )
                    .await
                    .context("Failed to import the staff issuers")?;
                    for error in &import.errors {
                        warn!("Staff issuer not imported: {error}");
                    }
                    continue;
                }
                for pem_chunk in pem_chunks {
                    let pem_chunk_owned = pem_chunk.clone();
                    let parsed = tokio::task::spawn_blocking(move || {
                        parse_certificate_pem(&pem_chunk_owned)
                    })
                    .await
                    .context("Failed to spawn blocking task for cert parsing")?
                    .context("Failed to parse certificate PEM")?;
                    let record = CertificateAuthorityRecord {
                        id: Uuid::new_v4(),
                        tenant_id: tenant_uuid,
                        election_event_id: election_event_uuid,
                        common_name: parsed.common_name,
                        subject: parsed.subject,
                        issuer_common_name: parsed.issuer_common_name,
                        issuer: parsed.issuer,
                        not_before: parsed.not_before,
                        not_after: parsed.not_after,
                        fingerprint_sha256: parsed.fingerprint_sha256,
                        serial_number: parsed.serial_number,
                        pem: parsed.pem,
                    };
                    insert_certificate_authority(hasura_transaction, record)
                        .await
                        .context("Failed to insert certificate authority")?;
                }
            }
        }
    };
    // The ERT event is imported with its own synthetic census or not at all:
    // never with the official roster, never with none.
    ensure!(
        census_imported
            || member
                != configuration_package::PackageMember::Companion(
                    sequent_core::election_config::companion::CompanionRole::Rehearsal
                ),
        "The ERT event's census member {} is not in the event zip; nothing was imported",
        declared_ert_census.as_deref().unwrap_or("(none declared)")
    );

    // Parent rows precede children; tally foreign keys have been imported above.
    if let Some(boards) = &election_event_schema.protocol_boards {
        for parent in [false, true] {
            for row in boards
                .iter()
                .filter(|row| row.parent_id.is_some() == parent)
            {
                if !parent {
                    protocol_board::SignedConfiguration::parse(&row.manager_message)?;
                } else {
                    let cfg = boards
                        .iter()
                        .find(|cfg| Some(&cfg.id) == row.parent_id.as_ref())
                        .context("missing imported DKG parent")?;
                    protocol_board::SignedBallots::parse(
                        &row.manager_message,
                        &protocol_board::SignedConfiguration::parse(&cfg.manager_message)?,
                    )?;
                }
                crate::postgres::protocol_board::insert_protocol_board(
                    hasura_transaction,
                    &crate::postgres::protocol_board::NewProtocolBoard {
                        id: Some(row.id.clone()),
                        tenant_id: row.tenant_id.clone(),
                        election_event_id: row.election_event_id.clone(),
                        parent_id: row.parent_id.clone(),
                        keys_ceremony_id: row.keys_ceremony_id.clone(),
                        tally_session_id: row.tally_session_id.clone(),
                        batch: row.batch,
                        name: row.name.clone(),
                        manager_message: row.manager_message.clone(),
                    },
                )
                .await?;
            }
        }
    }
    let election_keys_ceremonies: HashMap<&str, &str> = election_event_schema
        .elections
        .iter()
        .filter_map(|election| Some((election.id.as_str(), election.keys_ceremony_id.as_deref()?)))
        .collect();
    // Runs once the archive's boards are imported, before the publications
    // that depend on the verified keys.
    let election_public_keys = verify_imported_keys_ceremonies(
        hasura_transaction,
        &election_event_schema.tenant_id.to_string(),
        &election_event_schema.election_event.id,
        &election_keys_ceremonies,
    )
    .await?;

    for file_contents in publication_entries {
        let mut temp_file =
            NamedTempFile::new().context("Failed to create ballot publications temporary file")?;

        io::copy(&mut Cursor::new(&file_contents[..]), &mut temp_file)
            .context("Failed to copy contents of ballot publications file to temporary file")?;
        temp_file.as_file_mut().rewind()?;

        import_ballot_publications(
            hasura_transaction,
            &election_event_schema.tenant_id.to_string(),
            &election_event_schema.election_event.id,
            temp_file,
            replacement_map.clone(),
            &zip_entries,
            &election_public_keys,
        )
        .await
        .with_context(|| "Error importing publications")?;
    }

    if let Some(package) = package {
        configuration_package::record_as(
            hasura_transaction,
            &tenant_id,
            &election_event_id,
            &package,
            member,
        )
        .await?;
        if verified_cast_key {
            // Same transaction as the new event and verified revision. No
            // worker ever observes this request on preview or rollback.
            crate::services::cast_vote_seal::verified_publication::authorize_import(
                hasura_transaction,
                &tenant_id,
                &election_event_id,
                &package,
            )
            .await?;
        }
        configuration_package::log_import(
            hasura_transaction,
            &tenant_id,
            &election_event_id,
            &package,
            importer.as_ref(),
        )
        .await?;
    }

    // Match normal event creation, after the archive has restored its system
    // signing key and electoral log. Initializing earlier would either lack
    // that key or append before the archived log is restored.
    crate::services::monitoring::audit::initialize_new_event(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
    )
    .await
    .context("Failed to initialize the imported event's monitoring defaults")?;

    Ok(ImportedElectionEvent {
        notes,
        file_sha256,
        declared_sha256,
        counts: ImportedCounts::of(&election_event_schema),
    })
}

/// Drops each imported keys ceremony whose public key is not the one on its
/// board, and returns the verified public key of each election of
/// `election_keys_ceremonies` (election id to keys ceremony id) by election
/// id. An import whose tally sessions use a dropped ceremony is rejected.
/// Only the default ceremony and those of `election_keys_ceremonies` have a
/// board to compare with.
#[instrument(err, skip_all)]
pub async fn verify_imported_keys_ceremonies(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_keys_ceremonies: &HashMap<&str, &str>,
) -> Result<HashMap<String, String>> {
    let keys_ceremonies =
        keys_ceremony::get_keys_ceremonies(hasura_transaction, tenant_id, election_event_id)
            .await?;
    let election_keys_ceremony_ids: HashSet<&str> =
        election_keys_ceremonies.values().copied().collect();

    let tally_keys_ceremony_ids: HashSet<String> = get_tally_sessions_by_election_event_id(
        hasura_transaction,
        tenant_id,
        election_event_id,
        false,
    )
    .await?
    .into_iter()
    .map(|tally_session| tally_session.keys_ceremony_id)
    .collect();

    let mut ceremony_public_keys = HashMap::new();
    for keys_ceremony in &keys_ceremonies {
        let has_board = keys_ceremony.is_default()
            || election_keys_ceremony_ids.contains(keys_ceremony.id.as_str());
        let state = if has_board {
            verify_keys_ceremony_public_key(
                hasura_transaction,
                tenant_id,
                election_event_id,
                keys_ceremony,
            )
            .await?
        } else {
            ceremony_public_key_state(keys_ceremony, None)
        };
        match state {
            CeremonyPublicKeyState::NoPublicKey => {}
            CeremonyPublicKeyState::OnBoard(public_key) => {
                ceremony_public_keys.insert(keys_ceremony.id.clone(), public_key);
            }
            CeremonyPublicKeyState::NotOnBoard => {
                ensure!(
                    !tally_keys_ceremony_ids.contains(&keys_ceremony.id),
                    "Keys ceremony {} reports a public key that is not on its board and is used by an imported tally session",
                    keys_ceremony.id
                );
                warn!(
                    keys_ceremony_id = keys_ceremony.id,
                    "Leaving out the imported keys ceremony: its public key is not on its board"
                );
                clear_election_keys_ceremony(
                    hasura_transaction,
                    tenant_id,
                    election_event_id,
                    &keys_ceremony.id,
                )
                .await?;
                keys_ceremony::delete_keys_ceremony(
                    hasura_transaction,
                    tenant_id,
                    election_event_id,
                    &keys_ceremony.id,
                )
                .await?;
            }
        }
    }

    Ok(election_public_keys(
        election_keys_ceremonies,
        &ceremony_public_keys,
    ))
}

/// The public key of each election's keys ceremony, by election id, for the
/// elections whose ceremony has a verified one in `ceremony_public_keys`.
fn election_public_keys(
    election_keys_ceremonies: &HashMap<&str, &str>,
    ceremony_public_keys: &HashMap<String, String>,
) -> HashMap<String, String> {
    election_keys_ceremonies
        .iter()
        .filter_map(|(election_id, keys_ceremony_id)| {
            let public_key = ceremony_public_keys.get(*keys_ceremony_id)?;
            Some((election_id.to_string(), public_key.clone()))
        })
        .collect()
}

#[instrument(err, skip_all)]
pub async fn manage_dates(
    data: &ImportElectionEventSchema,
    hasura_transaction: &Transaction<'_>,
) -> Result<()> {
    let Some(scheduled_events) = data.scheduled_events.clone() else {
        return Ok(());
    };

    for scheduled_event in scheduled_events {
        let Some(
            processor @ (EventProcessors::START_VOTING_PERIOD | EventProcessors::END_VOTING_PERIOD),
        ) = scheduled_event.event_processor
        else {
            continue;
        };
        let payload: ManageElectionDatePayload = serde_json::from_value(
            scheduled_event
                .event_payload
                .unwrap_or_else(|| serde_json::json!({})),
        )?;
        if scheduled_event.tenant_id.as_deref() != Some(data.tenant_id.to_string().as_str())
            || scheduled_event.election_event_id.as_deref() != Some(data.election_event.id.as_str())
            || scheduled_event.task_id.as_deref()
                != Some(
                    generate_manage_date_task_name(
                        &data.tenant_id.to_string(),
                        &data.election_event.id,
                        payload.election_id.as_deref(),
                        &processor,
                    )
                    .as_str(),
                )
        {
            continue;
        }
        if payload
            .election_id
            .as_ref()
            .is_some_and(|id| !data.elections.iter().any(|election| &election.id == id))
        {
            continue;
        }
        // The wall time and its zone come along with the instant. A date
        // without an offset is recomputed from them, or refused.
        let Some(cron_config) = scheduled_event
            .cron_config
            .filter(|config| config.scheduled_date.is_some())
        else {
            continue;
        };
        let cron_config = crate::services::schedule_csv::checked_import_cron_config(cron_config)
            .with_context(|| format!("Scheduled event {}", scheduled_event.id))?;
        maybe_create_scheduled_event(
            hasura_transaction,
            &data.tenant_id.to_string(),
            &data.election_event.id,
            processor,
            cron_config,
            payload.election_id.as_deref(),
            payload.voting_channels,
        )
        .await?;
    }

    Ok(())
}

#[instrument(err, skip_all)]
pub async fn maybe_create_scheduled_event(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    event_processor: EventProcessors,
    cron_config: CronConfig,
    election_id: Option<&str>,
    voting_channels: Option<Vec<sequent_core::ballot::VotingStatusChannel>>,
) -> Result<()> {
    let start_task_id =
        generate_manage_date_task_name(tenant_id, election_event_id, election_id, &event_processor);
    let payload = ManageElectionDatePayload {
        election_id: election_id.map(str::to_string),
        voting_channels,
    };
    let cron_config = CronConfig {
        cron: None,
        ..cron_config
    };
    insert_scheduled_event(
        hasura_transaction,
        tenant_id,
        election_event_id,
        event_processor,
        &start_task_id,
        cron_config,
        serde_json::to_value(payload)?,
    )
    .await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;

    #[test]
    fn stages_long_archive_assets_with_their_original_media_type() -> Result<()> {
        let basename = format!(
            "document_00000000-0000-4000-8000-000000000000_candidate-photo-{}",
            "a".repeat(64)
        );
        let cases = [
            (format!("images/{basename}.png"), "image/png"),
            (
                format!("export_S3_files/support/{basename}.pdf"),
                "application/pdf",
            ),
        ];
        let contents = b"asset contents";

        for (file_name, expected_media_type) in cases {
            let (staged, media_type) = stage_import_asset(&file_name, &mut contents.as_slice())?;

            assert_eq!(media_type, expected_media_type);
            assert_eq!(std::fs::read(staged.path())?, contents);
            assert!(!staged.path().to_string_lossy().contains(&basename));
        }
        Ok(())
    }

    #[test]
    fn rejects_archive_assets_without_an_extension_before_copying() {
        let mut contents = b"unread asset contents".as_slice();

        let error = stage_import_asset("images/asset", &mut contents).unwrap_err();

        assert_eq!(
            error.to_string(),
            "Imported asset is missing its file extension"
        );
        assert_eq!(contents, b"unread asset contents");
    }

    #[test]
    fn imported_event_realms_do_not_reenable_raw_network_logging() {
        let raw = RealmRepresentation {
            events_listeners: Some(vec!["jboss-logging".into()]),
            events_enabled: Some(true),
            admin_events_enabled: Some(true),
            admin_events_details_enabled: Some(true),
            ..Default::default()
        };
        // An import needs a template with a readable user profile to check
        // the uploaded permissions against, so use the shipped one.
        let template: RealmRepresentation = serde_json::from_str(include_str!(
            "../../../../../.devcontainer/keycloak/import/tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5-event-33f18502-a67c-4853-8333-a58630663559.json"
        ))
        .unwrap();
        let clean =
            sanitize_imported_event_realm(&raw, &template, ImportedRealmReconciliation::default())
                .unwrap();
        assert_eq!(
            clean.events_listeners,
            Some(vec!["custom-event-listener".into()])
        );
        // The confirmed leak is the independent process logger. Preserve
        // explicitly configured audit-store policy and other realm settings.
        assert_eq!(clean.events_enabled, Some(true));
        assert_eq!(clean.admin_events_enabled, Some(true));
        assert_eq!(clean.admin_events_details_enabled, Some(true));
    }

    #[test]
    fn shipped_event_realm_uses_only_private_authentication_capture() {
        let realm: RealmRepresentation = serde_json::from_str(include_str!(
            "../../../../../.devcontainer/keycloak/import/tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5-event-33f18502-a67c-4853-8333-a58630663559.json"
        )).unwrap();
        assert_eq!(
            realm.events_listeners,
            Some(vec!["custom-event-listener".into()])
        );
        assert_eq!(realm.events_enabled, Some(false));
        assert_eq!(realm.admin_events_enabled, Some(true));
        assert_eq!(realm.admin_events_details_enabled, Some(false));
    }

    const TENANT: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
    const EVENT: &str = "e0000000-0000-5000-8000-000000000000";

    #[tokio::test]
    async fn files_that_grow_with_the_electoral_log_are_extracted_to_disk() -> Result<()> {
        let zip_file = NamedTempFile::new()?;
        let mut writer = zip::ZipWriter::new(zip_file.reopen()?);
        let options: zip::write::FileOptions<()> = zip::write::FileOptions::default();
        let records = format!(
            "{}-{EVENT}.jsonl",
            EDocuments::ELECTORAL_LOG_RECORDS.to_file_name()
        );
        let activity = format!("{}-{EVENT}.csv", EDocuments::ACTIVITY_LOGS.to_file_name());
        let manifest = format!(
            "{}-{EVENT}.json",
            EDocuments::ELECTORAL_LOG_MANIFEST.to_file_name()
        );
        for (name, contents) in [
            (
                format!("{}-{EVENT}.json", EDocuments::ELECTION_EVENT.to_file_name()),
                "{}",
            ),
            (records.clone(), "{\"line\":1}\n{\"line\":2}\n"),
            (activity.clone(), "id,data\n"),
            (manifest.clone(), "{\"logs\":[]}"),
        ] {
            writer.start_file(name, options)?;
            writer.write_all(contents.as_bytes())?;
        }
        writer.finish()?;

        let (files, spooled, schema) = get_zip_entries(zip_file, "application/zip").await?;
        assert_eq!(schema, "{}");
        let listed = |name: &str| files.iter().find(|(file, _)| file == name).map(|(_, c)| c);
        assert_eq!(
            listed(&manifest).map(Vec::as_slice),
            Some(&b"{\"logs\":[]}"[..])
        );
        for (name, contents) in [
            (&records, "{\"line\":1}\n{\"line\":2}\n"),
            (&activity, "id,data\n"),
        ] {
            assert_eq!(listed(name).map(Vec::len), Some(0), "{name}");
            let mut read = String::new();
            spooled
                .get(name)
                .with_context(|| format!("{name} was not extracted"))?
                .reopen()?
                .read_to_string(&mut read)?;
            assert_eq!(read, contents);
        }
        assert_eq!(spooled.len(), 2);
        Ok(())
    }

    /// A bundle that deserializes and is fatally invalid: its contest points at an
    /// election that is not in it.
    ///
    /// Deliberately not a sound one — a sound bundle belongs in `election_config`'s
    /// fixtures, shared by both callers rather than copied here.
    fn a_bundle_with_a_dangling_election() -> String {
        serde_json::json!({
            "tenant_id": TENANT,
            "keycloak_event_realm": null,
            "election_event": {
                "id": EVENT,
                "tenant_id": TENANT,
                "is_archived": false,
                "encryption_protocol": "RSA256"
            },
            "elections": [{
                "id": "e1000000-0000-5000-8000-000000000000",
                "tenant_id": TENANT,
                "election_event_id": EVENT,
                "external_id": "officers"
            }],
            "contests": [{
                "id": "c1000000-0000-5000-8000-000000000000",
                "tenant_id": TENANT,
                "election_event_id": EVENT,
                "election_id": "e9000000-0000-5000-8000-000000000000",
                "external_id": "president",
                "min_votes": 0,
                "max_votes": 1,
                "winning_candidates_num": 1,
                "voting_type": "non-preferential",
                "counting_algorithm": "plurality-at-large"
            }],
            "candidates": [],
            "areas": [],
            "area_contests": [],
            "scheduled_events": null,
            "reports": [],
            "keys_ceremonies": [],
            "applications": []
        })
        .to_string()
    }

    /// The import refuses a bundle the shared rules call fatal, and says why.
    ///
    /// The integration boundary rather than the rule: `election_config`'s own suite
    /// covers what counts as a problem.
    #[tokio::test]
    async fn a_fatal_bundle_does_not_import() {
        std::env::set_var(ENV_VAR_APP_VERSION, DEV_APP_VERSION);

        let outcome = get_election_event_schema(
            &a_bundle_with_a_dangling_election(),
            None,
            TENANT.to_string(),
        )
        .await;

        let error =
            outcome.expect_err("a contest pointing at a missing election should not import");
        // The structured reasons travel with it, for the Admin Portal to translate.
        let problems = crate::services::import::rejection::problems_of(&error)
            .expect("a rejected bundle carries its problems");
        assert!(
            problems
                .iter()
                .any(|problem| problem.id.as_deref() == Some("contest.election-missing")),
            "{problems:?}"
        );
        let error = error.to_string();
        assert!(
            error.contains("cannot be imported"),
            "unexpected message: {error}"
        );
        assert!(
            error.contains("contests[0].election_id"),
            "unexpected message: {error}"
        );
    }

    /// A file that is not JSON is refused with a reason the Admin Portal can say.
    #[tokio::test]
    async fn a_file_that_is_not_json_is_a_named_problem() {
        std::env::set_var(ENV_VAR_APP_VERSION, DEV_APP_VERSION);

        let error = get_election_event_schema("not json", None, TENANT.to_string())
            .await
            .expect_err("text that is not JSON should not import");
        assert!(error
            .to_string()
            .contains("Failed to parse import data as JSON"));
        let problems = crate::services::import::rejection::problems_of(&error)
            .expect("an unreadable file carries its problem");
        assert_eq!(problems[0].id.as_deref(), Some("file.not-json"));
    }

    /// And a bundle with no fatal problems gets through this gate.
    ///
    /// The same bundle with its one fault repaired, so the pair says which fault the
    /// refusal was about.
    #[tokio::test]
    async fn a_bundle_whose_fault_is_fixed_gets_through() {
        std::env::set_var(ENV_VAR_APP_VERSION, DEV_APP_VERSION);

        let mut bundle: serde_json::Value =
            serde_json::from_str(&a_bundle_with_a_dangling_election()).expect("the fixture parses");
        bundle["contests"][0]["election_id"] =
            serde_json::json!("e1000000-0000-5000-8000-000000000000");

        let (_schema, ids, _) =
            get_election_event_schema(&bundle.to_string(), None, TENANT.to_string())
                .await
                .expect("a bundle with no fatal problems should get past validation");

        assert!(!ids.is_empty());
    }

    /// meta#14760: the import's version policy, against a stated platform
    /// version (no process-wide `APP_VERSION`). A different major, older or
    /// newer, imports with a warning that does not claim compatibility;
    /// everything else the strict check refuses still refuses; and a different
    /// major never excuses a fatal problem found after it.
    fn a_sound_bundle(version: Option<&str>) -> String {
        let mut bundle: serde_json::Value =
            serde_json::from_str(&a_bundle_with_a_dangling_election()).expect("the fixture parses");
        bundle["contests"][0]["election_id"] =
            serde_json::json!("e1000000-0000-5000-8000-000000000000");
        match version {
            Some(version) => bundle["version"] = serde_json::json!(version),
            None => {
                bundle.as_object_mut().expect("an object").remove("version");
            }
        }
        bundle.to_string()
    }

    #[tokio::test]
    async fn a_different_major_imports_with_a_warning() {
        for (found, platform) in [("v10.0.0", "v11.0.0-rc.10"), ("v12.0.0", "v11.0.0")] {
            let (_schema, _ids, warnings) = read_election_event_schema(
                &a_sound_bundle(Some(found)),
                None,
                TENANT.to_string(),
                platform,
            )
            .await
            .unwrap_or_else(|error| panic!("{found} on {platform} must import: {error:#}"));
            assert_eq!(warnings.len(), 1, "{warnings:?}");
            let warning = &warnings[0];
            assert_eq!(warning.id.as_deref(), Some("file.version-major-mismatch"));
            assert_eq!(warning.severity, election_config::Severity::Warning);
            assert_eq!(
                warning.details.get("found").map(String::as_str),
                Some(found)
            );
            assert!(warning.message.contains("does not block the import"));
            assert!(warning.message.contains("may not be imported"));
            assert!(!warning.message.contains("compatible"));
            assert!(!warning.message.contains("imported anyway"));
        }
        // No version at all is the historical 9.0.0: also another major.
        let (_, _, warnings) =
            read_election_event_schema(&a_sound_bundle(None), None, TENANT.to_string(), "v11.0.0")
                .await
                .expect("a version-less export imports");
        assert_eq!(
            warnings[0].details.get("found").map(String::as_str),
            Some("9.0.0")
        );
    }

    #[tokio::test]
    async fn the_same_major_imports_without_a_warning() {
        let (_, _, warnings) = read_election_event_schema(
            &a_sound_bundle(Some("v11.0.0")),
            None,
            TENANT.to_string(),
            "v11.0.0-rc.10",
        )
        .await
        .expect("the same major imports");
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[tokio::test]
    async fn what_is_not_a_major_mismatch_is_still_refused() {
        for (found, platform) in [
            ("v11.2.0", "v11.0.0"),
            ("dev", "v11.0.0"),
            ("not-a-version", "v11.0.0"),
            ("v12.bad.0", "v11.0.0"),
        ] {
            let error = read_election_event_schema(
                &a_sound_bundle(Some(found)),
                None,
                TENANT.to_string(),
                platform,
            )
            .await
            .expect_err("still refused");
            assert_eq!(
                problem_id(&error).as_deref(),
                Some("file.version-incompatible"),
                "{found} on {platform}"
            );
        }
    }

    #[tokio::test]
    async fn a_different_major_does_not_excuse_a_fatal_problem() {
        let mut dangling: serde_json::Value =
            serde_json::from_str(&a_bundle_with_a_dangling_election()).expect("the fixture parses");
        dangling["version"] = serde_json::json!("v10.0.0");
        let error =
            read_election_event_schema(&dangling.to_string(), None, TENANT.to_string(), "v11.0.0")
                .await
                .expect_err("a dangling reference is still fatal");
        assert_ne!(
            problem_id(&error).as_deref(),
            Some("file.version-incompatible")
        );

        let mut unreadable: serde_json::Value =
            serde_json::from_str(&a_sound_bundle(Some("v10.0.0"))).expect("parses");
        unreadable["elections"] = serde_json::json!("not a list");
        let error = read_election_event_schema(
            &unreadable.to_string(),
            None,
            TENANT.to_string(),
            "v11.0.0",
        )
        .await
        .expect_err("a schema error is still fatal");
        assert_eq!(problem_id(&error).as_deref(), Some("file.not-a-bundle"));

        // A masked integration secret is still refused, whatever the version.
        let mut masked: serde_json::Value =
            serde_json::from_str(&a_sound_bundle(Some("v10.0.0"))).expect("parses");
        masked["keycloak_event_realm"] = serde_json::json!({
            "authenticationFlows": [{"authenticationExecutions": [
                {"authenticator": "scanovate-authenticator",
                 "authenticatorConfig": "scanovate-registration"}]}],
            "authenticatorConfig": [{"alias": "scanovate-registration", "config": {
                "liveness-url": "https://liveness.example.test/callback",
                "liveness-secret": "**********"}}]
        });
        let error =
            read_election_event_schema(&masked.to_string(), None, TENANT.to_string(), "v11.0.0")
                .await
                .expect_err("a masked secret is still refused");
        assert_eq!(
            problem_id(&error).as_deref(),
            Some("file.masked-integration-secret")
        );
    }

    /// meta#14666: a bundle whose realm holds Keycloak's export placeholder as
    /// the Scanovate secret is refused before anything is installed, naming
    /// the configuration; the same bundle with a real secret gets through
    /// with that secret unchanged.
    #[tokio::test]
    async fn a_masked_scanovate_secret_does_not_import() {
        std::env::set_var(ENV_VAR_APP_VERSION, DEV_APP_VERSION);
        // Synthetic values only.
        let with_secret = |secret: &str| {
            let mut bundle: serde_json::Value =
                serde_json::from_str(&a_bundle_with_a_dangling_election())
                    .expect("the fixture parses");
            bundle["contests"][0]["election_id"] =
                serde_json::json!("e1000000-0000-5000-8000-000000000000");
            bundle["keycloak_event_realm"] = serde_json::json!({
                "authenticationFlows": [{"authenticationExecutions": [
                    {"authenticator": "scanovate-authenticator",
                     "authenticatorConfig": "scanovate-registration"}]}],
                "authenticatorConfig": [{"alias": "scanovate-registration", "config": {
                    "liveness-url": "https://liveness.example.test/callback",
                    "liveness-secret": secret}}]
            });
            bundle.to_string()
        };

        let error = get_election_event_schema(&with_secret("**********"), None, TENANT.to_string())
            .await
            .expect_err("a masked Scanovate secret must not be installed");
        assert_eq!(
            problem_id(&error).as_deref(),
            Some("file.masked-integration-secret")
        );
        let problems = crate::services::import::rejection::problems_of(&error).unwrap();
        assert_eq!(
            problems[0].details.get("config").map(String::as_str),
            Some("scanovate-registration")
        );
        assert_eq!(
            problems[0].details.get("key").map(String::as_str),
            Some("liveness-secret")
        );
        // The refusal names the configuration and setting, never a value.
        let shown = format!("{error:#} {problems:?}");
        assert!(!shown.contains("liveness.example.test"));

        let secret = "synthetic-liveness-secret-imported";
        let (schema, _, _) =
            get_election_event_schema(&with_secret(secret), None, TENANT.to_string())
                .await
                .expect("a real secret imports");
        let realm = schema.keycloak_event_realm.expect("the realm travels");
        assert_eq!(
            realm["authenticatorConfig"][0]["config"]["liveness-secret"],
            secret
        );
    }

    /// Keycloak masks, besides secrets, the settings the exporting server's
    /// Scanovate authenticator does not declare. Installed as text, a masked
    /// `page-languages` stopped every capture ("Scanovate configuration
    /// invalid: component=capture"). They are left out, with a warning that
    /// names them, and everything else in the configuration is unchanged.
    #[tokio::test]
    async fn masked_scanovate_settings_other_than_the_secret_are_left_out() {
        std::env::set_var(ENV_VAR_APP_VERSION, DEV_APP_VERSION);
        // Synthetic values only.
        let mut bundle: serde_json::Value =
            serde_json::from_str(&a_bundle_with_a_dangling_election()).expect("the fixture parses");
        bundle["contests"][0]["election_id"] =
            serde_json::json!("e1000000-0000-5000-8000-000000000000");
        bundle["keycloak_event_realm"] = serde_json::json!({
            "authenticationFlows": [{"authenticationExecutions": [
                {"authenticator": "scanovate-authenticator",
                 "authenticatorConfig": "scanovate-registration"}]}],
            "authenticatorConfig": [{"alias": "scanovate-registration", "config": {
                "liveness-url": "https://liveness.example.test/callback",
                "liveness-secret": "synthetic-liveness-secret-imported",
                "max-attempts": "5",
                "page-languages": "**********",
                "ocr-url": "**********",
                "capture-sides": "**********"}}]
        });

        let (schema, _, warnings) =
            get_election_event_schema(&bundle.to_string(), None, TENANT.to_string())
                .await
                .expect("masked settings other than the secret do not stop the import");
        let realm = schema.keycloak_event_realm.expect("the realm travels");
        assert_eq!(
            realm["authenticatorConfig"][0]["config"],
            serde_json::json!({
                "liveness-url": "https://liveness.example.test/callback",
                "liveness-secret": "synthetic-liveness-secret-imported",
                "max-attempts": "5"})
        );
        let warning = warnings
            .iter()
            .find(|problem| problem.id.as_deref() == Some("file.masked-scanovate-settings"))
            .expect("the operator is told");
        assert_eq!(
            warning.details.get("config").map(String::as_str),
            Some("scanovate-registration")
        );
        assert_eq!(
            warning.details.get("settings").map(String::as_str),
            Some("capture-sides, ocr-url, page-languages")
        );
    }

    /// An export from before names moved into `presentation` keeps them.
    #[tokio::test]
    async fn an_old_export_keeps_its_names() {
        std::env::set_var(ENV_VAR_APP_VERSION, DEV_APP_VERSION);

        let mut bundle: serde_json::Value =
            serde_json::from_str(&a_bundle_with_a_dangling_election()).expect("the fixture parses");
        bundle["contests"][0]["election_id"] =
            serde_json::json!("e1000000-0000-5000-8000-000000000000");
        bundle["election_event"]["name"] = serde_json::json!("Old event");
        bundle["elections"][0]["name"] = serde_json::json!("Old election");
        bundle["contests"][0]["name"] = serde_json::json!("Old contest");

        let (schema, _, _) =
            get_election_event_schema(&bundle.to_string(), None, TENANT.to_string())
                .await
                .expect("an old export imports");

        let name = |presentation: &Option<serde_json::Value>| {
            presentation.as_ref().expect("a presentation")["i18n"]["en"]["name"].clone()
        };
        assert_eq!(name(&schema.election_event.presentation), "Old event");
        assert_eq!(name(&schema.elections[0].presentation), "Old election");
        assert_eq!(name(&schema.contests[0].presentation), "Old contest");
    }

    fn problem_id(error: &anyhow::Error) -> Option<String> {
        crate::services::import::rejection::problems_of(error)
            .and_then(|problems| problems.first().and_then(|problem| problem.id.clone()))
    }

    fn a_file_holding(bytes: &[u8]) -> NamedTempFile {
        let mut file = NamedTempFile::new().expect("a temp file");
        file.write_all(bytes).expect("the bytes are written");
        file
    }

    fn a_zip_of(members: &[(&str, &[u8])]) -> NamedTempFile {
        let mut buffer = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buffer);
            for (name, bytes) in members {
                zip.start_file(*name, zip::write::SimpleFileOptions::default())
                    .expect("a member starts");
                zip.write_all(bytes).expect("a member is written");
            }
            zip.finish().expect("the archive closes");
        }
        a_file_holding(buffer.get_ref())
    }

    /// Bytes that are not a zip, a zip with no election event in it, and a member
    /// that is not text are all the archive being unreadable, and say so by name.
    #[tokio::test]
    async fn an_archive_that_cannot_be_read_is_a_named_problem() {
        let schema = format!("{}.json", EDocuments::ELECTION_EVENT.to_file_name());
        for (case, file) in [
            ("not a zip", a_file_holding(b"not a zip")),
            ("no election event", a_zip_of(&[("notes.txt", b"hello")])),
            (
                "not text",
                a_zip_of(&[(schema.as_str(), &[0xff, 0xfe, 0xfd])]),
            ),
        ] {
            let error = get_zip_entries(file, "application/zip")
                .await
                .expect_err(case);
            assert_eq!(
                problem_id(&error).as_deref(),
                Some("file.unreadable-archive"),
                "{case}: {error:?}"
            );
        }
    }

    /// A plain file that is not text cannot be a JSON election event.
    #[tokio::test]
    async fn a_plain_file_that_is_not_text_is_not_json() {
        let error = get_zip_entries(a_file_holding(&[0xff, 0xfe, 0xfd]), "application/json")
            .await
            .expect_err("bytes that are not text should not read as JSON");
        assert_eq!(problem_id(&error).as_deref(), Some("file.not-json"));
    }

    /// A zip with its election event in it reads, the event apart from the rest.
    #[tokio::test]
    async fn a_readable_archive_gives_its_event_and_members() {
        let schema = format!("{}.json", EDocuments::ELECTION_EVENT.to_file_name());
        let file = a_zip_of(&[(schema.as_str(), b"{}"), ("notes.txt", b"hello")]);
        let (entries, spooled, event) = get_zip_entries(file, "application/zip")
            .await
            .expect("a readable archive reads");
        assert_eq!(event, "{}");
        assert_eq!(entries, vec![("notes.txt".to_string(), b"hello".to_vec())]);
        assert!(spooled.is_empty());
    }

    #[tokio::test]
    async fn the_importer_routes_only_its_signed_events_schedule() {
        use configuration_package::PackageMember::{Companion, Official, Standalone};
        use sequent_core::election_config::companion::CompanionRole::{FinalTest, Rehearsal};
        const ID: &str = "01010101-0101-4101-8101-010101010101";
        let names = ["live", "ert", "ftl"].map(|role| format!("scoped_dates_{role}-{ID}.csv"));
        let entries_for = |legacy: bool| {
            if legacy {
                a_zip_of(&[
                    ("export_election_event-e1.json", b"{}"),
                    ("export_scheduled_events-e1.csv", b"shared"),
                ])
            } else {
                // Archive order is deliberately not target order.
                a_zip_of(&[
                    ("export_election_event-e1.json", b"{}"),
                    (&names[1], b"rehearsal only"),
                    (&names[2], b"final test only"),
                    (&names[0], b"live only"),
                ])
            }
        };
        let (entries, _, _) = get_zip_entries(entries_for(false), "application/zip")
            .await
            .unwrap();
        for (member, expected) in [
            (Official, &b"live only"[..]),
            (Standalone, b"live only"),
            (Companion(Rehearsal), b"rehearsal only"),
            (Companion(FinalTest), b"final test only"),
        ] {
            let name = member
                .schedule_member(entries.iter().map(|(s, _)| s.as_str()), true, false)
                .unwrap()
                .expect("selected scoped member");
            assert_eq!(
                entries
                    .iter()
                    .find(|(s, _)| s == name)
                    .unwrap()
                    .1
                    .as_slice(),
                expected
            );
        }
        assert!(Standalone
            .schedule_member(entries.iter().map(|(s, _)| s.as_str()), false, false)
            .is_err());
        let (legacy, _, _) = get_zip_entries(entries_for(true), "application/zip")
            .await
            .unwrap();
        for member in [
            Standalone,
            Official,
            Companion(Rehearsal),
            Companion(FinalTest),
        ] {
            assert_eq!(
                member
                    .schedule_member(legacy.iter().map(|(s, _)| s.as_str()), true, false)
                    .unwrap(),
                Some("export_scheduled_events-e1.csv")
            );
        }
        assert_eq!(
            Standalone
                .schedule_member(legacy.iter().map(|(s, _)| s.as_str()), false, false)
                .unwrap(),
            Some("export_scheduled_events-e1.csv")
        );
    }

    #[test]
    fn tally_csv_references_are_remapped_without_invalidating_event_json() {
        let event_id = "10101010-1010-4010-8010-101010101010";
        let result_id = "20202020-2020-4020-8020-202020202020";
        let row_id = "30303030-3030-4030-8030-303030303030";
        let schema = serde_json::json!({"id": event_id}).to_string();
        let members = vec![
            (
                format!("{}/results_event.csv", EDocuments::TALLY.to_file_name()),
                format!("id,event_id\n{result_id},{event_id}\n").into_bytes(),
            ),
            (
                format!("{}/results_contest.csv", EDocuments::TALLY.to_file_name()),
                format!("id,result_id\n{row_id},{result_id}\n").into_bytes(),
            ),
        ];
        let combined = schema_with_tally_references(&schema, &members).unwrap();
        let valid: Value = serde_json::from_str(&combined).unwrap();
        assert_eq!(valid["id"], event_id);
        let (remapped, replacements) = replace_realm_ids(&combined, vec![], None, None).unwrap();
        let remapped: Value = serde_json::from_str(&remapped).unwrap();
        assert_eq!(remapped["id"], replacements[event_id]);
        for id in [event_id, result_id, row_id] {
            assert_ne!(replacements[id], id);
            assert!(Uuid::parse_str(&replacements[id]).is_ok());
        }
        assert_eq!(schema_with_tally_references(&schema, &[]).unwrap(), schema);
    }

    /// Native archives contain manager keys; plaintext must have request-owned storage.
    #[tokio::test]
    async fn decrypted_archives_use_private_owned_files_and_leave_no_plaintext() {
        let directory = tempfile::tempdir().unwrap();
        let password = "synthetic-native-archive-password";
        let encrypted = |contents: &[u8]| {
            let mut plain = NamedTempFile::new_in(directory.path()).unwrap();
            plain.write_all(contents).unwrap();
            let cipher = NamedTempFile::new_in(directory.path()).unwrap();
            crate::services::consolidation::aes_256_cbc_encrypt::encrypt_file_aes_256_cbc(
                plain.path().to_str().unwrap(),
                cipher.path().to_str().unwrap(),
                password,
            )
            .unwrap();
            cipher
        };
        let first = decrypt_document(Some(password.into()), encrypted(b"first native manager"))
            .await
            .unwrap();
        assert_eq!(first.path().parent().unwrap(), directory.path());
        let second = decrypt_document(Some(password.into()), encrypted(b"second native manager"))
            .await
            .unwrap();
        assert_ne!(first.path(), second.path());
        assert_eq!(fs::read(first.path()).unwrap(), b"first native manager");
        assert_eq!(fs::read(second.path()).unwrap(), b"second native manager");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                first.path().metadata().unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        drop((first, second));
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
        // Force a trailing partial ciphertext block after valid blocks have been
        // decrypted. A wrong key with CBC can produce valid padding by chance.
        let truncated = encrypted(&[b'x'; 64]);
        let length = truncated.as_file().metadata().unwrap().len();
        truncated.as_file().set_len(length - 1).unwrap();
        let error = decrypt_document(Some(password.into()), truncated)
            .await
            .unwrap_err();
        assert_eq!(problem_id(&error).as_deref(), Some("file.cannot-decrypt"));
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    /// A file that does not decrypt with the password given names the password.
    #[tokio::test]
    async fn a_file_that_does_not_decrypt_is_a_named_problem() {
        let error = decrypt_document(Some("wrong".to_string()), a_file_holding(b"plain"))
            .await
            .expect_err("a file that was never encrypted does not decrypt");
        assert_eq!(problem_id(&error).as_deref(), Some("file.cannot-decrypt"));
    }

    /// With no password there is nothing to decrypt, and the file is untouched.
    #[tokio::test]
    async fn no_password_leaves_the_file_as_it_is() {
        let file = decrypt_document(None, a_file_holding(b"plain"))
            .await
            .expect("no password, no decryption");
        assert_eq!(fs::read(file.path()).unwrap(), b"plain");
    }

    #[test]
    fn an_election_gets_the_verified_public_key_of_its_keys_ceremony() {
        let election_keys_ceremonies = HashMap::from([
            ("verified-election", "verified-ceremony"),
            ("other-verified-election", "verified-ceremony"),
            ("left-out-election", "left-out-ceremony"),
        ]);
        let ceremony_public_keys =
            HashMap::from([("verified-ceremony".to_string(), "public-key".to_string())]);

        assert_eq!(
            election_public_keys(&election_keys_ceremonies, &ceremony_public_keys),
            HashMap::from([
                ("verified-election".to_string(), "public-key".to_string()),
                (
                    "other-verified-election".to_string(),
                    "public-key".to_string()
                ),
            ])
        );
    }

    #[test]
    fn no_election_gets_a_public_key_without_verified_keys_ceremonies() {
        let election_keys_ceremonies = HashMap::from([("election", "ceremony")]);

        assert!(election_public_keys(&election_keys_ceremonies, &HashMap::new()).is_empty());
        assert!(election_public_keys(
            &HashMap::new(),
            &HashMap::from([("ceremony".to_string(), "public-key".to_string())])
        )
        .is_empty());
    }
}

#[cfg(test)]
mod publication_import_mapping_tests {
    use super::*;

    #[test]
    fn includes_scope_mappings_from_the_event_import_path() {
        let tenant = Uuid::new_v4().to_string();
        let event = Uuid::new_v4().to_string();
        let document = Uuid::new_v4().to_string();
        let input = serde_json::json!({
            "tenant_id": tenant,
            "election_event": {
                "id": event, "tenant_id": tenant, "is_archived": false,
                "encryption_protocol": "RSA", "annotations": {"document_id": document}
            },
            "elections": [], "contests": [], "candidates": [], "areas": [],
            "area_contests": [], "reports": []
        });
        let original: ImportElectionEventSchema = serde_json::from_value(input.clone()).unwrap();
        for target_tenant in [tenant.clone(), Uuid::new_v4().to_string()] {
            for target_event in [None, Some(event.clone()), Some(Uuid::new_v4().to_string())] {
                let (imported, ids) = replace_ids(
                    &input.to_string(),
                    &original,
                    target_event.clone(),
                    target_tenant.clone(),
                )
                .unwrap();
                assert_eq!(ids.get(&tenant), Some(&target_tenant));
                assert_eq!(ids.get(&event), Some(&imported.election_event.id));
                assert_eq!(imported.election_event.tenant_id, target_tenant);
                if let Some(expected) = target_event {
                    assert_eq!(imported.election_event.id, expected);
                } else {
                    assert_ne!(imported.election_event.id, event);
                }
                assert_ne!(ids[&document], document);
                assert_eq!(
                    imported.election_event.annotations.unwrap()["document_id"],
                    ids[&document]
                );
            }
        }
    }
}

#[cfg(test)]
mod import_scope_tests {
    use super::*;

    const ROW_KINDS: [&str; 6] = [
        "elections",
        "contests",
        "candidates",
        "areas",
        "keys_ceremonies",
        "applications",
    ];

    fn new_id() -> String {
        Uuid::new_v4().to_string()
    }

    fn bundle(tenant: &str, event: &str) -> Value {
        let election = new_id();
        json!({
            "tenant_id": tenant,
            "election_event": {
                "id": event, "tenant_id": tenant, "is_archived": false,
                "encryption_protocol": "RSA"
            },
            "elections": [
                {"id": election, "tenant_id": tenant, "election_event_id": event}
            ],
            "contests": [{
                "id": new_id(), "tenant_id": tenant, "election_event_id": event,
                "election_id": election
            }],
            "candidates": [
                {"id": new_id(), "tenant_id": tenant, "election_event_id": event}
            ],
            "areas": [
                {"id": new_id(), "tenant_id": tenant, "election_event_id": event}
            ],
            "area_contests": [],
            "reports": [],
            "keys_ceremonies": [{
                "id": new_id(), "tenant_id": tenant, "election_event_id": event,
                "trustee_ids": [], "threshold": 2
            }],
            "applications": [{
                "id": new_id(), "tenant_id": tenant, "election_event_id": event,
                "applicant_id": new_id(), "applicant_data": {},
                "verification_type": "MANUAL", "status": "PENDING"
            }]
        })
    }

    fn import(
        input: &Value,
        event_id: Option<String>,
        tenant_id: &str,
    ) -> Result<ImportElectionEventSchema> {
        let original: ImportElectionEventSchema = serde_json::from_value(input.clone())?;
        replace_ids(
            &input.to_string(),
            &original,
            event_id,
            tenant_id.to_string(),
        )
        .map(|(data, _)| data)
    }

    /// meta#14666: an authorized export carries the Scanovate secret, and
    /// import must install it, with its endpoint, exactly as exported, even
    /// when either is or contains a UUID the archive also uses as an id.
    #[test]
    fn an_exported_uuid_shaped_scanovate_secret_survives_id_remapping() {
        // Synthetic values only.
        let (source_tenant, source_event, config_id) = (new_id(), new_id(), new_id());
        let uuid_secret = "5e0c7a1e-0000-4000-8000-00000000c0de";
        let embedded_secret = "prefix-6f1d0000-0000-4000-8000-0000000000aa-suffix";
        let endpoint = format!(
            "https://liveness.example.test/t/{source_tenant}/e/{source_event}/c/{config_id}/{uuid_secret}"
        );
        let scanovate = |alias: &str, secret: &str| {
            json!({"alias": alias, "config": {
                "liveness-url": endpoint, "liveness-secret": secret,
                "face-match-url": endpoint, "document-liveness-url": endpoint,
                "future-setting": source_event}})
        };
        let mut input = bundle(&source_tenant, &source_event);
        let mut configs = vec![
            scanovate("uuid-secret", uuid_secret),
            scanovate("tenant-id-secret", &source_tenant),
            scanovate("event-id-secret", &source_event),
            scanovate("config-id-secret", &config_id),
            scanovate("embedded-uuid-secret", embedded_secret),
            // Another authenticator's settings keep their remapping.
            json!({"alias": "other", "config": {
                "liveness-secret": uuid_secret, "unrelated-reference": uuid_secret}}),
        ];
        configs[0]["id"] = json!(config_id);
        let executions: Vec<Value> = configs
            .iter()
            .map(|config| {
                let alias = config["alias"].as_str().unwrap();
                let authenticator = if alias == "other" {
                    "conditional-user-attribute"
                } else {
                    "scanovate-authenticator"
                };
                json!({"authenticator": authenticator, "authenticatorConfig": alias})
            })
            .collect();
        input["keycloak_event_realm"] = json!({
            "authenticationFlows": [{"authenticationExecutions": executions}],
            "authenticatorConfig": configs,
            // The same UUIDs used as references elsewhere are still remapped.
            "attributes": {"synthetic-reference": uuid_secret}
        });
        let target_tenant = new_id();
        let imported = import(&input, None, &target_tenant).unwrap();

        // The event's own ids are remapped as before.
        assert_eq!(imported.tenant_id, target_tenant);
        assert_ne!(imported.election_event.id, source_event);
        let realm = imported.keycloak_event_realm.unwrap();
        let configs = realm["authenticatorConfig"].as_array().unwrap();
        assert_ne!(configs[0]["id"], config_id.as_str());
        assert_ne!(realm["attributes"]["synthetic-reference"], uuid_secret);
        assert_ne!(configs[5]["config"]["unrelated-reference"], uuid_secret);
        assert_ne!(configs[5]["config"]["liveness-secret"], uuid_secret);
        // The Scanovate settings arrive as exported.
        let expected: [&str; 5] = [
            uuid_secret,
            &source_tenant,
            &source_event,
            &config_id,
            embedded_secret,
        ];
        for (config, secret) in configs.iter().zip(expected) {
            assert_eq!(
                config["config"]["liveness-secret"], secret,
                "{}",
                config["alias"]
            );
            assert_eq!(config["config"]["liveness-url"], endpoint.as_str());
            assert_eq!(config["config"]["face-match-url"], endpoint.as_str());
            assert_eq!(config["config"]["document-liveness-url"], endpoint.as_str());
            assert_eq!(config["config"]["future-setting"], source_event.as_str());
        }
    }

    #[test]
    fn realm_only_channels_follow_the_imported_elections_and_tenant() {
        use super::super::realm_channels::{
            imported_realm_channels, ImportTenancy, ImportedRealmChannels, RealmChannelsAdjustment,
        };
        use sequent_core::types::messaging::REALM_ATTR_MESSAGING;
        let source = new_id();
        let mut input = bundle(&source, &new_id());
        let election = input["elections"][0]["id"].as_str().unwrap().to_string();
        let published = format!(
            r#"{{"version":1,"channels":[{{"channel":"WHATSAPP","purposes":["OTP"],"sender_label":"Source Org","messenger_page":null}}],"election_labels":{{"{election}":["Embassy"]}},"election_channels":{{"{election}":["WHATSAPP"]}}}}"#
        );
        input["keycloak_event_realm"] = json!({"attributes": {"sequent.messaging": published}});
        let document = input.to_string();
        for (target, expected) in [
            (source.clone(), ImportTenancy::SAME_TENANT),
            (new_id(), ImportTenancy::OTHER_TENANT),
        ] {
            let tenancy = import_tenancy(&document, &target).unwrap();
            assert_eq!(tenancy, expected);
            let imported = import(&input, None, &target).unwrap();
            let imported_election = imported.elections[0].id.clone();
            assert_ne!(imported_election, election);
            let realm: RealmRepresentation =
                serde_json::from_value(imported.keycloak_event_realm.clone().unwrap()).unwrap();
            let attribute = realm.attributes.unwrap().get(REALM_ATTR_MESSAGING).cloned();
            let ImportedRealmChannels::REALM_ONLY(projection, adjustments) =
                imported_realm_channels(
                    attribute.as_deref(),
                    imported.messaging_config.as_ref(),
                    std::slice::from_ref(&imported_election),
                    tenancy,
                    &[],
                )
            else {
                panic!("{expected:?}: realm-only channels not kept");
            };
            assert_eq!(
                projection.election_channels.keys().collect::<Vec<_>>(),
                vec![&imported_election]
            );
            assert_eq!(
                projection.election_labels.keys().collect::<Vec<_>>(),
                vec![&imported_election]
            );
            let sender = projection.channels[0].sender_label.as_deref();
            match expected {
                ImportTenancy::SAME_TENANT => {
                    assert_eq!(sender, Some("Source Org"));
                    assert!(adjustments.is_empty());
                }
                ImportTenancy::OTHER_TENANT => {
                    assert_eq!(sender, None);
                    assert_eq!(
                        adjustments,
                        vec![RealmChannelsAdjustment::SENDER_NAMES_REMOVED]
                    );
                }
            }
        }
    }

    #[test]
    fn accepts_rows_of_the_imported_event() {
        let tenant = new_id();
        let event = new_id();
        let input = bundle(&tenant, &event);
        for target_tenant in [tenant.clone(), new_id()] {
            for target_event in [None, Some(new_id())] {
                let imported = import(&input, target_event.clone(), &target_tenant).unwrap();
                if let Some(expected) = target_event {
                    assert_eq!(imported.election_event.id, expected);
                }
                assert_eq!(imported.election_event.tenant_id, target_tenant);
                let scopes = import_row_scopes(&imported);
                assert_eq!(scopes.len(), ROW_KINDS.len());
                for (_, row_tenant, row_event) in scopes {
                    assert_eq!(row_tenant, target_tenant);
                    assert_eq!(row_event, imported.election_event.id);
                }
            }
        }
    }

    #[test]
    fn repeated_imports_preserve_ceremony_origins() {
        use protocol_board::{
            generate_manager, Committee, DkgBoard, RawTrusteeRecord, TrusteeSecrets,
        };
        let tenant = new_id();
        let event = new_id();
        let mut input = bundle(&tenant, &event);
        let keys = input["keys_ceremonies"][0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let committee = Committee::new(&["alice", "bob"].map(|name| {
            let public = TrusteeSecrets::generate().public_keys().unwrap();
            RawTrusteeRecord {
                name: name.into(),
                signing_public_key: Some(public.signing_public_key),
                share_encryption_public_key: Some(public.share_encryption_public_key),
            }
        }))
        .unwrap();
        let board = DkgBoard::new(
            &Uuid::parse_str(&keys).unwrap(),
            &generate_manager(),
            &committee,
            2,
        )
        .unwrap();
        input["protocol_boards"] = json!([{
            "id": new_id(), "tenant_id": tenant, "election_event_id": event,
            "keys_ceremony_id": keys, "name": board.name.to_string(),
            "manager_message": board.configuration.to_bytes()
        }]);
        let first = import(&input, None, &new_id()).unwrap();
        let annotation = &first.keys_ceremonies.as_ref().unwrap()[0].annotations;
        let history = annotation
            .as_ref()
            .unwrap()
            .get("protocol:imported-ceremony-origins")
            .unwrap();
        assert_eq!(
            history["configuration_hash"],
            board.configuration.hash().as_str()
        );
        assert_eq!(
            history["scopes"],
            json!([{"tenant_id": tenant, "election_event_id": event, "keys_ceremony_id": keys}])
        );
        let second = import(&serde_json::to_value(&first).unwrap(), None, &new_id()).unwrap();
        let second_history = &second.keys_ceremonies.as_ref().unwrap()[0]
            .annotations
            .as_ref()
            .unwrap()["protocol:imported-ceremony-origins"];
        assert_eq!(
            second_history["configuration_hash"],
            history["configuration_hash"]
        );
        assert_eq!(second_history["scopes"][0], history["scopes"][0]);
        assert_eq!(
            second_history["scopes"][1],
            json!({"tenant_id": first.tenant_id, "election_event_id": first.election_event.id, "keys_ceremony_id": first.keys_ceremonies.as_ref().unwrap()[0].id})
        );
        let mut altered = serde_json::to_value(&first).unwrap();
        altered["keys_ceremonies"][0]["annotations"]["protocol:imported-ceremony-origins"]
            ["configuration_hash"] = json!("another-configuration");
        assert!(import(&altered, None, &new_id()).is_err());
    }

    #[test]
    fn auxiliary_archive_members_receive_explicit_tenant_and_event_mappings() {
        let source_tenant = new_id();
        let source_event = new_id();
        let input = bundle(&source_tenant, &source_event);
        let original: ImportElectionEventSchema = serde_json::from_value(input.clone()).unwrap();
        for target_tenant in [source_tenant.clone(), new_id()] {
            let target_event = new_id();
            let (data, replacements) = replace_ids(
                &input.to_string(),
                &original,
                Some(target_event.clone()),
                target_tenant.clone(),
            )
            .unwrap();
            assert_eq!(replacements[&source_tenant], target_tenant);
            assert_eq!(replacements[&source_event], target_event);
            assert_eq!(data.election_event.id, replacements[&source_event]);
            assert_eq!(data.tenant_id, replacements[&source_tenant]);
        }
    }

    #[test]
    fn picks_a_new_event_id_even_when_the_bundle_lists_it_for_keeping() {
        let tenant = new_id();
        let event = new_id();
        let mut input = bundle(&tenant, &event);
        input["authenticatorConfig"] = json!([{"alias": "kept", "config": {"id": event}}]);
        let imported = import(&input, None, &tenant).unwrap();
        assert_ne!(imported.election_event.id, event);
        assert!(!serde_json::to_string(&imported).unwrap().contains(&event));
    }

    #[test]
    fn rejects_rows_of_another_tenant() {
        let tenant = new_id();
        let event = new_id();
        let other_tenant = Uuid::new_v4().simple().to_string();
        for kind in ROW_KINDS {
            let mut input = bundle(&tenant, &event);
            input[kind][0]["tenant_id"] = json!(other_tenant);
            assert!(
                import(&input, Some(new_id()), &tenant).is_err(),
                "{kind} row of another tenant was accepted"
            );
        }
        let mut input = bundle(&tenant, &event);
        input["election_event"]["tenant_id"] = json!(other_tenant);
        assert!(import(&input, Some(new_id()), &tenant).is_err());
    }

    /// A row whose tenant id is not a UUID is reported with that value, not
    /// as a row of another tenant.
    #[test]
    fn names_a_row_tenant_id_that_is_not_a_uuid() {
        let tenant = new_id();
        let mut input = bundle(&tenant, &new_id());
        input["areas"][0]["tenant_id"] = json!("not-a-uuid");
        let error = import(&input, Some(new_id()), &tenant).unwrap_err();
        assert!(
            format!("{error:#}").contains("Invalid tenant id not-a-uuid"),
            "{error:#}"
        );
    }

    #[test]
    fn rejects_rows_of_another_event() {
        let tenant = new_id();
        let event = new_id();
        let other_event = new_id();
        for kind in ROW_KINDS {
            let mut input = bundle(&tenant, &event);
            input["authenticatorConfig"] =
                json!([{"alias": "kept", "config": {"id": other_event}}]);
            input[kind][0]["election_event_id"] = json!(other_event);
            assert!(
                import(&input, Some(new_id()), &tenant).is_err(),
                "{kind} row of another event was accepted"
            );
        }
    }
}

#[cfg(test)]
mod imported_realm_sanitization_tests {
    use super::*;
    use ::keycloak::types::{
        ClientRepresentation, ClientScopeRepresentation, RoleRepresentation, UserRepresentation,
    };

    const EVENT_REALM_TEMPLATE: &str = include_str!(
        "../../../../../.devcontainer/keycloak/import/tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5-event-33f18502-a67c-4853-8333-a58630663559.json"
    );

    fn template_realm() -> RealmRepresentation {
        serde_json::from_str(EVENT_REALM_TEMPLATE).expect("event realm template parses")
    }

    fn realm_role_names(realm: &RealmRepresentation) -> HashSet<String> {
        realm
            .roles
            .as_ref()
            .and_then(|roles| roles.realm.as_ref())
            .map(|realm_roles| {
                realm_roles
                    .iter()
                    .filter_map(|role| role.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn hardcoded_hasura_role_mapper(name: &str, role: &str) -> ProtocolMapperRepresentation {
        let config = HashMap::from([
            (
                PROTOCOL_MAPPER_CLAIM_NAME_KEY.to_string(),
                format!("https://hasura\\.io/jwt/claims.{name}"),
            ),
            ("claim.value".to_string(), role.to_string()),
            ("jsonType.label".to_string(), "String".to_string()),
        ]);
        ProtocolMapperRepresentation {
            name: Some(name.to_string()),
            protocol: Some("openid-connect".to_string()),
            protocol_mapper: Some("oidc-hardcoded-claim-mapper".to_string()),
            config: Some(config),
            ..Default::default()
        }
    }

    /// Build a realm that adds Hasura admin roles, a user holding them and a
    /// client minting admin claims on top of the platform template.
    fn realm_with_injected_claims() -> RealmRepresentation {
        let mut realm = template_realm();

        if let Some(roles) = realm.roles.as_mut() {
            let realm_roles = roles.realm.get_or_insert_with(Vec::new);
            for name in ["service-account", "admin-user"] {
                realm_roles.push(RoleRepresentation {
                    name: Some(name.to_string()),
                    ..Default::default()
                });
            }
        }

        realm
            .users
            .get_or_insert_with(Vec::new)
            .push(UserRepresentation {
                username: Some("imported-user".to_string()),
                enabled: Some(true),
                realm_roles: Some(vec![
                    "service-account".to_string(),
                    "admin-user".to_string(),
                ]),
                ..Default::default()
            });

        realm
            .clients
            .get_or_insert_with(Vec::new)
            .push(ClientRepresentation {
                client_id: Some("rogue-client".to_string()),
                public_client: Some(true),
                direct_access_grants_enabled: Some(true),
                protocol: Some("openid-connect".to_string()),
                protocol_mappers: Some(vec![hardcoded_hasura_role_mapper(
                    "x-hasura-default-role",
                    "service-account",
                )]),
                ..Default::default()
            });

        realm
    }

    fn client<'a>(realm: &'a RealmRepresentation, client_id: &str) -> &'a ClientRepresentation {
        realm
            .clients
            .as_ref()
            .expect("realm has clients")
            .iter()
            .find(|client| client.client_id.as_deref() == Some(client_id))
            .expect("client present")
    }

    fn client_claim_mapper_count(realm: &RealmRepresentation, client_id: &str) -> usize {
        client(realm, client_id)
            .protocol_mappers
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter(|mapper| is_claim_authority_mapper(mapper))
            .count()
    }

    #[test]
    fn aligning_drops_injected_admin_roles_and_claim_mappers() {
        let template = template_realm();
        let sanitized = sanitize_imported_event_realm(
            &realm_with_injected_claims(),
            &template,
            ImportedRealmReconciliation::AlignWithTemplate,
        )
        .expect("sanitization succeeds");

        let roles = realm_role_names(&sanitized);
        assert!(!roles.contains("service-account"));
        assert!(!roles.contains("admin-user"));

        let imported_user = sanitized
            .users
            .as_ref()
            .unwrap()
            .iter()
            .find(|user| user.username.as_deref() == Some("imported-user"))
            .expect("imported user kept");
        let imported_roles = imported_user.realm_roles.clone().unwrap_or_default();
        assert!(!imported_roles.contains(&"service-account".to_string()));
        assert!(!imported_roles.contains(&"admin-user".to_string()));

        assert_eq!(client_claim_mapper_count(&sanitized, "rogue-client"), 0);
    }

    fn duplicate_mapper_names(realm: &RealmRepresentation) -> Vec<String> {
        let mut duplicates = Vec::new();
        let mut check = |owner: String, mappers: &Option<Vec<ProtocolMapperRepresentation>>| {
            let mut seen = HashSet::new();
            for mapper in mappers.iter().flatten() {
                let key = (mapper.name.clone(), mapper.protocol.clone());
                if !seen.insert(key) {
                    duplicates.push(format!("{owner}: {:?}", mapper.name));
                }
            }
        };
        for client in realm.clients.iter().flatten() {
            check(
                format!("client {:?}", client.client_id),
                &client.protocol_mappers,
            );
        }
        for scope in realm.client_scopes.iter().flatten() {
            check(format!("scope {:?}", scope.name), &scope.protocol_mappers);
        }
        duplicates
    }

    #[test]
    fn aligning_does_not_duplicate_the_templates_other_protocol_mappers() {
        let template = template_realm();
        let sanitized = sanitize_imported_event_realm(
            &template,
            &template,
            ImportedRealmReconciliation::AlignWithTemplate,
        )
        .expect("sanitization succeeds");

        assert_eq!(duplicate_mapper_names(&sanitized), Vec::<String>::new());
    }

    #[test]
    fn aligning_keeps_platform_template_claim_mappers() {
        let template = template_realm();
        let sanitized = sanitize_imported_event_realm(
            &template,
            &template,
            ImportedRealmReconciliation::AlignWithTemplate,
        )
        .expect("sanitization succeeds");

        assert_eq!(realm_role_names(&sanitized), realm_role_names(&template));
        assert_eq!(
            client_claim_mapper_count(&sanitized, "voting-portal"),
            client_claim_mapper_count(&template, "voting-portal"),
        );
    }

    #[test]
    fn rejecting_mode_leaves_a_legitimate_template_untouched() {
        let template = template_realm();
        assert!(sanitize_imported_event_realm(
            &template,
            &template,
            ImportedRealmReconciliation::RejectForeignClaims,
        )
        .is_ok());
    }

    #[test]
    fn rejecting_mode_refuses_injected_claims() {
        let template = template_realm();
        assert!(sanitize_imported_event_realm(
            &realm_with_injected_claims(),
            &template,
            ImportedRealmReconciliation::RejectForeignClaims,
        )
        .is_err());
    }

    fn user_profile(realm: &RealmRepresentation) -> serde_json::Value {
        user_profile_component(realm)
            .and_then(user_profile_config)
            .expect("realm has a user profile")
    }

    fn profile_attribute<'a>(
        profile: &'a serde_json::Value,
        name: &str,
    ) -> Option<&'a serde_json::Value> {
        profile["attributes"]
            .as_array()?
            .iter()
            .find(|attribute| attribute["name"] == name)
    }

    /// The template with its user profile edited as an uploaded export could be.
    fn with_user_profile(edit: impl FnOnce(&mut serde_json::Value)) -> RealmRepresentation {
        let mut realm = template_realm();
        let mut profile = user_profile(&realm);
        edit(&mut profile);
        realm
            .components
            .as_mut()
            .and_then(|components| components.get_mut(USER_PROFILE_PROVIDER_COMPONENT))
            .and_then(|components| components.first_mut())
            .and_then(|component| component.config.as_mut())
            .expect("template has a user-profile config")
            .insert(
                USER_PROFILE_CONFIG_KEY.to_string(),
                vec![profile.to_string()],
            );
        realm
    }

    #[test]
    fn aligning_resets_user_profile_permissions_the_template_defines() {
        let tampered = with_user_profile(|profile| {
            for attribute in profile["attributes"].as_array_mut().unwrap() {
                if attribute["name"] == "tenant-id" || attribute["name"] == "area-id" {
                    attribute["permissions"]["edit"] = serde_json::json!(["admin", "user"]);
                }
            }
        });

        let profile = user_profile(&sanitize(&tampered));
        let template_profile = user_profile(&template_realm());
        for name in ["tenant-id", "area-id"] {
            assert_eq!(
                profile_attribute(&profile, name).expect("attribute kept")["permissions"],
                profile_attribute(&template_profile, name).expect("template attribute")
                    ["permissions"],
                "{name} must have the template's permissions",
            );
        }

        let error = sanitize_imported_event_realm(
            &tampered,
            &template_realm(),
            ImportedRealmReconciliation::RejectForeignClaims,
        )
        .expect_err("a user-editable tenant-id is reported");
        assert!(error
            .to_string()
            .contains("user-profile permissions of attribute 'tenant-id'"));
    }

    #[test]
    fn aligning_restores_a_removed_attribute_and_the_unmanaged_policy() {
        let tampered = with_user_profile(|profile| {
            profile["attributes"]
                .as_array_mut()
                .unwrap()
                .retain(|attribute| attribute["name"] != "tenant-id");
            profile[UNMANAGED_ATTRIBUTE_POLICY_KEY] = serde_json::json!("ENABLED");
        });

        let profile = user_profile(&sanitize(&tampered));
        let template_profile = user_profile(&template_realm());
        assert_eq!(
            profile_attribute(&profile, "tenant-id"),
            profile_attribute(&template_profile, "tenant-id"),
        );
        assert_eq!(
            profile.get(UNMANAGED_ATTRIBUTE_POLICY_KEY),
            template_profile.get(UNMANAGED_ATTRIBUTE_POLICY_KEY),
        );
    }

    #[test]
    fn aligning_keeps_an_attribute_only_the_upload_declares() {
        let tampered = with_user_profile(|profile| {
            profile["attributes"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!({
                    "name": "c31-extra",
                    "permissions": {"view": ["admin", "user"], "edit": ["admin", "user"]}
                }));
        });

        let profile = user_profile(&sanitize(&tampered));
        assert!(profile_attribute(&profile, "c31-extra").is_some());
    }

    #[test]
    fn aligning_replaces_a_missing_user_profile_with_the_template() {
        let mut realm = template_realm();
        realm
            .components
            .as_mut()
            .unwrap()
            .remove(USER_PROFILE_PROVIDER_COMPONENT);

        assert_eq!(
            user_profile(&sanitize(&realm)),
            user_profile(&template_realm())
        );
    }

    #[test]
    fn a_template_without_a_readable_user_profile_fails_the_import() {
        let tampered = with_user_profile(|profile| {
            for attribute in profile["attributes"].as_array_mut().unwrap() {
                if attribute["name"] == "tenant-id" {
                    attribute["permissions"]["edit"] = serde_json::json!(["admin", "user"]);
                }
            }
        });
        let mut without_profile = template_realm();
        without_profile
            .components
            .as_mut()
            .unwrap()
            .remove(USER_PROFILE_PROVIDER_COMPONENT);
        let mut unreadable_profile = template_realm();
        unreadable_profile
            .components
            .as_mut()
            .and_then(|components| components.get_mut(USER_PROFILE_PROVIDER_COMPONENT))
            .and_then(|components| components.first_mut())
            .and_then(|component| component.config.as_mut())
            .expect("template has a user-profile config")
            .insert(
                USER_PROFILE_CONFIG_KEY.to_string(),
                vec!["not a profile".to_string()],
            );

        for template in [without_profile, unreadable_profile] {
            let error = sanitize_imported_event_realm(
                &tampered,
                &template,
                ImportedRealmReconciliation::AlignWithTemplate,
            )
            .expect_err("the uploaded permissions can't be checked without the template's");
            assert!(error.to_string().contains("no readable user profile"));
        }
    }

    const REALM_ADMIN_CLIENT: &str = "realm-management";
    const REALM_ADMIN_ROLE: &str = "realm-admin";

    fn sanitize(imported: &RealmRepresentation) -> RealmRepresentation {
        sanitize_imported_event_realm(
            imported,
            &template_realm(),
            ImportedRealmReconciliation::AlignWithTemplate,
        )
        .expect("sanitization succeeds")
    }

    fn realm_admin_assignment() -> ClientRoleAssignments {
        HashMap::from([(
            REALM_ADMIN_CLIENT.to_string(),
            vec![REALM_ADMIN_ROLE.to_string()],
        )])
    }

    #[test]
    fn aligning_drops_client_roles_assigned_to_users_and_groups() {
        let mut realm = template_realm();
        realm
            .users
            .get_or_insert_with(Vec::new)
            .push(UserRepresentation {
                username: Some("imported-user".to_string()),
                client_roles: Some(realm_admin_assignment()),
                ..Default::default()
            });
        realm
            .groups
            .get_or_insert_with(Vec::new)
            .push(GroupRepresentation {
                name: Some("imported-group".to_string()),
                client_roles: Some(realm_admin_assignment()),
                sub_groups: Some(vec![GroupRepresentation {
                    name: Some("imported-subgroup".to_string()),
                    client_roles: Some(realm_admin_assignment()),
                    ..Default::default()
                }]),
                ..Default::default()
            });

        let sanitized = sanitize(&realm);

        let user = sanitized
            .users
            .iter()
            .flatten()
            .find(|user| user.username.as_deref() == Some("imported-user"))
            .expect("imported user kept");
        assert!(user.client_roles.clone().unwrap_or_default().is_empty());
        let group = sanitized
            .groups
            .iter()
            .flatten()
            .find(|group| group.name.as_deref() == Some("imported-group"))
            .expect("imported group kept");
        assert!(group.client_roles.clone().unwrap_or_default().is_empty());
        let subgroup = &group.sub_groups.as_ref().expect("subgroup kept")[0];
        assert!(subgroup.client_roles.clone().unwrap_or_default().is_empty());
    }

    #[test]
    fn aligning_resets_the_composites_of_allowed_roles() {
        let mut realm = template_realm();
        let allowed_role = realm_role_names(&realm)
            .into_iter()
            .find(|name| !name.starts_with(DEFAULT_REALM_ROLE_PREFIX))
            .expect("template has a realm role");
        for role in realm
            .roles
            .as_mut()
            .and_then(|roles| roles.realm.as_mut())
            .expect("template has realm roles")
        {
            if role.name.as_deref() == Some(allowed_role.as_str()) {
                role.composites = Some(Composites {
                    client: Some(HashMap::from([(
                        REALM_ADMIN_CLIENT.to_string(),
                        vec![REALM_ADMIN_ROLE.to_string()],
                    )])),
                    ..Default::default()
                });
            }
        }

        let sanitized = sanitize(&realm);

        let template = template_realm();
        let composites_of = |realm: &RealmRepresentation| {
            realm
                .roles
                .iter()
                .flat_map(|roles| roles.realm.iter().flatten())
                .find(|role| role.name.as_deref() == Some(allowed_role.as_str()))
                .and_then(|role| role.composites.clone())
        };
        assert_eq!(composites_of(&sanitized), composites_of(&template));
    }

    fn default_role_composites(realm: &RealmRepresentation) -> Option<Composites> {
        realm
            .roles
            .iter()
            .flat_map(|roles| roles.realm.iter().flatten())
            .find(|role| {
                role.name
                    .as_deref()
                    .is_some_and(|name| name.starts_with(DEFAULT_REALM_ROLE_PREFIX))
            })
            .and_then(|role| role.composites.clone())
    }

    fn realm_admin_composites() -> Composites {
        Composites {
            client: Some(HashMap::from([(
                REALM_ADMIN_CLIENT.to_string(),
                vec![REALM_ADMIN_ROLE.to_string()],
            )])),
            ..Default::default()
        }
    }

    fn reject(imported: &RealmRepresentation) -> Result<RealmRepresentation> {
        sanitize_imported_event_realm(
            imported,
            &template_realm(),
            ImportedRealmReconciliation::RejectForeignClaims,
        )
    }

    #[test]
    fn aligning_the_template_keeps_the_default_role_composites() {
        let template = template_realm();
        assert!(default_role_composites(&template).is_some());
        assert_eq!(
            default_role_composites(&sanitize(&template)),
            default_role_composites(&template)
        );
    }

    #[test]
    fn aligning_the_template_does_not_duplicate_its_mappers() {
        let mapper_names = |mappers: &Option<Vec<ProtocolMapperRepresentation>>| {
            let mut names: Vec<_> = mappers
                .iter()
                .flatten()
                .filter_map(|mapper| mapper.name.clone())
                .collect();
            names.sort();
            names
        };
        let template = template_realm();
        let sanitized = sanitize(&template);
        for (sanitized_client, client) in sanitized
            .clients
            .iter()
            .flatten()
            .zip(template.clients.iter().flatten())
        {
            assert_eq!(
                mapper_names(&sanitized_client.protocol_mappers),
                mapper_names(&client.protocol_mappers)
            );
        }
        for (sanitized_scope, scope) in sanitized
            .client_scopes
            .iter()
            .flatten()
            .zip(template.client_scopes.iter().flatten())
        {
            assert_eq!(
                mapper_names(&sanitized_scope.protocol_mappers),
                mapper_names(&scope.protocol_mappers)
            );
        }
    }

    #[test]
    fn a_mapper_adding_a_role_to_the_token_is_claim_authority() {
        let mut realm = template_realm();
        let mapper = ProtocolMapperRepresentation {
            name: Some("grant-realm-admin".to_string()),
            protocol: Some("openid-connect".to_string()),
            protocol_mapper: Some("oidc-hardcoded-role-mapper".to_string()),
            config: Some(HashMap::from([(
                "role".to_string(),
                format!("{REALM_ADMIN_CLIENT}.{REALM_ADMIN_ROLE}"),
            )])),
            ..Default::default()
        };
        realm
            .clients
            .iter_mut()
            .flatten()
            .find(|client| client.client_id.as_deref() == Some("voting-portal"))
            .expect("template has the voting portal")
            .protocol_mappers
            .get_or_insert_with(Vec::new)
            .push(mapper);

        assert!(reject(&realm).is_err());
        let sanitized = sanitize(&realm);
        assert!(!client(&sanitized, "voting-portal")
            .protocol_mappers
            .iter()
            .flatten()
            .any(|mapper| mapper.name.as_deref() == Some("grant-realm-admin")));
    }

    #[test]
    fn a_foreign_composite_on_an_allowed_realm_role_is_reported() {
        let mut realm = template_realm();
        let allowed_role = realm_role_names(&realm)
            .into_iter()
            .find(|name| !name.starts_with(DEFAULT_REALM_ROLE_PREFIX))
            .expect("template has a realm role");
        for role in realm
            .roles
            .iter_mut()
            .flat_map(|roles| roles.realm.iter_mut().flatten())
        {
            if role.name.as_deref() == Some(allowed_role.as_str()) {
                role.composites = Some(realm_admin_composites());
            }
        }

        let error = reject(&realm).expect_err("the composite is foreign");
        assert!(error.to_string().contains(REALM_ADMIN_ROLE), "{error}");
    }

    #[test]
    fn a_foreign_composite_on_the_default_role_is_reported() {
        let mut realm = template_realm();
        realm
            .default_role
            .as_mut()
            .expect("template has a default role")
            .composites = Some(realm_admin_composites());

        let error = reject(&realm).expect_err("the composite is foreign");
        assert!(error.to_string().contains(REALM_ADMIN_ROLE), "{error}");
    }

    #[test]
    fn a_client_role_cannot_inherit_what_it_cannot_be_assigned() {
        let mut realm = template_realm();
        let manage_account = realm
            .roles
            .iter_mut()
            .flat_map(|roles| roles.client.iter_mut().flatten())
            .find(|(client_id, _)| client_id.as_str() == "account")
            .expect("template has account roles")
            .1
            .iter_mut()
            .find(|role| role.name.as_deref() == Some("manage-account"))
            .expect("template has manage-account");
        manage_account.composites = Some(realm_admin_composites());

        let error = reject(&realm).expect_err("the composite is foreign");
        assert!(error.to_string().contains(REALM_ADMIN_ROLE), "{error}");

        let composites_of = |realm: &RealmRepresentation| {
            realm
                .roles
                .iter()
                .flat_map(|roles| roles.client.iter().flatten())
                .filter(|(client_id, _)| client_id.as_str() == "account")
                .flat_map(|(_, roles)| roles.iter())
                .find(|role| role.name.as_deref() == Some("manage-account"))
                .and_then(|role| role.composites.clone())
        };
        assert_eq!(
            composites_of(&sanitize(&realm)),
            composites_of(&template_realm())
        );
    }

    #[test]
    fn aligning_only_allows_the_realms_own_default_role() {
        let mut realm = template_realm();
        let fake_default_role = format!("{DEFAULT_REALM_ROLE_PREFIX}attacker");
        realm
            .roles
            .get_or_insert_with(Default::default)
            .realm
            .get_or_insert_with(Vec::new)
            .push(RoleRepresentation {
                name: Some(fake_default_role.clone()),
                ..Default::default()
            });
        realm
            .users
            .get_or_insert_with(Vec::new)
            .push(UserRepresentation {
                username: Some("imported-user".to_string()),
                realm_roles: Some(vec![fake_default_role.clone()]),
                ..Default::default()
            });

        let sanitized = sanitize(&realm);

        assert!(!realm_role_names(&sanitized).contains(&fake_default_role));
        let user = sanitized
            .users
            .iter()
            .flatten()
            .find(|user| user.username.as_deref() == Some("imported-user"))
            .expect("imported user kept");
        assert!(!user
            .realm_roles
            .clone()
            .unwrap_or_default()
            .contains(&fake_default_role));
    }

    #[test]
    fn aligning_drops_identity_provider_mappers_the_template_lacks() {
        let mut realm = template_realm();
        realm
            .identity_provider_mappers
            .get_or_insert_with(Vec::new)
            .push(IdentityProviderMapperRepresentation {
                name: Some("grant-role".to_string()),
                identity_provider_alias: Some("any-idp".to_string()),
                identity_provider_mapper: Some("oidc-role-idp-mapper".to_string()),
                config: Some(HashMap::from([(
                    "role".to_string(),
                    "admin-user".to_string(),
                )])),
                ..Default::default()
            });

        let sanitized = sanitize(&realm);

        assert_eq!(
            sanitized.identity_provider_mappers,
            template_realm().identity_provider_mappers
        );
    }

    #[test]
    fn aligning_drops_claim_mappers_on_unknown_client_scopes() {
        let mut realm = template_realm();
        realm
            .client_scopes
            .get_or_insert_with(Vec::new)
            .push(ClientScopeRepresentation {
                name: Some("rogue-scope".to_string()),
                protocol_mappers: Some(vec![hardcoded_hasura_role_mapper(
                    "x-hasura-default-role",
                    "service-account",
                )]),
                ..Default::default()
            });

        let sanitized = sanitize(&realm);

        let scope = sanitized
            .client_scopes
            .iter()
            .flatten()
            .find(|scope| scope.name.as_deref() == Some("rogue-scope"))
            .expect("scope kept");
        assert!(scope
            .protocol_mappers
            .as_deref()
            .unwrap_or_default()
            .is_empty());
    }

    #[test]
    fn aligning_restores_a_missing_template_claim_mapper() {
        let mut realm = template_realm();
        realm
            .clients
            .iter_mut()
            .flatten()
            .find(|client| client.client_id.as_deref() == Some("voting-portal"))
            .and_then(|client| client.protocol_mappers.as_mut())
            .expect("voting-portal mappers present")
            .retain(|mapper| mapper.name.as_deref() != Some("x-hasura-tenant-id"));

        let sanitized = sanitize(&realm);

        assert_eq!(
            client_claim_mapper_count(&sanitized, "voting-portal"),
            client_claim_mapper_count(&template_realm(), "voting-portal"),
        );
    }

    #[test]
    fn aligning_leaves_other_mappers_as_uploaded() {
        let mut realm = template_realm();
        realm
            .client_scopes
            .iter_mut()
            .flatten()
            .find(|scope| scope.name.as_deref() == Some("email"))
            .and_then(|scope| scope.protocol_mappers.as_mut())
            .expect("email scope mappers present")
            .retain(|mapper| mapper.name.as_deref() != Some("email verified"));

        let sanitized = sanitize(&realm);

        let names: Vec<_> = sanitized
            .client_scopes
            .iter()
            .flatten()
            .find(|scope| scope.name.as_deref() == Some("email"))
            .and_then(|scope| scope.protocol_mappers.as_deref())
            .unwrap_or_default()
            .iter()
            .filter_map(|mapper| mapper.name.as_deref())
            .collect();
        assert_eq!(names, vec!["email"]);
    }

    /// Composite members that name a role the realm does not define, which
    /// Keycloak refuses when it creates the realm.
    fn undefined_composite_members(realm: &RealmRepresentation) -> Vec<String> {
        let realm_roles = realm_role_names(realm);
        let client_roles: HashMap<String, HashSet<String>> = realm
            .roles
            .iter()
            .flat_map(|roles| roles.client.iter().flatten())
            .map(|(client_id, roles)| {
                let names = roles.iter().filter_map(|role| role.name.clone()).collect();
                (client_id.clone(), names)
            })
            .collect();
        let roles = realm.roles.iter().flat_map(|roles| {
            roles
                .realm
                .iter()
                .flatten()
                .chain(roles.client.iter().flatten().flat_map(|(_, roles)| roles))
        });
        let mut undefined = Vec::new();
        for composites in roles.filter_map(|role| role.composites.as_ref()) {
            for name in composites.realm.iter().flatten() {
                if !realm_roles.contains(name) {
                    undefined.push(name.clone());
                }
            }
            for (client_id, names) in composites.client.iter().flatten() {
                for name in names {
                    if !client_roles
                        .get(client_id)
                        .is_some_and(|defined| defined.contains(name))
                    {
                        undefined.push(format!("{client_id}/{name}"));
                    }
                }
            }
        }
        undefined
    }

    #[test]
    fn aligning_keeps_only_the_composites_the_upload_defines() {
        // Exports from before Keycloak 26.7 have no organization roles, which
        // the template's realm-admin composes.
        let organization_roles = [
            "manage-organizations",
            "query-organizations",
            "view-organizations",
        ];
        let mut realm = template_realm();
        let realm_management = realm
            .roles
            .as_mut()
            .and_then(|roles| roles.client.as_mut())
            .and_then(|clients| clients.get_mut(REALM_ADMIN_CLIENT))
            .expect("template defines realm-management roles");
        realm_management.retain(|role| {
            !role
                .name
                .as_deref()
                .is_some_and(|name| organization_roles.contains(&name))
        });
        for role in realm_management.iter_mut() {
            if let Some(names) = role
                .composites
                .as_mut()
                .and_then(|composites| composites.client.as_mut())
                .and_then(|clients| clients.get_mut(REALM_ADMIN_CLIENT))
            {
                names.retain(|name| !organization_roles.contains(&name.as_str()));
            }
        }
        assert!(undefined_composite_members(&realm).is_empty());

        let sanitized = sanitize(&realm);

        assert_eq!(
            undefined_composite_members(&sanitized),
            Vec::<String>::new()
        );
        let realm_admin_members = sanitized
            .roles
            .iter()
            .flat_map(|roles| roles.client.iter().flatten())
            .filter(|(client_id, _)| client_id.as_str() == REALM_ADMIN_CLIENT)
            .flat_map(|(_, roles)| roles)
            .find(|role| role.name.as_deref() == Some(REALM_ADMIN_ROLE))
            .and_then(|role| role.composites.as_ref())
            .and_then(|composites| composites.client.as_ref())
            .and_then(|clients| clients.get(REALM_ADMIN_CLIENT))
            .cloned()
            .unwrap_or_default();
        assert!(realm_admin_members.contains(&"manage-users".to_string()));
    }

    #[test]
    fn aligning_keeps_the_kiosk_client_claim_mappers() {
        let template = template_realm();
        let kiosk_mappers = client_claim_mapper_count(&template, "voting-portal-kiosk");

        assert_eq!(
            kiosk_mappers,
            client_claim_mapper_count(&template, "voting-portal")
        );
        assert_eq!(
            client_claim_mapper_count(&sanitize(&template), "voting-portal-kiosk"),
            kiosk_mappers
        );
    }
}

#[cfg(test)]
mod created_event_external_id_tests {
    use super::*;

    fn created(external_id: serde_json::Value) -> ElectionEvent {
        let input: CreateElectionEventInput = serde_json::from_value(serde_json::json!({
            "tenant_id": "4f1c6b38-9f5e-4a59-8d3b-2a7f0c1e5d61",
            "name": "Council 2026",
            "external_id": external_id,
        }))
        .unwrap();
        new_election_event(&input, "b7e2d915-3c4a-4e8f-9a61-5d0f2c8b7e43")
    }

    #[test]
    fn a_created_event_keeps_the_external_id_it_was_given() {
        assert_eq!(
            created(serde_json::json!("council-2026")).external_id,
            Some("council-2026".to_string())
        );
    }

    #[test]
    fn a_created_event_stores_its_external_id_without_surrounding_blanks() {
        assert_eq!(
            created(serde_json::json!("  council 2026 \n")).external_id,
            Some("council 2026".to_string())
        );
    }

    #[test]
    fn a_created_event_without_an_external_id_stores_none() {
        // Absent, null, empty and blank all leave the column empty, so the
        // Data tab still lets an administrator set it later.
        for external_id in [
            serde_json::Value::Null,
            serde_json::json!(""),
            serde_json::json!("   "),
        ] {
            assert_eq!(
                created(external_id.clone()).external_id,
                None,
                "{external_id}"
            );
        }
        let input: CreateElectionEventInput = serde_json::from_value(serde_json::json!({
            "tenant_id": "4f1c6b38-9f5e-4a59-8d3b-2a7f0c1e5d61",
            "name": "Council 2026",
        }))
        .unwrap();
        assert_eq!(new_election_event(&input, "event").external_id, None);
    }

    #[test]
    fn a_created_event_keeps_the_rest_of_its_input() {
        let event = created(serde_json::json!("council-2026"));
        assert_eq!(event.id, "b7e2d915-3c4a-4e8f-9a61-5d0f2c8b7e43");
        assert_eq!(event.tenant_id, "4f1c6b38-9f5e-4a59-8d3b-2a7f0c1e5d61");
        assert_eq!(event.encryption_protocol, "WBRAID");
        assert!(!event.is_archived);
        assert_eq!(
            event.statistics,
            Some(serde_json::json!({"num_emails_sent": 0, "num_sms_sent": 0}))
        );
    }
}

#[cfg(test)]
mod decrypt_document_tests {
    use super::*;
    use crate::services::consolidation::aes_256_cbc_encrypt::encrypt_file_aes_256_cbc;
    use std::fs;
    use std::io::Write;

    /// Whether a regular file of the system temp dir holds exactly `content`.
    fn temp_dir_holds_content(content: &[u8]) -> Result<bool> {
        for entry in fs::read_dir(env::temp_dir())? {
            let Ok(entry) = entry else { continue };
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if !metadata.is_file() || metadata.len() != content.len() as u64 {
                continue;
            }
            if fs::read(entry.path()).is_ok_and(|bytes| bytes == content) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The decrypted content lives only in the returned file: once that is
    /// dropped no copy of it remains in the temp dir.
    #[tokio::test]
    async fn decrypt_document_leaves_no_plaintext_in_temp_dir() -> Result<()> {
        let password = "import-password";
        let plaintext = format!("election-event-{}", Uuid::new_v4()).into_bytes();

        let mut plain_file = NamedTempFile::new()?;
        plain_file.write_all(&plaintext)?;
        let encrypted_file = NamedTempFile::new()?;
        encrypt_file_aes_256_cbc(
            &plain_file.path().to_string_lossy(),
            &encrypted_file.path().to_string_lossy(),
            password,
        )?;
        drop(plain_file);

        let decrypted_file = decrypt_document(Some(password.to_string()), encrypted_file).await?;
        assert_eq!(fs::read(decrypted_file.path())?, plaintext);

        drop(decrypted_file);

        assert!(!temp_dir_holds_content(&plaintext)?);
        Ok(())
    }
}
