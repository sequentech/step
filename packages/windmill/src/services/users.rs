// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::area::get_areas;
use crate::postgres::cast_vote::{get_voter_cast_vote_state, VoterCastVoteState};
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::keycloak_realm::find_realm_id;
use crate::services::cast_votes::{get_users_with_vote_info, CastVoteStatus};
use crate::services::ceremonies::election_electorates::authorization_alias;
use crate::services::database::PgConfig;
use crate::services::election::is_election_event_locked_down;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use futures::TryStreamExt;
use keycloak::types::GroupRepresentation;
use keycloak::KeycloakError;
use sequent_core::serialization::deserialize_with_path::deserialize_value;
use sequent_core::services::keycloak::{get_event_realm, KeycloakAdminClient, PubKeycloakAdmin};
use sequent_core::types::keycloak::*;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::cmp::min;
use std::env;
use std::path::PathBuf;
use std::str::FromStr;
use std::{
    collections::{HashMap, HashSet},
    convert::From,
};
use strum_macros::{Display, EnumString};

use crate::services::sql_utils::{escape_sql_identifier, escape_sql_literal};
use sequent_core::services::uuid_validation::parse_uuid_v4;
use tokio::fs::File;
use tokio::io::{copy, AsyncWriteExt, BufWriter};
use tokio_postgres::row::Row;
use tokio_postgres::types::ToSql;
use tokio_util::io::StreamReader;
use tracing::error;
use tracing::{debug, info, instrument};
use uuid::Uuid;

pub const VALIDATE_ID_ATTR_NAME: &str = "sequent.read-only.id-card-number-validated";
pub const DELEGATE_TO_ATTR_NAME: &str = "delegate-vote-to";
pub const VALIDATE_ID_REGISTERED_VOTER: &str = "VERIFIED";

/// A voter's current Sequent-side state, as far as reconciliation cares.
#[derive(Debug, Clone)]
pub struct VoterSnapshot {
    pub username: String,
    /// Keycloak's own internal user id (`user_entity.id`) — same value
    /// `cast_vote.voter_id_string` carries (as text there), so this is what
    /// actually matches against the event-wide cast-vote state map;
    /// `username` is a separate, mutable-in-theory identifier not safe to key
    /// that lookup on.
    pub voter_id: Uuid,
    pub enabled: bool,
    /// The voter's resolved area name (`WARD-SCHOOLBOARD-POLL`, uppercased —
    /// see `reconciliation::snapshot`), `None` if their `area-id` attribute
    /// doesn't resolve to a known area (or is unset).
    pub area_name: Option<String>,
    pub dob: Option<String>,
    /// Raw `voted-channel` attribute value; `None` means no channel is
    /// recorded, which is not proof the voter has not voted (see
    /// `has_valid_internet_vote`). File-side comparisons normalize this value
    /// explicitly at the boundary.
    pub voted_channel: Option<String>,
    pub has_valid_internet_vote: bool,
    pub has_unresolved_internet_vote: bool,
    /// Raw `disable-comment` attribute value (`sequent_core::types::keycloak::DISABLE_COMMENT`),
    /// used by `diff.rs` to classify an already-disabled voter — see the
    /// classification rules in `reconciliation::diff::classify_file_row`.
    pub disable_comment: Option<String>,
}

const VOTER_SNAPSHOT_PAGE_SIZE: i64 = 5_000;

/// One keyset-paginated page of the realm's voter-group users, ordered by
/// username, with every attribute. Restricting the query to the configured
/// voter group prevents service accounts and administrators in the same
/// realm from being emitted as Sequent-only voters. `after_username` is the
/// last username of the previous page (`None` for the first page); an empty
/// result means the scan is done.
///
/// Kept as a direct query against Keycloak's own Postgres rather than the
/// Admin REST API (`GET /admin/realms/{realm}/users`, see
/// `sequent_core::services::keycloak::admin_client`): that endpoint only
/// offers offset-based (`first`/`max`) pagination, which is not
/// concurrency-safe — a user created or deleted elsewhere in the realm while
/// a scan is in progress shifts every later offset, silently skipping or
/// duplicating voters. The keyset scan here (`username > $2`) doesn't have
/// that failure mode, which reconciliation (needing to see every voter
/// exactly once) depends on.
#[instrument(skip(keycloak_transaction, areas_by_id), err)]
pub async fn fetch_realm_voter_snapshots_page(
    keycloak_transaction: &Transaction<'_>,
    realm: &str,
    voter_group_name: &str,
    after_username: Option<&str>,
    areas_by_id: &HashMap<String, String>,
) -> Result<Vec<VoterSnapshot>> {
    let statement = keycloak_transaction
        .prepare(
            r#"
                SELECT
                    u.id AS voter_id,
                    u.username,
                    u.enabled,
                    json_object_agg(ua.name, ua.value) FILTER (WHERE ua.name IS NOT NULL) AS attributes
                FROM user_entity u
                INNER JOIN realm AS ra ON ra.id = u.realm_id
                INNER JOIN user_group_membership ugm ON ugm.user_id = u.id
                INNER JOIN keycloak_group kg ON kg.id = ugm.group_id AND kg.realm_id = u.realm_id
                LEFT JOIN user_attribute ua ON ua.user_id = u.id
                WHERE ra.name = $1
                    AND kg.name = $2
                    AND u.username > $3
                GROUP BY u.id, u.username, u.enabled
                ORDER BY u.username
                LIMIT $4
            "#,
        )
        .await?;

    let rows: Vec<Row> = keycloak_transaction
        .query(
            &statement,
            &[
                &realm,
                &voter_group_name,
                &after_username.unwrap_or(""),
                &VOTER_SNAPSHOT_PAGE_SIZE,
            ],
        )
        .await?;

    Ok(rows
        .into_iter()
        .filter_map(|row| voter_snapshot_row_to_snapshot(row, areas_by_id))
        .collect())
}

/// Batch-fetches voter-group snapshots for exactly the usernames named in
/// `usernames` (typically one reconciliation-file batch's worth of
/// `VoterID`s), in a single round trip via `= ANY($2)` — the file-driven
/// counterpart to `fetch_realm_voter_snapshots_page`'s Sequent-driven
/// pagination, so reconciliation never needs the whole file's rows resident
/// in memory to look voters up. A username with no matching row simply
/// isn't present in the result; the caller treats that as "this file row's
/// voter doesn't exist in Sequent" (D, forward direction). `usernames` are
/// compared as stored, so they must already be in Keycloak's form
/// (`normalize_username`).
#[instrument(skip(keycloak_transaction, areas_by_id, usernames), err)]
pub async fn fetch_realm_voter_snapshots_by_usernames(
    keycloak_transaction: &Transaction<'_>,
    realm: &str,
    voter_group_name: &str,
    usernames: &[String],
    areas_by_id: &HashMap<String, String>,
) -> Result<Vec<VoterSnapshot>> {
    if usernames.is_empty() {
        return Ok(Vec::new());
    }

    let statement = keycloak_transaction
        .prepare(
            r#"
                SELECT
                    u.id AS voter_id,
                    u.username,
                    u.enabled,
                    json_object_agg(ua.name, ua.value) FILTER (WHERE ua.name IS NOT NULL) AS attributes
                FROM user_entity u
                INNER JOIN realm AS ra ON ra.id = u.realm_id
                INNER JOIN user_group_membership ugm ON ugm.user_id = u.id
                INNER JOIN keycloak_group kg ON kg.id = ugm.group_id AND kg.realm_id = u.realm_id
                LEFT JOIN user_attribute ua ON ua.user_id = u.id
                WHERE ra.name = $1
                    AND kg.name = $2
                    AND u.username = ANY($3)
                GROUP BY u.id, u.username, u.enabled
            "#,
        )
        .await?;

    let rows: Vec<Row> = keycloak_transaction
        .query(&statement, &[&realm, &voter_group_name, &usernames])
        .await?;

    Ok(rows
        .into_iter()
        .filter_map(|row| voter_snapshot_row_to_snapshot(row, areas_by_id))
        .collect())
}

#[instrument(skip(row, areas_by_id))]
fn voter_snapshot_row_to_snapshot(
    row: Row,
    areas_by_id: &HashMap<String, String>,
) -> Option<VoterSnapshot> {
    let voter_id: String = row.get("voter_id");
    let voter_id = Uuid::parse_str(&voter_id).ok()?;
    let username: String = row.get("username");
    let enabled: bool = row.get("enabled");
    let attributes: Option<serde_json::Value> = row.get("attributes");
    let attributes = attributes.unwrap_or(serde_json::Value::Null);

    let attr = |key: &str| -> Option<String> {
        attributes
            .get(key)
            .and_then(|value| value.as_str())
            .map(str::to_string)
    };

    let area_id = attr(AREA_ID_ATTR_NAME);
    let area_name = area_id.and_then(|id| areas_by_id.get(&id).cloned());

    Some(VoterSnapshot {
        username,
        voter_id,
        enabled,
        area_name,
        dob: attr(DATE_OF_BIRTH),
        voted_channel: attr(VOTED_CHANNEL),
        has_valid_internet_vote: false, // filled in by reconciliation's event-wide vote-state query
        has_unresolved_internet_vote: false, // filled in by reconciliation's event-wide vote-state query
        disable_comment: attr(DISABLE_COMMENT),
    })
}

#[instrument(skip(hasura_transaction), err)]
async fn get_area_ids(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: Option<String>,
    election_id: Option<String>,
    area_id: Option<String>,
    param_number: i32,
) -> Result<(Option<Vec<String>>, String, String)> {
    let tenant_uuid = parse_uuid_v4(&tenant_id)?;
    let election_event_uuid: Option<Uuid> = election_event_id
        .map(|val| parse_uuid_v4(&val))
        .transpose()
        .map_err(|err| anyhow!("Error parsing election_event_id as UUID: {}", err))?;

    if election_event_uuid.is_none() {
        return Ok((None, "".to_string(), "".to_string()));
    }
    let is_explicit_election_filter = election_id.is_some();
    let election_uuid: Option<Uuid> = election_id
        .map(|val| parse_uuid_v4(&val))
        .transpose()
        .map_err(|err| anyhow!("Error parsing election_id as UUID: {}", err))?;

    let is_explicit_area_filter = area_id.is_some();
    let area_ids: Vec<String> = match area_id {
        Some(area_id_value) => vec![area_id_value],
        None => {
            // LEFT JOINed (not INNER) so areas with no contest at all still come back
            // when no specific election is requested ($3 IS NULL) — otherwise voters
            // in such an area silently vanish from the list instead of showing up so
            // an admin can reassign them. When $3 IS a specific election, the WHERE
            // still requires a matching contest, so callers like get_total_voters
            // (participation report denominator) keep excluding areas that can't
            // vote in that election — this must stay that way, or reports miscount.
            let areas_statement = hasura_transaction
                .prepare(
                    r#"
                SELECT DISTINCT
                    a.id::VARCHAR
                FROM
                    sequent_backend.area a
                LEFT JOIN
                    sequent_backend.area_contest ac ON a.id = ac.area_id AND ac.tenant_id = $1 AND ac.election_event_id = $2
                LEFT JOIN
                    sequent_backend.contest c ON ac.contest_id = c.id AND c.tenant_id = $1 AND c.election_event_id = $2
                WHERE
                    a.tenant_id = $1 AND
                    a.election_event_id = $2 AND
                    ($3::uuid IS NULL OR c.election_id = $3::uuid);
            "#,
                )
                .await?;
            let rows: Vec<Row> = hasura_transaction
                .query(
                    &areas_statement,
                    &[&tenant_uuid, &election_event_uuid, &election_uuid],
                )
                .await
                .map_err(|err| anyhow!("Error running the areas query: {}", err))?;
            let area_ids: Vec<String> = rows
                .into_iter()
                .map(|row| -> Result<String> {
                    Ok(row
                        .try_get::<&str, String>("id")
                        .map_err(|err| anyhow!("Error getting the area id of a row: {}", err))?)
                })
                .collect::<Result<Vec<String>>>()
                .map_err(|err| anyhow!("Error getting the areas ids: {}", err))?;
            area_ids
        }
    };

    debug!("area_ids: {area_ids:?}");
    // LEFT JOIN so voters with no area-id attribute still produce a row
    // (area_attr.user_id IS NULL) instead of being dropped by the join.
    let area_ids_join_clause = format!(
        r#"
    LEFT JOIN
        user_attribute AS area_attr ON u.id = area_attr.user_id AND area_attr.name = '{AREA_ID_ATTR_NAME}'
    "#,
    );
    let area_ids_where_clause = if is_explicit_area_filter || is_explicit_election_filter {
        // A specific area, or a specific election within the event, was
        // requested — keep strict matching. Relaxing this for the
        // election-scoped case would let voters with no area attribute
        // count toward that election's totals (e.g. get_total_voters,
        // the participation report denominator) even though they have no
        // contest to vote in for it.
        format!(
            r#"
    AND area_attr.value = ANY(${})
    "#,
            param_number,
        )
    } else {
        // Fully unscoped request (no area, no election): also surface voters
        // with no area assigned so they show up to be reviewed/reassigned.
        format!(
            r#"
    AND (
        area_attr.value = ANY(${}) OR area_attr.user_id IS NULL
    )
    "#,
            param_number,
        )
    };

    Ok((Some(area_ids), area_ids_join_clause, area_ids_where_clause))
}

