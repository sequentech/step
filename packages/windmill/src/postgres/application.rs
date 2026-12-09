// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::HashMap;

use crate::{
    postgres::election::get_election_permission_label,
    services::application::ApplicationAnnotations,
    services::application_post::{application_post_label, PostLabelArea},
    services::enrollment_windows::POST_ATTRIBUTE,
    types::application::{ApplicationStatus, ApplicationType},
};

#[derive(Clone, Debug)]
pub struct EnrollmentFilters {
    pub status: ApplicationStatus,
    pub verification_type: Option<ApplicationType>,
}
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use sequent_core::types::hasura::core::Application;
use serde_json::Value;
use tokio_postgres::row::Row;
// use tokio_postgres::types::ToSql;
use chrono::DateTime;
use chrono::Local;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use serde::Serialize;
use serde_json::json;
use tokio_postgres::types::{Json, ToSql};
use tracing::{event, instrument, Level};
use uuid::Uuid;

pub struct ApplicationWrapper(pub Application);

/// Annotations without the applicant's credentials, which applications
/// stored before meta#15627 kept there: nothing that reads an application
/// (exports, signing, notices) gets them. Only
/// [`get_application_credentials`] reads them.
pub fn without_credentials(annotations: Option<Value>) -> Option<Value> {
    annotations.map(|mut annotations| {
        if let Some(object) = annotations.as_object_mut() {
            object.remove("credentials");
        }
        annotations
    })
}

impl TryFrom<Row> for ApplicationWrapper {
    type Error = anyhow::Error;
    fn try_from(item: Row) -> Result<Self> {
        Ok(ApplicationWrapper(Application {
            id: item.try_get::<_, Uuid>("id")?.to_string(),
            created_at: item.get("created_at"),
            updated_at: item.get("updated_at"),
            tenant_id: item.try_get::<_, Uuid>("tenant_id")?.to_string(),
            election_event_id: item.try_get::<_, Uuid>("election_event_id")?.to_string(),
            area_id: item
                .try_get::<_, Uuid>("area_id")
                .map(|value| value.to_string())
                .ok(),
            applicant_id: item.try_get("applicant_id")?,
            applicant_data: item.try_get("applicant_data")?,
            labels: item.try_get("labels")?,
            annotations: without_credentials(item.try_get("annotations")?),
            verification_type: item.try_get("verification_type")?,
            status: item.try_get("status")?,
        }))
    }
}

