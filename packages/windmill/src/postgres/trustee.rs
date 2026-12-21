// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{anyhow, Context, Result};
use deadpool_postgres::{Client as DbClient, Transaction};
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::ceremonies::TrusteeKeysCustody;
use sequent_core::types::hasura::core::Trustee;
use sequent_core::types::trustee_keys::TRUSTEE_KEYS_CUSTODY_ANNOTATION;
use serde_json::value::Value;
use tokio_postgres::row::Row;
use tracing::{event, instrument, Level};
use uuid::Uuid;

pub struct TrusteeWrapper(pub Trustee);

impl TryFrom<Row> for TrusteeWrapper {
    type Error = anyhow::Error;

    fn try_from(item: Row) -> Result<Self> {
        Ok(TrusteeWrapper(Trustee {
            id: item.try_get::<_, Uuid>("id")?.to_string(),
            public_key: item.try_get::<_, Option<String>>("public_key")?,
            share_encryption_public_key: item
                .try_get::<_, Option<String>>("share_encryption_public_key")?,
            name: item.try_get::<_, Option<String>>("name")?,
            tenant_id: item.try_get::<_, Uuid>("tenant_id")?.to_string(),
            created_at: item.get("created_at"),
            last_updated_at: item.get("last_updated_at"),
            labels: item.try_get("labels")?,
            annotations: item.try_get("annotations")?,
        }))
    }
}

#[instrument(err, skip(hasura_transaction))]
pub async fn get_trustees_by_id(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    trustee_ids: &Vec<String>,
) -> Result<Vec<Trustee>> {
    let trustee_uuids = trustee_ids
        .clone()
        .into_iter()
        .map(|id| parse_uuid_v4(&id).map_err(|err| anyhow!("{:?}", err)))
        .collect::<Result<Vec<Uuid>>>()?;
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    *
                FROM
                    sequent_backend.trustee
                WHERE
                    tenant_id = $1 AND
                    id = ANY($2);
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(&statement, &[&parse_uuid_v4(tenant_id)?, &trustee_uuids])
        .await?;

    rows.into_iter()
        .map(|row| -> Result<Trustee> {
            row.try_into()
                .map(|res: TrusteeWrapper| -> Trustee { res.0 })
        })
        .collect::<Result<Vec<Trustee>>>()
}

#[instrument(err, skip(hasura_transaction))]
pub async fn get_trustees_by_name(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    names: &Vec<String>,
) -> Result<Vec<Trustee>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    *
                FROM
                    sequent_backend.trustee
                WHERE
                    tenant_id = $1 AND
                    name = ANY($2);
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(&statement, &[&parse_uuid_v4(tenant_id)?, &names])
        .await?;

    rows.into_iter()
        .map(|row| -> Result<Trustee> {
            row.try_into()
                .map(|res: TrusteeWrapper| -> Trustee { res.0 })
        })
        .collect::<Result<Vec<Trustee>>>()
}

#[instrument(err, skip(hasura_transaction))]
pub async fn get_trustee_by_name(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    name: &str,
) -> Result<Trustee> {
    let trustees =
        get_trustees_by_name(hasura_transaction, tenant_id, &vec![name.to_string()]).await?;

    trustees
        .get(0)
        .map(|tally_session: &Trustee| tally_session.clone())
        .ok_or(anyhow!("Trustee {name} not found"))
}

#[instrument(err, skip(hasura_transaction))]
pub async fn get_all_trustees(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
) -> Result<Vec<Trustee>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    *
                FROM
                    sequent_backend.trustee
                WHERE
                    tenant_id = $1;
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(&statement, &[&parse_uuid_v4(tenant_id)?])
        .await?;

    let elements: Vec<Trustee> = rows
        .into_iter()
        .map(|row| -> Result<Trustee> {
            row.try_into()
                .map(|res: TrusteeWrapper| -> Trustee { res.0 })
        })
        .collect::<Result<Vec<Trustee>>>()?;

    Ok(elements)
}

/// Register a native trustee's two public keys in the tenant, as the
/// Settings → Trustees form does, with the row's `annotations` (none for a
/// trustee that holds its own keys). Returns the new row's id.
#[instrument(err, skip(hasura_transaction, public_key, share_encryption_public_key))]
pub async fn insert_trustee(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    name: &str,
    public_key: &str,
    share_encryption_public_key: &str,
    annotations: Option<&Value>,
) -> Result<String> {
    let statement = hasura_transaction
        .prepare(
            r#"
                INSERT INTO sequent_backend.trustee
                    (tenant_id, name, public_key, share_encryption_public_key, annotations)
                VALUES ($1, $2, $3, $4, $5)
                RETURNING id;
            "#,
        )
        .await?;
    let row = hasura_transaction
        .query_one(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &name,
                &public_key,
                &share_encryption_public_key,
                &annotations,
            ],
        )
        .await
        .with_context(|| format!("Error registering trustee {name}"))?;
    let id: Uuid = row.get("id");
    Ok(id.to_string())
}

