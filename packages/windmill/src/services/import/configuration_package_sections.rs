// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What each section of a delivery would change on the target, computed from
//! the target's current state. Pure: the platform target reads the state and
//! calls these, so preview and convergence checks are the same code.

use super::configuration_package_apply::SectionPreview;
use crate::services::post_scope::{is_atomic_label, TEST_LABEL_SUFFIX};
use anyhow::{anyhow, Context, Result};
use sequent_core::election_config::tenant_package::{TenantConfiguration, TrusteePublic};
use sequent_core::types::hasura::core::{Tenant, Trustee};
use sequent_core::types::permissions::{Permissions, RealmRolePolicy};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// One row of `export_permissions-<tenant>.csv`: a group and exactly its roles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupRoles {
    pub group: String,
    pub roles: BTreeSet<String>,
}

/// Read the roles file the same way `read_roles_config_file` does: a header,
/// then `group,role|role`; an empty cell is a group with no roles.
pub fn read_group_roles(csv_bytes: &[u8]) -> Result<Vec<GroupRoles>> {
    let mut reader = csv::Reader::from_reader(csv_bytes);
    let mut rows = Vec::new();
    for record in reader.records() {
        let record = record.context("Error reading the roles file")?;
        let group = record
            .get(0)
            .ok_or_else(|| anyhow!("Role not found"))?
            .to_string();
        let roles = record
            .get(1)
            .ok_or_else(|| anyhow!("Permissions not found"))?
            .split('|')
            .filter(|role| !role.is_empty())
            .map(str::to_string)
            .collect();
        rows.push(GroupRoles { group, roles });
    }
    Ok(rows)
}

/// The template group the receiving tenant keeps `sign-change-signing-rules`
/// on (see [`kept_on_import`]).
pub const RULES_SIGNER_GROUP: &str = "admin";

/// Whether an import must leave `role` on `group` when the group has it.
/// Preview and apply both decide with this, and it only ever keeps a grant
/// the group holds directly: it never adds one.
///
/// - `tenant-reset` belongs to the receiving tenant: a package can grant it,
///   but revoking it would take away the right to reset the very import that
///   revoked it.
/// - `sign-change-signing-rules` on the `admin` group is receiver-managed
///   (sequentech/meta#15516): the release that adds it grants it to `admin`
///   when the realm upgrades, and a workbook written before that release has
///   no row for it, so its roles file cannot tell "never heard of it" from
///   "revoked". Keeping it there stops an older workbook from silently
///   removing the only signer of Protected Actions changes. Any other group
///   gets exactly what the package lists, so an SBEI group's omission still
///   removes it.
pub fn kept_on_import(group: &str, role: &str) -> bool {
    role == Permissions::TENANT_RESET.to_string()
        || (group == RULES_SIGNER_GROUP
            && role == Permissions::SIGN_CHANGE_SIGNING_RULES.to_string())
}

/// The roles an import takes from `group`: those it holds directly that the
/// package does not list, except the ones [`kept_on_import`] leaves. Preview
/// and apply both remove exactly these.
pub fn removed_on_import<'a>(
    group: &str,
    assigned: impl IntoIterator<Item = &'a String>,
    listed: impl Fn(&String) -> bool,
) -> Vec<&'a String> {
    assigned
        .into_iter()
        .filter(|role| !listed(*role) && !kept_on_import(group, role))
        .collect()
}