#[instrument(err, skip(hasura_transaction))]
pub async fn get_permission_label_from_post(
    hasura_transaction: &Transaction<'_>,
    post_name: &str,
    post_description: &str,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<(Option<String>, Option<Uuid>)> {
    let query = r#"
        SELECT el.permission_label, a.id
        FROM sequent_backend.area a
            LEFT JOIN sequent_backend.area_contest ac ON a.id = ac.area_id
            LEFT JOIN sequent_backend.contest con ON ac.contest_id = con.id
            LEFT JOIN sequent_backend.election el ON con.election_id = el.id
        WHERE
            a.name ILIKE '%' || $1 || '%' AND
            a.description ILIKE '%' || $2 || '%' AND
            a.tenant_id = $3 AND
            ac.tenant_id = $3 AND
            con.tenant_id = $3 AND
            el.tenant_id = $3 AND
            a.election_event_id = $4 AND
            ac.election_event_id = $4 AND
            con.election_event_id = $4 AND
            el.election_event_id = $4
        LIMIT 1
        "#;

    let statement = hasura_transaction
        .prepare(query)
        .await
        .map_err(|err| anyhow!("Error preparing the application query: {err}"))?;

    let row = hasura_transaction
        .query_opt(
            &statement,
            &[
                &post_name,
                &post_description,
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error querying applications: {err}"))?;

    let permission_label = row.as_ref().and_then(|row| row.get("permission_label"));
    let area_id = row.as_ref().and_then(|row| row.get("id"));

    Ok((permission_label, area_id))
}

/// The event's areas that vote in an election, one row per area and
/// election, with the election's permission label.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_post_label_areas(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Vec<PostLabelArea>> {
    let statement = hasura_transaction
        .prepare(
            r#"
            SELECT DISTINCT
                a.id AS area_id,
                a.name,
                a.description,
                el.id AS election_id,
                el.permission_label
            FROM sequent_backend.area a
                JOIN sequent_backend.area_contest ac
                    ON ac.area_id = a.id
                    AND ac.tenant_id = a.tenant_id
                    AND ac.election_event_id = a.election_event_id
                JOIN sequent_backend.contest con
                    ON con.id = ac.contest_id
                    AND con.tenant_id = a.tenant_id
                    AND con.election_event_id = a.election_event_id
                JOIN sequent_backend.election el
                    ON el.id = con.election_id
                    AND el.tenant_id = a.tenant_id
                    AND el.election_event_id = a.election_event_id
            WHERE
                a.tenant_id = $1
                AND a.election_event_id = $2
            "#,
        )
        .await
        .map_err(|err| anyhow!("Error preparing the post label areas query: {err}"))?;
    let rows = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error querying the post label areas: {err}"))?;
    rows.into_iter()
        .map(|row| -> Result<PostLabelArea> {
            Ok(PostLabelArea {
                area_id: row.try_get::<_, Uuid>("area_id")?.to_string(),
                name: row
                    .try_get::<_, Option<String>>("name")?
                    .unwrap_or_default(),
                description: row.try_get("description")?,
                election_id: row.try_get::<_, Uuid>("election_id")?.to_string(),
                permission_label: row.try_get("permission_label")?,
            })
        })
        .collect()
}

#[instrument(err, skip_all)]
pub async fn insert_application(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    area_id: &Option<Uuid>,
    applicant_id: &str,
    applicant_data: &HashMap<String, String>,
    labels: &Option<Value>,
    annotations: &ApplicationAnnotations,
    verification_type: &ApplicationType,
    status: &ApplicationStatus,
    permission_label: &Option<String>,
) -> Result<Uuid> {
    let statement = hasura_transaction
        .prepare(
            r#"
            INSERT INTO sequent_backend.applications
            (
                tenant_id,
                election_event_id,
                area_id,
                applicant_id,
                applicant_data,
                labels,
                annotations,
                verification_type,
                status,
                permission_label,
                credentials
            )
            VALUES (
                $1,
                $2,
                $3,
                $4,
                $5,
                $6,
                $7,
                $8,
                $9,
                $10,
                $11
            )
            RETURNING id;
            "#,
        )
        .await
        .map_err(|err| anyhow!("Error preparing the insert application query: {err}"))?;

    hasura_transaction
        .query_one(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &area_id,
                &applicant_id,
                &serde_json::to_value(applicant_data)?,
                &labels,
                &serde_json::to_value(annotations)?,
                &verification_type.to_string(),
                &status.to_string(),
                &permission_label,
                &annotations.credentials_to_keep(status),
            ],
        )
        .await
        .map_err(|err| anyhow!("Error inserting application: {err}"))?
        .try_get("id")
        .map_err(|err| anyhow!("Error reading the inserted application id: {err}"))
}

/// The credentials an approval sets on the voter: the `credentials` column,
/// or, for an application stored before meta#15627, its annotations' copy.
#[instrument(err, skip_all)]
pub async fn get_application_credentials(
    hasura_transaction: &Transaction<'_>,
    id: &str,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Option<Value>> {
    let row = hasura_transaction
        .query_opt(
            r#"
            SELECT COALESCE(credentials, annotations -> 'credentials') AS credentials
            FROM sequent_backend.applications
            WHERE id = $1 AND tenant_id = $2 AND election_event_id = $3
            FOR UPDATE
            "#,
            &[
                &parse_uuid_v4(id)?,
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error reading the application credentials: {err}"))?;
    Ok(row
        .map(|row| row.try_get::<_, Option<Value>>("credentials"))
        .transpose()
        .map_err(|err| anyhow!("Error reading the application credentials: {err}"))?
        .flatten()
        .filter(|credentials| !credentials.is_null()))
}

#[instrument(err, skip_all)]
pub async fn get_application_for_update(
    hasura_transaction: &Transaction<'_>,
    id: &str,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Option<Application>> {
    let row = hasura_transaction
        .query_opt(
            r#"
            SELECT *
            FROM sequent_backend.applications
            WHERE id = $1 AND tenant_id = $2 AND election_event_id = $3
            FOR UPDATE
            "#,
            &[
                &parse_uuid_v4(id)?,
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
            ],
        )
        .await
        .with_context(|| "Error reading the application")?;
    row.map(|row| ApplicationWrapper::try_from(row).map(|wrapper| wrapper.0))
        .transpose()
}

/// Rejects an automatically accepted application with `reason`, only while
/// it is still automatically accepted. Nothing when it no longer is.
#[instrument(err, skip(hasura_transaction))]
pub async fn reject_accepted_automatic_application(
    hasura_transaction: &Transaction<'_>,
    id: &str,
    tenant_id: &str,
    election_event_id: &str,
    reason: &Value,
) -> Result<Option<Application>> {
    let row = hasura_transaction
        .query_opt(
            r#"
            UPDATE sequent_backend.applications
            SET
                status = $4,
                updated_at = NOW(),
                annotations = jsonb_set(
                    COALESCE(annotations, '{}'::jsonb), '{rejection_reason}', $5, true
                ) - 'credentials'
            WHERE
                id = $1 AND tenant_id = $2 AND election_event_id = $3
                AND status = $6 AND verification_type = $7
            RETURNING *
            "#,
            &[
                &parse_uuid_v4(id)?,
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &ApplicationStatus::REJECTED.to_string(),
                &Json(reason),
                &ApplicationStatus::ACCEPTED.to_string(),
                &ApplicationType::AUTOMATIC.to_string(),
            ],
        )
        .await
        .with_context(|| "Error rejecting the application")?;
    row.map(|row| ApplicationWrapper::try_from(row).map(|wrapper| wrapper.0))
        .transpose()
}

#[instrument(err, skip_all)]
pub async fn update_application_status(
    hasura_transaction: &Transaction<'_>,
    id: &str,
    tenant_id: &str,
    election_event_id: &str,
    applicant_id: &str,
    status: ApplicationStatus,
    verification_type: ApplicationType,
    rejection_reason: Option<String>,
    rejection_message: Option<String>,
    admin_name: &str,
    group_names: &Vec<String>,
) -> Result<Application> {
    // Base query structure
    let base_query = r#"
        UPDATE
            sequent_backend.applications
        SET
            status = $1,
            -- A decision naming no voter keeps the one the application is
            -- stored under.
            applicant_id = COALESCE(NULLIF(btrim($2::text), ''), applicant_id),
            verification_type = $3,
            updated_at = NOW(),
            -- The applicant's credentials never stay in the annotations,
            -- which admin-portal roles read (meta#15627). An acceptance sets
            -- them on the voter, so they go; a rejected application keeps
            -- them in the column no Hasura role selects, for a later
            -- approval. Both SET expressions read the row as it was.
            credentials = CASE
                WHEN $1::varchar = 'ACCEPTED' THEN NULL
                ELSE COALESCE(credentials, annotations -> 'credentials')
            END,
            annotations = {} - 'credentials'
        WHERE
            id = $4 AND
            tenant_id = $5 AND
            election_event_id = $6
        RETURNING *;
    "#;
    // Serialize group names to JSON string
    let group_names_json = serde_json::to_string(&group_names)?;

    // Build annotations update dynamically
    let annotations_update = {
        let mut update = "COALESCE(annotations, '{}'::jsonb)".to_string();
        update = format!(
            "jsonb_set({}, '{{verified_by}}', to_jsonb($7::text), true)",
            update
        );
        update = format!(
            "jsonb_set({}, '{{verified_by_role}}', to_jsonb($8::text), true)",
            update
        );
        if rejection_reason.is_some() {
            update = format!(
                "jsonb_set({}, '{{rejection_reason}}', to_jsonb($9::text), true)",
                update
            );
        }
        if rejection_message.is_some() {
            update = format!(
                "jsonb_set({}, '{{rejection_message}}', to_jsonb($10::text), true)",
                update
            );
        }
        update
    };

    // Finalize the query
    let query = base_query.replace("{}", &annotations_update);

    // Prepare the statement
    let statement = hasura_transaction
        .prepare(&query)
        .await
        .map_err(|err| anyhow!("Error preparing the update query: {err}"))?;

    // Parse UUIDs
    let status_str = status.to_string();
    let verification_type_str = verification_type.to_string();
    let parsed_id = parse_uuid_v4(id)?;
    let parsed_tenant_id = parse_uuid_v4(tenant_id)?;
    let parsed_election_event_id = parse_uuid_v4(election_event_id)?;

    // Build parameter list
    let mut params: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = vec![
        &status_str,
        &applicant_id,
        &verification_type_str,
        &parsed_id,
        &parsed_tenant_id,
        &parsed_election_event_id,
        &admin_name,
        &group_names_json,
    ];
    if let Some(reason) = &rejection_reason {
        params.push(reason);
    }
    if let Some(message) = &rejection_message {
        params.push(message);
    }

    // Execute the query
    let rows: Vec<Row> = hasura_transaction
        .query(&statement, &params)
        .await
        .map_err(|err| anyhow!("Error updating application: {err}"))?;

    let results: Vec<Application> = rows
        .into_iter()
        .map(|row| -> Result<Application> {
            row.try_into()
                .map(|res: ApplicationWrapper| -> Application { res.0 })
        })
        .collect::<Result<Vec<Application>>>()?;

    // Return the updated application or error if none found
    let application = results
        .get(0)
        .map(|element: &Application| element.clone())
        .ok_or(anyhow!(
            "Error updating application: No application with id {id} found."
        ))?;

    Ok(application)
}

/// Which of `voter_ids` have an accepted application in the election event:
/// the voters who already enrolled, automatically or by a reviewer.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_voters_with_accepted_application(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    voter_ids: &[String],
) -> Result<std::collections::HashSet<String>> {
    if voter_ids.is_empty() {
        return Ok(Default::default());
    }
    let rows = hasura_transaction
        .query(
            r#"
            SELECT DISTINCT applicant_id
            FROM sequent_backend.applications
            WHERE
                tenant_id = $1 AND
                election_event_id = $2 AND
                status = $3 AND
                applicant_id = ANY($4)
            "#,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &ApplicationStatus::ACCEPTED.to_string(),
                &voter_ids,
            ],
        )
        .await
        .with_context(|| "Error reading the voters' accepted applications")?;
    rows.into_iter()
        .map(|row| {
            row.try_get::<_, String>("applicant_id")
                .with_context(|| "Error reading an accepted application's voter")
        })
        .collect()
}

#[instrument(err, skip_all)]
pub async fn get_applications(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    area_id: &str,
    filters: Option<&EnrollmentFilters>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> Result<(Vec<Application>, Option<i64>)> {
    let mut query = r#"
        SELECT *
        FROM sequent_backend.applications
        WHERE area_id = $1
          AND tenant_id = $2
          AND election_event_id = $3
    "#
    .to_string();

    let parsed_area_id = parse_uuid_v4(area_id)?;
    let parsed_tenant_id = parse_uuid_v4(tenant_id)?;
    let parsed_election_event_id = parse_uuid_v4(election_event_id)?;

    let mut params: Vec<&(dyn ToSql + Sync)> = vec![
        &parsed_area_id,
        &parsed_tenant_id,
        &parsed_election_event_id,
    ];

    let mut param_index = 4;
    let status;
    let verification_type;
    if let Some(filters) = filters {
        query.push_str(format!(" AND status = ${}", param_index).as_str());
        status = filters.clone().status.to_string();
        params.push(&status);
        param_index += 1;

        if filters.verification_type.is_some() {
            query.push_str(format!(" AND verification_type = ${}", param_index).as_str());
            verification_type = filters
                .verification_type
                .clone()
                .ok_or(anyhow!("Empty application type"))?
                .to_string();
            params.push(&verification_type);
            param_index += 1;
        }
    }

    query.push_str(" ORDER BY created_at ASC, id ASC");
    let lim;
    if let Some(limit) = limit {
        query.push_str(&format!(" LIMIT ${}", param_index));
        lim = limit.clone();
        params.push(&lim);
        param_index += 1;
    }
    let off;
    if let Some(offset) = offset {
        query.push_str(&format!(" OFFSET ${}", param_index));
        off = offset.clone();
        params.push(&off);
    }

    let statement = hasura_transaction
        .prepare(&query)
        .await
        .map_err(|err| anyhow!("Error preparing the application query: {err}"))?;

    let rows = hasura_transaction
        .query(&statement, &params)
        .await
        .map_err(|err| anyhow!("Error querying applications: {err}"))?;

    let results: Vec<Application> = rows
        .iter()
        .map(|row| {
            ApplicationWrapper::try_from(row.clone())
                .map(|wrapper| wrapper.0)
                .map_err(|err| anyhow!(err))
        })
        .collect::<Result<Vec<Application>>>()?;

    let last_offset = if results.is_empty() {
        None
    } else {
        Some(offset.unwrap_or(0) + results.len() as i64)
    };

    Ok((results, last_offset))
}

#[instrument(err, skip_all)]
pub async fn count_applications(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    area_id: Option<&str>,
    filters: Option<&EnrollmentFilters>,
    role: Option<&str>,
) -> Result<i64> {
    let mut current_param_place = 3;
    let area_clause = match area_id {
        Some(area_id) => {
            current_param_place += 1;
            format!("AND area_id = $3 ")
        }
        None => "".to_string(),
    };

    let mut query = format!(
        r#"
        SELECT COUNT(*)
        FROM sequent_backend.applications
        WHERE 
          tenant_id = $1
          AND election_event_id = $2
          {area_clause}
    "#
    );
    // AND WHERE annotations ->'verified_by_role' @> '["admin"]'::jsonb
    let parsed_tenant_id = parse_uuid_v4(tenant_id)?;
    let parsed_election_event_id = parse_uuid_v4(election_event_id)?;

    let mut params: Vec<&(dyn ToSql + Sync)> = vec![&parsed_tenant_id, &parsed_election_event_id];

    let mut optional_area_id: Option<Uuid> = None; // Declare the variable outside the match

    if let Some(area_id) = area_id {
        let parsed_area_id = parse_uuid_v4(area_id)?;
        optional_area_id = Some(parsed_area_id); // Store the value in the variable
    }

    if let Some(ref area_id) = optional_area_id {
        params.push(area_id); // Push the reference to the vector
    }

    use serde_json::Value as JsonValue;
    let mut role_json: JsonValue = JsonValue::Array(Vec::new());
    // let role_json_value: Json<serde_json::Value>;

    // Handle the role condition if provided
    if let Some(role) = role {
        // Create a longer-lived string by binding the formatted value to a variable
        role_json = JsonValue::Array(vec![JsonValue::String(role.to_string())]);
        let place = current_param_place.to_string();
        // Add the dynamic role condition to the query
        query.push_str(&format!(
            " AND (annotations->>'verified_by_role')::jsonb @> ${place}::jsonb"
        ));
        // Push the actual String, not a reference
        params.push(&role_json); // Now `role_json` is moved into `params`, not borrowed
        current_param_place += 1;
    }

    // Apply filters if provided
    let status;
    let verification_type;
    if let Some(filters) = filters {
        let place = current_param_place.to_string();
        query.push_str(&format!(" AND status = ${place}"));
        status = filters.clone().status.to_string();
        params.push(&status);
        current_param_place += 1;

        if filters.verification_type.is_some() {
            let place = current_param_place.to_string();
            query.push_str(&format!(" AND verification_type = ${place}"));
            verification_type = filters
                .verification_type
                .clone()
                .ok_or(anyhow!("Empty application type"))?
                .to_string();
            params.push(&verification_type);
        }
    }

    let statement = hasura_transaction.prepare(&query).await.map_err(|err| {
        // Print the error before returning it
        eprintln!("Error in query: {:?}", err);
        anyhow!("Error preparing the application query: {err}")
    })?;

    let row: Row = hasura_transaction
        .query_one(&statement, &params)
        .await
        .map_err(|err| {
            // Print the error before returning it
            eprintln!("Error in row: {:?}", err);
            anyhow!("Error during query: {err}")
        })?;

    let count: i64 = row.get(0);

    Ok(count)
}

#[instrument(err, skip_all)]
pub async fn get_applications_by_election(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_id: Option<&str>,
) -> Result<Vec<Application>> {
    let mut query = r#"
        SELECT *
        FROM sequent_backend.applications
        WHERE tenant_id = $1
          AND election_event_id = $2
    "#
    .to_string();

    let parsed_tenant_id = parse_uuid_v4(tenant_id)?;
    let parsed_election_event_id = parse_uuid_v4(election_event_id)?;

    // List what the election's Approvals tab lists: the applications with
    // the election's permission label, or every application of the event
    // when that label is missing or empty.
    let permission_label = match election_id {
        Some(election_id) => get_election_permission_label(
            hasura_transaction,
            tenant_id,
            election_event_id,
            Some(election_id.to_string()),
        )
        .await?
        .into_iter()
        .find(|label| !label.is_empty()),
        None => None,
    };

    let mut params: Vec<&(dyn ToSql + Sync)> = vec![&parsed_tenant_id, &parsed_election_event_id];
    if let Some(permission_label) = &permission_label {
        query.push_str(" AND permission_label = $3");
        params.push(permission_label);
    }

    let statement = hasura_transaction
        .prepare(&query)
        .await
        .map_err(|err| anyhow!("Error preparing the application query: {err}"))?;

    let rows: Vec<Row> = hasura_transaction
        .query(&statement, &params)
        .await
        .map_err(|err| anyhow!("Error querying applications: {err}"))?;

    let results: Vec<Application> = rows
        .into_iter()
        .map(|row| -> Result<Application> {
            row.try_into()
                .map(|res: ApplicationWrapper| -> Application { res.0 })
        })
        .collect::<Result<Vec<Application>>>()?;

    Ok(results)
}

/// An application and its own permission label: the label of the Post whose
/// Approvals tab lists it, none for an application of no Post.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelledApplication {
    pub application: Application,
    pub permission_label: Option<String>,
}

/// Every application of the election event, each with its own permission
/// label.
#[instrument(err, skip_all)]
pub async fn get_labelled_applications(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Vec<LabelledApplication>> {
    let statement = hasura_transaction
        .prepare(
            r#"
            SELECT *
            FROM sequent_backend.applications
            WHERE tenant_id = $1
              AND election_event_id = $2
            "#,
        )
        .await
        .map_err(|err| anyhow!("Error preparing the application query: {err}"))?;
    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error querying applications: {err}"))?;
    rows.into_iter()
        .map(|row| -> Result<LabelledApplication> {
            let permission_label = row.try_get("permission_label")?;
            Ok(LabelledApplication {
                application: ApplicationWrapper::try_from(row)?.0,
                permission_label,
            })
        })
        .collect()
}

/// Inserts imported applications, each with the permission label of its
/// Post (`services::application_post`).
#[instrument(err, skip_all)]
pub async fn insert_applications(
    hasura_transaction: &Transaction<'_>,
    applications: &[Application],
) -> Result<()> {
    let statement = hasura_transaction
        .prepare(
            r#"
            INSERT INTO sequent_backend.applications
            (
                id,
                created_at,
                updated_at,
                tenant_id,
                election_event_id,
                area_id,
                applicant_id,
                applicant_data,
                labels,
                annotations,
                verification_type,
                status,
                permission_label
            )
            VALUES (
                $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13
            );
            "#,
        )
        .await
        .map_err(|err| anyhow!("Error preparing the insert applications query: {err}"))?;

    let mut event_areas: HashMap<(&str, &str), Vec<PostLabelArea>> = HashMap::new();
    for application in applications {
        let event = (
            application.tenant_id.as_str(),
            application.election_event_id.as_str(),
        );
        if !event_areas.contains_key(&event) {
            let areas = get_post_label_areas(hasura_transaction, event.0, event.1).await?;
            event_areas.insert(event, areas);
        }
        let permission_label = application_post_label(
            event.1,
            application
                .applicant_data
                .get(POST_ATTRIBUTE)
                .and_then(Value::as_str),
            application.area_id.as_deref(),
            event_areas
                .get(&event)
                .map(Vec::as_slice)
                .unwrap_or_default(),
        );
        let area_id = application
            .area_id
            .as_ref()
            .map(|id| parse_uuid_v4(id))
            .transpose()?;
        hasura_transaction
            .execute(
                &statement,
                &[
                    &parse_uuid_v4(&application.id)?,
                    &application.created_at,
                    &application.updated_at,
                    &parse_uuid_v4(&application.tenant_id)?,
                    &parse_uuid_v4(&application.election_event_id)?,
                    &area_id,
                    &application.applicant_id,
                    &application.applicant_data,
                    &application.labels,
                    // An imported file never brings credentials: an approval would set
                    // them on the voter (meta#15627).
                    &without_credentials(application.annotations.clone()),
                    &application.verification_type.to_string(),
                    &application.status.to_string(),
                    &permission_label,
                ],
            )
            .await
            .map_err(|err| anyhow!("Error inserting application: {err}"))?;
    }

    Ok(())
}