/// Replace a trustee's two public keys, and record who holds its keys in its
/// annotations, keeping its other annotations.
#[instrument(err, skip(hasura_transaction, public_key, share_encryption_public_key))]
pub async fn replace_trustee_public_keys(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    trustee_id: &str,
    public_key: &str,
    share_encryption_public_key: &str,
    keys_custody: TrusteeKeysCustody,
) -> Result<()> {
    let updated = hasura_transaction
        .execute(
            r#"
                UPDATE sequent_backend.trustee
                SET
                    public_key = $3,
                    share_encryption_public_key = $4,
                    annotations = COALESCE(annotations, '{}'::jsonb)
                        || jsonb_build_object($5::text, $6::text),
                    last_updated_at = now()
                WHERE
                    tenant_id = $1 AND
                    id = $2;
            "#,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(trustee_id)?,
                &public_key,
                &share_encryption_public_key,
                &TRUSTEE_KEYS_CUSTODY_ANNOTATION,
                &keys_custody.to_string(),
            ],
        )
        .await
        .with_context(|| format!("Error replacing the public keys of trustee {trustee_id}"))?;
    if updated != 1 {
        return Err(anyhow!("Trustee {trustee_id} not found"));
    }
    Ok(())
}

/// The public keys a sealed trustee's runner last registered, through its
/// authenticated registration, for the trustee row of that id and name in
/// that tenant. Unlike the row's public fields and annotations, nothing but
/// that registration writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrusteeRunnerBinding {
    pub tenant_id: String,
    pub trustee_id: String,
    pub trustee_name: String,
    pub signing_public_key: String,
    pub share_encryption_public_key: String,
}

impl TrusteeRunnerBinding {
    /// Whether `row` is exactly the trustee and the keys the runner
    /// registered.
    pub fn binds(&self, row: &Trustee) -> bool {
        self.tenant_id == row.tenant_id
            && self.trustee_id == row.id
            && row.name.as_deref() == Some(self.trustee_name.as_str())
            && row.public_key.as_deref() == Some(self.signing_public_key.as_str())
            && row.share_encryption_public_key.as_deref()
                == Some(self.share_encryption_public_key.as_str())
    }
}

/// Record the keys the runner registered for the trustee, replacing the
/// ones it registered before.
#[instrument(err, skip_all)]
pub async fn upsert_runner_binding(
    hasura_transaction: &Transaction<'_>,
    binding: &TrusteeRunnerBinding,
) -> Result<()> {
    hasura_transaction
        .execute(
            r#"
                INSERT INTO sequent_backend.trustee_runner_binding
                    (tenant_id, trustee_id, trustee_name, signing_public_key,
                     share_encryption_public_key)
                VALUES ($1, $2, $3, $4, $5)
                ON CONFLICT (tenant_id, trustee_id) DO UPDATE SET
                    trustee_name = EXCLUDED.trustee_name,
                    signing_public_key = EXCLUDED.signing_public_key,
                    share_encryption_public_key = EXCLUDED.share_encryption_public_key,
                    registered_at = now();
            "#,
            &[
                &parse_uuid_v4(&binding.tenant_id)?,
                &parse_uuid_v4(&binding.trustee_id)?,
                &binding.trustee_name,
                &binding.signing_public_key,
                &binding.share_encryption_public_key,
            ],
        )
        .await
        .with_context(|| {
            format!(
                "Error recording the runner's keys of trustee {}",
                binding.trustee_id
            )
        })?;
    Ok(())
}

/// A trustee an HSM runner manages, as its authenticated registration
/// recorded it: the name its token names and the row it last registered.
/// Kept across a tenant reset; never written from editable fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrusteeRunnerIdentity {
    pub tenant_id: String,
    pub trustee_name: String,
    pub trustee_id: String,
}

impl TrusteeRunnerIdentity {
    /// Whether `row` is the trustee the runner manages: the same row, or a
    /// row of the same name (a reset or an import may have put another row
    /// back under it).
    pub fn manages(&self, row: &Trustee) -> bool {
        self.tenant_id == row.tenant_id
            && (self.trustee_id == row.id
                || row.name.as_deref() == Some(self.trustee_name.as_str()))
    }
}