/// The role section's changes. `current` maps each existing group to the
/// realm roles assigned to it; `realm_roles` are the roles the realm defines.
/// Like the importer, a listed group gets exactly its roles (additions and
/// removals, except roles [`kept_on_import`]) and groups not listed are left
/// alone.
pub fn role_changes(
    wanted: &[GroupRoles],
    current: &BTreeMap<String, BTreeSet<String>>,
    realm_roles: &BTreeSet<String>,
) -> SectionPreview {
    let mut blockers = Vec::new();
    let mut changes = Vec::new();
    let mut needs_apply = false;
    for row in wanted {
        let unknown: Vec<&String> = row
            .roles
            .iter()
            .filter(|role| !realm_roles.contains(*role))
            .collect();
        if !unknown.is_empty() {
            blockers.push(format!(
                "group '{}' requests roles the realm does not define: {}",
                row.group,
                unknown
                    .iter()
                    .map(|r| r.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        for role in &row.roles {
            if let Err(reserved) = RealmRolePolicy::require_ordinary(role) {
                blockers.push(format!("group '{}': {reserved}", row.group));
            }
        }
        match current.get(&row.group) {
            None => {
                needs_apply = true;
                changes.push(json!({
                    "group": row.group, "action": "create",
                    "add": row.roles, "remove": [],
                }));
            }
            Some(assigned) => {
                let add: Vec<&String> = row.roles.difference(assigned).collect();
                let remove =
                    removed_on_import(&row.group, assigned, |role| row.roles.contains(role));
                let action = if add.is_empty() && remove.is_empty() {
                    "unchanged"
                } else {
                    needs_apply = true;
                    "update"
                };
                changes.push(json!({
                    "group": row.group, "action": action,
                    "add": add, "remove": remove,
                }));
            }
        }
    }
    SectionPreview {
        needs_apply,
        changes: Value::Array(changes),
        blockers,
    }
}

/// One object field of the tenant record with the package's keys over the
/// current ones: keys the package does not name are kept.
fn merged_object(
    current: Option<&Value>,
    wanted: Option<&serde_json::Map<String, Value>>,
) -> Option<Value> {
    let Some(wanted) = wanted else {
        return current.cloned();
    };
    let mut merged = match current {
        Some(Value::Object(map)) => map.clone(),
        _ => serde_json::Map::new(),
    };
    for (key, value) in wanted {
        merged.insert(key.clone(), value.clone());
    }
    Some(Value::Object(merged))
}

/// The tenant record after applying the package: its id, slug, active state
/// and test flag are the target's own.
pub fn merged_tenant(current: &Tenant, wanted: &TenantConfiguration) -> Tenant {
    Tenant {
        labels: wanted.labels.clone().or_else(|| current.labels.clone()),
        annotations: merged_object(current.annotations.as_ref(), wanted.annotations.as_ref()),
        voting_channels: merged_object(
            current.voting_channels.as_ref(),
            wanted.voting_channels.as_ref(),
        ),
        settings: merged_settings(current.settings.as_ref(), wanted.settings.as_ref()),
        ..current.clone()
    }
}

/// The settings field merged like the others, except that a reserved setting
/// is always the installed one. The preview blocks a package that would change
/// it; this keeps it even when the installed value changed after that preview.
fn merged_settings(
    current: Option<&Value>,
    wanted: Option<&serde_json::Map<String, Value>>,
) -> Option<Value> {
    let merged = merged_object(current, wanted)?;
    keep_reserved_settings(Some(merged), current)
}

/// `settings` with every reserved setting replaced by the installed one, or
/// removed where none is installed. Whatever writes a tenant's settings from
/// a file (a package, a restored backup) passes them through this, so a file
/// never decides what the tenant trusts. Settings that are not an object
/// become one when there is an installed reserved setting to keep.
pub fn keep_reserved_settings(settings: Option<Value>, installed: Option<&Value>) -> Option<Value> {
    let kept: Vec<(&str, &Value)> = RESERVED_SETTINGS
        .iter()
        .filter_map(|key| {
            installed
                .and_then(|settings| settings.get(*key))
                .map(|value| (*key, value))
        })
        .collect();
    let mut map = match settings {
        Some(Value::Object(map)) => map,
        other if kept.is_empty() => return other,
        _ => serde_json::Map::new(),
    };
    for key in RESERVED_SETTINGS {
        map.remove(key);
    }
    for (key, value) in kept {
        map.insert(key.to_string(), value.clone());
    }
    Some(Value::Object(map))
}

/// Tenant settings a package may not change: they decide what the tenant
/// trusts, so they are set on the installed system only.
pub const RESERVED_SETTINGS: [&str; 1] =
    [sequent_core::election_config::package_verify::CONFIGURATION_SIGNING_SETTING];

/// The tenant record's changes: each field whose merged value differs, with
/// the keys that change. Changing a reserved setting blocks the section.
pub fn tenant_configuration_changes(
    current: &Tenant,
    wanted: &TenantConfiguration,
) -> SectionPreview {
    let reserved: Vec<String> = RESERVED_SETTINGS
        .iter()
        .filter(|key| {
            wanted
                .settings
                .as_ref()
                .and_then(|s| s.get(**key))
                .is_some_and(|value| {
                    current.settings.as_ref().and_then(|s| s.get(**key)) != Some(value)
                })
        })
        .map(|key| {
            format!(
                "the package would change the tenant's {key}, which only the installed system sets"
            )
        })
        .collect();
    let merged = merged_tenant(current, wanted);
    let mut changes = Vec::new();
    for (field, before, after) in [
        ("labels", &current.labels, &merged.labels),
        ("annotations", &current.annotations, &merged.annotations),
        (
            "voting_channels",
            &current.voting_channels,
            &merged.voting_channels,
        ),
        ("settings", &current.settings, &merged.settings),
    ] {
        if before == after {
            continue;
        }
        let keys: Vec<&String> = match (before, after) {
            (Some(Value::Object(b)), Some(Value::Object(a))) => a
                .iter()
                .filter(|(key, value)| b.get(*key) != Some(*value))
                .map(|(key, _)| key)
                .collect(),
            (_, Some(Value::Object(a))) => a.keys().collect(),
            _ => vec![],
        };
        changes.push(json!({"field": field, "action": "update", "keys": keys}));
    }
    SectionPreview {
        needs_apply: !changes.is_empty(),
        changes: Value::Array(changes),
        blockers: reserved,
    }
}

/// Tenant settings: the display name and localization texts the importer
/// applies, compared with the realm's.
pub fn tenant_settings_changes(
    current_display_name: Option<&str>,
    current_localization: Option<&Value>,
    wanted: &Value,
) -> SectionPreview {
    let mut changes = Vec::new();
    if let Some(name) = wanted.get("displayName").and_then(Value::as_str) {
        let action = if current_display_name == Some(name) {
            "unchanged"
        } else {
            "update"
        };
        changes.push(json!({
            "field": "displayName", "action": action,
            "from": current_display_name, "to": name,
        }));
    }
    if let Some(texts) = wanted.get("localizationTexts") {
        let action = if current_localization == Some(texts) {
            "unchanged"
        } else {
            "update"
        };
        changes.push(json!({"field": "localizationTexts", "action": action}));
    }
    let needs_apply = changes.iter().any(|c| c["action"] == "update");
    SectionPreview {
        needs_apply,
        changes: Value::Array(changes),
        blockers: vec![],
    }
}

/// The columns the producer writes for administrators. Anything else, a
/// credential column above all, is refused: the user import would accept a
/// `password` or a hash.
pub const ADMIN_COLUMNS: [&str; 11] = [
    "username",
    "email",
    "first_name",
    "last_name",
    "group_name",
    "permission_labels",
    "trustee",
    "title",
    "sequent.read-only.mobile-number",
    "enabled",
    "email_verified",
];

/// Columns of `admin_users.csv` the package may not carry.
pub fn admin_column_problems(csv_bytes: &[u8]) -> Result<Vec<String>> {
    let mut reader = csv::Reader::from_reader(csv_bytes);
    let headers = reader
        .headers()
        .context("Error reading the administrators file")?;
    Ok(headers
        .iter()
        .filter(|h| !ADMIN_COLUMNS.contains(h))
        .map(|h| {
            format!("the administrators file carries column '{h}', which a package may not set")
        })
        .collect())
}

/// One administrator row of `admin_users.csv`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminRow {
    pub username: String,
    pub group: String,
    pub fields: BTreeMap<String, String>,
}

pub fn read_admin_rows(csv_bytes: &[u8]) -> Result<Vec<AdminRow>> {
    let mut reader = csv::Reader::from_reader(csv_bytes);
    let headers = reader
        .headers()
        .context("Error reading the administrators file")?
        .clone();
    let column = |name: &str| {
        headers
            .iter()
            .position(|h| h == name)
            .ok_or_else(|| anyhow!("the administrators file has no `{name}` column"))
    };
    let (username, group) = (column("username")?, column("group_name")?);
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    let mut columns = BTreeSet::new();
    for header in &headers {
        if !ADMIN_COLUMNS.contains(&header) || !columns.insert(header) {
            return Err(anyhow!(
                "unsupported or duplicate administrator column: {header}"
            ));
        }
    }
    for record in reader.records() {
        let record = record.context("Error reading the administrators file")?;
        let username = record.get(username).unwrap_or_default().to_string();
        let group = record.get(group).unwrap_or_default().to_string();
        if username.is_empty()
            || username.trim() != username
            || group.is_empty()
            || group.trim() != group
            || group.contains('|')
            || !seen.insert(username.to_lowercase())
        {
            return Err(anyhow!(
                "administrator rows require unique usernames and one nonempty group"
            ));
        }
        let mut fields = BTreeMap::new();
        for (header, value) in headers.iter().zip(record.iter()) {
            if value.chars().any(char::is_control) {
                return Err(anyhow!(
                    "administrator field {header} contains a control character"
                ));
            }
            if ["username", "group_name"].contains(&header) {
                continue;
            }
            // A blank email cell is not an instruction to erase an existing address.
            if header == "email" && value.trim().is_empty() {
                continue;
            }
            let value = if ["enabled", "email_verified"].contains(&header) {
                match value.to_ascii_lowercase().as_str() {
                    "true" => "true".to_string(),
                    "false" => "false".to_string(),
                    _ => {
                        return Err(anyhow!(
                            "administrator field {header} must be true or false"
                        ))
                    }
                }
            } else if header == "email" {
                let email = value.trim().to_lowercase();
                if email.len() > 254 || email.parse::<lettre::Address>().is_err() {
                    return Err(anyhow!("administrator email is not an address"));
                }
                email
            } else {
                value.to_string()
            };
            if header != "permission_labels" && value.contains('|') {
                return Err(anyhow!(
                    "administrator field {header} must be single-valued"
                ));
            }
            if header == "permission_labels"
                && !value.is_empty()
                && value
                    .split('|')
                    .any(|v| v.trim().is_empty() || v.trim() != v || !is_atomic_label(v))
            {
                return Err(anyhow!(
                    "permission labels must be nonempty pipe-separated labels, without quotes, \
                     backslashes or control characters"
                ));
            }
            fields.insert(header.to_string(), value);
        }
        rows.push(AdminRow {
            username,
            group,
            fields,
        });
    }
    Ok(rows)
}

/// Administrators: an account that already exists is never re-created or
/// given credentials. It counts as in place only when it is in its package
/// group; an existing account outside that group (an earlier import that
/// created it but did not assign it, or someone else's account) blocks the
/// section rather than being changed or passed over. `existing` maps each
/// existing username (lower-cased) to its groups; `groups` are the groups the
/// realm has or the package's roles section creates.
pub fn admin_changes(
    wanted: &[AdminRow],
    existing: &BTreeMap<String, BTreeSet<String>>,
    groups: &BTreeSet<String>,
) -> SectionPreview {
    let mut blockers = Vec::new();
    let mut changes = Vec::new();
    let mut needs_apply = false;
    for row in wanted {
        if !groups.contains(&row.group) {
            blockers.push(format!(
                "administrator '{}' names group '{}', which neither the realm nor the package defines",
                row.username, row.group
            ));
        }
        let action = match existing.get(&row.username.to_lowercase()) {
            None => {
                needs_apply = true;
                "create"
            }
            Some(member_of) if member_of.contains(&row.group) => "exists",
            Some(_) => {
                blockers.push(format!(
                    "administrator '{}' exists but is not in group '{}'; assign it by hand or remove the account, then apply again",
                    row.username, row.group
                ));
                "conflict"
            }
        };
        changes.push(json!({
            "username": row.username,
            "group": row.group,
            "action": action,
        }));
    }
    SectionPreview {
        needs_apply,
        changes: Value::Array(changes),
        blockers,
    }
}

/// Existing public account fields only. Credentials are never read or compared.
#[derive(Debug, Clone, Default)]
pub struct ExistingAdmin {
    pub service_account: bool,
    pub fields: BTreeMap<String, BTreeSet<String>>,
}

/// Exact label replacements for existing accounts. An absent column means
/// preserve; an empty cell explicitly clears labels. Ordering is immaterial.
pub fn admin_permission_label_updates(
    wanted: &[AdminRow],
    current: &BTreeMap<String, ExistingAdmin>,
) -> BTreeMap<String, BTreeSet<String>> {
    wanted
        .iter()
        .filter_map(|row| {
            let existing = current.get(&row.username.to_lowercase())?;
            let value = row.fields.get("permission_labels")?;
            let expected: BTreeSet<String> = value
                .split('|')
                .filter(|v| !v.is_empty())
                .map(str::to_string)
                .collect();
            let actual = existing
                .fields
                .get("permission_labels")
                .cloned()
                .unwrap_or_default();
            (expected != actual).then(|| (row.username.to_lowercase(), expected))
        })
        .collect()
}

/// Keep label-only changes visible and pending until the target converges.
pub fn preview_admin_permission_labels(
    preview: &mut SectionPreview,
    wanted: &[AdminRow],
    current: &BTreeMap<String, ExistingAdmin>,
) {
    let updates = admin_permission_label_updates(wanted, current);
    if !updates.is_empty() {
        preview.needs_apply = true;
    }
    if let Some(changes) = preview.changes.as_array_mut() {
        for change in changes {
            let username = change["username"]
                .as_str()
                .unwrap_or_default()
                .to_lowercase();
            if let Some(labels) = updates.get(&username) {
                if change["action"] == "exists" {
                    change["action"] = json!("update-permission-labels");
                    change["permission_labels"] = json!(labels);
                }
            }
        }
    }
}

/// Explicit profile changes for an existing administrator; never include credentials.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminProfileUpdate {
    pub email: Option<String>,
    pub email_verified: Option<bool>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
}

fn admin_field_differs(existing: &ExistingAdmin, field: &str, value: &str) -> bool {
    if matches!(field, "first_name" | "last_name") {
        let name = value.trim();
        return !name.is_empty()
            && !existing.fields.get(field).is_some_and(|names| {
                names.len() == 1 && names.iter().any(|current| current.trim() == name)
            });
    }
    if field == "email" {
        let email = value.trim().to_lowercase();
        if email.is_empty() {
            return false;
        }
        return !existing.fields.get(field).is_some_and(|addresses| {
            addresses
                .iter()
                .any(|address| address.trim().to_lowercase() == email)
        });
    }
    let expected: BTreeSet<_> = value.split('|').filter(|v| !v.is_empty()).collect();
    let actual: BTreeSet<_> = existing
        .fields
        .get(field)
        .into_iter()
        .flatten()
        .map(String::as_str)
        .filter(|v| !v.is_empty())
        .collect();
    expected != actual
}

/// The route stamps AnyGroup only from USER_WRITE + ROLE_WRITE on this tenant.
/// A package signature never supplies the operator's permissions.
pub(super) fn profile_write_stamped(
    privileges: &super::import_users::ImportUsersPrivileges,
) -> bool {
    matches!(
        privileges.group_assignment,
        super::import_users::GroupAssignmentPolicy::AnyGroup
    )
}

pub fn admin_profile_updates(
    wanted: &[AdminRow],
    current: &BTreeMap<String, ExistingAdmin>,
    verified: bool,
) -> BTreeMap<String, AdminProfileUpdate> {
    if !verified {
        return BTreeMap::new();
    }
    wanted
        .iter()
        .filter_map(|row| {
            let username = row.username.to_lowercase();
            let existing = current.get(&username)?;
            if existing.service_account {
                return None;
            }
            let email = row
                .fields
                .get("email")
                .filter(|value| admin_field_differs(existing, "email", value))
                .cloned();
            let flag = row.fields.get("email_verified");
            let email_verified = if email.is_some() {
                // Verification of the former address must not carry over implicitly.
                Some(flag.is_some_and(|value| value == "true"))
            } else {
                flag.filter(|value| admin_field_differs(existing, "email_verified", value))
                    .map(|value| value == "true")
            };
            let changed_name = |field| {
                row.fields
                    .get(field)
                    .filter(|value| admin_field_differs(existing, field, value))
                    .map(|value| value.trim().to_owned())
            };
            let first_name = changed_name("first_name");
            let last_name = changed_name("last_name");
            (email.is_some()
                || email_verified.is_some()
                || first_name.is_some()
                || last_name.is_some())
            .then_some((
                username,
                AdminProfileUpdate {
                    email,
                    email_verified,
                    first_name,
                    last_name,
                },
            ))
        })
        .collect()
}

pub fn preview_admin_profile(
    preview: &mut SectionPreview,
    updates: &BTreeMap<String, AdminProfileUpdate>,
) {
    if let Some(changes) = preview.changes.as_array_mut() {
        for change in changes {
            let username = change["username"].as_str().unwrap_or_default();
            let Some(update) = updates.get(&username.to_lowercase()) else {
                continue;
            };
            if change["action"] != "exists" && change["action"] != "update-permission-labels" {
                continue;
            }
            let mut warnings = Vec::new();
            if update.email.is_some() {
                warnings.push(format!(
                    "Administrator '{username}': Apply will overwrite the existing email."
                ));
            }
            if let Some(verified) = update.email_verified {
                warnings.push(format!(
                    "Administrator '{username}': Apply will set email verification to {verified}."
                ));
            }
            let updates_name = update.first_name.is_some() || update.last_name.is_some();
            for (changed, field) in [
                (update.first_name.is_some(), "first name"),
                (update.last_name.is_some(), "last name"),
            ] {
                if changed {
                    warnings.push(format!(
                        "Administrator '{username}': Apply will overwrite the existing {field}."
                    ));
                }
            }
            if change["action"] == "exists" {
                change["action"] = json!(if updates_name {
                    "update-profile"
                } else {
                    "update-email"
                });
            }
            change["warnings"] = json!(warnings);
            preview.needs_apply = true;
        }
    }
}

/// Verified packages may reconcile the explicitly supplied email and nonblank name fields and
/// existing permission-label behavior is unchanged. All other constraints remain strict.
pub fn admin_detail_problems(
    wanted: &[AdminRow],
    current: &BTreeMap<String, ExistingAdmin>,
    trustees: &BTreeSet<String>,
    privileges: &super::import_users::ImportUsersPrivileges,
    verified: bool,
) -> Vec<String> {
    use super::import_users::{GroupAssignmentPolicy, PermissionLabelPolicy};
    let may_update_profile = verified && profile_write_stamped(privileges);
    let mut blockers = Vec::new();
    for row in wanted {
        if row.group != "voter"
            && !matches!(privileges.group_assignment, GroupAssignmentPolicy::AnyGroup)
        {
            blockers.push(format!(
                "administrator '{}' group assignment requires user-write and role-write",
                row.username
            ));
        }
        if (row
            .fields
            .get("permission_labels")
            .is_some_and(|v| !v.is_empty())
            || admin_permission_label_updates(std::slice::from_ref(row), current)
                .contains_key(&row.username.to_lowercase()))
            && !matches!(privileges.permission_labels, PermissionLabelPolicy::Allowed)
        {
            blockers.push(format!(
                "administrator '{}' permission labels require permission-label-write",
                row.username
            ));
        }
        if let Some(name) = row.fields.get("trustee").filter(|v| !v.is_empty()) {
            if !trustees.contains(name) {
                blockers.push(format!("administrator '{}' refers to an unregistered trustee; register its genuine public keys first", row.username));
            }
        }
        if let Some(existing) = current.get(&row.username.to_lowercase()) {
            if existing.service_account {
                blockers.push(format!(
                    "administrator '{}' is a service account and cannot be reconciled by a roster",
                    row.username
                ));
            }
            for (field, value) in &row.fields {
                if field == "permission_labels"
                    || (may_update_profile
                        && matches!(
                            field.as_str(),
                            "email" | "email_verified" | "first_name" | "last_name"
                        ))
                {
                    continue;
                }
                if admin_field_differs(existing, field, value) {
                    if field == "trustee" && !value.is_empty() {
                        let current = existing.fields.get("trustee");
                        let unassigned =
                            current.is_none_or(|values| values.iter().all(String::is_empty));
                        if unassigned {
                            blockers.push(format!(
                                "administrator '{}' already exists without an assigned trustee; edit the user, select the approved entity in Acted trustee, then preview again",
                                row.username,
                            ));
                        } else {
                            blockers.push(format!(
                                "administrator '{}' has a different trustee assignment; the package will not replace it. Verify Acted trustee on that user before previewing again",
                                row.username,
                            ));
                        }
                    } else {
                        blockers.push(format!("administrator '{}' existing field '{}' differs; reconcile explicitly before applying", row.username, field));
                    }
                }
            }
        }
    }
    blockers
}

/// The rows of `admin_users.csv` whose accounts do not exist yet, with its
/// header, so the account-creation importer never rewrites an existing account.
pub fn absent_admin_rows(
    csv_bytes: &[u8],
    existing_usernames: &BTreeMap<String, BTreeSet<String>>,
) -> Result<Vec<u8>> {
    let mut reader = csv::Reader::from_reader(csv_bytes);
    let headers = reader.headers()?.clone();
    // Validate before forwarding; preserve exactly the supplied supported columns.
    read_admin_rows(csv_bytes)?;
    let username = headers
        .iter()
        .position(|h| h == "username")
        .ok_or_else(|| anyhow!("the administrators file has no username column"))?;
    let mut writer = csv::Writer::from_writer(Vec::new());
    writer.write_record(&headers)?;
    for record in reader.records() {
        let record = record?;
        let name = record.get(username).unwrap_or_default().to_lowercase();
        if !existing_usernames.contains_key(&name) {
            writer.write_record(&record)?;
        }
    }
    writer
        .into_inner()
        .map_err(|e| anyhow!("Error writing the administrators file: {e}"))
}

/// Trustees: registered by name with their two public keys. A trustee whose
/// registered keys differ is a blocker, never an overwrite: key material is
/// not replaced by a package. Keys are checked natively before anything is
/// registered.
pub fn trustee_changes(wanted: &[TrusteePublic], existing: &[Trustee]) -> SectionPreview {
    let mut blockers = Vec::new();
    // The key ceremony and the importer resolve trustees by name, so a name
    // must be present and appear once.
    let mut names = BTreeSet::new();
    for trustee in wanted {
        if trustee.name.trim().is_empty() {
            blockers.push("a trustee in the package has no name".to_string());
        } else if !names.insert(trustee.name.as_str()) {
            blockers.push(format!(
                "trustee '{}' appears more than once in the package",
                trustee.name
            ));
        }
    }
    let records: Vec<protocol_board::RawTrusteeRecord> = wanted
        .iter()
        .map(|t| protocol_board::RawTrusteeRecord {
            name: t.name.clone(),
            signing_public_key: Some(t.signing_public_key.clone()),
            share_encryption_public_key: Some(t.share_encryption_public_key.clone()),
        })
        .collect();
    if let Err(error) = protocol_board::Committee::new(&records) {
        blockers.push(format!(
            "trustee public keys are not valid native keys: {error:#}"
        ));
    }
    let mut changes = Vec::new();
    let mut needs_apply = false;
    for trustee in wanted {
        let registered = existing
            .iter()
            .find(|t| t.name.as_deref() == Some(trustee.name.as_str()));
        let action = match registered {
            None => {
                needs_apply = true;
                "register"
            }
            Some(row)
                if row.public_key.as_deref() == Some(trustee.signing_public_key.as_str())
                    && row.share_encryption_public_key.as_deref()
                        == Some(trustee.share_encryption_public_key.as_str()) =>
            {
                "unchanged"
            }
            Some(_) => {
                blockers.push(format!(
                    "trustee '{}' is registered with different public keys; a package does not replace key material",
                    trustee.name
                ));
                "conflict"
            }
        };
        changes.push(json!({"name": trustee.name, "action": action}));
    }
    SectionPreview {
        needs_apply,
        changes: Value::Array(changes),
        blockers,
    }
}

/// What the target holds of the package's event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventState {
    /// Neither the event nor its realm.
    Absent,
    /// The event's realm exists without the event: an earlier import stopped
    /// after creating it. The Apply deletes that realm and imports the event
    /// with a fresh one (sequentech/meta#15549): it is this tenant's realm of
    /// the package's own event id, and no event row exists, so nothing
    /// finished is lost. Not an existing event.
    RealmOnly,
    /// The event exists. The import commits the event last, after its
    /// census, so its existence means the import finished; `voters` are the
    /// realm's people, compared with the package's census.
    Present { voters: BTreeSet<String> },
}

impl EventState {
    /// No event row: the event is still to be imported, whether or not an
    /// earlier run left its realm.
    pub fn is_missing(&self) -> bool {
        matches!(self, EventState::Absent | EventState::RealmOnly)
    }
}

/// The event: imported once, and confirmed with its census by username.
/// `problems` are the event's own preflight blockers (validation, trustee
/// references), reported before anything is applied.
pub fn event_changes(
    event_id: &str,
    state: &EventState,
    census: &BTreeSet<String>,
    problems: Vec<String>,
) -> SectionPreview {
    let mut blockers = problems;
    let action = match state {
        EventState::Absent => "import",
        EventState::RealmOnly => "recreate-realm",
        EventState::Present { voters } if voters == census => "exists",
        EventState::Present { voters } => {
            let missing = census.difference(voters).count();
            let extra = voters.difference(census).count();
            blockers.push(format!(
                "event {event_id}'s voters differ from the package's census: {missing} of the census are not in the event and {extra} people in the event are not in the census; reconcile them by hand"
            ));
            "census-differs"
        }
    };
    SectionPreview {
        needs_apply: state.is_missing(),
        changes: json!([{"electionEventId": event_id, "action": action, "censusSize": census.len()}]),
        blockers,
    }
}

/// One event of a package that creates several from the same document: its
/// id on this tenant, the external id it is stored under and its role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedEvent {
    pub event_id: String,
    pub external_id: String,
    /// `official`, or the companion's role.
    pub role: &'static str,
    pub state: EventState,
    /// The event's own census, when it is not the official one: the ERT
    /// event's signed roster. `None` is the package's official census.
    pub census: Option<BTreeSet<String>>,
}