/// Which optional multiplicity column the voter dump emits, if any. Delegated
/// voting and voter-weighted voting are mutually exclusive, so this is one
/// choice rather than two independent flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoterMultiplicityColumn {
    None,
    DelegateCount,
    VoteWeight,
}

/// A voter field the tally census reads when the tally runs. Changing one
/// can leave a cast ballot out of the tally or change how many times it
/// counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CensusAttribute {
    Enabled,
    AreaId,
    AuthorizedElectionIds,
    VoteWeight,
    DelegateVoteTo,
}

impl CensusAttribute {
    const KEYCLOAK_ATTRIBUTES: [CensusAttribute; 4] = [
        CensusAttribute::AreaId,
        CensusAttribute::AuthorizedElectionIds,
        CensusAttribute::VoteWeight,
        CensusAttribute::DelegateVoteTo,
    ];

    pub fn name(self) -> &'static str {
        match self {
            CensusAttribute::Enabled => "enabled",
            CensusAttribute::AreaId => AREA_ID_ATTR_NAME,
            CensusAttribute::AuthorizedElectionIds => AUTHORIZED_ELECTION_IDS_NAME,
            CensusAttribute::VoteWeight => VOTE_WEIGHT_ATTR_NAME,
            CensusAttribute::DelegateVoteTo => DELEGATE_TO_ATTR_NAME,
        }
    }
}

impl std::fmt::Display for CensusAttribute {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.name())
    }
}

fn census_values(values: Option<&Vec<String>>) -> Vec<&str> {
    let mut values: Vec<&str> = values.into_iter().flatten().map(String::as_str).collect();
    values.sort_unstable();
    values
}

/// The census attributes an edit of `current` would change. `enabled` and
/// `attributes` are what the edit writes; an attribute it leaves out keeps
/// its value, as `KeycloakAdminClient::edit_user` merges attributes.
pub fn changed_census_attributes(
    current: &User,
    enabled: Option<bool>,
    attributes: &HashMap<String, Vec<String>>,
) -> Vec<CensusAttribute> {
    let mut changed = vec![];
    if enabled.is_some_and(|enabled| Some(enabled) != current.enabled) {
        changed.push(CensusAttribute::Enabled);
    }
    for attribute in CensusAttribute::KEYCLOAK_ATTRIBUTES {
        let Some(requested) = attributes.get(attribute.name()) else {
            continue;
        };
        let current_values = current
            .attributes
            .as_ref()
            .and_then(|current| current.get(attribute.name()));
        if census_values(Some(requested)) != census_values(current_values) {
            changed.push(attribute);
        }
    }
    changed
}

/// Why an edit changing `changed` must be refused: the voter has a valid or
/// in-progress ballot.
pub fn census_change_refusal(
    state: &VoterCastVoteState,
    changed: &[CensusAttribute],
) -> Option<String> {
    if changed.is_empty() || !state.has_active_vote() {
        return None;
    }
    let names: Vec<String> = changed.iter().map(ToString::to_string).collect();
    Some(format!(
        "Cannot change {} of a voter who has cast a ballot",
        names.join(", ")
    ))
}

/// Why an edit changing `changed` must be refused on a locked-down election
/// event.
pub fn census_change_locked_down_refusal(changed: &[CensusAttribute]) -> String {
    let names: Vec<String> = changed.iter().map(ToString::to_string).collect();
    format!(
        "Cannot change {} while the election event is locked down",
        names.join(", ")
    )
}

/// The delegates whose delegator count an edit of `current` changes. A
/// delegate's ballot counts once for each voter delegating to them, so
/// these are the ballots a delegation change reweights.
pub fn reweighted_delegates(
    current: &User,
    attributes: &HashMap<String, Vec<String>>,
) -> Vec<String> {
    let Some(requested) = attributes.get(DELEGATE_TO_ATTR_NAME) else {
        return vec![];
    };
    let current_values = current
        .attributes
        .as_ref()
        .and_then(|current| current.get(DELEGATE_TO_ATTR_NAME));
    let mut balance: HashMap<&str, i64> = HashMap::new();
    for username in current_values.into_iter().flatten() {
        *balance.entry(username.as_str()).or_default() -= 1;
    }
    for username in requested {
        *balance.entry(username.as_str()).or_default() += 1;
    }
    let mut delegates: Vec<String> = balance
        .into_iter()
        .filter(|(username, count)| *count != 0 && !username.is_empty())
        .map(|(username, _)| username.to_string())
        .collect();
    delegates.sort_unstable();
    delegates
}

/// Why an edit of the election event voter `current` must be refused, if it
/// must: it changes a census attribute that counts a valid or in-progress
/// ballot. That is the voter's own ballot or, for a delegation change, the
/// ballot of each delegate the change adds the voter to or removes them
/// from.
#[instrument(
    skip(hasura_transaction, keycloak_transaction, current, attributes),
    err
)]
pub async fn census_edit_refusal(
    hasura_transaction: &Transaction<'_>,
    keycloak_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    current: &User,
    enabled: Option<bool>,
    attributes: &HashMap<String, Vec<String>>,
) -> Result<Option<String>> {
    let changed = changed_census_attributes(current, enabled, attributes);
    if changed.is_empty() {
        return Ok(None);
    }
    if is_election_event_locked_down(tenant_id, election_event_id).await? {
        return Ok(Some(census_change_locked_down_refusal(&changed)));
    }
    let user_id = current
        .id
        .as_deref()
        .ok_or_else(|| anyhow!("The voter has no id"))?;
    let tenant_uuid = parse_uuid_v4(tenant_id)?;
    let election_event_uuid = parse_uuid_v4(election_event_id)?;
    let state = get_voter_cast_vote_state(
        hasura_transaction,
        &tenant_uuid,
        &election_event_uuid,
        user_id,
    )
    .await?;
    if let Some(reason) = census_change_refusal(&state, &changed) {
        return Ok(Some(reason));
    }

    let realm = get_event_realm(tenant_id, election_event_id);
    for delegate in reweighted_delegates(current, attributes) {
        for delegate_id in get_users_by_username(keycloak_transaction, &realm, &delegate).await? {
            let state = get_voter_cast_vote_state(
                hasura_transaction,
                &tenant_uuid,
                &election_event_uuid,
                &delegate_id,
            )
            .await?;
            if state.has_active_vote() {
                return Ok(Some(format!(
                    "Cannot change {} while the delegate {delegate} has cast a ballot",
                    CensusAttribute::DelegateVoteTo
                )));
            }
        }
    }
    Ok(None)
}

#[instrument(skip(keycloak_transaction), err)]
pub async fn list_keycloak_enabled_users_by_area_id_and_authorized_elections(
    keycloak_transaction: &Transaction<'_>,
    realm: &str,
    area_id: &str,
    election_alias: &str,
    output_file: &PathBuf,
    multiplicity_column: VoterMultiplicityColumn,
) -> Result<()> {
    // At most one extra column is emitted, always at index 1. Both variants are
    // correlated scalar subqueries rather than joins so that `GROUP BY u.id`
    // still holds.
    let multiplicity_statement = match multiplicity_column {
        VoterMultiplicityColumn::DelegateCount => {
            let no_service_account_delegators = service_account_exclusion("delegator");
            format!(
                r#"
            ,(
                SELECT
                    COUNT(delegator.id)
                FROM
                    user_entity AS delegator
                JOIN
                    user_attribute AS ua_delegate ON delegator.id = ua_delegate.user_id
                WHERE
                    {no_service_account_delegators} AND
                    ua_delegate.name = '{DELEGATE_TO_ATTR_NAME}' AND
                    ua_delegate.value = u.username
            ) AS delegate_count
        "#
            )
        }
        VoterMultiplicityColumn::VoteWeight => {
            // COALESCE is mandatory: a voter without the attribute yields SQL NULL,
            // which COPY .. FORMAT CSV writes as an empty field. The cast to bigint
            // makes the aggregate numeric rather than lexicographic, which
            // matters because Keycloak allows several rows for one
            // (user_id, name) pair. MIN rather than MAX so an unexpected
            // duplicate cannot silently grant more voting power than the
            // smallest value recorded for the voter.
            format!(
                r#"
            ,(
                SELECT
                    COALESCE(MIN((NULLIF(ua_weight.value, ''))::bigint), {DEFAULT_VOTE_WEIGHT})
                FROM
                    user_attribute AS ua_weight
                WHERE
                    ua_weight.user_id = u.id AND
                    ua_weight.name = '{VOTE_WEIGHT_ATTR_NAME}'
            ) AS vote_weight
        "#
            )
        }
        VoterMultiplicityColumn::None => "".to_string(),
    };

    // COPY does not support parameters so we have to add them using format.
    // Validate area_id as v4 UUID before interpolating into SQL.
    parse_uuid_v4(area_id)?;
    let realm_escaped = escape_sql_literal(realm);
    let area_id_escaped = escape_sql_literal(area_id);
    let election_alias_escaped = escape_sql_literal(election_alias);

    let no_service_accounts = service_account_exclusion("u");

    let statement = format!(
        r#"
        SELECT
            u.id
            {multiplicity_statement}
        FROM
            user_entity AS u
        JOIN
            realm ra ON u.realm_id = ra.id
        LEFT JOIN
            user_attribute ua_area ON u.id = ua_area.user_id AND ua_area.name = '{AREA_ID_ATTR_NAME}'
        LEFT JOIN
            user_attribute ua_elections ON u.id = ua_elections.user_id AND ua_elections.name = '{AUTHORIZED_ELECTION_IDS_NAME}'
        WHERE
            ra.name = '{realm_escaped}' AND
            {no_service_accounts} AND
            u.enabled IS TRUE AND
            ua_area.value = '{area_id_escaped}' AND
            (ua_elections.value = '{election_alias_escaped}' OR ua_elections.value IS NULL)
        GROUP BY
            u.id
        ORDER BY
            u.id
    "#
    );

    let tokio_temp_file = File::create(output_file)
        .await
        .expect("Could not create/open temporary file for tokio");

    let copy_out_query = format!("COPY ({}) TO STDOUT WITH (FORMAT CSV)", statement);
    let mut writer = BufWriter::new(tokio_temp_file);

    debug!("copy_out_query: {copy_out_query}");

    let reader = keycloak_transaction.copy_out(&copy_out_query).await?;

    let adapt_pg_error_to_io_error = |pg_err: tokio_postgres::Error| {
        std::io::Error::new(std::io::ErrorKind::Other, pg_err.to_string())
    };
    let io_error_stream = reader.map_err(adapt_pg_error_to_io_error);

    let async_reader = StreamReader::new(io_error_stream);
    tokio::pin!(async_reader);

    let bytes_copied = copy(&mut async_reader, &mut writer).await?;

    info!("voters bytes_copied: {bytes_copied}");

    writer.flush().await?;

    Ok(())
}

/// The enabled voters of any of `areas` who may vote in the election with
/// alias `election_alias`, each counted once however many of those areas
/// they belong to, leaving out every voter who also belongs to one of
/// `except_areas`.
///
/// A voter qualifies exactly as in
/// [`list_keycloak_enabled_users_by_area_id_and_authorized_elections`]: an
/// enabled account that is not a service account, in the event's realm, whose
/// authorized elections are unset or include the election.
#[instrument(skip(keycloak_transaction), err)]
pub async fn count_keycloak_enabled_voters_of_areas(
    keycloak_transaction: &Transaction<'_>,
    realm: &str,
    areas: &[String],
    except_areas: &[String],
    election_alias: &str,
) -> Result<u64> {
    if areas.is_empty() {
        return Ok(0);
    }
    let no_service_accounts = service_account_exclusion("u");
    let statement = format!(
        r#"
        SELECT
            COUNT(*) AS voters
        FROM
            user_entity AS u
        JOIN
            realm AS ra ON u.realm_id = ra.id
        WHERE
            ra.name = $1 AND
            {no_service_accounts} AND
            u.enabled IS TRUE AND
            EXISTS (
                SELECT 1 FROM user_attribute AS ua_area
                WHERE ua_area.user_id = u.id AND
                    ua_area.name = '{AREA_ID_ATTR_NAME}' AND
                    ua_area.value = ANY($2)
            ) AND
            NOT EXISTS (
                SELECT 1 FROM user_attribute AS ua_area
                WHERE ua_area.user_id = u.id AND
                    ua_area.name = '{AREA_ID_ATTR_NAME}' AND
                    ua_area.value = ANY($3)
            ) AND
            (
                NOT EXISTS (
                    SELECT 1 FROM user_attribute AS ua_elections
                    WHERE ua_elections.user_id = u.id AND
                        ua_elections.name = '{AUTHORIZED_ELECTION_IDS_NAME}'
                ) OR
                EXISTS (
                    SELECT 1 FROM user_attribute AS ua_elections
                    WHERE ua_elections.user_id = u.id AND
                        ua_elections.name = '{AUTHORIZED_ELECTION_IDS_NAME}' AND
                        (ua_elections.value = $4 OR ua_elections.value IS NULL)
                )
            )
    "#
    );
    let row = keycloak_transaction
        .query_one(
            statement.as_str(),
            &[&realm, &areas, &except_areas, &election_alias],
        )
        .await
        .context("Error counting the enabled voters of the areas")?;
    let voters: i64 = row.try_get("voters")?;
    Ok(voters.try_into()?)
}

