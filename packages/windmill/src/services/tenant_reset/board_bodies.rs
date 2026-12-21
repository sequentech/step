// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The message bodies b4 keeps in S3, under `<board>/messages/` at the root
//! of its bucket. A reset deletes those of the tenant's protocol boards,
//! after the boards' rows.
//!
//! Windmill reaches b4's bucket with settings of its own, the same ones b4
//! reads under other names, so its own document storage is unchanged:
//!
//! | Windmill | b4 | |
//! |---|---|---|
//! | `WBRAID_B4_S3_BUCKET` | `S3_BUCKET_NAME` | Unset: the bodies are left, and the reset says so |
//! | `WBRAID_B4_S3_ENDPOINT_URL` | `AWS_ENDPOINT_URL` | Unset: AWS's own endpoint |
//! | `WBRAID_B4_S3_ACCESS_KEY_ID`, `WBRAID_B4_S3_SECRET_ACCESS_KEY` | `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` | Unset: windmill's own AWS credentials |
//!
//! Addressing is path-style, as b4's.

use anyhow::{anyhow, Context, Result};
use aws_sdk_s3::types::{Delete, ObjectIdentifier};
use sequent_core::util::aws::get_from_env_aws_config;
use std::collections::BTreeSet;
use tracing::{info, instrument};

pub const BUCKET_ENV: &str = "WBRAID_B4_S3_BUCKET";
pub const ENDPOINT_ENV: &str = "WBRAID_B4_S3_ENDPOINT_URL";
pub const ACCESS_KEY_ENV: &str = "WBRAID_B4_S3_ACCESS_KEY_ID";
pub const SECRET_KEY_ENV: &str = "WBRAID_B4_S3_SECRET_ACCESS_KEY";
/// S3 lists, and deletes, at most this many keys per request.
const BATCH: i32 = 1000;

/// Where b4 keeps message bodies, as windmill's environment says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyStoreSettings {
    pub bucket: String,
    pub endpoint: Option<String>,
    pub credentials: Option<(String, String)>,
}

