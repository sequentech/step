// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::area::get_areas_by_name;
use crate::postgres::keycloak_realm;
use crate::services::database::{get_hasura_pool, get_keycloak_pool};
use crate::services::electoral_log::{
    post_voter_secret_attribute_audit_with_transaction, ElectoralLogAdminContext,
    VoterSecretAttributeAction, VoterSecretAttributeAudit,
};
use crate::services::import::rejection::reject;
use crate::services::sql_utils::{escape_sql_identifier, escape_sql_literal};
use crate::services::task_progress::{format_amount, ProgressMessage, TaskProgressReporter};
use crate::services::voter_secret_attributes::{
    encrypt_attribute_values, get_secret_attribute_config,
};
use crate::types::error::{Error, Result};
use anyhow::{anyhow, Context};
use base64::prelude::*;
use csv::StringRecord;
use deadpool_postgres::Transaction;
use futures::pin_mut;
use rand::prelude::*;
use rand::{thread_rng, Rng};
use regex::Regex;
use ring::{digest, pbkdf2};
use sequent_core::election_config::import_problems;
use sequent_core::services::keycloak::{
    get_event_realm, get_tenant_realm, MULTIVALUE_USER_ATTRIBUTE_SEPARATOR,
};
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::keycloak::{
    normalize_username, AREA_ID_ATTR_NAME, DEFAULT_VOTE_WEIGHT, MAX_TOTAL_VOTE_WEIGHT,
    MAX_VOTE_WEIGHT, MIN_VOTE_WEIGHT, PERMISSION_LABELS, TENANT_ID_ATTR_NAME, TRUSTEE_ATTR_NAME,
    VOTE_WEIGHT_ATTR_NAME,
};
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroU32;
use std::sync::LazyLock;
use tempfile::NamedTempFile;
use tokio_postgres::binary_copy::BinaryCopyInWriter;
use tokio_postgres::types::{ToSql, Type};
use tracing::{debug, info, instrument, warn};
use uuid::Uuid;

pub static HEADER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-zA-Z0-9._-]+$").expect("Failed to build header regex"));
static PBKDF2_ITERATIONS: LazyLock<NonZeroU32> =
    LazyLock::new(|| NonZeroU32::new(27_500).expect("PBKDF2_ITERATIONS must be non-zero"));
const NUMBER_OF_ITERATIONS_COL_NAME: &str = "num_of_iterations";
/// The required action that has an account choose its second factor among
/// those its realm enables (the MFA method selector Keycloak extension).
/// Every tenant realm account signs in with a password and a second factor,
/// so a tenant account this import writes gets it (meta#15413, meta#15418).
const MFA_METHOD_SELECTOR_ACTION: &str = "mfa-method-selector";
/// Keycloak's required action that has an account set up an authenticator
/// app: what a tenant account gets instead where its realm has the selector
/// turned off.
const CONFIGURE_TOTP_ACTION: &str = "CONFIGURE_TOTP";
const SALT_COL_NAME: &str = "password_salt";
const HASHED_PASSWORD_COL_NAME: &str = "hashed_password";
const PASSWORD_COL_NAME: &str = "password";
const USERNAME_COL_NAME: &str = "username";
const EMAIL_COL_NAME: &str = "email";
const EMAIL_VERIFIED_COL_NAME: &str = "email_verified";
const GROUP_COL_NAME: &str = "group_name";
const AREA_NAME_COL_NAME: &str = "area_name";
const ELECTION_COL_PREFIX: &str = "election__";
const INTERNAL_USER_ID_COL_NAME: &str = "sequent_internal_user_id";
const RESERVED_COL_NAMES: [&str; 8] = [
    HASHED_PASSWORD_COL_NAME,
    SALT_COL_NAME,
    PASSWORD_COL_NAME,
    GROUP_COL_NAME,
    NUMBER_OF_ITERATIONS_COL_NAME,
    EMAIL_VERIFIED_COL_NAME,
    INTERNAL_USER_ID_COL_NAME,
    // Always set from the importing tenant, never from the file.
    TENANT_ID_ATTR_NAME,
];
const DEFAULT_GROUP_NAME: &str = "voter";
/// Voters created with each query.
const IMPORT_CHUNK_SIZE: usize = 5_000;
/// Creating the voters takes the import up to this percentage. The rest is
/// recording the import, which follows.
const CREATING_END_PERCENTAGE: u8 = 95;
static PBKDF2_ALGORITHM: pbkdf2::Algorithm = pbkdf2::PBKDF2_HMAC_SHA256;
const CREDENTIAL_LEN: usize = digest::SHA256_OUTPUT_LEN;
pub type Credential = [u8; CREDENTIAL_LEN];

/// What a voters import calls the file it refuses, in the English it logs.
const VOTERS_FILE: &str = "voters file";

/// Validates a non-empty `vote-weight` cell. The bulk import writes straight
/// into Keycloak's tables, bypassing the realm user profile validators, so this
/// is the only place a bad weight is caught before it reaches the tally.
fn validate_vote_weight(value: &str, row: usize) -> Result<u64> {
    let weight: u64 = value.parse().map_err(|_| {
        reject(
            VOTERS_FILE,
            import_problems::vote_weight_not_a_number(
                row,
                VOTE_WEIGHT_ATTR_NAME,
                value,
                MAX_VOTE_WEIGHT,
            ),
        )
    })?;
    if !(MIN_VOTE_WEIGHT..=MAX_VOTE_WEIGHT).contains(&weight) {
        return Err(reject(
            VOTERS_FILE,
            import_problems::vote_weight_out_of_range(
                row,
                VOTE_WEIGHT_ATTR_NAME,
                value,
                MIN_VOTE_WEIGHT,
                MAX_VOTE_WEIGHT,
            ),
        )
        .into());
    }
    Ok(weight)
}

/// Which realm groups an import may put its users in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GroupAssignmentPolicy {
    /// `group_name` cells must be empty or name the default voter group.
    #[default]
    DefaultGroupOnly,
    /// `group_name` cells may name any group of the realm.
    AnyGroup,
}

/// Whether an import may set the `permission_labels` attribute.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PermissionLabelPolicy {
    /// `permission_labels` cells must be empty.
    #[default]
    Forbidden,
    /// `permission_labels` cells may hold any labels.
    Allowed,
}

/// Whether an import may set the `trustee` attribute, the trustee a user acts
/// as in the key and tally ceremonies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrusteePolicy {
    /// `trustee` cells must be empty.
    #[default]
    Forbidden,
    /// `trustee` cells may name any trustee.
    Allowed,
}

/// What the user who started an import is allowed to grant through it. The
/// task caller derives it from that user's permissions; a body without it gets
/// the restrictive defaults.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportUsersPrivileges {
    pub group_assignment: GroupAssignmentPolicy,
    pub permission_labels: PermissionLabelPolicy,
    pub trustee: TrusteePolicy,
}

/// Refuses a cell that sets something the importing user may not set.
///
/// Every imported user gets the id of the tenant being imported into, so a
/// `tenant-id` cell may only be empty or repeat that id. The `group_name`,
/// `permission_labels` and `trustee` columns are checked against the caller's
/// privileges.
fn ensure_cell_allowed(
    column_name: &str,
    value: &str,
    tenant_id: &str,
    privileges: &ImportUsersPrivileges,
    row: usize,
) -> Result<()> {
    if value.is_empty() {
        return Ok(());
    }
    match column_name {
        TENANT_ID_ATTR_NAME => {
            let value = value.trim();
            if value.is_empty() || value.eq_ignore_ascii_case(tenant_id) {
                return Ok(());
            }
            Err(anyhow!(
                "Invalid `{TENANT_ID_ATTR_NAME}` value {value:?} on row {row}: \
                 users are imported into the selected tenant, so the column must \
                 be empty or hold that tenant's id"
            )
            .into())
        }
        GROUP_COL_NAME if value != DEFAULT_GROUP_NAME => match privileges.group_assignment {
            GroupAssignmentPolicy::AnyGroup => Ok(()),
            GroupAssignmentPolicy::DefaultGroupOnly => Err(anyhow!(
                "Invalid `{GROUP_COL_NAME}` value {value:?} on row {row}: assigning a \
                 group other than `{DEFAULT_GROUP_NAME}` requires the `{}` and `{}` \
                 permissions",
                Permissions::USER_WRITE,
                Permissions::ROLE_WRITE
            )
            .into()),
        },
        PERMISSION_LABELS => match privileges.permission_labels {
            PermissionLabelPolicy::Allowed => Ok(()),
            PermissionLabelPolicy::Forbidden => Err(anyhow!(
                "Invalid `{PERMISSION_LABELS}` value on row {row}: setting permission \
                 labels requires the `{}` permission",
                Permissions::PERMISSION_LABEL_WRITE
            )
            .into()),
        },
        TRUSTEE_ATTR_NAME => match privileges.trustee {
            TrusteePolicy::Allowed => Ok(()),
            TrusteePolicy::Forbidden => Err(anyhow!(
                "Invalid `{TRUSTEE_ATTR_NAME}` value on row {row}: setting a user's \
                 trustee requires the `{}` permission",
                Permissions::TRUSTEE_WRITE
            )
            .into()),
        },
        _ => Ok(()),
    }
}

/// A participation column (`election__…`) only reports who voted, so import
/// never stores it. Its name can also be longer than the 63 bytes PostgreSQL
/// keeps of an identifier.
fn is_participation_column(column_name: &str) -> bool {
    column_name.starts_with(ELECTION_COL_PREFIX)
}

