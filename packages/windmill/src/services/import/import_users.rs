// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::area::get_areas_by_name;
use crate::postgres::keycloak_realm;
use crate::postgres::keycloak_realm::get_duplicate_emails_allowed;
use crate::services::database::{get_hasura_pool, get_keycloak_pool};
use crate::services::electoral_log::{
    post_voter_secret_attribute_audit_with_transaction, ElectoralLogAdminContext,
    VoterSecretAttributeAction, VoterSecretAttributeAudit,
};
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
use sequent_core::services::keycloak::{
    get_event_realm, get_tenant_realm, MULTIVALUE_USER_ATTRIBUTE_SEPARATOR,
};
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::keycloak::{
    AREA_ID_ATTR_NAME, MAX_VOTE_WEIGHT, MIN_VOTE_WEIGHT, PERMISSION_LABELS, TENANT_ID_ATTR_NAME,
    VOTE_WEIGHT_ATTR_NAME,
};
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;
use std::sync::LazyLock;
use tempfile::NamedTempFile;
use tokio_postgres::binary_copy::BinaryCopyInWriter;
use tokio_postgres::types::{ToSql, Type};
use tracing::{debug, info, instrument};
use uuid::Uuid;

pub static HEADER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-zA-Z0-9._-]+$").expect("Failed to build header regex"));
static PBKDF2_ITERATIONS: LazyLock<NonZeroU32> =
    LazyLock::new(|| NonZeroU32::new(27_500).expect("PBKDF2_ITERATIONS must be non-zero"));
const NUMBER_OF_ITERATIONS_COL_NAME: &str = "num_of_iterations";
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
/// Creating the voters takes the import up to this percentage. The rest is the
/// database maintenance that follows.
pub const CREATING_END_PERCENTAGE: u8 = 95;
static PBKDF2_ALGORITHM: pbkdf2::Algorithm = pbkdf2::PBKDF2_HMAC_SHA256;
const CREDENTIAL_LEN: usize = digest::SHA256_OUTPUT_LEN;
pub type Credential = [u8; CREDENTIAL_LEN];