/// The events of a package that declares companions, official first: each
/// is previewed as [`event_changes`] previews a single event, with its
/// external id and role. They are created together, in one transaction, so
/// they are applied only while none of them exists, and some existing
/// without the others is a blocker, never a completed pair: one was removed
/// or created by hand, and nothing here overwrites or deletes either. An
/// event whose realm alone exists is not an existing one
/// ([`EventState::is_missing`]).
pub fn paired_event_changes(
    events: &[PairedEvent],
    census: &BTreeSet<String>,
    problems: Vec<String>,
) -> SectionPreview {
    let mut blockers = problems;
    let mut changes = Vec::new();
    for event in events {
        let own = event.census.as_ref().unwrap_or(census);
        let single = event_changes(&event.event_id, &event.state, own, Vec::new());
        blockers.extend(single.blockers);
        let mut change = single.changes.get(0).cloned().unwrap_or_else(|| json!({}));
        change["externalId"] = json!(event.external_id);
        change["role"] = json!(event.role);
        changes.push(change);
    }
    let absent: Vec<&PairedEvent> = events
        .iter()
        .filter(|event| event.state.is_missing())
        .collect();
    if !absent.is_empty() && absent.len() < events.len() {
        let names = |events: Vec<&PairedEvent>| {
            events
                .iter()
                .map(|event| {
                    format!(
                        "{} '{}' ({})",
                        event.role, event.external_id, event.event_id
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        blockers.push(format!(
            "these events are created together and only some of them exist: {} missing while {} \
             exists; none is imported alone, so reconcile them by hand",
            names(absent.clone()),
            names(
                events
                    .iter()
                    .filter(|event| !event.state.is_missing())
                    .collect()
            ),
        ));
    }
    SectionPreview {
        needs_apply: !events.is_empty() && absent.len() == events.len(),
        changes: json!(changes),
        blockers,
    }
}

/// The permission labels the package's ERT test twins carry, each once.
pub fn test_twin_labels(elections: &[sequent_core::types::hasura::core::Election]) -> Vec<String> {
    elections
        .iter()
        .filter(|election| crate::services::election_event_status::is_test_copy(election))
        .filter_map(|election| election.permission_label.as_deref())
        .filter(|label| !label.trim().is_empty())
        .map(str::to_string)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// The labels of the package's test twins that the twins build reserves:
/// `<LABEL>-TEST` (`post_scope::TEST_LABEL_SUFFIX`). Only these are checked
/// against the tenant: a legacy twin that shares its official election's
/// plain label keeps importing as it did before (meta#15555).
pub fn reserved_test_twin_labels(
    elections: &[sequent_core::types::hasura::core::Election],
) -> Vec<String> {
    test_twin_labels(elections)
        .into_iter()
        .filter(|label| label.ends_with(TEST_LABEL_SUFFIX))
        .collect()
}

/// A blocker for each label of the package's test twins that is not one
/// canonical permission label: trimmed and atomic
/// (`post_scope::is_atomic_label`), so never read back as several.
pub fn test_twin_label_problems(
    elections: &[sequent_core::types::hasura::core::Election],
) -> Vec<String> {
    test_twin_labels(elections)
        .into_iter()
        .filter(|label| label.trim() != label.as_str() || !is_atomic_label(label))
        .map(|label| {
            format!(
                "the permission label {label:?} of this package's ERT test elections is not one \
                 label: it may not hold '|', '\"', '\\', a control character or surrounding spaces"
            )
        })
        .collect()
}

/// A blocker for each reserved TEST label of the package's test twins
/// (`reserved_test_twin_labels`) that an election of the same package, not
/// itself a test twin, also carries: the package's own events are replaced
/// on import rather than read from the tenant, so their incoming rows are
/// checked here, and a TEST label stays a test twins' scope only.
pub fn test_label_scope_problems(
    elections: &[sequent_core::types::hasura::core::Election],
) -> Vec<String> {
    let reserved: BTreeSet<String> = reserved_test_twin_labels(elections).into_iter().collect();
    elections
        .iter()
        .filter(|election| !crate::services::election_event_status::is_test_copy(election))
        .filter_map(|election| {
            let label = election.permission_label.as_deref()?;
            let pair = (label.to_string(), election.id.clone());
            reserved.contains(label).then_some(pair)
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|(label, election)| {
            format!(
                "the permission label '{label}' of this package's ERT test elections is also \
                 carried by its election {election}, which is not an ERT test election; a TEST \
                 label may be carried only by ERT test elections"
            )
        })
        .collect()
}

/// A blocker for each label of the package's test twins that an election of
/// another event, not itself a test twin, already carries in the tenant:
/// labels are tenant-wide, so the twins would join that election's scope.
pub fn test_label_collision_problems(collisions: &[(String, String)]) -> Vec<String> {
    collisions
        .iter()
        .map(|(label, event)| {
            format!(
                "the permission label '{label}' of this package's ERT test elections is \
                 already used in event {event} by an election that is not an ERT test \
                 election; labels are tenant-wide, so relabel that election before applying"
            )
        })
        .collect()
}

/// The TEST labels the package's elections that are not test twins carry,
/// each once: a legacy official label that ends in `-TEST`
/// (`post_scope::TEST_LABEL_SUFFIX`). Only these can meet a test twin's
/// reserved label in the tenant; every other official label is never
/// checked, so a legacy official label keeps importing as before.
pub fn official_test_labels(
    elections: &[sequent_core::types::hasura::core::Election],
) -> Vec<String> {
    elections
        .iter()
        .filter(|election| !crate::services::election_event_status::is_test_copy(election))
        .filter_map(|election| election.permission_label.as_deref())
        .filter(|label| label.ends_with(TEST_LABEL_SUFFIX))
        .map(str::to_string)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// A blocker for each label of the package's elections that are not test
/// twins that a test twin of another event already carries in the tenant:
/// labels are tenant-wide, so the official election would join that twin's
/// TEST scope, and every administrator assigned it would see the election.
pub fn official_label_collision_problems(collisions: &[(String, String)]) -> Vec<String> {
    collisions
        .iter()
        .map(|(label, event)| {
            format!(
                "the permission label '{label}' of this package's official elections is \
                 already the TEST label of an ERT test election in event {event}; labels are \
                 tenant-wide, so relabel one of them before applying"
            )
        })
        .collect()
}

/// The usernames of the event zip's census, read the way the importer would
/// find it. More than one census file, or one that is not CSV, is ambiguous
/// and refused rather than guessed.
pub fn census_usernames(event_zip: &[u8]) -> Result<std::result::Result<BTreeSet<String>, String>> {
    census_usernames_where(event_zip, |name| {
        super::configuration_package::is_census_for(
            super::configuration_package::PackageMember::Standalone,
            name,
            None,
        )
    })
}

/// The usernames of `member`'s own census in the event zip, chosen by the
/// rule the import applies ([`super::configuration_package::is_census_for`]):
/// the signed ERT census for the ERT event, the official census otherwise.
pub fn member_census_usernames(
    event_zip: &[u8],
    member: super::configuration_package::PackageMember,
    declared_ert_census: Option<&str>,
) -> Result<std::result::Result<BTreeSet<String>, String>> {
    census_usernames_where(event_zip, |name| {
        super::configuration_package::is_census_for(member, name, declared_ert_census)
    })
}

/// What keeps the ERT roster apart from the official one, before anything is
/// applied: the declared member is a dedicated `ert_census-` CSV that the
/// official census rule never matches, it is in the event zip exactly once,
/// and no username is in both censuses (compared as the import stores them).
/// Rows and usernames are never named, only counted.
pub fn ert_roster_problems(event_zip: &[u8], declared_ert_census: &str) -> Result<Vec<String>> {
    use super::configuration_package::PackageMember;
    use sequent_core::election_config::companion::{CompanionRole, ERT_CENSUS_MEMBER_STEM};
    let mut problems = Vec::new();
    let name = declared_ert_census
        .rsplit('/')
        .next()
        .unwrap_or(declared_ert_census);
    if !name.starts_with(&format!("{ERT_CENSUS_MEMBER_STEM}-"))
        || !name.ends_with(".csv")
        || sequent_core::election_config::package_contract::is_census_member(declared_ert_census)
    {
        problems.push(format!(
            "the ERT census '{declared_ert_census}' is not a dedicated {ERT_CENSUS_MEMBER_STEM}- CSV apart from the official census"
        ));
        return Ok(problems);
    }
    let members = sequent_core::election_config::manifest::read_zip(event_zip, "election event")
        .map_err(|p| anyhow!("{p}"))?;
    let copies = members
        .iter()
        .filter(|m| m.name == declared_ert_census)
        .count();
    if copies != 1 {
        problems.push(format!(
            "the event zip holds the ERT census '{declared_ert_census}' {copies} time(s); exactly one is applied"
        ));
        return Ok(problems);
    }
    let ert = member_census_usernames(
        event_zip,
        PackageMember::Companion(CompanionRole::Rehearsal),
        Some(declared_ert_census),
    )?;
    let official = census_usernames(event_zip)?;
    match (ert, official) {
        (Err(problem), _) => problems.push(format!("the ERT census: {problem}")),
        (_, Err(_)) => {}
        (Ok(ert), Ok(official)) => {
            if ert.is_empty() {
                problems.push("the ERT census has no voters".to_string());
            }
            let shared = ert.intersection(&official).count();
            if shared > 0 {
                problems.push(format!(
                    "{shared} username(s) are in both the ERT census and the official census; the ERT roster is synthetic voters only"
                ));
            }
        }
    }
    Ok(problems)
}

/// The usernames of the one census member `select` picks in the event zip.
fn census_usernames_where(
    event_zip: &[u8],
    select: impl Fn(&str) -> bool,
) -> Result<std::result::Result<BTreeSet<String>, String>> {
    let members = sequent_core::election_config::manifest::read_zip(event_zip, "election event")
        .map_err(|p| anyhow!("{p}"))?;
    let census: Vec<_> = members.iter().filter(|m| select(&m.name)).collect();
    let voters = match census.as_slice() {
        [] => return Ok(Ok(BTreeSet::new())),
        [one] if one.name.ends_with(".csv") => one,
        _ => {
            return Ok(Err(format!(
                "the event carries {} census files ({}); exactly one CSV is applied",
                census.len(),
                census
                    .iter()
                    .map(|m| m.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )))
        }
    };
    let mut reader = csv::Reader::from_reader(voters.bytes.as_slice());
    let column = reader
        .headers()
        .context("Error reading the census")?
        .iter()
        .position(|h| h == "username");
    let Some(column) = column else {
        return Ok(Err("the census has no username column".to_string()));
    };
    // The user insert is all-or-nothing and fails on a repeated username, and
    // the event is applied last: refused here, before any section changes.
    // Rows are named by number, never by the voter's username.
    let mut usernames = BTreeSet::new();
    for (index, record) in reader.records().enumerate() {
        let record = record.context("Error reading the census")?;
        let row = index + 2;
        let username = record.get(column).unwrap_or_default();
        if username.trim().is_empty() {
            return Ok(Err(format!("census row {row} has no username")));
        }
        if !usernames.insert(super::import_users::normalize_username(username)) {
            return Ok(Err(format!(
                "census row {row} repeats an earlier username (compared ignoring case)"
            )));
        }
    }
    Ok(Ok(usernames))
}

/// The event document of an event zip.
pub fn event_document(event_zip: &[u8]) -> Result<Vec<u8>> {
    let members = sequent_core::election_config::manifest::read_zip(event_zip, "election event")
        .map_err(|p| anyhow!("{p}"))?;
    members
        .into_iter()
        .find(|m| m.name.contains("export_election_event") && m.name.ends_with(".json"))
        .map(|m| m.bytes)
        .ok_or_else(|| anyhow!("the event zip has no event document"))
}

/// The key ceremonies' trustee references, resolved the way the importer
/// resolves them (by name) against the trustees the tenant has and those
/// the package registers. The importer maps an unknown name to an empty id,
/// so an unresolved or ambiguous name blocks before anything is applied.
pub fn trustee_reference_problems(
    referenced: &[String],
    registered: &[String],
    planned: &BTreeSet<String>,
) -> Vec<String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for name in registered {
        *counts.entry(name.as_str()).or_default() += 1;
    }
    let mut problems = Vec::new();
    let mut seen = BTreeSet::new();
    for name in referenced {
        if !seen.insert(name) {
            continue;
        }
        match counts.get(name.as_str()) {
            Some(n) if *n > 1 => problems.push(format!(
                "the key ceremony names trustee '{name}', which {n} registered trustees share"
            )),
            Some(_) => {}
            None if planned.contains(name) => {}
            None => problems.push(format!(
                "the key ceremony names trustee '{name}', which neither the tenant nor the package registers"
            )),
        }
    }
    problems
}

#[cfg(test)]
#[path = "configuration_package_sections_tests.rs"]
mod tests;

/// Why an application may not admit a signed package now, from its last import
/// of the same configuration (`freshness`, and the event it went into):
///
/// - a newer revision is admitted;
/// - a revision not newer than the last import (another package) is a rollback
///   and refused;
/// - **the same package again**:
///   - **format 2: imported exactly once.** It is refused unless
///     `imported_by_this_run`: this very invocation's election-event submission
///     succeeded and recorded it, and the re-preview after that section (run()
///     re-previews each section once applied) is checking its own result. A
///     fresh replay, a retry or redelivery after the import committed, or a
///     resumed earlier record is refused at the initial preview, before any
///     write. A matching derived event id or prior record is never enough;
///   - format 1 (unchanged): admitted again only into this application's own
///     event, so a resumed application can settle; refused into another event.
pub fn admission_problem(
    last: Option<(
        std::result::Result<
            sequent_core::election_config::package_verify::Freshness,
            sequent_core::election_config::problem::Problem,
        >,
        &str,
    )>,
    derived_event_id: &str,
    format: sequent_core::election_config::manifest::ManifestFormat,
    revision: u64,
    imported_by_this_run: bool,
) -> Option<String> {
    use sequent_core::election_config::manifest::ManifestFormat;
    use sequent_core::election_config::package_verify::Freshness;
    use sequent_core::election_config::problem::{Code, Problem};
    let problem = |p: Problem| format!("{}: {}", p.path, p.message);
    match last? {
        (Ok(Freshness::New), _) => None,
        (Ok(Freshness::AlreadyImported), imported_into)
            if format == ManifestFormat::V2
                && imported_by_this_run
                && imported_into == derived_event_id =>
        {
            None
        }
        (Ok(Freshness::AlreadyImported), imported_into) if format == ManifestFormat::V2 => {
            Some(problem(
                Problem::error(
                    Code::Rollback,
                    "manifest.configuration.revision",
                    format!(
                        "revision {revision} of this configuration is already imported (into \
                         event {imported_into}); a format-2 package is imported exactly once"
                    ),
                )
                .id("package.already-imported"),
            ))
        }
        (Ok(Freshness::AlreadyImported), imported_into) if imported_into == derived_event_id => {
            None
        }
        (Ok(Freshness::AlreadyImported), imported_into) => Some(format!(
            "this package was already imported into event {imported_into}, not by this application; it cannot be applied again"
        )),
        (Err(p), _) => Some(problem(p)),
    }
}

/// Why a verified package that declares companion events (`companions`,
/// beside configuration `external_id`) may not be imported as one event:
/// its official event would exist without them. Only the package's
/// application imports it, creating every event it declares in one
/// transaction. Nothing for a package that declares none.
pub fn companion_admission_problem(
    companions: &[sequent_core::election_config::companion::CompanionEvent],
    external_id: &str,
) -> Option<sequent_core::election_config::problem::Problem> {
    use sequent_core::election_config::problem::{Code, Problem};
    let declared = companions
        .iter()
        .map(|companion| format!("{} '{}'", companion.role.as_str(), companion.external_id))
        .collect::<Vec<_>>();
    if declared.is_empty() {
        return None;
    }
    Some(
        Problem::error(
            Code::InvalidValue,
            "manifest.content.companion_events",
            format!(
                "configuration '{external_id}' also declares the event(s) {}, which are only \
                 imported together with it, by applying the configuration package; nothing was \
                 applied, so no event is created alone",
                declared.join(", ")
            ),
        )
        .id("package.companions-unsupported"),
    )
}

/// Whether the event brings messaging settings that need messaging-config-write:
/// a messaging configuration, or channels its realm publishes without one that
/// the import would publish (`election_ids` are the event's elections).
pub fn carries_messaging(
    messaging_config: Option<&serde_json::Value>,
    keycloak_event_realm: Option<&serde_json::Value>,
    election_ids: &[String],
) -> bool {
    use super::realm_channels::{imported_realm_channels, ImportTenancy, ImportedRealmChannels};
    use sequent_core::types::messaging::REALM_ATTR_MESSAGING;
    messaging_config.is_some()
        || matches!(
            imported_realm_channels(
                keycloak_event_realm
                    .and_then(|realm| realm["attributes"][REALM_ATTR_MESSAGING].as_str()),
                None,
                election_ids,
                ImportTenancy::SAME_TENANT,
                &[],
            ),
            ImportedRealmChannels::REALM_ONLY(..)
        )
}

/// The importer skips messaging settings its caller may not write and still
/// reports the event imported, so that is a blocker beforehand.
pub fn messaging_problem(
    carries_messaging_config: bool,
    permission: &crate::services::messaging::config::MessagingConfigPermission,
) -> Option<String> {
    use crate::services::messaging::config::MessagingConfigPermission;
    (carries_messaging_config && *permission != MessagingConfigPermission::PERMITTED).then(|| {
        "the event carries messaging settings, which the import would skip without messaging-config-write".to_string()
    })
}