/// Where the staging loop in `import_users_file()` puts a cell of an input
/// column. Only `Staged` cells are written to the temp table, in input order,
/// matching the columns `get_copy_from_query()` creates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InputCell {
    Staged,
    Password,
    Iterations,
    Salt,
    HashedPassword,
    Participation,
}

fn input_cell(column_name: &str) -> InputCell {
    match column_name {
        name if is_participation_column(name) => InputCell::Participation,
        PASSWORD_COL_NAME => InputCell::Password,
        NUMBER_OF_ITERATIONS_COL_NAME => InputCell::Iterations,
        SALT_COL_NAME => InputCell::Salt,
        HASHED_PASSWORD_COL_NAME => InputCell::HashedPassword,
        _ => InputCell::Staged,
    }
}

/// The `user_entity` columns the import fills. Every other temp table column,
/// but the reserved ones and the participation ones, is a user attribute.
const USER_ENTITY_COLUMNS: [&str; 8] = [
    "id",
    "email",
    "email_constraint",
    "enabled",
    "first_name",
    "last_name",
    "username",
    "not_before",
];

/// Whether `get_insert_user_query()` writes a column to `user_attribute`.
fn is_user_attribute_column(column_name: &str) -> bool {
    !USER_ENTITY_COLUMNS.contains(&column_name)
        && !RESERVED_COL_NAMES.contains(&column_name)
        && !is_participation_column(column_name)
}

/// A cell as the temp table stores it, once its column's own processing is
/// done. A user attribute cell holds a `|`-separated list: each value is
/// trimmed and the blank ones dropped, so a blank cell, or one of only spaces
/// and separators, stores no attribute at all rather than one holding "",
/// which the token mapper and the census would take for a value.
fn stage_cell(column_name: &str, processed: String) -> String {
    if !is_user_attribute_column(column_name) {
        return processed;
    }
    processed
        .split(MULTIVALUE_USER_ATTRIBUTE_SEPARATOR)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join(MULTIVALUE_USER_ATTRIBUTE_SEPARATOR)
}

fn sanitize_db_key(key: &String) -> String {
    key.replace(".", "_").replace("-", "_")
}

fn hash_password(password: &String, salt: &[u8]) -> Result<String> {
    let mut output: Credential = [0u8; CREDENTIAL_LEN];
    pbkdf2::derive(
        PBKDF2_ALGORITHM,
        *PBKDF2_ITERATIONS,
        salt,
        password.as_bytes(),
        &mut output,
    );

    let generated_hash = BASE64_STANDARD.encode(&output);
    Ok(generated_hash)
}

//////////////////////////////////////////////////////////////////////
/*
 * Creates a temp table and load voters from the voters_file with COPY FROM
 *
 * Notes:
 * - The temp table use the tenant_id and election_event_id in the name to
 *   avoid name clashes, and of course as it's temporal it's removed after
 *   the commit.
 *
 * The result is a tuple with:
 *  1. The name of the voters_table
 *  2. The SQL Query with the CREATE TEMP TABLE statement
 *  3. The SQL Query with COPY FROM statement
 *  4. The Vector with the name of the input columns loaded. The columns being
 *     loaded come from the CSV file's first row.
 *  5. The Vector with the name of the processed columns loaded. The columns being
 *     loaded come from the CSV file's first row changing the password for example.
 *  6. The vector with the types of the columns.
 *
 *  Possible Table columns:
 *  - email: string. example: "somebody@example.com"
 *  - enabled: (TRUE or FALSE, ignore-case). Example: "TRUE"
 *  - first_name: string. Example: "John"
 *  - last_name: string. Example: "Doe"
 *  - username: string. Example: "johndoe"
 *  - sequent.read-only.mobile-number: string. Example: "+34666777888"
 *  - area_name: string. Example "Area 52"
 *  - vote-weight: positive whole number. Example "3". Only meaningful when
 *    the election event uses the voters-weighted voting policy.
 *  - group_name: string. Example "voter"
 *  - password: string: Example "secret-password"
 */
#[instrument(ret)]
fn get_copy_from_query(
    headers: &StringRecord,
) -> anyhow::Result<(String, String, String, Vec<String>, Vec<String>, Vec<Type>)> {
    let random_number: u64 = rand::random();

    let temp_table_name = format!("temp_voters_{}", random_number);
    let headers_vec = headers.iter().map(String::from).collect::<Vec<String>>();

    let input_column_names = headers_vec
        .iter()
        .map(|column_name| match column_name.as_str() {
            column_name if column_name == AREA_NAME_COL_NAME => AREA_ID_ATTR_NAME.to_string(),
            _ => column_name.clone(),
        })
        .collect::<Vec<String>>();

    // This is the list of columns, in order, of the temporal voters table.
    // It is important to match columns and order of elements with the data
    // being processed and sent through the COPY FROM STDIN below in the
    // variable `owned_data` in `import_users_file()`
    let processed_column_names = headers_vec
        .iter()
        .filter_map(|column_name| match column_name.as_str() {
            column_name if column_name == AREA_NAME_COL_NAME => Some(AREA_ID_ATTR_NAME.to_string()),
            column_name if column_name == PASSWORD_COL_NAME => None,
            column_name if column_name == SALT_COL_NAME => None,
            column_name if column_name == HASHED_PASSWORD_COL_NAME => None,
            column_name if column_name == NUMBER_OF_ITERATIONS_COL_NAME => None,
            _ => Some(column_name.clone()),
        })
        .chain(if headers_vec.iter().any(|s| s == PASSWORD_COL_NAME) {
            vec![
                SALT_COL_NAME.to_string(),
                HASHED_PASSWORD_COL_NAME.to_string(),
                NUMBER_OF_ITERATIONS_COL_NAME.to_string(),
            ]
            .into_iter()
        } else if headers_vec.iter().any(|s| s == HASHED_PASSWORD_COL_NAME) {
            vec![
                SALT_COL_NAME.to_string(),
                HASHED_PASSWORD_COL_NAME.to_string(),
                NUMBER_OF_ITERATIONS_COL_NAME.to_string(),
            ]
            .into_iter()
        } else {
            Vec::new().into_iter()
        })
        // note that in this case, username is at the end
        .chain(if !headers_vec.iter().any(|s| s == USERNAME_COL_NAME) {
            vec![USERNAME_COL_NAME.to_string()].into_iter()
        } else {
            Vec::new().into_iter()
        })
        .chain(std::iter::once(INTERNAL_USER_ID_COL_NAME.to_string()))
        .collect::<Vec<String>>();

    // Two headers can map to the same field (`area_name` and `area-id`), or to
    // the same temp table column once sanitized. Left alone that surfaces as a
    // duplicate-column error from Postgres that names neither header.
    // `vote_weight` is the spelling an operator is most likely to reach for, and
    // it would be accepted as an ordinary attribute, stored under a name the
    // ballot dump never reads, and tallied as weight 1 for every voter. Refuse
    // it by name rather than let that happen silently.
    let vote_weight_key = VOTE_WEIGHT_ATTR_NAME.replace('-', "");
    for header in headers_vec.iter() {
        let normalised = header.replace(['_', '.', '-'], "");
        if normalised.eq_ignore_ascii_case(&vote_weight_key) && header != VOTE_WEIGHT_ATTR_NAME {
            return Err(reject(
                VOTERS_FILE,
                import_problems::vote_weight_misspelled(header, VOTE_WEIGHT_ATTR_NAME),
            ));
        }
    }

    // Compare sanitized, case-folded names, since that is what becomes the temp
    // table column: `area-id` and `area_id`, or `Email` and `email`, are
    // distinct headers that collide there.
    let mut seen: Vec<String> = Vec::with_capacity(processed_column_names.len());
    for column_name in &processed_column_names {
        let sanitized = sanitize_db_key(column_name).to_lowercase();
        if seen.contains(&sanitized) {
            return Err(
                reject(VOTERS_FILE, import_problems::duplicate_column(column_name)).context(
                    format!(
                        "Duplicate column `{column_name}` in the import file: two headers \
                 map to the same field"
                    ),
                ),
            );
        }
        seen.push(sanitized);
    }

    // Participation columns are checked with every other header above, so a
    // repeated one is still refused, and are then left out of the temp table.
    // `import_users_file()` skips their cells to match.
    let processed_column_names = processed_column_names
        .into_iter()
        .filter(|column_name| !is_participation_column(column_name))
        .collect::<Vec<String>>();

    // Create the table creation query
    let quoted_table_name = escape_sql_identifier(&temp_table_name);
    let create_table_query = format!(
        "CREATE TEMP TABLE {} ({});",
        quoted_table_name,
        processed_column_names
            .iter()
            .map(|name| format!("{} VARCHAR", sanitize_db_key(&name.to_string())))
            .collect::<Vec<String>>()
            .join(", ")
    );

    // Create the COPY FROM STDIN query
    let copy_from_query = format!("COPY {} FROM STDIN BINARY;", quoted_table_name);

    let processed_column_types = processed_column_names
        .iter()
        .map(|_column_name| Type::VARCHAR)
        .collect::<Vec<Type>>();

    Ok((
        temp_table_name,
        create_table_query,
        copy_from_query,
        input_column_names,
        processed_column_names,
        processed_column_types,
    ))
}

/// Whose realm an import writes accounts into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImportRealm {
    /// The tenant's realm: its administrators, SBEI members and trustees,
    /// who sign in with a password and a second factor.
    Tenant,
    /// An election event's realm, which its voters sign in to.
    ElectionEvent,
}