/// SQL boolean operator used to chain filter clauses in WHERE conditions.
#[derive(Debug, Clone, Copy, EnumString, Display)]
pub enum SqlBooleanOperator {
    #[strum(serialize = " AND")]
    And,
    #[strum(serialize = "")]
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, EnumString, Display, Serialize)]
pub enum FilterOption {
    /// Those elements that contain the string are returned.
    IsLike(String),
    /// ILIKE but with unaccent and replacing blanks by single wildcards to detect hyphens.
    IsLikeUnaccentHyphens(String),
    /// Those elements that do not contain the string are returned.
    IsNotLike(String),
    /// Those elements that match precisely the string are returned.
    IsEqual(String),
    /// Those elements that do not match precisely the string are returned.
    IsNotEqual(String),
    /// Equals but uses a generated normalized column and compares to normalized text.
    IsEqualNormalized(String),
    /// When it is true, those elements that are null or empty are returned. When it is false they are discarded.
    IsEmpty(bool),
    /// Option not valid or set to null instead of an object, then it should not filter anything, display all.
    InvalidOrNull,
}

impl FilterOption {
    /// Get the parametrized sql clause which is a condition to filter at the given column, to be used in the WHERE clause.
    /// This function returns a tuple with the clause and the optional param, for which the param number must be provided.
    ///
    ///
    /// It is recommended to pass as param_number the current count of parameters in the dynamic sql query.
    /// If the returned parameter is Some, then the param count must be incremented by 1.
    fn get_sql_filter_clause(
        &self,
        col_name: &str,
        param_number: i32,
        operator: SqlBooleanOperator,
    ) -> (String, Option<String>) {
        // col_name is always supplied by internal code (hardcoded string
        // literals), never from user input. We still escape it as a SQL
        // identifier as defense-in-depth.
        let col_name = escape_sql_identifier(col_name);
        match self {
            Self::IsLike(pattern) => (
                format!(
                    r#"(${param_number}::VARCHAR IS NULL OR {col_name} ILIKE ${param_number}){operator}"#,
                ),
                Some(format!("%{}%", pattern)),
            ),
            Self::IsLikeUnaccentHyphens(pattern) => {
                let pattern = pattern.replace(" ", "_"); // replace blanks by single wildcards to detect hyphens
                (
                    format!(
                        r#"(${param_number}::VARCHAR IS NULL OR UNACCENT({col_name}) ILIKE ${param_number}){operator} "#,
                    ),
                    Some(format!("%{}%", pattern)),
                )
            }
            Self::IsEqualNormalized(pattern) => (
                format!(
                    r#"(normalize_text({col_name}) = normalize_text(${param_number})){operator} "#,
                ),
                Some(format!("{}", pattern)),
            ),

            Self::IsNotLike(pattern) => (
                format!(
                    r#"({col_name} IS NULL OR {col_name} NOT ILIKE ${param_number}){operator} "#,
                ),
                Some(format!("%{}%", pattern)),
            ),
            Self::IsEqual(pattern) => (
                format!(r#"({col_name} = ${param_number}){operator} "#,),
                Some(pattern.into()),
            ),
            Self::IsNotEqual(pattern) => (
                format!(r#"({col_name} <> ${param_number}){operator} "#,),
                Some(pattern.into()),
            ),
            Self::IsEmpty(true) => (
                format!(r#"({col_name} IS NULL OR {col_name} = ''){operator} "#,),
                None,
            ),
            Self::IsEmpty(false) => (
                format!(r#"({col_name} IS NOT NULL AND {col_name} <> ''){operator} "#,),
                None,
            ),
            Self::InvalidOrNull => {
                ("".to_string(), None) // no filtering
            }
        }
    }
}

impl<'de> Deserialize<'de> for FilterOption {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value: Value = Deserialize::deserialize(deserializer)?;
        let map: HashMap<String, Value> = deserialize_value(value).map_err(|e| {
            serde::de::Error::custom(format!("Error parsing FilterOption o HMap: {e:?}"))
        })?;
        // Get the first key and value
        let (op, pattern_val) = map
            .iter()
            .next()
            .ok_or_else(|| serde::de::Error::custom("Error parsing FilterOption from map"))?;

        let filter: FilterOption = FilterOption::from_str(op).map_err(|e| {
            serde::de::Error::custom(format!("Error parsing FilterOption from str: {e:?}"))
        })?;

        let filter = match filter {
            FilterOption::InvalidOrNull => FilterOption::InvalidOrNull,
            FilterOption::IsEmpty(_) => {
                FilterOption::IsEmpty(pattern_val.as_bool().ok_or_else(|| {
                    serde::de::Error::custom(format!(
                        "Expected boolean value for IsEmpty Value: {pattern_val:?}"
                    ))
                })?)
            }
            FilterOption::IsLike(_) => {
                FilterOption::IsLike(deserialize_value(pattern_val.clone()).map_err(|e| {
                    serde::de::Error::custom(format!(
                        "Error parsing String value {pattern_val:?} for pattern: {e:?}"
                    ))
                })?)
            }
            FilterOption::IsLikeUnaccentHyphens(_) => FilterOption::IsLikeUnaccentHyphens(
                deserialize_value(pattern_val.clone()).map_err(|e| {
                    serde::de::Error::custom(format!(
                        "Error parsing String value {pattern_val:?} for pattern: {e:?}"
                    ))
                })?,
            ),
            FilterOption::IsNotLike(_) => {
                FilterOption::IsNotLike(deserialize_value(pattern_val.clone()).map_err(|e| {
                    serde::de::Error::custom(format!(
                        "Error parsing String value {pattern_val:?} for pattern: {e:?}"
                    ))
                })?)
            }
            FilterOption::IsEqual(_) => {
                FilterOption::IsEqual(deserialize_value(pattern_val.clone()).map_err(|e| {
                    serde::de::Error::custom(format!(
                        "Error parsing String value {pattern_val:?} for pattern: {e:?}"
                    ))
                })?)
            }
            FilterOption::IsNotEqual(_) => {
                FilterOption::IsNotEqual(deserialize_value(pattern_val.clone()).map_err(|e| {
                    serde::de::Error::custom(format!(
                        "Error parsing String value {pattern_val:?} for pattern: {e:?}"
                    ))
                })?)
            }
            FilterOption::IsEqualNormalized(_) => {
                FilterOption::IsNotEqual(deserialize_value(pattern_val.clone()).map_err(|e| {
                    serde::de::Error::custom(format!(
                        "Error parsing String value {pattern_val:?} for pattern: {e:?}"
                    ))
                })?)
            }
        };

        Ok(filter)
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Default, Serialize, Deserialize)]
pub struct ListUsersFilter {
    pub tenant_id: String,
    pub election_event_id: Option<String>,
    pub election_id: Option<String>,
    pub area_id: Option<String>,
    pub realm: String,
    pub search: Option<String>,
    pub first_name: Option<FilterOption>,
    pub last_name: Option<FilterOption>,
    pub username: Option<FilterOption>,
    pub email: Option<FilterOption>,
    pub limit: Option<i32>,
    pub offset: Option<i32>,
    pub user_ids: Option<Vec<String>>,
    pub attributes: Option<HashMap<String, String>>,
    pub email_verified: Option<bool>,
    pub enabled: Option<bool>,
    pub sort: Option<HashMap<String, String>>,
    pub has_voted: Option<bool>,
    pub authorized_to_election_alias: Option<String>,
}

impl ListUsersFilter {
    pub fn new(tenant_id: &str, realm: &str) -> Self {
        Self {
            tenant_id: tenant_id.to_string(),
            realm: realm.to_string(),
            ..Default::default()
        }
    }
}

fn get_query_bool_condition(field: &str, value: Option<bool>) -> String {
    match value {
        Some(true) => format!(r#"AND u.{} = true"#, field),
        Some(false) => format!(r#"AND u.{} = false"#, field),
        None => "".to_string(),
    }
}

/// Keycloak materialises a `user_entity` row for every client that has service accounts
/// enabled (`service-account-ivr-service`, `service-account-realm-management`, ...). Those
/// rows live in the same realm as the voters but are not voters, so they must never reach a
/// voter count or listing. `service_account_client_link` holds the owning client's id and is
/// null for real users, which makes it an exact test rather than a username-prefix guess.
fn service_account_exclusion(alias: &str) -> String {
    format!("{alias}.service_account_client_link IS NULL")
}

/// Base parameters shared by voter queries: resolved realm ID and optional user ID allowlist.
/// Resolving the ID first lets PostgreSQL use per-realm population statistics,
/// which a join on realm.name cannot provide for large, unevenly sized realms.
/// Keep parameter positions shared between the listing and count queries.
struct VoterScopeParams<'a> {
    params: Vec<&'a (dyn ToSql + Sync)>,
    realm_id_param: i32,
    user_ids_param: i32,
    next_param_number: i32,
}

/// Takes `realm_id`/`user_ids` by reference (rather than `&ListUsersFilter`) so callers keep
/// borrowing only those two fields — a whole-struct borrow here would conflict with the
/// later partial moves out of other `filter` fields (e.g. `filter.sort`).
fn voter_scope_params<'a>(
    realm_id: &'a String,
    user_ids: &'a Option<Vec<String>>,
) -> VoterScopeParams<'a> {
    VoterScopeParams {
        params: vec![realm_id, user_ids],
        realm_id_param: 1,
        user_ids_param: 2,
        next_param_number: 3,
    }
}

/// WHERE-clause head shared by the voter count and voter listing queries: scope to the realm,
/// drop service accounts, then apply the caller's filters. `filters_clause` is the caller's
/// already-composed column filters, which carries its own trailing boolean operator when set.
/// `realm_id_param`/`user_ids_param` must be the positions returned by `voter_scope_params` for
/// the same `params` vec, so the placeholders here always match where the values were pushed.
fn voter_scope_clause(filters_clause: &str, realm_id_param: i32, user_ids_param: i32) -> String {
    let no_service_accounts = service_account_exclusion("u");
    format!(
        r#"u.realm_id = ${realm_id_param} AND
            {no_service_accounts} AND
            {filters_clause}
            (u.id = ANY(${user_ids_param}) OR ${user_ids_param} IS NULL)"#
    )
}

/// Gets sort clause ORDER BY, and the field parameter (column name or configurable attribute).
/// Checks if the field is valid and return None otherwise.
///
/// Maps the order input from the user into one of the valid options (ASC or DESC) to avoid injection, since we cannot put them as an sql parameter.
fn get_sort_clause_and_field_param(
    sort: Option<HashMap<String, String>>,
    param_number: i32,
) -> (String, Option<String>) {
    const ASC: &str = "ASC";
    const DESC: &str = "DESC";
    fn sanitize_string(s: &str) -> String {
        s.trim_matches('\'').to_string()
    }
    let (sort_field, verified_order) = match sort {
        Some(sort_fields) => {
            let field = sort_fields
                .get("'field'")
                .map(|f| sanitize_string(f))
                .unwrap_or_else(|| "id".to_string());

            let order = sort_fields
                .get("'order'")
                .map(|o| match sanitize_string(o).to_uppercase().as_str() {
                    ASC => ASC,
                    DESC => DESC,
                    _ => ASC,
                })
                .unwrap_or_else(|| ASC);
            (field, order.to_string())
        }
        None => ("id".to_string(), ASC.to_string()),
    };

    match sort_field.as_str() {
        "id" | "email" | "first_name" | "last_name" | "username" | "enabled" | "email_verified" => {
            (format!(r#"ORDER BY {sort_field} {verified_order}"#), None)
        }
        "has_voted" | "actions" => ("".to_string(), None),
        _ => (
            format!(
                r#"ORDER BY (SELECT value FROM user_attribute ua WHERE ua.user_id = u.id AND ua.name = ${}) {}"#,
                param_number, verified_order
            ),
            Some(sort_field),
        ),
    }
}

/// Keeps voters without `authorized-election-ids`, or with a value that is
/// the election's key or NULL, matching the census in
/// `count_keycloak_enabled_voters_of_areas`.
fn authorized_election_where_clause(name_param: i32) -> String {
    let key_param = name_param + 1;
    format!(
        r#"
        AND (
            NOT EXISTS (
                SELECT 1 FROM user_attribute AS authorization_attr
                WHERE authorization_attr.user_id = u.id AND
                    authorization_attr.name = ${name_param}
            ) OR
            EXISTS (
                SELECT 1 FROM user_attribute AS authorization_attr
                WHERE authorization_attr.user_id = u.id AND
                    authorization_attr.name = ${name_param} AND
                    (authorization_attr.value = ${key_param} OR authorization_attr.value IS NULL)
            )
        )
        "#
    )
}

/// The `authorized-election-ids` filter of a voter query.
enum AuthorizedElectionKey {
    /// Filter by this value, or not at all when `None`.
    Filter(Option<String>),
    /// The query names an election that doesn't exist, so no voter matches.
    UnknownElection,
}

/// The `authorized-election-ids` value that authorizes a voter for the election
/// the filter is scoped to: its external id, or its id when it has none, as the
/// Keycloak mapper and the tally census read it. Without an election, the
/// caller's alias is used as given.
async fn authorized_election_key(
    hasura_transaction: &Transaction<'_>,
    filter: &ListUsersFilter,
) -> Result<AuthorizedElectionKey> {
    let (Some(election_event_id), Some(election_id)) =
        (&filter.election_event_id, &filter.election_id)
    else {
        return Ok(AuthorizedElectionKey::Filter(
            filter.authorized_to_election_alias.clone(),
        ));
    };
    let election_uuid = parse_uuid_v4(election_id)?;
    let Some(row) = hasura_transaction
        .query_opt(
            r#"
            SELECT external_id
            FROM sequent_backend.election
            WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3
            "#,
            &[
                &parse_uuid_v4(&filter.tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &election_uuid,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error reading the election's external id: {err}"))?
    else {
        return Ok(AuthorizedElectionKey::UnknownElection);
    };
    let external_id: Option<String> = row.try_get("external_id")?;
    Ok(AuthorizedElectionKey::Filter(Some(authorization_alias(
        &election_uuid.to_string(),
        external_id.as_deref(),
    ))))
}

#[instrument(skip(hasura_transaction, keycloak_transaction, filter), err)]
pub async fn count_keycloak_users(
    hasura_transaction: &Transaction<'_>,
    keycloak_transaction: &Transaction<'_>,
    filter: ListUsersFilter,
) -> Result<i32> {
    let Some(realm_id) = find_realm_id(keycloak_transaction, &filter.realm).await? else {
        return Ok(0);
    };
    let VoterScopeParams {
        mut params,
        realm_id_param,
        user_ids_param,
        mut next_param_number,
    } = voter_scope_params(&realm_id, &filter.user_ids);

    // Build filter clauses for basic fields.
    let mut filters_clause = String::new();
    let mut filter_params: Vec<String> = Vec::new();
    for (col_name, filter_option) in [
        ("email", &filter.email),
        ("first_name", &filter.first_name),
        ("last_name", &filter.last_name),
        ("username", &filter.username),
    ] {
        if let Some(filter_obj) = filter_option {
            let (clause, param) = filter_obj.get_sql_filter_clause(
                col_name,
                next_param_number,
                SqlBooleanOperator::And,
            );
            filters_clause.push_str(&clause);
            if let Some(param) = param {
                next_param_number += 1;
                filter_params.push(param.to_string());
            }
        }
    }
    for filt_param in filter_params.iter() {
        params.push(filt_param);
    }

    // Add area-related joins/filters.
    let (area_ids, area_ids_join_clause, area_ids_where_clause) = get_area_ids(
        hasura_transaction,
        &filter.tenant_id,
        filter.election_event_id.clone(),
        filter.election_id.clone(),
        filter.area_id.clone(),
        next_param_number,
    )
    .await?;
    if let Some(area_ids) = &area_ids {
        params.push(area_ids);
        next_param_number += 1;
    }

    // Handle optional authorized election alias filtering.
    let AuthorizedElectionKey::Filter(election_alias) =
        authorized_election_key(hasura_transaction, &filter).await?
    else {
        return Ok(0);
    };
    let authorized_alias_where_clause = match election_alias {
        Some(_) => authorized_election_where_clause(next_param_number),
        None => String::new(),
    };
    if election_alias.is_some() {
        params.push(&AUTHORIZED_ELECTION_IDS_NAME);
        params.push(&election_alias);
        next_param_number += 2;
    }

    // Append boolean conditions.
    let enabled_condition = get_query_bool_condition("enabled", filter.enabled);
    let email_verified_condition =
        get_query_bool_condition("email_verified", filter.email_verified);

    // Process dynamic attribute filters if any.
    let mut dynamic_attr_conditions: Vec<String> = Vec::new();
    let mut dynamic_attr_params: Vec<Option<String>> = Vec::new();
    if let Some(attributes) = &filter.attributes {
        for (key, value) in attributes {
            dynamic_attr_conditions.push(format!(
                r#"EXISTS (
                    SELECT 1 FROM user_attribute ua 
                    WHERE ua.user_id = u.id 
                      AND ua.name = ${} 
                      AND UNACCENT(ua.value) ILIKE ${}
                )"#,
                next_param_number,
                next_param_number + 1
            ));
            dynamic_attr_params.push(Some(key.trim_matches('\'').to_string()));
            dynamic_attr_params.push(Some(format!("%{value}%")));
            next_param_number += 2;
        }
    }
    for param in &dynamic_attr_params {
        params.push(param);
    }
    let dynamic_attr_clause = if dynamic_attr_conditions.is_empty() {
        String::new()
    } else {
        format!("AND ({})", dynamic_attr_conditions.join(" OR "))
    };

    // Build the count query using only the necessary filtering clauses.
    let scope_clause = voter_scope_clause(&filters_clause, realm_id_param, user_ids_param);
    let count_query = format!(
        r#"
        SELECT COUNT(*) AS total_count
        FROM user_entity AS u
        {area_ids_join_clause}
        WHERE
            {scope_clause}
            {area_ids_where_clause}
            {authorized_alias_where_clause}
            {enabled_condition}
            {email_verified_condition}
            {dynamic_attr_clause}
        "#,
    );
    debug!("Count query: {count_query:?}");

    // Prepare and execute the count query.
    let stmt = keycloak_transaction.prepare(&count_query).await?;
    let row: Row = keycloak_transaction
        .query_one(&stmt, &params)
        .await
        .map_err(|err| anyhow!("{}", err))?;
    let count: i32 = row.try_get::<&str, i64>("total_count")?.try_into()?;
    info!("Total eligible users: {count}");
    Ok(count)
}

#[instrument(skip(hasura_transaction, keycloak_transaction, filter), err)]
pub async fn list_users(
    hasura_transaction: &Transaction<'_>,
    keycloak_transaction: &Transaction<'_>,
    filter: ListUsersFilter,
) -> Result<(Vec<User>, i32)> {
    let low_sql_limit = PgConfig::from_env()?.low_sql_limit;
    let default_sql_limit = PgConfig::from_env()?.default_sql_limit;
    let query_limit: i64 =
        std::cmp::min(low_sql_limit, filter.limit.unwrap_or(default_sql_limit)).into();
    let query_offset: i64 = filter.offset.unwrap_or(0).into();

    let Some(realm_id) = find_realm_id(keycloak_transaction, &filter.realm).await? else {
        return Ok((Vec::new(), 0));
    };

    let VoterScopeParams {
        mut params,
        realm_id_param,
        user_ids_param,
        mut next_param_number,
    } = voter_scope_params(&realm_id, &filter.user_ids);

    let mut filters_clause = "".to_string();
    let mut filter_params: Vec<String> = vec![];
    for tuple in [
        ("email", &filter.email),
        ("first_name", &filter.first_name),
        ("last_name", &filter.last_name),
        ("username", &filter.username),
    ] {
        let (col_name, filter_option) = tuple;
        match filter_option {
            Some(filter_obj) => {
                let (clause, param) = filter_obj.get_sql_filter_clause(
                    col_name,
                    next_param_number,
                    SqlBooleanOperator::And,
                );
                filters_clause.push_str(&clause);
                if let Some(param) = param {
                    next_param_number += 1;
                    filter_params.push(param.to_string());
                }
            }
            None => {}
        }
    }
    for filt_param in filter_params.iter() {
        params.push(filt_param);
    }

    let (area_ids, area_ids_join_clause, area_ids_where_clause) = get_area_ids(
        hasura_transaction,
        &filter.tenant_id,
        filter.election_event_id.clone(),
        filter.election_id.clone(),
        filter.area_id.clone(),
        next_param_number,
    )
    .await?;

    if let Some(area_ids) = &area_ids {
        params.push(area_ids);
        next_param_number += 1;
    }

    let AuthorizedElectionKey::Filter(election_alias) =
        authorized_election_key(hasura_transaction, &filter).await?
    else {
        return Ok((Vec::new(), 0));
    };
    let authorized_alias_where_clause = match election_alias {
        Some(_) => authorized_election_where_clause(next_param_number),
        None => String::new(),
    };

    if election_alias.is_some() {
        params.push(&AUTHORIZED_ELECTION_IDS_NAME);
        params.push(&election_alias);
        next_param_number += 2;
    }

    let enabled_condition = get_query_bool_condition("enabled", filter.enabled);
    let email_verified_condition =
        get_query_bool_condition("email_verified", filter.email_verified);

    let mut dynamic_attr_conditions: Vec<String> = Vec::new();
    let mut dynamic_attr_params: Vec<Option<String>> = vec![];

    if let Some(attributes) = &filter.attributes {
        for (key, value) in attributes {
            dynamic_attr_conditions.push(format!(
                 r#"EXISTS (SELECT 1 FROM user_attribute ua WHERE ua.user_id = u.id AND ua.name = ${} AND UNACCENT(ua.value) ILIKE ${})"#,
                next_param_number,
                next_param_number + 1
            ));
            let val = Some(format!("%{value}%"));
            let formatted_keyy = key.trim_matches('\'').to_string();
            dynamic_attr_params.push(Some(formatted_keyy.clone()));
            dynamic_attr_params.push(val.clone());
            next_param_number += 2;
        }
    }
    for value in &dynamic_attr_params {
        params.push(value);
    }

    let dynamic_attr_clause = match dynamic_attr_conditions.is_empty() {
        true => "".to_string(),
        false => {
            format!(r#"AND({})"#, dynamic_attr_conditions.join(" OR "))
        }
    };

    // The count query below has no ORDER BY clause, so it must not receive the
    // optional dynamic-attribute sort parameter used by the listing query.
    let count_params_len = params.len();
    let mut sort_params: Vec<Option<String>> = vec![];
    let (sort_clause, field_param) =
        get_sort_clause_and_field_param(filter.sort, next_param_number);

    if field_param.is_some() {
        sort_params.push(field_param);
        next_param_number += 1;
    }
    for value in &sort_params {
        params.push(value);
    }

    debug!("parameters count: {}", next_param_number - 1);
    let scope_clause = voter_scope_clause(&filters_clause, realm_id_param, user_ids_param);
    let statement_str = format!(
        r#"
        WITH limited_users AS MATERIALIZED (
            SELECT
                u.id,
                u.email,
                u.email_verified,
                u.enabled,
                u.first_name,
                u.last_name,
                u.realm_id,
                u.username,
                u.created_timestamp
            FROM
                user_entity AS u
            {area_ids_join_clause}
            WHERE
                {scope_clause}
                {area_ids_where_clause}
                {authorized_alias_where_clause}
                {enabled_condition}
                {email_verified_condition}
                {dynamic_attr_clause}
            {sort_clause}
            LIMIT {query_limit} OFFSET {query_offset}
        )
        SELECT
            lu.id,
            lu.email,
            lu.email_verified,
            lu.enabled,
            lu.first_name,
            lu.last_name,
            lu.realm_id,
            lu.username,
            lu.created_timestamp,
            COALESCE(attr_json.attributes, '{{}}'::json) AS attributes
        FROM limited_users lu
        LEFT JOIN LATERAL (
            SELECT
                json_object_agg(attr.name, attr.values_array) AS attributes
            FROM (
                SELECT
                    ua.name,
                    json_agg(ua.value) AS values_array
                FROM user_attribute ua
                WHERE ua.user_id = lu.id
                GROUP BY ua.name
            ) attr
        ) attr_json ON TRUE;
        "#
    );
    debug!("statement_str {statement_str:?}");

    let statement = keycloak_transaction.prepare(statement_str.as_str()).await?;
    let rows: Vec<Row> = keycloak_transaction
        .query(&statement, &params.as_slice())
        .await
        .map_err(|err| anyhow!("{}", err))?;
    let realm: &str = &filter.realm;
    info!(
        "Count rows {} for realm={realm}, query_limit={query_limit}",
        rows.len()
    );

    // Count the amount of users for pagination
    let count_statement_str = format!(
        r#"
    SELECT
        COUNT(*) as total_count
    FROM
        user_entity AS u
    {area_ids_join_clause}
    WHERE
        {scope_clause}
        {area_ids_where_clause}
        {authorized_alias_where_clause}
        {enabled_condition}
        {email_verified_condition}
        {dynamic_attr_clause}
    ;
    "#
    );
    debug!("statement_str {count_statement_str:?}");

    let count_statement = keycloak_transaction
        .prepare(count_statement_str.as_str())
        .await?;
    let count_row: Row = keycloak_transaction
        .query_one(&count_statement, &params[..count_params_len])
        .await
        .map_err(|err| anyhow!("{}", err))?;

    let count: i32 = count_row.try_get::<&str, i64>("total_count")?.try_into()?;

    // Process the users
    let users = rows
        .into_iter()
        .map(|row| -> Result<User> { row.try_into() })
        .collect::<Result<Vec<User>>>()?;
    if let Some(ref some_election_event_id) = filter.election_event_id {
        let unique_area_ids_set: HashSet<String> =
            users.iter().filter_map(|user| user.get_area_id()).collect();
        let area_ids: Vec<String> = unique_area_ids_set.into_iter().collect();

        let areas_by_ids = get_areas(
            hasura_transaction,
            filter.tenant_id.as_str(),
            some_election_event_id.as_str(),
            &area_ids,
        )
        .await
        .with_context(|| "can't find areas by ids")?;
        let get_area = |user: &User| {
            let area_id = user.get_area_id()?;
            return areas_by_ids.iter().find_map(|area| {
                let Some(ref area_dot_id) = area.id else {
                    return None;
                };
                if area_dot_id == &area_id {
                    Some(area.clone())
                } else {
                    None
                }
            });
        };
        let users_with_area = users
            .into_iter()
            .map(|user| {
                let area = get_area(&user);
                User {
                    area: area,
                    ..user.clone()
                }
            })
            .collect();
        Ok((users_with_area, count))
    } else {
        Ok((users, count))
    }
}

#[instrument(skip(hasura_transaction, keycloak_transaction, filter), err)]
pub async fn list_users_with_vote_info(
    hasura_transaction: &Transaction<'_>,
    keycloak_transaction: &Transaction<'_>,
    filter: ListUsersFilter,
) -> Result<(Vec<User>, i32)> {
    let tenant_id = filter.tenant_id.clone();
    let election_event_id = filter
        .election_event_id
        .clone()
        .ok_or(anyhow!("Election event id is empty"))?;
    let election_id = filter.election_id.clone();

    let filter_by_has_voted = filter.has_voted.clone();
    let (mut users, users_count) = list_users(hasura_transaction, keycloak_transaction, filter)
        .await
        .with_context(|| "Error listing users")?;

    let users: Vec<User> = get_users_with_vote_info(
        hasura_transaction,
        tenant_id.as_str(),
        election_event_id.as_str(),
        election_id,
        users,
        filter_by_has_voted,
    )
    .await
    .with_context(|| "Error listing users with vote info")?;

    Ok((users, users_count))
}

#[instrument(skip(keycloak_transaction), err)]
pub async fn count_keycloak_enabled_users(
    keycloak_transaction: &Transaction<'_>,
    realm: &str,
) -> Result<i64> {
    let no_service_accounts = service_account_exclusion("u");
    let statement = keycloak_transaction
        .prepare(
            format!(
                r#"
                SELECT
                    COUNT(DISTINCT u.id) AS total_users
                FROM
                    user_entity AS u
                INNER JOIN
                    realm AS ra ON ra.id = u.realm_id
                WHERE
                    ra.name = $1 AND
                    {no_service_accounts} AND
                    u.enabled IS TRUE
                "#
            )
            .as_str(),
        )
        .await?;

    let params: Vec<&(dyn ToSql + Sync)> = vec![&realm];

    let row = keycloak_transaction
        .query_one(&statement, &params)
        .await
        .map_err(|err| anyhow!("{}", err))?;

    let user_count: i64 = row.get("total_users");
    Ok(user_count)
}

/// Use only for verifying application!, does not work as it seems for other situations, then use list_users instead.
#[instrument(skip(hasura_transaction, keycloak_transaction, filter), err)]
pub async fn lookup_users(
    hasura_transaction: &Transaction<'_>,
    keycloak_transaction: &Transaction<'_>,
    filter: ListUsersFilter,
) -> Result<Vec<User>> {
    let low_sql_limit = PgConfig::from_env()
        .map_err(|e| anyhow!("Error getting low_sql_limit {e:?}"))?
        .low_sql_limit;

    let default_sql_limit = PgConfig::from_env()
        .map_err(|e| anyhow!("Error getting default_sql_limit {e:?}"))?
        .default_sql_limit;

    let query_limit: i64 =
        std::cmp::min(low_sql_limit, filter.limit.unwrap_or(default_sql_limit)).into();

    let mut params: Vec<&(dyn ToSql + Sync)> = vec![&filter.realm, &query_limit];
    let mut next_param_number = 3;

    let mut filters_clause = "".to_string();
    let mut filter_params: Vec<String> = vec![];
    for tuple in [
        ("email", &filter.email),
        ("first_name", &filter.first_name),
        ("last_name", &filter.last_name),
        ("username", &filter.username),
    ] {
        let (col_name, filter_option) = tuple;
        match filter_option {
            Some(filter_obj) => {
                let (clause, param) = filter_obj.get_sql_filter_clause(
                    col_name,
                    next_param_number,
                    SqlBooleanOperator::None,
                );
                let clause = format!(
                    r#"
                    SELECT
                        ue.id, "{col_name}"
                    FROM user_entity ue
                    WHERE
                        {clause}
                    UNION ALL
                    "#
                );
                filters_clause.push_str(&clause);
                if let Some(param) = param {
                    next_param_number += 1;
                    filter_params.push(param.to_string());
                }
            }
            None => {}
        }
    }
    for filt_param in filter_params.iter() {
        params.push(filt_param);
    }

    let enabled_condition = get_query_bool_condition("enabled", filter.enabled);

    let mut dynamic_attr_conditions: Vec<String> = Vec::new();
    let mut dynamic_attr_params: Vec<Option<String>> = vec![];

    if let Some(attributes) = &filter.attributes {
        for (key, value) in attributes {
            dynamic_attr_conditions.push(format!(
                r#"(ua.name = ${} AND normalize_text(ua.value) = normalize_text(${}))"#,
                next_param_number,
                next_param_number + 1
            ));
            let val = Some(value.to_string());
            let formatted_keyy = key.trim_matches('\'').to_string();
            dynamic_attr_params.push(Some(formatted_keyy.clone()));
            dynamic_attr_params.push(val.clone());
            next_param_number += 2;
        }
    }
    for value in &dynamic_attr_params {
        params.push(value);
    }

    let dynamic_attr_clause = match dynamic_attr_conditions.is_empty() {
        true => "".to_string(),
        false => dynamic_attr_conditions.join(" OR "),
    };
    let no_service_accounts = service_account_exclusion("u");

    debug!("parameters count: {}", next_param_number - 1);

    let statement_str = format!(
        r#"
        WITH matched_ids AS (
            {filters_clause}
            SELECT
                ua.user_id, ua.name
            FROM user_attribute ua
            WHERE
                {dynamic_attr_clause}
        ),
        score_matches AS (
            SELECT mu.id, count(*) as match_score FROM matched_ids mu
            LEFT JOIN user_entity u ON u.id = mu.id
            LEFT JOIN realm ra ON ra.id = u.realm_id
            WHERE
                ra.name = $1
                AND {no_service_accounts}
                {enabled_condition}
            GROUP BY mu.id
        )
        SELECT match_score, u.id, u.email, u.email_verified, u.enabled, u.first_name, u.last_name, u.realm_id, u.username, u.created_timestamp, COALESCE(
                attr_json.attributes, '{{}}'::json
            ) AS attributes
        FROM
            score_matches rm
        INNER JOIN user_entity u ON u.id = rm.id
        LEFT JOIN LATERAL (
            SELECT json_object_agg(attr.name, attr.values_array) AS attributes
            FROM (
                    SELECT ua.name, json_agg(ua.value) AS values_array
                    FROM user_attribute ua
                    WHERE
                        ua.user_id = u.id
                    GROUP BY
                        ua.name
                ) attr
        ) attr_json ON true
        WHERE  match_score = (
                SELECT MAX(match_score)
                FROM score_matches
            )
        LIMIT $2
        "#
    );
    debug!("statement: {}", statement_str);

    let statement = keycloak_transaction.prepare(statement_str.as_str()).await?;
    let rows: Vec<Row> = keycloak_transaction
        .query(&statement, &params.as_slice())
        .await
        .map_err(|err| anyhow!("{}", err))?;
    let realm: &str = &filter.realm;
    debug!(
        "Count rows {} for realm={realm}, query_limit={query_limit}",
        rows.len()
    );

    let users = rows
        .into_iter()
        .map(|row| -> Result<User> { row.try_into() })
        .collect::<Result<Vec<User>>>()?;
    if let Some(ref some_election_event_id) = filter.election_event_id {
        let area_ids: Vec<String> = users.iter().filter_map(|user| user.get_area_id()).collect();
        let areas_by_ids = get_areas(
            hasura_transaction,
            filter.tenant_id.as_str(),
            some_election_event_id.as_str(),
            &area_ids,
        )
        .await
        .with_context(|| "can't find areas by ids")?;
        let get_area = |user: &User| {
            let area_id = user.get_area_id()?;
            return areas_by_ids.iter().find_map(|area| {
                let Some(ref area_dot_id) = area.id else {
                    return None;
                };
                if area_dot_id == &area_id {
                    Some(area.clone())
                } else {
                    None
                }
            });
        };
        let users_with_area = users
            .into_iter()
            .map(|user| {
                let area = get_area(&user);
                User {
                    area: area,
                    ..user.clone()
                }
            })
            .collect();
        Ok(users_with_area)
    } else {
        Ok(users)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, EnumString, Display)]
pub enum AttributesFilterBy {
    IsLike,      // Those elements that contain the string are returned
    IsEqual,     // Those elements that match precisely the string are returned
    NotExist,    // Those elements that Not exist with givin value
    PartialLike, // Those elements that Not exist with givin value
}

#[derive(Debug, Clone)]
pub struct AttributesFilterOption {
    pub value: String,
    pub filter_by: AttributesFilterBy,
}

impl AttributesFilterOption {
    /// Return the sql condition to filter at the given column, to be used in the WHERE clause
    pub fn get_sql_filter_clause(&self, index: usize) -> String {
        let filter_option = self;
        match filter_option.filter_by {
            AttributesFilterBy::IsLike => {
                format!("EXISTS (SELECT 1 FROM user_attribute ua WHERE ua.user_id = u.id AND ua.name = ${} AND ua.value ILIKE ${})",index - 1,index)
            }
            AttributesFilterBy::IsEqual => {
                format!("EXISTS (SELECT 1 FROM user_attribute ua WHERE ua.user_id = u.id AND ua.name = ${} AND ua.value = ${})",index -1, index)
            }
            AttributesFilterBy::NotExist => {
                format!("NOT EXISTS (SELECT 1 FROM user_attribute ua WHERE ua.user_id = u.id AND ua.name = ${} AND ua.value = ${})",index -1, index)
            }
            AttributesFilterBy::PartialLike => {
                format!("EXISTS (SELECT 1 FROM user_attribute ua WHERE ua.user_id = u.id AND ua.name = ${} AND ua.value ILIKE '%' || ${} || '%')",index -1, index)
            }
        }
    }
}

#[instrument(skip(keycloak_transaction), err)]
pub async fn count_keycloak_enabled_users_by_attrs(
    keycloak_transaction: &Transaction<'_>,
    realm: &str,
    attrs: Option<HashMap<String, AttributesFilterOption>>, // bool : true = equal, false = isLike
) -> Result<i64> {
    let mut attr_conditions = Vec::new();
    let mut params: Vec<&(dyn ToSql + Sync)> = vec![&realm];

    if let Some(attributes) = &attrs {
        for (attr_name, attr_value) in attributes.iter() {
            let clause = attr_value.get_sql_filter_clause(params.len() + 2);
            params.push(attr_name);
            params.push(&attr_value.value);

            attr_conditions.push(clause);
        }
    }

    let attr_conditions_sql = if attr_conditions.is_empty() {
        r#"TRUE"#.to_string()
    } else {
        attr_conditions.join(r#" AND "#)
    };

    let no_service_accounts = service_account_exclusion("u");
    let statement = keycloak_transaction
        .prepare(
            format!(
                r#"
            SELECT
                COUNT(DISTINCT u.id) AS total_users
            FROM
                user_entity AS u
            INNER JOIN
                realm AS ra ON ra.id = u.realm_id
            WHERE
                ra.name = $1
                AND {no_service_accounts}
                AND u.enabled IS TRUE
                AND ({attr_conditions_sql})
            "#
            )
            .as_str(),
        )
        .await?;

    let row = keycloak_transaction
        .query_one(&statement, &params)
        .await
        .map_err(|err| anyhow!("Error executing the query: {}", err))?;

    let user_count: i64 = row.get("total_users");
    Ok(user_count)
}

// use std::error::Error;
// use reqwest::Client;

#[derive(Debug, Deserialize)]
struct Group {
    id: String,
    name: String,
}

#[instrument(skip(keycloak_transaction), err)]
pub async fn check_is_user_verified(
    keycloak_transaction: &Transaction<'_>,
    realm: &str,
    user_id: &str,
) -> Result<bool> {
    let statement = keycloak_transaction
        .prepare(
            format!(
                r#"
            SELECT EXISTS (
                SELECT 1 
                FROM user_attribute ua
                INNER JOIN user_entity u ON ua.user_id = u.id
                INNER JOIN realm r ON u.realm_id = r.id
                WHERE r.name = $1 
                AND u.id = $2
                AND ua.name = '{VALIDATE_ID_ATTR_NAME}'
                AND ua.value = '{VALIDATE_ID_REGISTERED_VOTER}'
            ) AS is_verified;
            "#
            )
            .as_str(),
        )
        .await?;

    let params: Vec<&(dyn ToSql + Sync)> = vec![&realm, &user_id];

    let row = keycloak_transaction
        .query_one(&statement, &params)
        .await
        .map_err(|err| anyhow!("{}", err))?;

    let is_verified: bool = row.get("is_verified");
    Ok(is_verified)
}

/// Returns a vector with user ids.
/// It is up to the caller to handle when there are mutiple users with the same username or the vector is empty - not found.
/// `username` is matched in the form Keycloak stores it (`normalize_username`).
#[instrument(err, skip(keycloak_transaction))]
pub async fn get_users_by_username(
    keycloak_transaction: &Transaction<'_>,
    realm: &str,
    username: &str,
) -> Result<Vec<String>> {
    let username = normalize_username(username);
    let params: Vec<&(dyn ToSql + Sync)> = vec![&realm, &username];

    let statement = keycloak_transaction
        .prepare(&format!(
            r#"
        SELECT 
            u.id
        FROM 
            user_entity u
        INNER JOIN
            realm AS ra ON ra.id = u.realm_id
        LEFT JOIN LATERAL (
            SELECT
                json_object_agg(ua.name, ua.value) AS attributes
            FROM user_attribute ua
            WHERE ua.user_id = u.id
            GROUP BY ua.user_id
        ) attr_json ON true
        WHERE
            ra.name = $1
            AND u.username = $2
        "#,
        ))
        .await?;

    let rows: Vec<Row> = keycloak_transaction
        .query(&statement, &params.as_slice())
        .await
        .map_err(|err| anyhow!("{}", err))?;

    let user_ids = rows
        .into_iter()
        .filter_map(|row| row.get("id"))
        .collect::<Vec<String>>();

    Ok(user_ids)
}

/// Returns the username of the user id or None if it does not exist.
#[instrument(err, skip(keycloak_transaction))]
pub async fn get_username_by_id(
    keycloak_transaction: &Transaction<'_>,
    realm: &str,
    user_id: &str,
) -> Result<Option<String>> {
    let params: Vec<&(dyn ToSql + Sync)> = vec![&realm, &user_id];

    let statement = keycloak_transaction
        .prepare(&format!(
            r#"
        SELECT
            u.username
        FROM
            user_entity u
        INNER JOIN
            realm AS ra ON ra.id = u.realm_id
        LEFT JOIN LATERAL (
            SELECT
                json_object_agg(ua.name, ua.value) AS attributes
            FROM user_attribute ua
            WHERE ua.user_id = u.id
            GROUP BY ua.user_id
        ) attr_json ON true
        WHERE
            ra.name = $1
            AND u.id = $2
        "#,
        ))
        .await?;

    let rows: Vec<Row> = keycloak_transaction
        .query(&statement, &params.as_slice())
        .await
        .map_err(|err| anyhow!("{err:?}"))?;

    let user_ids = rows
        .into_iter()
        .filter_map(|row| row.get("username"))
        .collect::<Vec<String>>();
    match user_ids.is_empty() {
        true => Ok(None),
        false => Ok(Some(user_ids[0].clone())),
    }
}

#[instrument(err, skip_all(keycloak_transaction))]
pub async fn get_user_area_id(
    keycloak_transaction: &Transaction<'_>,
    realm: &str,
    user_id: &str,
) -> Result<Option<String>> {
    let params: Vec<&(dyn ToSql + Sync)> = vec![&realm, &user_id];

    let statement = keycloak_transaction
        .prepare(&format!(
            r#"
        SELECT
             attr_json.attributes ->> '{AREA_ID_ATTR_NAME}' AS area_id
        FROM
            user_entity u
        INNER JOIN
            realm AS ra ON ra.id = u.realm_id
        LEFT JOIN LATERAL (
            SELECT
                json_object_agg(ua.name, ua.value) AS attributes
            FROM
                user_attribute ua
            WHERE
                ua.user_id = u.id
            GROUP BY
                ua.user_id
        ) attr_json ON true
        WHERE
            ra.name = $1
            AND u.id = $2
        "#
        ))
        .await?;

    let rows: Vec<Row> = keycloak_transaction
        .query(&statement, &params.as_slice())
        .await
        .map_err(|err| anyhow!("{err:?}"))?;

    // Assuming there is at most one matching row, we extract the area_id (which might be null)
    if let Some(row) = rows.into_iter().next() {
        let area_id: Option<String> = row.get("area_id");
        Ok(area_id)
    } else {
        Ok(None)
    }
}

#[instrument(skip(hasura_transaction, filter), err)]
pub async fn count_have_voted(
    hasura_transaction: &Transaction<'_>,
    filter: &ListUsersFilter,
    tenant_id: &str,
) -> Result<(i32)> {
    let tenant_uuid = parse_uuid_v4(tenant_id)?;
    let mut params: Vec<Box<dyn ToSql + Send + Sync>> = vec![
        Box::new(tenant_uuid),
        Box::new(CastVoteStatus::Valid.to_string()),
    ];
    let mut filter_clauses: Vec<String> = vec!["status = $2".to_string()];
    let mut next_param_number = 3;

    if let Some(election_event_id_str) = &filter.election_event_id {
        let election_event_id_uuid = parse_uuid_v4(election_event_id_str)?;
        let clause = format!("election_event_id = ${next_param_number}");
        filter_clauses.push(clause);
        params.push(Box::new(election_event_id_uuid));
        next_param_number += 1;
    }
    if let Some(election_id_str) = &filter.election_id {
        let election_id_uuid = parse_uuid_v4(election_id_str)?;
        let clause = format!("election_id = ${next_param_number}");
        filter_clauses.push(clause);
        params.push(Box::new(election_id_uuid));
        next_param_number += 1;
    }
    let filter_clause = filter_clauses.join(" AND\n                    ");

    let statement_str = format!(
        r#"
                SELECT COUNT(DISTINCT voter_id_string)
                as total_count
                FROM sequent_backend.cast_vote
                WHERE
                    tenant_id = $1 AND
                    {filter_clause}
                "#
    );

    let statement = hasura_transaction.prepare(statement_str.as_str()).await?;
    let params_slice: Vec<&(dyn ToSql + Sync)> = params
        .iter()
        .map(|p| p.as_ref() as &(dyn ToSql + Sync))
        .collect();
    let count_row = hasura_transaction
        .query_one(&statement, &params_slice)
        .await?;
    let count = count_row.try_get::<&str, i64>("total_count")?.try_into()?;
    Ok(count)
}

fn has_voted_page_limit(filter: &ListUsersFilter, pg_config: &PgConfig) -> Result<usize> {
    let limit = filter.limit.ok_or(anyhow!("Limit not specified."))?;
    pg_config.page_limit(limit.into())
}

#[instrument(skip(hasura_transaction, keycloak_transaction, filter), err)]
pub async fn list_users_has_voted(
    hasura_transaction: &Transaction<'_>,
    keycloak_transaction: &Transaction<'_>,
    filter: ListUsersFilter,
    tenant_id: &str,
) -> Result<(Vec<User>, i32)> {
    let pg_config = PgConfig::from_env().map_err(|e| anyhow!("Error getting PgConfig {e:?}"))?;
    let limit = has_voted_page_limit(&filter, &pg_config)?;
    let batch_size = pg_config.default_sql_batch_size;
    info!("batch_size {batch_size}");
    let real_offset = filter.offset.unwrap_or(0);

    // Get the total number of users who have actually voted.
    let count_total_voted =
        count_have_voted(hasura_transaction, &filter, tenant_id).await? as usize;
    // Get the total voters
    let count_total_voters =
        count_keycloak_enabled_users(keycloak_transaction, &filter.realm).await? as usize;
    info!("count_total_voters: {count_total_voters}, count_total_voted: {count_total_voted}");
    let count_total_not_voted = if count_total_voted <= count_total_voters {
        count_total_voters - count_total_voted
    } else {
        0usize
    };

    // This will only store the final page of users.
    let mut final_users = Vec::with_capacity(limit);
    // Counter for how many users we still need to skip *after filtering*.
    let mut users_to_skip = real_offset as usize;
    // Counter for total users found that match the filter, to respect `count_voted`.
    let mut matching_users_found = 0;

    let mut fetch_offset = 0; // The offset for the database query.
    let mut total_users_from_filter = 0;

    // Loop until the page is full or we run out of potential users.
    while final_users.len() < limit {
        // If we've already processed all possible voted users, stop.
        if matching_users_found >= count_total_voted && Some(true) == filter.has_voted {
            break;
        }

        // If we've already processed all possible non voted users, stop.
        if matching_users_found >= count_total_not_voted && Some(false) == filter.has_voted {
            break;
        }

        let mut batch_filter = filter.clone();
        batch_filter.offset = Some(fetch_offset);
        batch_filter.limit = Some(batch_size as i32);

        let (mut voters, count_voters) =
            list_users_with_vote_info(hasura_transaction, keycloak_transaction, batch_filter)
                .await?;

        if total_users_from_filter == 0 {
            total_users_from_filter = count_voters;
        }

        let fetched_count = voters.len();
        if fetched_count == 0 {
            break; // No more users available from the source.
        }

        fetch_offset += fetched_count as i32;

        // Filter the batch by the `has_voted` criteria.
        if let Some(has_voted) = filter.has_voted {
            voters.retain(|voter| {
                let info_count = voter.votes_info.as_ref().map(|v| v.len()).unwrap_or(0);
                if has_voted {
                    info_count > 0
                } else {
                    info_count == 0
                }
            });
        }

        // Process the filtered batch, skipping or collecting each user.
        for voter in voters {
            matching_users_found += 1;

            if users_to_skip > 0 {
                users_to_skip -= 1;
                continue; // Skip this user and move to the next.
            }

            // If skipping is done, start collecting.
            final_users.push(voter);

            // If the page is full, we can stop entirely.
            if final_users.len() == limit {
                break;
            }
        }
    }

    // The total count should not exceed the number of users who have actually voted or not voted.
    let final_total = if let Some(true) = filter.has_voted {
        min(total_users_from_filter, count_total_voted as i32)
    } else {
        min(total_users_from_filter, count_total_not_voted as i32)
    };

    Ok((final_users, final_total))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has_voted_filter(limit: Option<i32>) -> ListUsersFilter {
        ListUsersFilter {
            limit,
            has_voted: Some(true),
            ..ListUsersFilter::new("tenant-id", "realm")
        }
    }

    #[test]
    fn has_voted_page_limit_is_capped_by_low_sql_limit() {
        let pg_config = PgConfig::default();
        assert_eq!(
            has_voted_page_limit(&has_voted_filter(Some(i32::MAX)), &pg_config).unwrap(),
            usize::try_from(pg_config.low_sql_limit).unwrap()
        );
        assert_eq!(
            has_voted_page_limit(&has_voted_filter(Some(50)), &pg_config).unwrap(),
            50
        );
    }

    #[test]
    fn has_voted_page_limit_rejects_missing_zero_and_negative_values() {
        for limit in [None, Some(0), Some(-1), Some(i32::MIN)] {
            assert!(has_voted_page_limit(&has_voted_filter(limit), &PgConfig::default()).is_err());
        }
    }

    #[test]
    fn test_sql_boolean_operator_and_format() {
        let clause = format!("(col = $1){}", SqlBooleanOperator::And);
        assert_eq!(clause, "(col = $1) AND");
    }

    #[test]
    fn test_sql_boolean_operator_none_format() {
        let clause = format!("(col = $1){}", SqlBooleanOperator::None);
        assert_eq!(clause, "(col = $1)");
    }

    #[test]
    fn test_service_account_exclusion_targets_the_given_alias() {
        // The tally eligibility query joins user_entity twice, as `u` and as `delegator`.
        assert_eq!(
            service_account_exclusion("u"),
            "u.service_account_client_link IS NULL"
        );
        assert_eq!(
            service_account_exclusion("delegator"),
            "delegator.service_account_client_link IS NULL"
        );
    }

    #[test]
    fn test_voter_scope_clause_excludes_service_accounts() {
        let clause = voter_scope_clause("", 1, 2);
        assert!(
            clause.contains("u.service_account_client_link IS NULL"),
            "voter queries must not report Keycloak service accounts as voters: {clause}"
        );
    }

    #[test]
    fn test_voter_scope_clause_keeps_realm_and_caller_filters() {
        let filters_clause = format!(r#"("email" = $3){}"#, SqlBooleanOperator::And);
        let clause = voter_scope_clause(&filters_clause, 1, 2);

        assert!(clause.contains("u.realm_id = $1"));
        assert!(clause.contains(r#"("email" = $3) AND"#));
        assert!(clause.contains("(u.id = ANY($2) OR $2 IS NULL)"));
    }

    #[tokio::test]
    #[ignore = "requires a development Keycloak database configured through KEYCLOAK_DB__*"]
    async fn voter_listing_and_count_keep_realm_isolation_and_missing_realm_behavior() -> Result<()>
    {
        let pool = crate::services::database::generate_keycloak_pool().await?;
        let mut client = pool.get().await?;
        let transaction = client.transaction().await?;
        transaction
            .batch_execute(
                r#"
                CREATE TEMP TABLE realm (LIKE public.realm INCLUDING ALL) ON COMMIT DROP;
                CREATE TEMP TABLE user_entity (LIKE public.user_entity INCLUDING ALL) ON COMMIT DROP;
                CREATE TEMP TABLE user_attribute (LIKE public.user_attribute INCLUDING ALL) ON COMMIT DROP;
                INSERT INTO realm (id, name) VALUES ('realm-a', 'event-a'), ('realm-b', 'event-b');
                INSERT INTO user_entity (id, realm_id, username, enabled, email_verified, service_account_client_link)
                VALUES ('voter-a', 'realm-a', 'alice', true, false, NULL),
                       ('voter-b', 'realm-a', 'bob', false, false, NULL),
                       ('service', 'realm-a', 'service-account', true, false, 'client'),
                       ('other-realm', 'realm-b', 'alice', true, false, NULL);
                INSERT INTO user_attribute (id, user_id, name, value)
                VALUES ('attr-a', 'voter-a', 'test-field', 'example');
                "#,
            )
            .await?;

        // No event filter: the Hasura transaction is unused, so both arguments
        // can safely share this transaction and its temporary Keycloak tables.
        let mut filter = ListUsersFilter::new("10000000-0000-4000-8000-000000000001", "event-a");
        filter.limit = Some(1);
        let (users, count) = list_users(&transaction, &transaction, filter.clone()).await?;
        assert_eq!(count, 2);
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].id.as_deref(), Some("voter-a"));
        assert_eq!(
            users[0].attributes.as_ref().unwrap()["test-field"],
            vec!["example"]
        );
        assert_eq!(
            count_keycloak_users(&transaction, &transaction, filter.clone()).await?,
            count
        );

        filter.offset = Some(1);
        let (users, count) = list_users(&transaction, &transaction, filter.clone()).await?;
        assert_eq!(count, 2);
        assert_eq!(users[0].id.as_deref(), Some("voter-b"));

        filter.offset = None;
        filter.enabled = Some(true);
        filter.user_ids = Some(vec![
            "voter-a".into(),
            "other-realm".into(),
            "service".into(),
        ]);
        let (users, count) = list_users(&transaction, &transaction, filter.clone()).await?;
        assert_eq!(count, 1);
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].id.as_deref(), Some("voter-a"));
        assert_eq!(
            count_keycloak_users(&transaction, &transaction, filter.clone()).await?,
            count
        );

        filter.realm = "missing-realm".into();
        let (users, count) = list_users(&transaction, &transaction, filter.clone()).await?;
        assert!(users.is_empty());
        assert_eq!(count, 0);
        assert_eq!(
            count_keycloak_users(&transaction, &transaction, filter).await?,
            0
        );
        assert!(crate::postgres::keycloak_realm::get_realm_id(
            &transaction,
            "missing-realm".into()
        )
        .await
        .is_err());
        transaction.rollback().await?;
        Ok(())
    }

    fn voter(enabled: bool, attributes: &[(&str, &[&str])]) -> User {
        User {
            enabled: Some(enabled),
            attributes: Some(
                attributes
                    .iter()
                    .map(|(name, values)| {
                        (
                            name.to_string(),
                            values.iter().map(|value| value.to_string()).collect(),
                        )
                    })
                    .collect(),
            ),
            ..User::default()
        }
    }

    fn requested(attributes: &[(&str, &[&str])]) -> HashMap<String, Vec<String>> {
        voter(true, attributes).attributes.unwrap_or_default()
    }

    #[test]
    fn census_changes_detect_every_tally_attribute() {
        let current = voter(
            true,
            &[
                (AREA_ID_ATTR_NAME, &["area-a"]),
                (AUTHORIZED_ELECTION_IDS_NAME, &["mayor", "council"]),
                (VOTE_WEIGHT_ATTR_NAME, &["1"]),
                (DELEGATE_TO_ATTR_NAME, &["alice"]),
            ],
        );
        let edit = requested(&[
            (AREA_ID_ATTR_NAME, &["area-b"]),
            (AUTHORIZED_ELECTION_IDS_NAME, &["mayor"]),
            (VOTE_WEIGHT_ATTR_NAME, &["5"]),
            (DELEGATE_TO_ATTR_NAME, &["bob"]),
        ]);

        assert_eq!(
            changed_census_attributes(&current, Some(false), &edit),
            vec![
                CensusAttribute::Enabled,
                CensusAttribute::AreaId,
                CensusAttribute::AuthorizedElectionIds,
                CensusAttribute::VoteWeight,
                CensusAttribute::DelegateVoteTo,
            ]
        );
    }

    #[test]
    fn census_changes_detect_added_and_removed_attributes() {
        let current = voter(true, &[(AUTHORIZED_ELECTION_IDS_NAME, &["mayor"])]);
        let edit = requested(&[
            (AUTHORIZED_ELECTION_IDS_NAME, &[]),
            (VOTE_WEIGHT_ATTR_NAME, &["3"]),
        ]);

        assert_eq!(
            changed_census_attributes(&current, None, &edit),
            vec![
                CensusAttribute::AuthorizedElectionIds,
                CensusAttribute::VoteWeight,
            ]
        );
    }

    #[test]
    fn echoed_or_unrelated_values_change_no_census_attribute() {
        let current = voter(
            true,
            &[
                (AREA_ID_ATTR_NAME, &["area-a"]),
                (AUTHORIZED_ELECTION_IDS_NAME, &["mayor", "council"]),
                ("first-language", &["en"]),
            ],
        );
        let edit = requested(&[
            (AREA_ID_ATTR_NAME, &["area-a"]),
            (AUTHORIZED_ELECTION_IDS_NAME, &["council", "mayor"]),
            (VOTE_WEIGHT_ATTR_NAME, &[]),
            ("first-language", &["fr"]),
        ]);

        assert!(changed_census_attributes(&current, Some(true), &edit).is_empty());
        assert!(changed_census_attributes(&current, None, &HashMap::new()).is_empty());
    }

    #[test]
    fn reweighted_delegates_are_the_delegates_gained_or_lost() {
        let current = voter(true, &[(DELEGATE_TO_ATTR_NAME, &["alice"])]);

        assert_eq!(
            reweighted_delegates(&current, &requested(&[(DELEGATE_TO_ATTR_NAME, &["bob"])])),
            vec!["alice".to_string(), "bob".to_string()]
        );
        assert_eq!(
            reweighted_delegates(&current, &requested(&[(DELEGATE_TO_ATTR_NAME, &[])])),
            vec!["alice".to_string()]
        );
        assert_eq!(
            reweighted_delegates(
                &voter(true, &[]),
                &requested(&[(DELEGATE_TO_ATTR_NAME, &["bob"])])
            ),
            vec!["bob".to_string()]
        );
    }

    #[test]
    fn an_unchanged_delegation_reweights_no_delegate() {
        let current = voter(true, &[(DELEGATE_TO_ATTR_NAME, &["alice"])]);

        assert!(
            reweighted_delegates(&current, &requested(&[(DELEGATE_TO_ATTR_NAME, &["alice"])]))
                .is_empty()
        );
        assert!(
            reweighted_delegates(&current, &requested(&[(AREA_ID_ATTR_NAME, &["area-b"])]))
                .is_empty()
        );
    }

    fn cast_vote_state(has_unresolved_vote: bool, has_valid_vote: bool) -> VoterCastVoteState {
        VoterCastVoteState {
            has_unresolved_vote,
            has_valid_vote,
        }
    }

    #[test]
    fn census_change_is_refused_for_a_voter_with_an_active_ballot() {
        let changed = [CensusAttribute::AreaId, CensusAttribute::VoteWeight];
        for state in [cast_vote_state(true, false), cast_vote_state(false, true)] {
            assert_eq!(
                census_change_refusal(&state, &changed).as_deref(),
                Some("Cannot change area-id, vote-weight of a voter who has cast a ballot")
            );
        }
    }

    #[test]
    fn a_locked_down_event_refuses_the_census_change_naming_it() {
        assert_eq!(
            census_change_locked_down_refusal(&[CensusAttribute::Enabled, CensusAttribute::AreaId]),
            "Cannot change enabled, area-id while the election event is locked down"
        );
    }

    #[test]
    fn census_change_is_allowed_without_an_active_ballot_or_without_changes() {
        assert_eq!(
            census_change_refusal(&cast_vote_state(false, false), &[CensusAttribute::Enabled]),
            None
        );
        assert_eq!(
            census_change_refusal(&cast_vote_state(false, true), &[]),
            None
        );
    }

    #[tokio::test]
    #[ignore = "requires PostgreSQL configured through KEYCLOAK_DB__*"]
    async fn the_voters_of_areas_are_the_enabled_ones_each_counted_once() -> Result<()> {
        const NORTH: &str = "20000000-0000-4000-8000-00000000000a";
        const SOUTH: &str = "20000000-0000-4000-8000-00000000000b";
        // An area whose contests are all acclaimed: nothing to tally there.
        const ACCLAIMED: &str = "20000000-0000-4000-8000-00000000000c";
        const ELSEWHERE: &str = "20000000-0000-4000-8000-00000000000d";
        // Every voter of this area is disabled.
        const DISABLED: &str = "20000000-0000-4000-8000-00000000000e";
        // Its voter is authorized for an election without an external id,
        // which Keycloak names by its id.
        const BY_ID: &str = "20000000-0000-4000-8000-00000000000f";
        const ELECTION_ID: &str = "30000000-0000-4000-8000-000000000001";
        const ELECTION_ALIAS: &str = "election-a";

        let pool = crate::services::database::generate_keycloak_pool().await?;
        let mut client = pool.get().await?;
        let transaction = client.transaction().await?;
        transaction
            .batch_execute(&format!(
                r#"
                CREATE TEMP TABLE realm (id TEXT PRIMARY KEY, name TEXT) ON COMMIT DROP;
                CREATE TEMP TABLE user_entity (
                    id TEXT PRIMARY KEY,
                    realm_id TEXT,
                    username TEXT,
                    enabled BOOLEAN,
                    service_account_client_link TEXT
                ) ON COMMIT DROP;
                CREATE TEMP TABLE user_attribute (
                    id SERIAL PRIMARY KEY,
                    user_id TEXT,
                    name TEXT,
                    value TEXT
                ) ON COMMIT DROP;
                INSERT INTO realm (id, name) VALUES ('realm-a', 'event-a'), ('realm-b', 'event-b');
                INSERT INTO user_entity (id, realm_id, username, enabled, service_account_client_link)
                VALUES ('north-1', 'realm-a', 'north-1', true, NULL),
                       ('north-2', 'realm-a', 'north-2', true, NULL),
                       ('north-off', 'realm-a', 'north-off', false, NULL),
                       ('south-1', 'realm-a', 'south-1', true, NULL),
                       ('acclaimed-1', 'realm-a', 'acclaimed-1', true, NULL),
                       ('acclaimed-2', 'realm-a', 'acclaimed-2', true, NULL),
                       ('acclaimed-off', 'realm-a', 'acclaimed-off', false, NULL),
                       ('both', 'realm-a', 'both', true, NULL),
                       ('this-election', 'realm-a', 'this-election', true, NULL),
                       ('other-election', 'realm-a', 'other-election', true, NULL),
                       ('elsewhere', 'realm-a', 'elsewhere', true, NULL),
                       ('disabled-1', 'realm-a', 'disabled-1', false, NULL),
                       ('disabled-2', 'realm-a', 'disabled-2', false, NULL),
                       ('by-id', 'realm-a', 'by-id', true, NULL),
                       ('service', 'realm-a', 'service', true, 'client'),
                       ('other-realm', 'realm-b', 'other-realm', true, NULL);
                INSERT INTO user_attribute (user_id, name, value)
                VALUES ('north-1', '{AREA_ID_ATTR_NAME}', '{NORTH}'),
                       ('north-2', '{AREA_ID_ATTR_NAME}', '{NORTH}'),
                       ('north-off', '{AREA_ID_ATTR_NAME}', '{NORTH}'),
                       ('south-1', '{AREA_ID_ATTR_NAME}', '{SOUTH}'),
                       ('acclaimed-1', '{AREA_ID_ATTR_NAME}', '{ACCLAIMED}'),
                       ('acclaimed-2', '{AREA_ID_ATTR_NAME}', '{ACCLAIMED}'),
                       ('acclaimed-off', '{AREA_ID_ATTR_NAME}', '{ACCLAIMED}'),
                       ('both', '{AREA_ID_ATTR_NAME}', '{NORTH}'),
                       ('both', '{AREA_ID_ATTR_NAME}', '{ACCLAIMED}'),
                       ('this-election', '{AREA_ID_ATTR_NAME}', '{SOUTH}'),
                       ('this-election', '{AUTHORIZED_ELECTION_IDS_NAME}', 'election-b'),
                       ('this-election', '{AUTHORIZED_ELECTION_IDS_NAME}', '{ELECTION_ALIAS}'),
                       ('other-election', '{AREA_ID_ATTR_NAME}', '{SOUTH}'),
                       ('other-election', '{AUTHORIZED_ELECTION_IDS_NAME}', 'election-b'),
                       ('elsewhere', '{AREA_ID_ATTR_NAME}', '{ELSEWHERE}'),
                       ('disabled-1', '{AREA_ID_ATTR_NAME}', '{DISABLED}'),
                       ('disabled-2', '{AREA_ID_ATTR_NAME}', '{DISABLED}'),
                       ('by-id', '{AREA_ID_ATTR_NAME}', '{BY_ID}'),
                       ('by-id', '{AUTHORIZED_ELECTION_IDS_NAME}', '{ELECTION_ID}'),
                       ('service', '{AREA_ID_ATTR_NAME}', '{NORTH}'),
                       ('other-realm', '{AREA_ID_ATTR_NAME}', '{NORTH}');
                "#
            ))
            .await?;

        let areas = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        let count = |of: Vec<String>, except: Vec<String>| {
            let transaction = &transaction;
            async move {
                count_keycloak_enabled_voters_of_areas(
                    transaction,
                    "event-a",
                    &of,
                    &except,
                    ELECTION_ALIAS,
                )
                .await
            }
        };

        // north-1, north-2, both, south-1, this-election, acclaimed-1 and
        // acclaimed-2: `both` once although it is in two of the areas, and
        // nobody disabled, authorized elsewhere, a service account or from
        // another realm.
        assert_eq!(count(areas(&[NORTH, SOUTH, ACCLAIMED]), vec![]).await?, 7);
        // Each area on its own, as the per-area census reads them.
        assert_eq!(count(areas(&[NORTH]), vec![]).await?, 3);
        assert_eq!(count(areas(&[SOUTH]), vec![]).await?, 2);
        assert_eq!(count(areas(&[ACCLAIMED]), vec![]).await?, 3);
        // The acclaimed area beside two areas counted elsewhere: `both` is
        // already one of theirs.
        assert_eq!(count(areas(&[ACCLAIMED]), areas(&[NORTH, SOUTH])).await?, 2);
        assert_eq!(count(areas(&[DISABLED]), vec![]).await?, 0);
        assert_eq!(
            count(areas(&[NORTH, SOUTH, ACCLAIMED, DISABLED]), vec![]).await?,
            7
        );
        assert_eq!(count(vec![], vec![]).await?, 0);
        // Named by its id, the election has the voter authorized by its id;
        // named by an empty alias, it does not.
        let by_id = |alias: &'static str| {
            let transaction = &transaction;
            async move {
                count_keycloak_enabled_voters_of_areas(
                    transaction,
                    "event-a",
                    &[BY_ID.to_string()],
                    &[],
                    alias,
                )
                .await
            }
        };
        assert_eq!(by_id(ELECTION_ID).await?, 1);
        assert_eq!(by_id("").await?, 0);
        transaction.rollback().await?;
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires PostgreSQL configured through HASURA_DB__*"]
    async fn election_scoped_voters_are_authorized_by_external_id_or_id() -> Result<()> {
        use sequent_core::services::keycloak::get_event_realm;

        let tenant = Uuid::new_v4();
        let event = Uuid::new_v4();
        let by_external_id = Uuid::new_v4();
        let by_id = Uuid::new_v4();
        let area = Uuid::new_v4();
        let realm = get_event_realm(&tenant.to_string(), &event.to_string());

        let pool = crate::services::database::generate_hasura_pool().await?;
        let mut client = pool.get().await?;
        let transaction = client.transaction().await?;
        transaction
            .batch_execute(&format!(
                r#"
                CREATE SCHEMA IF NOT EXISTS sequent_backend;
                CREATE TABLE IF NOT EXISTS sequent_backend.tenant (id UUID PRIMARY KEY, slug TEXT);
                CREATE TABLE IF NOT EXISTS sequent_backend.election_event (
                    id UUID PRIMARY KEY, tenant_id UUID, encryption_protocol TEXT
                );
                CREATE TABLE IF NOT EXISTS sequent_backend.election (
                    id UUID PRIMARY KEY, tenant_id UUID, election_event_id UUID,
                    external_id TEXT, num_allowed_revotes INT, status JSONB, presentation JSONB
                );
                CREATE TABLE IF NOT EXISTS sequent_backend.area (
                    id UUID PRIMARY KEY, tenant_id UUID, election_event_id UUID, name TEXT
                );
                CREATE TABLE IF NOT EXISTS sequent_backend.contest (
                    id UUID PRIMARY KEY, tenant_id UUID, election_event_id UUID, election_id UUID
                );
                CREATE TABLE IF NOT EXISTS sequent_backend.area_contest (
                    id UUID PRIMARY KEY, tenant_id UUID, election_event_id UUID,
                    contest_id UUID, area_id UUID
                );
                INSERT INTO sequent_backend.tenant (id, slug) VALUES ('{tenant}', '{tenant}');
                INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol)
                VALUES ('{event}', '{tenant}', 'RSA256');
                INSERT INTO sequent_backend.election
                    (id, tenant_id, election_event_id, external_id, num_allowed_revotes, status, presentation)
                VALUES
                    ('{by_external_id}', '{tenant}', '{event}', 'election-a', 1, '{{}}',
                     '{{"i18n": {{"en": {{"alias": "Mayor"}}}}}}'),
                    ('{by_id}', '{tenant}', '{event}', NULL, 1, '{{}}', NULL);
                INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name)
                VALUES ('{area}', '{tenant}', '{event}', 'Area');
                INSERT INTO sequent_backend.contest (id, tenant_id, election_event_id, election_id)
                VALUES (gen_random_uuid(), '{tenant}', '{event}', '{by_external_id}'),
                       (gen_random_uuid(), '{tenant}', '{event}', '{by_id}');
                INSERT INTO sequent_backend.area_contest (id, tenant_id, election_event_id, contest_id, area_id)
                SELECT gen_random_uuid(), tenant_id, election_event_id, id, '{area}'
                FROM sequent_backend.contest
                WHERE tenant_id = '{tenant}';

                CREATE TEMP TABLE realm (id TEXT PRIMARY KEY, name TEXT) ON COMMIT DROP;
                CREATE TEMP TABLE user_entity (
                    id TEXT PRIMARY KEY,
                    realm_id TEXT,
                    username TEXT,
                    email TEXT,
                    email_verified BOOLEAN,
                    enabled BOOLEAN,
                    first_name TEXT,
                    last_name TEXT,
                    created_timestamp BIGINT,
                    service_account_client_link TEXT
                ) ON COMMIT DROP;
                CREATE TEMP TABLE user_attribute (
                    id SERIAL PRIMARY KEY,
                    user_id TEXT,
                    name TEXT,
                    value TEXT
                ) ON COMMIT DROP;
                INSERT INTO realm (id, name) VALUES ('realm', '{realm}');
                INSERT INTO user_entity (id, realm_id, username, enabled, email_verified)
                VALUES ('unrestricted', 'realm', 'unrestricted', true, false),
                       ('external-id', 'realm', 'external-id', true, false),
                       ('election-id', 'realm', 'election-id', true, false),
                       ('display-alias', 'realm', 'display-alias', true, false),
                       ('null-value', 'realm', 'null-value', true, false),
                       ('null-and-key', 'realm', 'null-and-key', true, false),
                       ('no-area', 'realm', 'no-area', true, false);
                INSERT INTO user_attribute (user_id, name, value)
                VALUES ('unrestricted', '{AREA_ID_ATTR_NAME}', '{area}'),
                       ('external-id', '{AREA_ID_ATTR_NAME}', '{area}'),
                       ('external-id', '{AUTHORIZED_ELECTION_IDS_NAME}', 'election-a'),
                       ('election-id', '{AREA_ID_ATTR_NAME}', '{area}'),
                       ('election-id', '{AUTHORIZED_ELECTION_IDS_NAME}', '{by_id}'),
                       ('display-alias', '{AREA_ID_ATTR_NAME}', '{area}'),
                       ('display-alias', '{AUTHORIZED_ELECTION_IDS_NAME}', 'Mayor'),
                       ('null-value', '{AREA_ID_ATTR_NAME}', '{area}'),
                       ('null-value', '{AUTHORIZED_ELECTION_IDS_NAME}', NULL),
                       ('null-and-key', '{AREA_ID_ATTR_NAME}', '{area}'),
                       ('null-and-key', '{AUTHORIZED_ELECTION_IDS_NAME}', NULL),
                       ('null-and-key', '{AUTHORIZED_ELECTION_IDS_NAME}', 'election-a'),
                       ('no-area', '{AUTHORIZED_ELECTION_IDS_NAME}', 'election-a');
                "#
            ))
            .await?;

        let voters = |election: Uuid, alias: Option<&str>| {
            let transaction = &transaction;
            let filter = ListUsersFilter {
                election_event_id: Some(event.to_string()),
                election_id: Some(election.to_string()),
                authorized_to_election_alias: alias.map(str::to_string),
                ..ListUsersFilter::new(&tenant.to_string(), &realm)
            };
            async move {
                let count = count_keycloak_users(transaction, transaction, filter.clone()).await?;
                let (users, total) = list_users(transaction, transaction, filter).await?;
                assert_eq!(total, count);
                let mut ids: Vec<String> = users.into_iter().filter_map(|user| user.id).collect();
                ids.sort();
                anyhow::Ok(ids)
            }
        };

        // The election's display alias is not what the attribute holds, so a
        // caller passing it must not hide the voters authorized by external id.
        // A NULL value authorizes the voter, as in the census, and a voter with
        // several values is listed once.
        let by_external_id_voters =
            vec!["external-id", "null-and-key", "null-value", "unrestricted"];
        assert_eq!(
            voters(by_external_id, Some("Mayor")).await?,
            by_external_id_voters
        );
        assert_eq!(voters(by_external_id, None).await?, by_external_id_voters);
        // Without an external id, Keycloak names the election by its id.
        assert_eq!(
            voters(by_id, None).await?,
            vec!["election-id", "null-and-key", "null-value", "unrestricted"]
        );
        // An election that doesn't exist matches no voter instead of failing.
        assert!(voters(Uuid::new_v4(), None).await?.is_empty());
        assert!(voters(Uuid::new_v4(), Some("Mayor")).await?.is_empty());
        // An explicit area doesn't widen an unknown election to that area's voters.
        let unknown_in_area = ListUsersFilter {
            election_event_id: Some(event.to_string()),
            election_id: Some(Uuid::new_v4().to_string()),
            area_id: Some(area.to_string()),
            ..ListUsersFilter::new(&tenant.to_string(), &realm)
        };
        assert_eq!(
            count_keycloak_users(&transaction, &transaction, unknown_in_area.clone()).await?,
            0
        );
        assert!(list_users(&transaction, &transaction, unknown_in_area)
            .await?
            .0
            .is_empty());
        // An uppercase election id matches the lowercase id voters hold.
        let uppercase_id = ListUsersFilter {
            election_event_id: Some(event.to_string()),
            election_id: Some(by_id.to_string().to_uppercase()),
            ..ListUsersFilter::new(&tenant.to_string(), &realm)
        };
        assert_eq!(
            count_keycloak_users(&transaction, &transaction, uppercase_id).await?,
            4
        );
        transaction.rollback().await?;
        Ok(())
    }
}