/// Record that a runner manages the trustee of this name, now as the row
/// `trustee_id`.
#[instrument(err, skip_all)]
pub async fn upsert_runner_identity(
    hasura_transaction: &Transaction<'_>,
    identity: &TrusteeRunnerIdentity,
) -> Result<()> {
    hasura_transaction
        .execute(
            r#"
                INSERT INTO sequent_backend.trustee_runner_identity
                    (tenant_id, trustee_name, trustee_id)
                VALUES ($1, $2, $3)
                ON CONFLICT (tenant_id, trustee_name) DO UPDATE SET
                    trustee_id = EXCLUDED.trustee_id;
            "#,
            &[
                &parse_uuid_v4(&identity.tenant_id)?,
                &identity.trustee_name,
                &parse_uuid_v4(&identity.trustee_id)?,
            ],
        )
        .await
        .with_context(|| {
            format!(
                "Error recording that a runner manages trustee {}",
                identity.trustee_name
            )
        })?;
    Ok(())
}

/// The trustees of the tenant that HSM runners manage.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_runner_identities(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
) -> Result<Vec<TrusteeRunnerIdentity>> {
    let rows = hasura_transaction
        .query(
            r#"
                SELECT tenant_id, trustee_name, trustee_id
                FROM sequent_backend.trustee_runner_identity
                WHERE tenant_id = $1;
            "#,
            &[&parse_uuid_v4(tenant_id)?],
        )
        .await
        .context("Error reading the trustees runners manage")?;
    rows.into_iter()
        .map(|row| {
            Ok(TrusteeRunnerIdentity {
                tenant_id: row.try_get::<_, Uuid>("tenant_id")?.to_string(),
                trustee_name: row.try_get("trustee_name")?,
                trustee_id: row.try_get::<_, Uuid>("trustee_id")?.to_string(),
            })
        })
        .collect()
}

/// The runner bindings of the tenant's trustees of these ids.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_runner_bindings(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    trustee_ids: &[String],
) -> Result<Vec<TrusteeRunnerBinding>> {
    let ids = trustee_ids
        .iter()
        .map(String::as_str)
        .map(parse_uuid_v4)
        .collect::<Result<Vec<Uuid>>>()?;
    let rows = hasura_transaction
        .query(
            r#"
                SELECT tenant_id, trustee_id, trustee_name, signing_public_key,
                    share_encryption_public_key
                FROM sequent_backend.trustee_runner_binding
                WHERE tenant_id = $1 AND trustee_id = ANY($2);
            "#,
            &[&parse_uuid_v4(tenant_id)?, &ids],
        )
        .await
        .context("Error reading the trustees' runner bindings")?;
    rows.into_iter()
        .map(|row| {
            Ok(TrusteeRunnerBinding {
                tenant_id: row.try_get::<_, Uuid>("tenant_id")?.to_string(),
                trustee_id: row.try_get::<_, Uuid>("trustee_id")?.to_string(),
                trustee_name: row.try_get("trustee_name")?,
                signing_public_key: row.try_get("signing_public_key")?,
                share_encryption_public_key: row.try_get("share_encryption_public_key")?,
            })
        })
        .collect()
}

/// Who holds the trustee's keys, as its annotations record it. A trustee
/// whose annotations don't say holds its own keys.
pub fn trustee_custody(trustee: &Trustee) -> Result<TrusteeKeysCustody> {
    match trustee
        .annotations
        .as_ref()
        .and_then(|annotations| annotations.get(TRUSTEE_KEYS_CUSTODY_ANNOTATION))
    {
        None | Some(Value::Null) => Ok(TrusteeKeysCustody::SELF_HELD),
        Some(Value::String(custody)) => custody
            .parse()
            .map_err(|_| anyhow!("trustee {} has an unknown keys custody", trustee.id)),
        Some(_) => Err(anyhow!(
            "trustee {} has an unreadable keys custody",
            trustee.id
        )),
    }
}

/// The advisory lock that serializes the registrations of a tenant's
/// trustees by name: the one a configuration package's trustees section
/// takes too.
fn trustee_registration_lock_key(tenant_id: &str) -> String {
    format!("trustee-registration:{tenant_id}")
}

/// Holds the tenant's other trustee registrations, and the ceremonies about
/// to start with its trustees, back until this transaction ends.
#[instrument(err, skip(hasura_transaction))]
pub async fn lock_trustee_registration(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
) -> Result<()> {
    hasura_transaction
        .query_one(
            "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
            &[&trustee_registration_lock_key(tenant_id)],
        )
        .await
        .context("could not lock the tenant's trustee registrations")?;
    Ok(())
}

/// Holds the tenant's trustee registrations back until this transaction
/// ends, while other holders of this shared lock go on.
#[instrument(err, skip(hasura_transaction))]
pub async fn lock_trustee_registration_shared(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
) -> Result<()> {
    hasura_transaction
        .query_one(
            "SELECT pg_advisory_xact_lock_shared(hashtextextended($1, 0))",
            &[&trustee_registration_lock_key(tenant_id)],
        )
        .await
        .context("could not lock the tenant's trustee registrations")?;
    Ok(())
}