/// Validates a non-empty `vote-weight` cell. The bulk import writes straight
/// into Keycloak's tables, bypassing the realm user profile validators, so this
/// is the only place a bad weight is caught before it reaches the tally.
fn validate_vote_weight(value: &str, row: usize) -> Result<u64> {
    let weight: u64 = value.parse().map_err(|_| {
        anyhow!(
            "Invalid `{VOTE_WEIGHT_ATTR_NAME}` value {value:?} on row {row}: \
             must be a whole number between 1 and {MAX_VOTE_WEIGHT}"
        )
    })?;
    if !(MIN_VOTE_WEIGHT..=MAX_VOTE_WEIGHT).contains(&weight) {
        return Err(anyhow!(
            "Invalid `{VOTE_WEIGHT_ATTR_NAME}` value {value:?} on row {row}: \
             must be between {MIN_VOTE_WEIGHT} and {MAX_VOTE_WEIGHT}"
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

/// What the user who started an import is allowed to grant through it. The
/// task caller derives it from that user's permissions; a body without it gets
/// the restrictive defaults.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportUsersPrivileges {
    pub group_assignment: GroupAssignmentPolicy,
    pub permission_labels: PermissionLabelPolicy,
}

/// Refuses a cell that sets something the importing user may not set.
///
/// Every imported user gets the id of the tenant being imported into, so a
/// `tenant-id` cell may only be empty or repeat that id. The `group_name` and
/// `permission_labels` columns are checked against the caller's privileges.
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
        _ => Ok(()),
    }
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
            return Err(anyhow!(
                "Column `{header}` is not recognised. The per-voter vote weight \
                 column is spelled exactly `{VOTE_WEIGHT_ATTR_NAME}`, in lower \
                 case and hyphenated"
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
            return Err(anyhow!(
                "Duplicate column `{column_name}` in the import file: two headers \
                 map to the same field"
            ));
        }
        seen.push(sanitized);
    }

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

/*
 * Insert the voters from the temporal voters table into the user_element
 * and user_attribute tables. For each user, we enter in a single query
 * (using WITH statements or similar if need be) the user in the
 * "user_entity" table and multiple user attributesin "user_attribute"
 * table.
 */
#[instrument(err)]
fn get_insert_user_query(
    tenant_id: String,
    realm_id: String,
    voters_table: String,
    voters_table_columns: &Vec<String>,
    duplicate_emails_allowed: bool,
) -> anyhow::Result<String> {
    parse_uuid_v4(&tenant_id)
        .with_context(|| format!("invalid v4 UUID for tenant_id: {}", tenant_id))?;
    parse_uuid_v4(&realm_id)
        .with_context(|| format!("invalid v4 UUID for realm_id: {}", realm_id))?;
    let realm_id = escape_sql_literal(&realm_id);
    let tenant_id = escape_sql_literal(&tenant_id);
    let voters_table = escape_sql_identifier(&voters_table);

    // Build the INSERT query for user_entity
    let user_entity_columns = vec![
        "id",
        "email",
        "email_constraint",
        "enabled",
        "first_name",
        "last_name",
        "username",
        "not_before",
    ];
    let select_columns: Vec<String> = user_entity_columns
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
                    if duplicate_emails_allowed {
                        "gen_random_uuid()::text".to_string()
                    } else if voters_table_columns.contains(&"email".to_string()) {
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
        user_entity_columns.join(", "),
        select_columns.join(", "),
        voters_table,
    );

    // Assume all other columns are user attributes
    let user_attributes = voters_table_columns
        .clone()
        .into_iter()
        .filter(|col| {
            !user_entity_columns.contains(&col.as_str())
                && !RESERVED_COL_NAMES.iter().any(|&s| s == col)
                && !col.starts_with(ELECTION_COL_PREFIX)
        })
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

    let ret = format!(
        r#"
            WITH 
                new_user AS (
                    {user_entity_query}
                )
                {credentials_query}
                {group_query}
            {user_attribute_query};
            "#
    );
    info!("ret = {ret}");
    Ok(ret)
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
) -> Result<()> {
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
        .context("Error starting Keycloak transaction")?;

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
            return Err(Error::String(format!(
                "Error obtaining copy_from query: {err}"
            )));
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

    let duplicate_emails_allowed = get_duplicate_emails_allowed(&keycloak_transaction, &realm_id)
        .await
        .map_err(|err| Error::String(format!("Error obtaining duplicate_emails_allowed: {err}")))?;

    let insert_user_query = match get_insert_user_query(
        tenant_id.clone(),
        realm_id,
        voters_table.clone(),
        &voters_table_processed_columns_names,
        duplicate_emails_allowed,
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
                    return Err(Error::String(format!("Error reading CSV record: {err}")));
                }
            };
            owned_data.clear();
            let user_id = Uuid::new_v4().to_string();

            let mut password_salt: Option<String> = None;
            let mut hashed_password: Option<String> = None;
            let mut num_of_iterations = *PBKDF2_ITERATIONS;
            let mut password: Option<String> = None;
            for (data, column_name) in record.iter().zip(voters_table_input_columns_names.iter()) {
                ensure_cell_allowed(column_name, data, &tenant_id, &privileges, row_number)?;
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
                        column_name if column_name == USERNAME_COL_NAME => data.to_lowercase(),
                        column_name if column_name == EMAIL_COL_NAME => data.to_lowercase(),
                        column_name if column_name == EMAIL_VERIFIED_COL_NAME => data.to_lowercase(),
                        _ => data.to_string(),
                    };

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

                if column_name == PASSWORD_COL_NAME {
                    password = Some(data.to_string());
                } else if column_name == NUMBER_OF_ITERATIONS_COL_NAME {
                    num_of_iterations = match data.parse::<u32>() {
                        Ok(value) => NonZeroU32::new(value).unwrap_or(*PBKDF2_ITERATIONS),
                        Err(_) => *PBKDF2_ITERATIONS,
                    };
                } else if column_name == SALT_COL_NAME {
                    password_salt = Some(data.to_string());
                } else if column_name == HASHED_PASSWORD_COL_NAME {
                    hashed_password = Some(data.to_string());
                } else {
                    owned_data.push(processed_data);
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

            let row: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = owned_data
                .iter()
                .map(|data| data as &(dyn tokio_postgres::types::ToSql + Sync))
                .collect();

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
            .context("Error executing INSERT USER transaction")?;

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

    if let Err(err) = keycloak_transaction.commit().await {
        return Err(Error::String(format!(
            "Error committing transaction: {err}"
        )));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use csv::StringRecord;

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
        }
    }

    const TENANT_ID: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
    const OTHER_TENANT_ID: &str = "0c5bb0b5-4bb0-4d0f-a8fb-2c7a0f1d6c11";
    const REALM_ID: &str = "33f18502-a67c-4853-8333-a58630663559";

    fn insert_query_for(columns: &[&str]) -> String {
        let columns = columns
            .iter()
            .map(|column| column.to_string())
            .collect::<Vec<String>>();
        get_insert_user_query(
            TENANT_ID.to_string(),
            REALM_ID.to_string(),
            "temp_voters_1".to_string(),
            &columns,
            false,
        )
        .expect("query builds")
    }

    fn privileges(
        group_assignment: GroupAssignmentPolicy,
        permission_labels: PermissionLabelPolicy,
    ) -> ImportUsersPrivileges {
        ImportUsersPrivileges {
            group_assignment,
            permission_labels,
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
        for value in [
            "1",
            "5",
            "100000",
            "100001",
            "150000",
            "1000000",
            "12000000",
            "4294967295",
        ] {
            assert!(
                validate_vote_weight(value, 2).is_ok(),
                "vote weight {value} must be accepted"
            );
        }
    }

    #[test]
    fn invalid_vote_weights_are_rejected_naming_row_and_column() {
        for value in [
            "0",
            "-1",
            "1.5",
            "25.50",
            "62,75",
            "1e6",
            "abc",
            "4294967296",
            "18446744073709551616",
            "",
        ] {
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
        }
    }

    /// The tables of Keycloak that the import reads and writes.
    const KEYCLOAK_TABLES: &str = "
        DROP TABLE IF EXISTS realm, user_entity, user_attribute, credential, keycloak_group, user_group_membership;
        CREATE TABLE realm(id varchar(36) PRIMARY KEY, name varchar(255), duplicate_emails_allowed boolean NOT NULL DEFAULT false);
        CREATE TABLE user_entity(id varchar(36) PRIMARY KEY, email varchar(255), email_constraint varchar(255), email_verified boolean NOT NULL DEFAULT false, enabled boolean NOT NULL DEFAULT false, first_name varchar(255), last_name varchar(255), realm_id varchar(255), username varchar(255), created_timestamp bigint, not_before integer NOT NULL DEFAULT 0, UNIQUE (realm_id, email_constraint), UNIQUE (realm_id, username));
        CREATE TABLE user_attribute(name varchar(255) NOT NULL, value varchar(255), user_id varchar(36) NOT NULL REFERENCES user_entity(id), id varchar(36) PRIMARY KEY);
        CREATE TABLE credential(id varchar(36) PRIMARY KEY, type varchar(255), user_id varchar(36) REFERENCES user_entity(id), created_date bigint, user_label varchar(255), secret_data text, credential_data text, priority integer);
        CREATE TABLE keycloak_group(id varchar(36) PRIMARY KEY, name varchar(255), realm_id varchar(36));
        CREATE TABLE user_group_membership(group_id varchar(36) NOT NULL, user_id varchar(36) NOT NULL REFERENCES user_entity(id), membership_type varchar(255) NOT NULL, PRIMARY KEY (group_id, user_id));";

    #[tokio::test]
    #[ignore = "requires disposable PostgreSQL; use scripts/test_ballot_files.py"]
    async fn voters_are_created_in_chunks_or_not_at_all() -> Result<()> {
        use std::io::Write;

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
            result?;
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