/*
 * Insert the voters from the temporal voters table into the user_element
 * and user_attribute tables. For each user, we enter in a single query
 * (using WITH statements or similar if need be) the user in the
 * "user_entity" table and multiple user attributesin "user_attribute"
 * table.
 *
 * Accounts are written straight into Keycloak's database, so they get none
 * of the realm's default required actions. A tenant realm account gets
 * Configure OTP, when the realm has it enabled, so that it sets up an
 * authenticator at its first sign-in; the realm's sign-in asks for it from
 * then on. Election event (voter) accounts get no required action.
 */
#[instrument(err)]
fn get_insert_user_query(
    tenant_id: String,
    realm_id: String,
    voters_table: String,
    voters_table_columns: &Vec<String>,
    realm: ImportRealm,
) -> anyhow::Result<String> {
    parse_uuid_v4(&tenant_id)
        .with_context(|| format!("invalid v4 UUID for tenant_id: {}", tenant_id))?;
    parse_uuid_v4(&realm_id)
        .with_context(|| format!("invalid v4 UUID for realm_id: {}", realm_id))?;
    let realm_id = escape_sql_literal(&realm_id);
    let tenant_id = escape_sql_literal(&tenant_id);
    let voters_table = escape_sql_identifier(&voters_table);

    // Build the INSERT query for user_entity
    let select_columns: Vec<String> = USER_ENTITY_COLUMNS
        .iter()
        .map(|&column| {
            let col_name = column.to_string();
            match column {
                "id" => INTERNAL_USER_ID_COL_NAME.to_string(),
                // Cast enabled to boolean, with TRUE as default
                "enabled" => {
                    if voters_table_columns.contains(&col_name) {
                        "COALESCE(NULLIF(enabled, ''), 'TRUE')::boolean".to_string()
                    } else {
                        "'TRUE'::boolean".to_string()
                    }
                }
                // empty as default, lowercase required in keycloak
                "email" => {
                    if voters_table_columns.contains(&col_name) {
                        "NULLIF(LOWER(email), '')".to_string()
                    } else {
                        "NULL".to_string()
                    }
                }
                "email_constraint" => {
                    if voters_table_columns.contains(&"email".to_string()) {
                        "NULLIF(LOWER(email), '')".to_string()
                    } else {
                        "NULL".to_string()
                    }
                }
                "not_before" => "0".to_string(),
                // empty as default
                _ => {
                    if voters_table_columns.contains(&col_name) {
                        col_name
                    } else {
                        "''".to_string()
                    }
                }
            }
        })
        .collect();

    // Conditionally create the SELECT statement for email_verified.
    // If the column doesn't exist in the source table, default to true.
    let email_verified_select = if voters_table_columns.contains(&"email_verified".to_string()) {
        "COALESCE(NULLIF(email_verified, '')::boolean, true)".to_string()
    } else {
        "true".to_string()
    };

    let user_entity_query = format!(
        r#"INSERT INTO user_entity (
                    realm_id,
                    email_verified,
                    created_timestamp,
                    {}
                )
                SELECT
                    '{realm_id}',
                    {email_verified_select},
                    (extract(epoch from now()) * 1000)::bigint,
                    {}
                FROM
                    {}
                RETURNING *"#,
        USER_ENTITY_COLUMNS.join(", "),
        select_columns.join(", "),
        voters_table,
    );

    // Assume all other columns are user attributes
    let user_attributes = voters_table_columns
        .clone()
        .into_iter()
        .filter(|col| is_user_attribute_column(col))
        .collect::<Vec<String>>();

    // Build a single INSERT query for all user_attribute elements
    let values_subquery = user_attributes
        .iter()
        .map(|attr| {
            let sanitized_attr = sanitize_db_key(attr);
            format!(
                r#"
                SELECT
                    gen_random_uuid(),
                    nu.id,
                    '{attr}',
                    unnest(string_to_array(v.{sanitized_attr}, '{MULTIVALUE_USER_ATTRIBUTE_SEPARATOR}'))
                FROM
                    {voters_table} v
                JOIN
                    new_user nu ON
                        nu.id = v.{INTERNAL_USER_ID_COL_NAME}
                "#
            )
        })
        .chain(std::iter::once(format!(
            r#"
                SELECT
                    gen_random_uuid(),
                    nu.id,
                    '{TENANT_ID_ATTR_NAME}',
                    '{tenant_id}'
                FROM
                    new_user nu
                "#
        )))
        .collect::<Vec<String>>()
        .join(" UNION ALL ");

    let user_attribute_query = format!(
        r#"
            INSERT
            INTO user_attribute (id, user_id, name, value)
            {values_subquery}
            "#,
    );

    let group_name = if voters_table_columns.iter().any(|s| s == GROUP_COL_NAME) {
        format!("v.{GROUP_COL_NAME}")
    } else {
        format!("'{DEFAULT_GROUP_NAME}'")
    };

    let group_query = format!(
        r#",
            pre_user_group AS (
                SELECT
                    kg.id AS group_id,
                    nu.id AS user_id
                FROM
                    {voters_table} v
                JOIN
                    new_user nu ON
                        nu.id = v.{INTERNAL_USER_ID_COL_NAME}
                JOIN
                    keycloak_group kg ON
                        kg.name = {group_name}
                        AND kg.realm_id = '{realm_id}'
            ),
            user_group AS (
                INSERT 
                INTO user_group_membership (
                    group_id,
                    user_id,
                    membership_type
                )
                SELECT
                    pug.group_id,
                    pug.user_id,
                    'UNMANAGED'
                FROM pre_user_group pug
            )
            "#
    );

    // Inserts password credentials if need be
    let salt_col_name = SALT_COL_NAME;
    let hashed_password_col_name = HASHED_PASSWORD_COL_NAME;
    let credentials_query = if voters_table_columns
        .iter()
        .any(|s| s == hashed_password_col_name)
    {
        let num_iterations = if voters_table_columns
            .iter()
            .any(|s| s == NUMBER_OF_ITERATIONS_COL_NAME)
        {
            format!("v.{NUMBER_OF_ITERATIONS_COL_NAME}")
        } else {
            PBKDF2_ITERATIONS.to_string()
        };
        info!("num_iterations = {voters_table}");
        format!(
            r#",
                pre_credentials AS (
                SELECT
                    v.{salt_col_name} AS salt,
                    v.{hashed_password_col_name} AS hashed_password,
                    nu.id AS id,
                    {num_iterations} AS num_of_iterations
                FROM
                    {voters_table} v
                JOIN
                    new_user nu ON
                    nu.id = v.{INTERNAL_USER_ID_COL_NAME}
                ),
                credentials AS (
                INSERT 
                INTO credential (
                    id,
                    type,
                    user_id,
                    created_date,
                    user_label,
                    secret_data,
                    credential_data,
                    priority
                )
                SELECT
                    gen_random_uuid(),
                    'password',
                    pc.id,
                    (extract(epoch from now()) * 1000)::bigint,
                    'My password',
                    json_build_object(
                    'value', pc.hashed_password,
                    'salt', pc.salt
                    )::text,
                    json_build_object(
                    'hashIterations', pc.num_of_iterations,
                    'algorithm', 'pbkdf2-sha256',
                    'additionalParameters', json_build_object()
                    )::text,
                    10
                FROM pre_credentials pc
                )
                "#
        )
    } else {
        String::new()
    };

    // The CSV creates people, never client-linked service accounts. A trustee
    // attribute or service-account-looking username is not proof of machine
    // identity; interactive users with either still enroll.
    let second_factor_query = match realm {
        ImportRealm::Tenant => format!(
            r#",
                second_factor AS (
                INSERT
                INTO user_required_action (user_id, required_action)
                SELECT
                    nu.id,
                    rap.alias
                FROM new_user nu
                JOIN required_action_provider rap ON
                    rap.realm_id = '{realm_id}'
                    AND rap.enabled
                    AND (
                        rap.alias = '{MFA_METHOD_SELECTOR_ACTION}'
                        OR (
                            rap.alias = '{CONFIGURE_TOTP_ACTION}'
                            AND NOT EXISTS (
                                SELECT 1
                                FROM required_action_provider selector
                                WHERE
                                    selector.realm_id = '{realm_id}'
                                    AND selector.alias = '{MFA_METHOD_SELECTOR_ACTION}'
                                    AND selector.enabled
                            )
                        )
                    )
                )
                "#
        ),
        ImportRealm::ElectionEvent => String::new(),
    };

    let ret = format!(
        r#"
            WITH 
                new_user AS (
                    {user_entity_query}
                )
                {credentials_query}
                {group_query}
                {second_factor_query}
            {user_attribute_query};
            "#
    );
    info!("ret = {ret}");
    Ok(ret)
}

/// Counts accepted records, rather than source lines or SQL attribute rows.
/// The insert is all-or-nothing: duplicate usernames fail its transaction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportedUsersSummary {
    pub accepted_count: u64,
    pub counts_by_area: BTreeMap<String, u64>,
}

impl ImportedUsersSummary {
    fn accept(&mut self, area_id: Option<&str>, areas: &HashMap<String, String>) {
        self.accepted_count += 1;
        let key = area_id
            .and_then(|id| areas.get(id))
            .cloned()
            .unwrap_or_default();
        *self.counts_by_area.entry(key).or_default() += 1;
    }
}

/// Voters in the file, without its header.
fn count_voters(voters_file: &NamedTempFile, separator: u8) -> anyhow::Result<u64> {
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(separator)
        .from_reader(voters_file.reopen()?);
    let mut record = csv::ByteRecord::new();
    let mut count = 0;
    while reader.read_byte_record(&mut record)? {
        count += 1;
    }
    Ok(count)
}