impl BodyStoreSettings {
    /// `None` when no bucket is configured. An access key without its secret,
    /// or the other way round, is an error rather than a silent fallback.
    pub fn read(var: impl Fn(&str) -> Option<String>) -> Result<Option<Self>> {
        let set = |name: &str| {
            var(name)
                .map(|value| value.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let Some(bucket) = set(BUCKET_ENV) else {
            return Ok(None);
        };
        let credentials = match (set(ACCESS_KEY_ENV), set(SECRET_KEY_ENV)) {
            (Some(key), Some(secret)) => Some((key, secret)),
            (None, None) => None,
            _ => {
                return Err(anyhow!(
                    "{ACCESS_KEY_ENV} and {SECRET_KEY_ENV} must be set together"
                ))
            }
        };
        Ok(Some(Self {
            bucket,
            endpoint: set(ENDPOINT_ENV),
            credentials,
        }))
    }

    pub fn from_env() -> Result<Option<Self>> {
        Self::read(|name| std::env::var(name).ok())
    }
}

/// The prefix of a board's message bodies. A board name is one key segment:
/// an empty name, or one with a `/`, could reach other boards' keys.
pub fn body_prefix(board: &str) -> Result<String> {
    if board.is_empty() || board.contains('/') {
        return Err(anyhow!("Unexpected protocol board name {board:?}"));
    }
    Ok(format!("{board}/messages/"))
}

async fn client(settings: &BodyStoreSettings) -> Result<aws_sdk_s3::Client> {
    let sdk = get_from_env_aws_config().await?;
    let mut builder = aws_sdk_s3::config::Builder::from(&sdk).force_path_style(true);
    if let Some(endpoint) = &settings.endpoint {
        builder = builder.endpoint_url(endpoint);
    }
    if let Some((key, secret)) = &settings.credentials {
        builder = builder.credentials_provider(aws_sdk_s3::config::Credentials::new(
            key,
            secret,
            None,
            None,
            "wbraid-b4-bodies",
        ));
    }
    Ok(aws_sdk_s3::Client::from_conf(builder.build()))
}

/// Deletes every key under `prefix`, a page at a time. Idempotent: a prefix
/// with nothing left deletes nothing.
async fn delete_prefix(client: &aws_sdk_s3::Client, bucket: &str, prefix: &str) -> Result<usize> {
    let mut deleted = 0;
    loop {
        // Listed from the start each time: the previous page is gone.
        let page = client
            .list_objects_v2()
            .bucket(bucket)
            .prefix(prefix)
            .max_keys(BATCH)
            .send()
            .await
            .with_context(|| format!("Error listing {prefix} in bucket {bucket}"))?;
        let keys: Vec<ObjectIdentifier> = page
            .contents()
            .iter()
            .filter_map(|object| object.key())
            .map(|key| ObjectIdentifier::builder().key(key).build())
            .collect::<std::result::Result<_, _>>()?;
        if keys.is_empty() {
            return Ok(deleted);
        }
        let count = keys.len();
        let output = client
            .delete_objects()
            .bucket(bucket)
            .delete(
                Delete::builder()
                    .set_objects(Some(keys))
                    .quiet(true)
                    .build()?,
            )
            .send()
            .await
            .with_context(|| format!("Error deleting {prefix} in bucket {bucket}"))?;
        if let Some(error) = output.errors().first() {
            return Err(anyhow!(
                "Error deleting {} in bucket {bucket}: {} {}",
                error.key().unwrap_or(prefix),
                error.code().unwrap_or_default(),
                error.message().unwrap_or_default()
            ));
        }
        deleted += count;
    }
}

/// Deletes the message bodies of `boards`. Returns how many were deleted.
#[instrument(skip(settings), err)]
pub async fn delete_board_bodies(
    settings: &BodyStoreSettings,
    boards: &BTreeSet<String>,
) -> Result<usize> {
    let prefixes: Vec<String> = boards
        .iter()
        .map(|board| body_prefix(board))
        .collect::<Result<_>>()?;
    if prefixes.is_empty() {
        return Ok(0);
    }
    let client = client(settings).await?;
    let mut deleted = 0;
    for prefix in &prefixes {
        deleted += delete_prefix(&client, &settings.bucket, prefix).await?;
    }
    info!(
        deleted,
        boards = prefixes.len(),
        "Deleted protocol board message bodies"
    );
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn read(vars: &[(&str, &str)]) -> Result<Option<BodyStoreSettings>> {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        BodyStoreSettings::read(|name| vars.get(name).cloned())
    }

    #[test]
    fn without_a_bucket_there_is_nothing_to_reach() {
        assert_eq!(read(&[]).unwrap(), None);
        assert_eq!(read(&[(BUCKET_ENV, "  ")]).unwrap(), None);
        // An endpoint alone does not say where the bodies are.
        assert_eq!(read(&[(ENDPOINT_ENV, "http://minio:9000")]).unwrap(), None);
    }

    #[test]
    fn a_bucket_on_aws_uses_windmills_own_credentials() {
        assert_eq!(
            read(&[(BUCKET_ENV, "sequent-acme-bucket")]).unwrap(),
            Some(BodyStoreSettings {
                bucket: "sequent-acme-bucket".into(),
                endpoint: None,
                credentials: None,
            })
        );
    }

    #[test]
    fn a_bucket_elsewhere_has_its_endpoint_and_keys() {
        assert_eq!(
            read(&[
                (BUCKET_ENV, "wbraid-messages"),
                (ENDPOINT_ENV, "http://localstack:4566"),
                (ACCESS_KEY_ENV, "wbraid-dev"),
                (SECRET_KEY_ENV, "wbraid-dev-storage"),
            ])
            .unwrap(),
            Some(BodyStoreSettings {
                bucket: "wbraid-messages".into(),
                endpoint: Some("http://localstack:4566".into()),
                credentials: Some(("wbraid-dev".into(), "wbraid-dev-storage".into())),
            })
        );
    }

    #[test]
    fn half_a_key_pair_is_refused() {
        assert!(read(&[(BUCKET_ENV, "b"), (ACCESS_KEY_ENV, "k")]).is_err());
        assert!(read(&[(BUCKET_ENV, "b"), (SECRET_KEY_ENV, "s")]).is_err());
    }

    #[test]
    fn a_board_reaches_only_its_own_bodies() {
        assert_eq!(
            body_prefix("acmetenantboard1").unwrap(),
            "acmetenantboard1/messages/"
        );
        for name in ["", "a/b", "/", "board/messages"] {
            assert!(body_prefix(name).is_err(), "{name:?}");
        }
    }
}