#[instrument(err, skip(hasura_transaction, progress))]
pub async fn import_users_file(
    hasura_transaction: &Transaction<'_>,
    voters_file: &NamedTempFile,
    separator: u8,
    election_event_id: Option<String>,
    tenant_id: String,
    is_admin: bool,
    may_write_secret_attributes: bool,
    secret_write_initiator: Option<&ElectoralLogAdminContext>,
    privileges: ImportUsersPrivileges,
    progress: &TaskProgressReporter,
) -> Result<ImportedUsersSummary> {
    let mut keycloak_db_client = match get_keycloak_pool().await.get().await {
        Ok(client) => client,
        Err(err) => {
            return Err(Error::String(format!(
                "Error getting Keycloak DB pool: {err}"
            )));
        }
    };

    let keycloak_transaction = keycloak_db_client
        .transaction()
        .await
        .map_err(|err| anyhow!("Error starting Keycloak transaction: {err}"))?;

    keycloak_transaction
        .simple_query(
            r#"
                SET TRANSACTION ISOLATION LEVEL REPEATABLE READ;
                "#,
        )
        .await
        .with_context(|| "can't set transaction isolation level or encoding")?;

    // Only retrieve areas if not an admin and election_event_id is provided
    let areas_map = if !is_admin {
        match election_event_id {
            Some(ref event_id) => {
                match get_areas_by_name(&hasura_transaction, tenant_id.as_str(), event_id.as_str())
                    .await
                {
                    Ok(areas) => Some(areas),
                    Err(err) => {
                        return Err(Error::String(format!("Error retrieving areas: {err}")));
                    }
                }
            }
            None => {
                return Err(Error::String(format!(
                    "Using area-id without providing election-event-id (is_admin: {is_admin})"
                )));
            }
        }
    } else {
        None
    };

    let area_names: HashMap<String, String> = areas_map
        .as_ref()
        .map(|areas| {
            areas
                .iter()
                .map(|(name, id)| (id.clone(), name.trim().to_string()))
                .collect()
        })
        .unwrap_or_default();
    let mut summary = ImportedUsersSummary::default();

    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(separator)
        .from_reader(voters_file);

    let headers = match rdr.headers() {
        Ok(headers) => headers.clone(),
        Err(err) => {
            return Err(Error::String(format!(
                "Error reading CSV headers from voters file: {err}"
            )));
        }
    };

    info!("headers: {headers:?}");
    for header in headers.iter() {
        if !HEADER_RE.is_match(header) {
            return Err(Error::String(format!(
                "CSV Header contains characters not allowed: {header}"
            )));
        }
        if header == INTERNAL_USER_ID_COL_NAME {
            return Err(Error::String(format!(
                "CSV header `{INTERNAL_USER_ID_COL_NAME}` is reserved"
            )));
        }
    }

    let secret_names = if let Some(event_id) = election_event_id.as_deref() {
        get_secret_attribute_config(&tenant_id, event_id)
            .await
            .map_err(|err| Error::String(format!("{err:#}")))?
            .validated_names()
            .map_err(|err| Error::String(err.to_string()))?
    } else {
        Default::default()
    };
    let imported_secret_names = headers
        .iter()
        .filter(|header| secret_names.contains(*header))
        .map(str::to_string)
        .collect::<Vec<_>>();
    if !imported_secret_names.is_empty() && !may_write_secret_attributes {
        return Err(Error::String(format!(
            "Importing encrypted voter attributes requires voter-secret-attribute-write: {}",
            imported_secret_names.join(", ")
        )));
    }
    if let (false, Some(event_id)) = (
        imported_secret_names.is_empty(),
        election_event_id.as_deref(),
    ) {
        let initiator = secret_write_initiator.ok_or_else(|| {
            Error::String(
                "Importing encrypted voter attributes requires an identified initiator".to_string(),
            )
        })?;
        post_voter_secret_attribute_audit_with_transaction(
            hasura_transaction,
            &tenant_id,
            event_id,
            initiator,
            VoterSecretAttributeAction::Import,
            VoterSecretAttributeAudit {
                voter_id: None,
                voter_username: None,
                attribute_names: &imported_secret_names,
                document_id: None,
            },
        )
        .await
        .map_err(|err| {
            Error::String(format!(
                "Failed to record the secret-attribute electoral-log entry: {err:#}"
            ))
        })?;
    }

    let (
        voters_table,
        create_table_query,
        copy_from_query,
        voters_table_input_columns_names,
        voters_table_processed_columns_names,
        voters_table_processed_columns_types,
    ) = match get_copy_from_query(&headers) {
        Ok(result) => result,
        Err(err) => {
            // `context` keeps a rejection in the chain for the task to report.
            let message = format!("Error obtaining copy_from query: {err}");
            return Err(Error::Anyhow(err.context(message)));
        }
    };

    let realm_name = match election_event_id {
        Some(ref event_id) => get_event_realm(tenant_id.as_str(), event_id.as_str()),
        None => get_tenant_realm(tenant_id.as_str()),
    };

    let realm_id = match keycloak_realm::get_realm_id(&keycloak_transaction, realm_name).await {
        Ok(id) => id,
        Err(err) => {
            return Err(Error::String(format!("Error obtaining realm id: {err}")));
        }
    };

    let import_realm = match election_event_id {
        Some(_) => ImportRealm::ElectionEvent,
        None => ImportRealm::Tenant,
    };
    let insert_user_query = match get_insert_user_query(
        tenant_id.clone(),
        realm_id,
        voters_table.clone(),
        &voters_table_processed_columns_names,
        import_realm,
    ) {
        Ok(query) => query,
        Err(err) => {
            return Err(Error::String(format!(
                "Error obtaining insert_user_query: {err}"
            )));
        }
    };

    if let Err(err) = keycloak_transaction
        .execute(create_table_query.as_str(), &[])
        .await
    {
        return Err(Error::String(format!(
            "Error executing create table query: {err}"
        )));
    }

    // Known before starting, to show how far the import is. If the file can't be
    // read, the import itself says why below.
    let voter_count = count_voters(voters_file, separator).ok();
    progress.phase(
        ProgressMessage {
            key: "importVoters.creating",
            text: "Creating voters",
            unit: "voters",
            log: match voter_count {
                Some(count) => format!("Creating {}", format_amount(count, "voter", "voters")),
                None => "Creating voters".to_string(),
            },
        },
        0..=CREATING_END_PERCENTAGE,
        voter_count,
    );

    // 1. Owned data is defined outside the loop because otherwise the
    //    lifetime wouldn't match the one required in the write() function
    //    below, that writes into the COPY FROM STDIN sql sentence.
    // 2. `owned_data` is inserted into the temporal table in the order
    //    defined in `processed_column_names` of the function
    //    `get_copy_from_query()`. It's important to match these two
    //    together or else the temporal voters data table will be polluted
    //    with incorrectly assigned data.
    // A lower bound on the ciphertexts this file's voters will contribute: it
    // cannot see voters imported earlier, does not know which of them will
    // actually vote, and pools areas that the tally keeps separate. It only
    // ever warns, so none of that can reject a valid import.
    let mut imported_weight_total: u64 = 0;
    let mut owned_data: Vec<String> = Vec::new();
    // 1-based and counting the header, so it matches what a spreadsheet shows.
    let mut row_number: usize = 1;
    let mut records = rdr.records();
    // Voters are created a chunk at a time, all in this transaction, so that
    // the import advances steadily instead of ending in one very long query.
    loop {
        let mut chunk_rows = 0;
        let sink = match keycloak_transaction.copy_in(copy_from_query.as_str()).await {
            Ok(sink) => sink,
            Err(err) => {
                return Err(Error::String(format!(
                    "Error preparing COPY transaction: {err}"
                )));
            }
        };
        let writer = BinaryCopyInWriter::new(sink, &voters_table_processed_columns_types);
        pin_mut!(writer);

        for result in records.by_ref().take(IMPORT_CHUNK_SIZE) {
            row_number += 1;
            let record = match result {
                Ok(record) => record,
                Err(err) => {
                    let message = format!("Error reading CSV record: {err}");
                    return Err(Error::Anyhow(
                        reject(
                            VOTERS_FILE,
                            import_problems::unreadable_row(row_number, &err),
                        )
                        .context(message),
                    ));
                }
            };
            owned_data.clear();
            let user_id = Uuid::new_v4().to_string();

            let mut accepted_area_id: Option<String> = None;
            let mut password_salt: Option<String> = None;
            let mut hashed_password: Option<String> = None;
            let mut num_of_iterations = *PBKDF2_ITERATIONS;
            let mut password: Option<String> = None;
            for (data, column_name) in record.iter().zip(voters_table_input_columns_names.iter()) {
                ensure_cell_allowed(column_name, data, &tenant_id, &privileges, row_number)?;
                let cell = input_cell(column_name);
                // Not a temp table column: see `get_copy_from_query()`.
                if cell == InputCell::Participation {
                    continue;
                }
                let mut processed_data = match column_name.as_str() {
                    column_name if column_name == AREA_ID_ATTR_NAME && !is_admin => {
                        match areas_map
                            .as_ref()
                            .ok_or_else(|| {
                                anyhow!("Using area-id without providing election-event-id (is_admin: {is_admin})")
                            })?
                            .get(data)
                        {
                            Some(area_id) => area_id.to_string(),
                            None => {
                                info!("Area not found by name `{data}`, setting area to NULL");
                                "".to_string()
                            }
                        }
                    }
                    column_name if column_name == VOTE_WEIGHT_ATTR_NAME => {
                        let trimmed = data.trim();
                        // A blank cell votes with the default weight, so it
                        // counts as one ciphertext here too.
                        imported_weight_total = imported_weight_total.saturating_add(
                            trimmed.parse::<u64>().unwrap_or(DEFAULT_VOTE_WEIGHT),
                        );
                        // A blank cell means "no weight for this voter", which
                        // the ballot dump resolves to the default. Requiring a
                        // value would reject the usual way of authoring the
                        // file: weights for some voters, blanks for the rest.
                        if trimmed.is_empty() {
                            trimmed.to_string()
                        } else {
                            // Store the canonical number: `+5` and `007` parse
                            // here but would be rejected by the realm's integer
                            // validator on any later edit.
                            validate_vote_weight(trimmed, row_number)?.to_string()
                        }
                    }
                    column_name if column_name == USERNAME_COL_NAME => normalize_username(&data),
                    column_name if column_name == EMAIL_COL_NAME => data.to_lowercase(),
                    column_name if column_name == EMAIL_VERIFIED_COL_NAME => data.to_lowercase(),
                    _ => data.to_string(),
                };
                processed_data = stage_cell(column_name, processed_data);

                if column_name == AREA_ID_ATTR_NAME && !is_admin {
                    accepted_area_id = Some(processed_data.clone());
                }

                if secret_names.contains(column_name) && !processed_data.is_empty() {
                    let event_id = election_event_id.as_deref().ok_or_else(|| {
                        anyhow!("Encrypted voter attributes require an election event")
                    })?;
                    let values = processed_data
                        .split(MULTIVALUE_USER_ATTRIBUTE_SEPARATOR)
                        .map(str::to_string)
                        .collect::<Vec<_>>();
                    processed_data = encrypt_attribute_values(
                        &tenant_id,
                        event_id,
                        &user_id,
                        column_name,
                        &values,
                    )
                    .await?
                    .join(MULTIVALUE_USER_ATTRIBUTE_SEPARATOR);
                }

                match cell {
                    InputCell::Password => password = Some(data.to_string()),
                    InputCell::Iterations => {
                        num_of_iterations = match data.parse::<u32>() {
                            Ok(value) => NonZeroU32::new(value).unwrap_or(*PBKDF2_ITERATIONS),
                            Err(_) => *PBKDF2_ITERATIONS,
                        };
                    }
                    InputCell::Salt => password_salt = Some(data.to_string()),
                    InputCell::HashedPassword => hashed_password = Some(data.to_string()),
                    InputCell::Staged => owned_data.push(processed_data),
                    InputCell::Participation => {}
                }
            }

            if let Some(some_password) = password {
                let mut salt_bytes: Credential = Default::default();
                thread_rng().fill(&mut salt_bytes);

                password_salt = Some(BASE64_STANDARD.encode(salt_bytes));
                hashed_password = Some(
                    hash_password(&some_password, &salt_bytes)
                        .with_context(|| "Error generating hashed password")?,
                );
            }

            if voters_table_processed_columns_names
                .iter()
                .any(|s| s == HASHED_PASSWORD_COL_NAME)
            {
                owned_data.push(password_salt.ok_or_else(|| anyhow!("Password salt empty"))?);
                owned_data.push(hashed_password.ok_or_else(|| anyhow!("Hashed password empty"))?);
                owned_data.push(num_of_iterations.get().to_string());
            }

            if !voters_table_input_columns_names
                .iter()
                .any(|s| s == USERNAME_COL_NAME)
            {
                let username = Uuid::new_v4().to_string();
                owned_data.push(username);
            }

            owned_data.push(user_id);

            // Values go in by position: a row of any other length would put them
            // under the wrong columns.
            if owned_data.len() != voters_table_processed_columns_names.len() {
                return Err(Error::String(format!(
                    "Row {row_number}: {} values for {} voter table columns",
                    owned_data.len(),
                    voters_table_processed_columns_names.len()
                )));
            }

            let row: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = owned_data
                .iter()
                .map(|data| data as &(dyn tokio_postgres::types::ToSql + Sync))
                .collect();

            summary.accept(accepted_area_id.as_deref(), &area_names);

            if let Err(err) = writer.as_mut().write(row.as_slice()).await {
                return Err(Error::String(format!(
                    "Error writing to COPY IN transaction: {err}"
                )));
            }
            chunk_rows += 1;
            progress.advance(1);
        }

        if let Err(err) = writer.finish().await {
            return Err(Error::String(format!(
                "Error finishing COPY IN transaction: {err}"
            )));
        }

        let num_rows = keycloak_transaction
            .execute(insert_user_query.as_str(), &[])
            .await
            .map_err(|err| anyhow!("Error executing INSERT USER transaction: {err}"))?;

        info!("num_rows = {num_rows}");

        if chunk_rows < IMPORT_CHUNK_SIZE {
            break;
        }
        keycloak_transaction
            .batch_execute(&format!(
                "TRUNCATE {};",
                escape_sql_identifier(&voters_table)
            ))
            .await
            .context("Error emptying the temporary voters table")?;
    }

    // Warn rather than refuse: the limit applies per contest area, and this file
    // may spread its voters across several, so exceeding it here does not prove
    // any one area will. The exact check runs where the ballots are extracted.
    if imported_weight_total > MAX_TOTAL_VOTE_WEIGHT {
        warn!(
            "Imported vote weights total {imported_weight_total}, above the \
             per-area maximum of {MAX_TOTAL_VOTE_WEIGHT}. If these voters share \
             a contest area the tally will refuse to count them."
        );
    }

    if let Err(err) = keycloak_transaction.commit().await {
        return Err(Error::String(format!(
            "Error committing transaction: {err}"
        )));
    }

    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use csv::StringRecord;
    use sequent_core::types::keycloak::AUTHORIZED_ELECTION_IDS_NAME;

    #[test]
    fn accepted_voters_are_counted_once_under_the_stable_area_name() {
        let areas = [
            ("area-1".to_string(), "Area A".to_string()),
            ("area-2".to_string(), "Area B".to_string()),
        ]
        .into();
        let mut summary = ImportedUsersSummary::default();
        summary.accept(Some("area-1"), &areas);
        summary.accept(Some("area-1"), &areas);
        summary.accept(Some("area-2"), &areas);
        assert_eq!(summary.accepted_count, 3);
        assert_eq!(
            summary.counts_by_area,
            [("Area A".to_string(), 2), ("Area B".to_string(), 1)].into()
        );
    }

    #[test]
    fn an_unassigned_voter_cannot_disappear_from_the_import_counts() {
        let mut summary = ImportedUsersSummary::default();
        summary.accept(None, &Default::default());
        summary.accept(Some("missing-area"), &Default::default());
        assert_eq!(summary.accepted_count, 2);
        assert_eq!(summary.counts_by_area.get(""), Some(&2));
    }

    /// The import writes `user_attribute.name` straight from these lists and the
    /// ballot dump reads the attribute by name, so the column has to survive
    /// under exactly the name the dump looks for. If it does not, every weight
    /// silently resolves to the default and the election tallies unweighted.
    /// Sharing the name also keeps an export -> edit -> re-import round trip
    /// working, since the export names columns after the realm attributes.
    #[test]
    fn vote_weight_column_survives_as_the_attribute_the_dump_reads() {
        let headers = StringRecord::from(vec!["username", VOTE_WEIGHT_ATTR_NAME]);
        let (_, _, _, input_columns, processed_columns, _) =
            get_copy_from_query(&headers).expect("query builds");

        assert!(
            input_columns.contains(&VOTE_WEIGHT_ATTR_NAME.to_string()),
            "input columns must carry the attribute name, got {input_columns:?}"
        );
        assert!(
            processed_columns.contains(&VOTE_WEIGHT_ATTR_NAME.to_string()),
            "processed columns must carry the attribute name, got {processed_columns:?}"
        );
    }

    /// Headers that differ only by the characters `sanitize_db_key` rewrites,
    /// or by case, become one temp table column. Postgres would reject that with
    /// an error naming neither header.
    #[test]
    fn colliding_headers_are_rejected_with_both_names_visible() {
        for headers in [
            vec!["username", "area-id", "area_id"],
            vec!["username", "Email", "email"],
        ] {
            let record = StringRecord::from(headers.clone());
            let error =
                get_copy_from_query(&record).expect_err(&format!("{headers:?} must be rejected"));
            assert!(
                error.to_string().contains("Duplicate column"),
                "unexpected error for {headers:?}: {error}"
            );
            let problems = crate::services::import::rejection::problems_of(&error)
                .expect("a duplicate column is a reason the admin can act on");
            assert_eq!(problems[0].id.as_deref(), Some("voters.duplicate-column"));
        }
    }

    /// Participation columns pass the same header checks as any other, then
    /// stay out of the temp table: a long external ID makes a name PostgreSQL
    /// would cut to 63 bytes. `import_users_file()` stages the cells of every
    /// other input column, then the generated ones, in this order.
    #[test]
    fn participation_columns_are_checked_then_left_out_of_the_temp_table() {
        let long = format!("election__external_id__{}", "ab".repeat(60));
        let headers = StringRecord::from(vec![
            "username",
            "password",
            long.as_str(),
            "election__General_Election",
            "email",
        ]);
        let (_, create_table, _, input_columns, processed_columns, types) =
            get_copy_from_query(&headers).expect("query builds");

        assert_eq!(
            input_columns,
            [
                "username",
                "password",
                long.as_str(),
                "election__General_Election",
                "email"
            ]
        );
        assert_eq!(
            processed_columns,
            [
                "username",
                "email",
                SALT_COL_NAME,
                HASHED_PASSWORD_COL_NAME,
                NUMBER_OF_ITERATIONS_COL_NAME,
                INTERNAL_USER_ID_COL_NAME,
            ]
        );
        assert_eq!(types.len(), processed_columns.len());
        assert!(!create_table.contains("election__"), "{create_table}");
    }

    /// The staging loop writes `Staged` cells in input order, then the generated
    /// columns. Each value must land under its own temp table column, with the
    /// participation and password cells taken out of the row.
    #[test]
    fn staged_cells_line_up_with_the_temp_table_columns() {
        let headers = StringRecord::from(vec![
            "election__external_id__6e",
            "username",
            "password",
            "election__General_Election",
            "email",
            "area_name",
            "custom",
        ]);
        let values = ["true", "ada", "secret", "", "a@b.org", "North", "kept"];
        let (_, _, _, input_columns, processed_columns, _) =
            get_copy_from_query(&headers).expect("query builds");

        let cells = input_columns
            .iter()
            .zip(values)
            .map(|(column, value)| (input_cell(column), column.as_str(), value))
            .collect::<Vec<_>>();
        assert_eq!(cells[0].0, InputCell::Participation);
        assert_eq!(cells[2].0, InputCell::Password);
        assert_eq!(cells[3].0, InputCell::Participation);
        let staged = cells
            .iter()
            .filter(|(cell, _, _)| *cell == InputCell::Staged)
            .collect::<Vec<_>>();
        for (at, (_, column, _)) in staged.iter().enumerate() {
            assert_eq!(processed_columns[at], *column, "value {at}");
        }
        assert_eq!(
            staged
                .iter()
                .map(|(_, _, value)| *value)
                .collect::<Vec<_>>(),
            ["ada", "a@b.org", "North", "kept"]
        );
        assert_eq!(
            processed_columns[staged.len()..],
            [
                SALT_COL_NAME,
                HASHED_PASSWORD_COL_NAME,
                NUMBER_OF_ITERATIONS_COL_NAME,
                INTERNAL_USER_ID_COL_NAME,
            ]
        );
    }

    #[test]
    fn repeated_participation_columns_are_still_refused() {
        for headers in [
            vec![
                "username",
                "election__General_Election",
                "election__General_Election",
            ],
            vec![
                "username",
                "election__General-Election",
                "election__general_election",
            ],
        ] {
            let error = get_copy_from_query(&StringRecord::from(headers.clone()))
                .expect_err(&format!("{headers:?} must be rejected"));
            assert!(
                error.to_string().contains("Duplicate column"),
                "unexpected error for {headers:?}: {error}"
            );
        }
    }

    /// The header row the voters export writes, through a CSV round trip.
    #[test]
    fn exported_participation_columns_are_accepted_and_never_imported() {
        use crate::services::election::ElectionHead;
        use crate::services::export::export_users::get_headers;
        let elections = ["GE-2026", "ge-2026", "GE_2026", "x".repeat(80).as_str()]
            .iter()
            .enumerate()
            .map(|(at, external_id)| ElectionHead {
                id: at.to_string(),
                name: "General Election".to_string(),
                alias: None,
                external_id: Some(external_id.to_string()),
            })
            .collect();
        let exported = get_headers(&Some(elections), &vec![]).expect("export headers");
        let mut writer = csv::Writer::from_writer(vec![]);
        writer.write_record(&exported).unwrap();
        let bytes = writer.into_inner().unwrap();
        let headers = csv::Reader::from_reader(bytes.as_slice())
            .headers()
            .unwrap()
            .clone();

        assert!(headers.iter().all(|header| HEADER_RE.is_match(header)));
        let (table, create_table, _, input_columns, processed_columns, _) =
            get_copy_from_query(&headers).expect("the export's own headers import");
        assert_eq!(input_columns.len(), exported.len());
        assert!(!create_table.contains("election__"), "{create_table}");
        let insert = get_insert_user_query(
            TENANT_ID.to_string(),
            TENANT_ID.to_string(),
            table,
            &processed_columns,
            ImportRealm::ElectionEvent,
        )
        .unwrap();
        assert!(!insert.contains("election__"), "{insert}");
    }

    const TENANT_ID: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
    const OTHER_TENANT_ID: &str = "0c5bb0b5-4bb0-4d0f-a8fb-2c7a0f1d6c11";
    const REALM_ID: &str = "33f18502-a67c-4853-8333-a58630663559";

    fn insert_query_for(columns: &[&str]) -> String {
        insert_query_in(columns, ImportRealm::ElectionEvent)
    }

    fn insert_query_in(columns: &[&str], realm: ImportRealm) -> String {
        let columns = columns
            .iter()
            .map(|column| column.to_string())
            .collect::<Vec<String>>();
        get_insert_user_query(
            TENANT_ID.to_string(),
            REALM_ID.to_string(),
            "temp_voters_1".to_string(),
            &columns,
            realm,
        )
        .expect("query builds")
    }

    /// A tenant realm account the import writes chooses its second factor at
    /// its first sign-in: one MFA method selector row per new account where
    /// the realm has the selector enabled, or else Configure OTP where that is
    /// enabled. Voters get no required action.
    #[test]
    fn tenant_accounts_choose_a_second_factor_and_voters_do_not() {
        let columns = [
            USERNAME_COL_NAME,
            EMAIL_COL_NAME,
            SALT_COL_NAME,
            HASHED_PASSWORD_COL_NAME,
            INTERNAL_USER_ID_COL_NAME,
        ];
        let tenant = insert_query_in(&columns, ImportRealm::Tenant);
        assert_eq!(
            tenant.matches("INTO user_required_action").count(),
            1,
            "{tenant}"
        );
        assert!(
            tenant.contains("INTO user_required_action (user_id, required_action)"),
            "{tenant}"
        );
        assert!(
            tenant.contains(&format!("rap.realm_id = '{REALM_ID}'")),
            "{tenant}"
        );
        assert!(
            tenant.contains("rap.alias = 'mfa-method-selector'"),
            "{tenant}"
        );
        assert!(tenant.contains("rap.alias = 'CONFIGURE_TOTP'"), "{tenant}");
        assert!(
            tenant.contains("selector.alias = 'mfa-method-selector'"),
            "{tenant}"
        );
        assert!(tenant.contains("AND rap.enabled"), "{tenant}");
        assert!(tenant.contains("FROM new_user nu"), "{tenant}");
        // The password credential is still written, and nothing else changes.
        assert!(tenant.contains("INTO credential ("), "{tenant}");
        let voters = insert_query_in(&columns, ImportRealm::ElectionEvent);
        assert!(!voters.contains("user_required_action"), "{voters}");
        assert!(!voters.contains("second_factor"), "{voters}");
        assert!(voters.contains("INTO credential ("), "{voters}");
    }

    fn privileges(
        group_assignment: GroupAssignmentPolicy,
        permission_labels: PermissionLabelPolicy,
    ) -> ImportUsersPrivileges {
        ImportUsersPrivileges {
            group_assignment,
            permission_labels,
            trustee: TrusteePolicy::Forbidden,
        }
    }

    /// A `tenant-id` column in the file must not reach `user_attribute`: the
    /// only `tenant-id` row a user gets is the one written for the importing
    /// tenant, while the other columns are still imported.
    #[test]
    fn tenant_id_column_is_not_written_as_an_attribute() {
        let query = insert_query_for(&[
            USERNAME_COL_NAME,
            EMAIL_COL_NAME,
            TENANT_ID_ATTR_NAME,
            "first_name",
            "customerReference",
            INTERNAL_USER_ID_COL_NAME,
        ]);

        let tenant_column = format!("v.{}", sanitize_db_key(&TENANT_ID_ATTR_NAME.to_string()));
        assert!(
            !query.contains(&tenant_column),
            "the tenant-id column must not be read from the file:\n{query}"
        );
        assert_eq!(
            query.matches(&format!("'{TENANT_ID_ATTR_NAME}'")).count(),
            1,
            "only the importing tenant's id may be written:\n{query}"
        );
        assert!(query.contains(&format!("'{TENANT_ID}'")));
        assert!(query.contains("v.customerReference"));
    }

    /// The importing tenant's id is written for every user, also when the file
    /// has no attribute columns at all or only a `tenant-id` one.
    #[test]
    fn tenant_id_is_written_when_no_other_attribute_is_imported() {
        for columns in [
            vec![USERNAME_COL_NAME, EMAIL_COL_NAME, INTERNAL_USER_ID_COL_NAME],
            vec![
                USERNAME_COL_NAME,
                TENANT_ID_ATTR_NAME,
                INTERNAL_USER_ID_COL_NAME,
            ],
        ] {
            let query = insert_query_for(&columns);
            assert!(
                query.contains("INTO user_attribute"),
                "{columns:?} must still insert user attributes:\n{query}"
            );
            assert!(
                query.contains(&format!("'{TENANT_ID_ATTR_NAME}'"))
                    && query.contains(&format!("'{TENANT_ID}'")),
                "{columns:?} must write the importing tenant's id:\n{query}"
            );
        }
    }

    /// Without a `group_name` column the users join the default group, and
    /// with one each user joins the group named in the row.
    #[test]
    fn group_membership_follows_the_group_column() {
        let without_column = insert_query_for(&[USERNAME_COL_NAME, INTERNAL_USER_ID_COL_NAME]);
        assert!(
            without_column.contains(&format!("kg.name = '{DEFAULT_GROUP_NAME}'")),
            "{without_column}"
        );

        let with_column =
            insert_query_for(&[USERNAME_COL_NAME, GROUP_COL_NAME, INTERNAL_USER_ID_COL_NAME]);
        assert!(
            with_column.contains(&format!("kg.name = v.{GROUP_COL_NAME}")),
            "{with_column}"
        );
    }

    /// The column may be left empty or repeat the importing tenant's id, in any
    /// letter case and with surrounding spaces; a file naming another tenant is
    /// refused with the row and the column in the message.
    #[test]
    fn tenant_id_cell_must_be_empty_or_the_importing_tenant() {
        let restricted = ImportUsersPrivileges::default();
        for value in [
            "",
            " ",
            TENANT_ID,
            &TENANT_ID.to_uppercase(),
            &format!(" {TENANT_ID} "),
        ] {
            assert!(
                ensure_cell_allowed(TENANT_ID_ATTR_NAME, value, TENANT_ID, &restricted, 3).is_ok(),
                "tenant-id {value:?} must be accepted"
            );
        }

        for value in [
            OTHER_TENANT_ID,
            &format!("{TENANT_ID}|{OTHER_TENANT_ID}"),
            "not-a-tenant",
        ] {
            let error = ensure_cell_allowed(TENANT_ID_ATTR_NAME, value, TENANT_ID, &restricted, 3)
                .expect_err(&format!("tenant-id {value:?} must be rejected"));
            let message = error.to_string();
            assert!(message.contains("row 3"), "{message}");
            assert!(message.contains(TENANT_ID_ATTR_NAME), "{message}");
        }

        let all_privileges = privileges(
            GroupAssignmentPolicy::AnyGroup,
            PermissionLabelPolicy::Allowed,
        );
        assert!(ensure_cell_allowed(
            TENANT_ID_ATTR_NAME,
            OTHER_TENANT_ID,
            TENANT_ID,
            &all_privileges,
            3
        )
        .is_err());
    }

    /// A task body without privileges, such as one queued before the field
    /// existed, gets the most restrictive policies.
    #[test]
    fn restrictive_privileges_are_the_default() {
        let parsed: ImportUsersPrivileges =
            serde_json::from_value(serde_json::json!({})).expect("defaults apply");
        assert_eq!(
            parsed,
            privileges(
                GroupAssignmentPolicy::DefaultGroupOnly,
                PermissionLabelPolicy::Forbidden
            )
        );
    }

    /// Only the default group, or no group, can be assigned without the
    /// any-group policy; the error names the row and the column.
    #[test]
    fn group_other_than_default_requires_any_group_policy() {
        let restricted = ImportUsersPrivileges::default();
        let error = ensure_cell_allowed(GROUP_COL_NAME, "admin", TENANT_ID, &restricted, 4)
            .expect_err("a non-default group must be rejected");
        let message = error.to_string();
        assert!(message.contains("row 4"), "{message}");
        assert!(message.contains(GROUP_COL_NAME), "{message}");

        for value in ["", DEFAULT_GROUP_NAME] {
            assert!(
                ensure_cell_allowed(GROUP_COL_NAME, value, TENANT_ID, &restricted, 4).is_ok(),
                "group {value:?} must be accepted"
            );
        }

        let any_group = privileges(
            GroupAssignmentPolicy::AnyGroup,
            PermissionLabelPolicy::Forbidden,
        );
        assert!(ensure_cell_allowed(GROUP_COL_NAME, "admin", TENANT_ID, &any_group, 4).is_ok());
    }

    /// Any non-empty `permission_labels` cell needs the allowed policy, while
    /// an empty cell, such as one in a file exported from the same realm, does
    /// not.
    #[test]
    fn permission_labels_require_allowed_policy() {
        let restricted = ImportUsersPrivileges::default();
        for value in ["label-a", "label-a|label-b", " "] {
            let error = ensure_cell_allowed(PERMISSION_LABELS, value, TENANT_ID, &restricted, 9)
                .expect_err(&format!("labels {value:?} must be rejected"));
            let message = error.to_string();
            assert!(message.contains("row 9"), "{message}");
            assert!(message.contains(PERMISSION_LABELS), "{message}");
        }
        assert!(ensure_cell_allowed(PERMISSION_LABELS, "", TENANT_ID, &restricted, 9).is_ok());

        let allowed = privileges(
            GroupAssignmentPolicy::DefaultGroupOnly,
            PermissionLabelPolicy::Allowed,
        );
        assert!(ensure_cell_allowed(PERMISSION_LABELS, "label-a", TENANT_ID, &allowed, 9).is_ok());
    }

    /// Any non-empty `trustee` cell needs the allowed policy, which the group
    /// and label privileges don't give, while an empty cell does not.
    #[test]
    fn trustee_cells_require_allowed_policy() {
        let all_but_trustee = privileges(
            GroupAssignmentPolicy::AnyGroup,
            PermissionLabelPolicy::Allowed,
        );
        for value in ["trustee1", " "] {
            let error =
                ensure_cell_allowed(TRUSTEE_ATTR_NAME, value, TENANT_ID, &all_but_trustee, 5)
                    .expect_err(&format!("trustee {value:?} must be rejected"));
            let message = error.to_string();
            assert!(message.contains("row 5"), "{message}");
            assert!(message.contains(TRUSTEE_ATTR_NAME), "{message}");
            assert!(
                message.contains(&Permissions::TRUSTEE_WRITE.to_string()),
                "{message}"
            );
        }
        assert!(ensure_cell_allowed(TRUSTEE_ATTR_NAME, "", TENANT_ID, &all_but_trustee, 5).is_ok());

        let allowed = ImportUsersPrivileges {
            trustee: TrusteePolicy::Allowed,
            ..ImportUsersPrivileges::default()
        };
        assert!(ensure_cell_allowed(TRUSTEE_ATTR_NAME, "trustee1", TENANT_ID, &allowed, 5).is_ok());
    }

    /// Columns other than the restricted ones accept any value whatever the
    /// privileges, so ordinary imports are unchanged.
    #[test]
    fn ordinary_columns_are_not_restricted() {
        let restricted = ImportUsersPrivileges::default();
        for column in [USERNAME_COL_NAME, EMAIL_COL_NAME, "customerReference"] {
            assert!(ensure_cell_allowed(column, "admin", TENANT_ID, &restricted, 2).is_ok());
        }
    }

    #[test]
    fn valid_vote_weights_are_accepted() {
        for value in ["1", "5", "100000"] {
            assert!(
                validate_vote_weight(value, 2).is_ok(),
                "vote weight {value} must be accepted"
            );
        }
    }

    #[test]
    fn invalid_vote_weights_are_rejected_naming_row_and_column() {
        for value in ["0", "-1", "1.5", "abc", "100001", ""] {
            let error = validate_vote_weight(value, 7)
                .expect_err(&format!("vote weight {value:?} must be rejected"));
            let message = error.to_string();
            assert!(
                message.contains(VOTE_WEIGHT_ATTR_NAME),
                "error must name the column, got: {message}"
            );
            assert!(
                message.contains("row 7"),
                "error must name the row, got: {message}"
            );
            let problems = crate::services::import::rejection::problems_in(&error)
                .expect("a bad weight carries a problem the Admin Portal can say");
            assert!(
                problems[0]
                    .id
                    .as_deref()
                    .is_some_and(|id| id.starts_with("voters.vote-weight-")),
                "{problems:?}"
            );
            assert_eq!(problems[0].details["row"], "7");
        }
    }

    #[test]
    fn a_misspelled_vote_weight_column_is_a_named_problem() {
        let record = StringRecord::from(vec!["username", "vote_weight"]);
        let error = get_copy_from_query(&record).expect_err("vote_weight must be refused");
        let problems = crate::services::import::rejection::problems_of(&error)
            .expect("a misspelled column carries a problem");
        assert_eq!(
            problems[0].id.as_deref(),
            Some("voters.vote-weight-misspelled")
        );
        assert_eq!(problems[0].details["column"], "vote_weight");
    }

    /// meta#15784: an attribute cell stores the values it names, trimmed. A
    /// blank one stores nothing, so no reader finds an attribute holding "".
    #[test]
    fn attribute_cells_store_only_the_values_they_name() {
        for blank in ["", " ", "\t", "|", "||", " | | "] {
            assert_eq!(
                stage_cell(AUTHORIZED_ELECTION_IDS_NAME, blank.to_string()),
                "",
                "cell {blank:?}"
            );
        }
        assert_eq!(
            stage_cell(
                AUTHORIZED_ELECTION_IDS_NAME,
                " BANGKOK:e1 || BANGKOK:e1:test |".to_string()
            ),
            "BANGKOK:e1|BANGKOK:e1:test"
        );
        // Not attributes: they stay as their own processing left them.
        assert_eq!(
            stage_cell(USERNAME_COL_NAME, " ert-01 ".to_string()),
            " ert-01 "
        );
        assert_eq!(stage_cell("first_name", "Ana | ".to_string()), "Ana | ");
    }

    /// meta#15784, the ERT event's shape: four Post areas and two voters in
    /// each, who carry their area and leave `authorized-election-ids` blank.
    /// Each is stored with its area and no election attribute at all, so the
    /// token mapper and the census let the area decide: the Post's election
    /// and its TEST twin.
    #[tokio::test]
    #[ignore = "requires PostgreSQL configured through KEYCLOAK_DB__*"]
    async fn ert_voters_with_a_blank_election_cell_are_stored_with_their_area_only(
    ) -> anyhow::Result<()> {
        const POST_AREAS: [&str; 4] = [
            "40000000-0000-4000-8000-00000000000a",
            "40000000-0000-4000-8000-00000000000b",
            "40000000-0000-4000-8000-00000000000c",
            "40000000-0000-4000-8000-00000000000d",
        ];
        // The ways a workbook or a CSV editor leaves the cell blank.
        const BLANK_CELLS: [&str; 4] = ["", " ", "|", " || "];
        let columns = [
            USERNAME_COL_NAME,
            AREA_ID_ATTR_NAME,
            AUTHORIZED_ELECTION_IDS_NAME,
            INTERNAL_USER_ID_COL_NAME,
        ];
        let voters = POST_AREAS
            .iter()
            .flat_map(|area| [area, area])
            .enumerate()
            .map(|(index, area)| {
                [
                    format!("ert-{index}"),
                    area.to_string(),
                    BLANK_CELLS[index % BLANK_CELLS.len()].to_string(),
                    Uuid::new_v4().to_string(),
                ]
                .into_iter()
                .zip(columns)
                .map(|(cell, column)| stage_cell(column, cell))
                .collect::<Vec<String>>()
            })
            .collect::<Vec<_>>();

        let pool = crate::services::database::generate_keycloak_pool().await?;
        let mut client = pool.get().await?;
        let transaction = client.transaction().await?;
        transaction
            .batch_execute(
                r#"
                CREATE TEMP TABLE user_entity (
                    id VARCHAR(36) PRIMARY KEY,
                    realm_id VARCHAR(255),
                    email_verified BOOLEAN,
                    created_timestamp BIGINT,
                    email VARCHAR(255),
                    email_constraint VARCHAR(255),
                    enabled BOOLEAN,
                    first_name VARCHAR(255),
                    last_name VARCHAR(255),
                    username VARCHAR(255),
                    not_before INTEGER,
                    UNIQUE (realm_id, username)
                ) ON COMMIT DROP;
                CREATE TEMP TABLE user_attribute (
                    id VARCHAR(36) PRIMARY KEY,
                    user_id VARCHAR(36),
                    name VARCHAR(255),
                    value VARCHAR(255)
                ) ON COMMIT DROP;
                CREATE TEMP TABLE keycloak_group (
                    id VARCHAR(36),
                    name VARCHAR(255),
                    realm_id VARCHAR(36)
                ) ON COMMIT DROP;
                CREATE TEMP TABLE user_group_membership (
                    group_id VARCHAR(36),
                    user_id VARCHAR(36),
                    membership_type VARCHAR(255)
                ) ON COMMIT DROP;
                CREATE TEMP TABLE temp_voters_ert (
                    username VARCHAR,
                    area_id VARCHAR,
                    authorized_election_ids VARCHAR,
                    sequent_internal_user_id VARCHAR
                ) ON COMMIT DROP;
                "#,
            )
            .await?;
        for voter in &voters {
            transaction
                .execute(
                    "INSERT INTO temp_voters_ert VALUES ($1, $2, $3, $4)",
                    &[&voter[0], &voter[1], &voter[2], &voter[3]],
                )
                .await?;
        }
        let columns = columns.map(str::to_string).to_vec();
        transaction
            .batch_execute(&get_insert_user_query(
                TENANT_ID.to_string(),
                REALM_ID.to_string(),
                "temp_voters_ert".to_string(),
                &columns,
                ImportRealm::ElectionEvent,
            )?)
            .await?;

        let rows = transaction
            .query(
                "SELECT ue.username, ua.name, ua.value \
                 FROM user_attribute ua JOIN user_entity ue ON ue.id = ua.user_id",
                &[],
            )
            .await?;
        transaction.rollback().await?;

        let mut stored: BTreeMap<String, BTreeMap<String, Vec<String>>> = BTreeMap::new();
        for row in rows {
            stored
                .entry(row.get(0))
                .or_default()
                .entry(row.get(1))
                .or_default()
                .push(row.get(2));
        }
        assert_eq!(stored.len(), 8, "{stored:?}");
        for voter in &voters {
            let expected = BTreeMap::from([
                (AREA_ID_ATTR_NAME.to_string(), vec![voter[1].clone()]),
                (TENANT_ID_ATTR_NAME.to_string(), vec![TENANT_ID.to_string()]),
            ]);
            assert_eq!(stored.get(&voter[0]), Some(&expected), "{}", voter[0]);
        }
        Ok(())
    }

    /// The tables of Keycloak that the import reads and writes.
    const KEYCLOAK_TABLES: &str = "
        CREATE TABLE realm(id varchar(36) PRIMARY KEY, name varchar(255), duplicate_emails_allowed boolean NOT NULL DEFAULT false);
        CREATE TABLE user_entity(id varchar(36) PRIMARY KEY, email varchar(255), email_constraint varchar(255), email_verified boolean NOT NULL DEFAULT false, enabled boolean NOT NULL DEFAULT false, first_name varchar(255), last_name varchar(255), realm_id varchar(255), username varchar(255), created_timestamp bigint, not_before integer NOT NULL DEFAULT 0, UNIQUE (realm_id, email_constraint), UNIQUE (realm_id, username));
        CREATE TABLE user_attribute(name varchar(255) NOT NULL, value varchar(255), user_id varchar(36) NOT NULL REFERENCES user_entity(id), id varchar(36) PRIMARY KEY);
        CREATE TABLE credential(id varchar(36) PRIMARY KEY, type varchar(255), user_id varchar(36) REFERENCES user_entity(id), created_date bigint, user_label varchar(255), secret_data text, credential_data text, priority integer);
        CREATE TABLE keycloak_group(id varchar(36) PRIMARY KEY, name varchar(255), realm_id varchar(36));
        CREATE TABLE user_group_membership(group_id varchar(36) NOT NULL, user_id varchar(36) NOT NULL REFERENCES user_entity(id), membership_type varchar(255) NOT NULL, PRIMARY KEY (group_id, user_id));
        CREATE TABLE required_action_provider(id varchar(36) PRIMARY KEY, alias varchar(255), realm_id varchar(36), enabled boolean NOT NULL DEFAULT false);
        CREATE TABLE user_required_action(user_id varchar(36) NOT NULL REFERENCES user_entity(id), required_action varchar(255) NOT NULL, PRIMARY KEY (required_action, user_id));";

    #[tokio::test]
    #[ignore = "requires a PostgreSQL server at HASURA_DB__*, for a throwaway database"]
    async fn voters_are_created_in_chunks_or_not_at_all() -> Result<()> {
        use crate::services::database::has_own_database;
        use std::io::Write;

        if !has_own_database(
            "services::import::import_users::tests::voters_are_created_in_chunks_or_not_at_all",
        )
        .await
        {
            return Ok(());
        }

        let keycloak = get_keycloak_pool().await.get().await.context("Keycloak")?;
        keycloak.batch_execute(KEYCLOAK_TABLES).await?;
        keycloak
            .execute(
                "INSERT INTO realm(id, name) VALUES ($1, $2)",
                &[&REALM_ID, &get_tenant_realm(TENANT_ID)],
            )
            .await?;
        keycloak
            .execute(
                "INSERT INTO keycloak_group(id, name, realm_id) VALUES ('group', 'voter', $1)",
                &[&REALM_ID],
            )
            .await?;
        let mut hasura = get_hasura_pool().await.get().await.context("Hasura")?;
        let hasura_transaction = hasura.transaction().await?;

        // Two full chunks, one that ends exactly at the limit, and a short one.
        for (extra, duplicate) in [(0, false), (7, false), (7, true)] {
            keycloak
                .batch_execute("TRUNCATE user_entity CASCADE")
                .await?;
            let voters = 2 * IMPORT_CHUNK_SIZE + extra;
            let mut file = NamedTempFile::new().context("file")?;
            writeln!(file, "username,email,member-number").context("header")?;
            for voter in 0..voters {
                // The same username, in the first chunk and in the last one.
                let name = if duplicate && voter == voters - 1 {
                    0
                } else {
                    voter
                };
                writeln!(file, "Voter{name},v{voter}@example.com,{voter}|M{voter}")
                    .context("row")?;
            }
            file.flush().context("flush")?;
            assert_eq!(count_voters(&file, b',')?, voters as u64);

            let (progress, current) = TaskProgressReporter::in_memory();
            let result = import_users_file(
                &hasura_transaction,
                &NamedTempFile::from_parts(file.reopen().context("open")?, file.into_temp_path()),
                b',',
                None,
                TENANT_ID.to_string(),
                true,
                false,
                None,
                ImportUsersPrivileges::default(),
                &progress,
            )
            .await;
            let count = |query: &'static str| {
                let keycloak = &keycloak;
                async move {
                    keycloak
                        .query_one(query, &[])
                        .await
                        .map(|row| row.get::<_, i64>(0) as usize)
                }
            };
            if duplicate {
                assert!(result.is_err());
                assert_eq!(count("SELECT count(*) FROM user_entity").await?, 0);
                continue;
            }
            assert_eq!(result?.accepted_count, voters as u64);
            assert_eq!(count("SELECT count(*) FROM user_entity").await?, voters);
            assert_eq!(
                count("SELECT count(DISTINCT user_id) FROM user_group_membership").await?,
                voters
            );
            // Both values of the attribute, and the tenant, of each voter.
            assert_eq!(
                count(
                    "SELECT count(*) FROM user_attribute a JOIN user_entity u ON u.id = a.user_id
                     WHERE (a.name = 'member-number' AND u.username IN ('voter' || a.value, 'voter' || substr(a.value, 2)))
                        OR a.name = 'tenant-id'"
                )
                .await?,
                3 * voters
            );
            let (stored, lines) = current();
            let stored = stored.expect("progress");
            assert_eq!(stored.percentage, Some(CREATING_END_PERCENTAGE));
            assert_eq!(stored.done, Some(voters as u64));
            assert_eq!(
                lines,
                [format!(
                    "Creating {}",
                    format_amount(voters as u64, "voter", "voters")
                )]
            );
        }
        Ok(())
    }
}
