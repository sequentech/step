// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::util::aws::{
    build_s3_aws_config_for_endpoint, get_fetch_expiration_secs,
    get_from_env_aws_config, get_s3_aws_config, get_upload_expiration_secs,
    AWS_S3_PRIVATE_URI_ENV, AWS_S3_PUBLIC_BUCKET_ENV, AWS_S3_PUBLIC_URI_ENV,
};
use crate::util::temp_path::{
    generate_temp_file, get_public_assets_path_env_var,
};
use anyhow::{anyhow, Context, Result};
use aws_sdk_s3 as s3;
use aws_sdk_s3::operation::create_multipart_upload::CreateMultipartUploadOutput;
use aws_sdk_s3::types::{
    CompletedMultipartUpload, CompletedPart, Delete, ObjectIdentifier,
};
use aws_smithy_types::byte_stream::{ByteStream, Length};
use aws_smithy_types::error::metadata::ProvideErrorMetadata;
use core::time::Duration;
use s3::presigning::PresigningConfig;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::{env, error::Error};
use strum_macros::{Display, EnumString};
use tempfile::{NamedTempFile, TempPath};
use tokio::io::{self, AsyncRead, AsyncReadExt};
use tokio::sync::OnceCell;
use tokio::task::JoinSet;
use tracing::{info, instrument, warn};

static SERVER_S3_CLIENT: OnceCell<s3::Client> = OnceCell::const_new();
static CLIENT_S3_CLIENT: OnceCell<s3::Client> = OnceCell::const_new();

const MAX_CHUNK_SIZE: u64 = 16 * 1024 * 1024;
const AWS_HOSTED_S3_HOST_DELIMITER: &str = ".s3.";
const AWS_HOSTED_S3_DOMAIN_SUFFIX: &str = "amazonaws.com";
const AWS_S3_SERVICE_HOST_PREFIX: &str = "s3";
const S3_LIST_MAX_KEYS: i32 = 1000;
const S3_ERR_NO_DETAILS: &str = "no additional details available";
/// `DeleteObjects` accepts at most this many keys per request.
const S3_DELETE_MAX_KEYS: usize = 1000;
/// `DeleteObjects` requests sent at the same time by [`delete_s3_keys`].
const S3_DELETE_CONCURRENCY: usize = 4;
const S3_NO_SUCH_KEY: &str = "NoSuchKey";
const AWS_S3_ENDPOINT_STYLE_ENV: &str = "AWS_S3_ENDPOINT_STYLE";

/// Selects how the configured S3 endpoint addresses buckets. Any
/// S3-compatible provider can be supported without provider-specific code by
/// setting `AWS_S3_ENDPOINT_STYLE` to the style its endpoint uses.
#[derive(Clone, Copy, Debug, Default, Display, EnumString, Eq, PartialEq)]
enum S3EndpointStyle {
    /// The bucket name is part of the URL path, e.g. MinIO
    /// (`http://minio:9000/<bucket>/...`). This is the default: it also
    /// covers AWS's bucket-hosted endpoints, which are recognized
    /// automatically for backwards compatibility with existing zero-config
    /// AWS deployments.
    #[default]
    #[strum(serialize = "path-style-or-auto-detected-aws")]
    PathStyleOrAutoDetectedAws,
    /// The bucket name is embedded in the hostname as its first label, e.g.
    /// `<bucket>.<service-host>`. Any provider that addresses buckets this
    /// way (virtual-hosted-style) can opt in via
    /// `AWS_S3_ENDPOINT_STYLE=virtual-hosted`, regardless of which provider
    /// it is.
    #[strum(serialize = "virtual-hosted")]
    VirtualHosted,
}

/// Reads the optional endpoint style override from the environment, so
/// callers don't need to know which provider is configured.
fn get_s3_endpoint_style() -> Result<S3EndpointStyle> {
    match env::var(AWS_S3_ENDPOINT_STYLE_ENV) {
        Ok(value) => value.parse().with_context(|| {
            format!(
                "Invalid {AWS_S3_ENDPOINT_STYLE_ENV} value `{value}`, the only \
                 accepted value is `virtual-hosted`; omit the variable entirely \
                 for the default path-style/AWS-auto-detect behavior"
            )
        }),
        Err(env::VarError::NotPresent) => Ok(S3EndpointStyle::default()),
        Err(err) => Err(anyhow!(
            "{AWS_S3_ENDPOINT_STYLE_ENV} is set but not valid UTF-8: {err}"
        )),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum S3Endpoint {
    Server,
    Client,
}

impl S3Endpoint {
    fn env_var_name(self) -> &'static str {
        match self {
            Self::Server => AWS_S3_PRIVATE_URI_ENV,
            Self::Client => AWS_S3_PUBLIC_URI_ENV,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct ResolvedS3ListTargetParts {
    service_endpoint: Option<String>,
    bucket: String,
    prefix_root: Option<String>,
}

/// Carries the resolved S3 client, real bucket name, and optional logical
/// prefix root for list-style operations that must work on both MinIO and AWS.
struct ResolvedS3ListTarget {
    client: s3::Client,
    bucket: String,
    prefix_root: Option<String>,
}

impl ResolvedS3ListTarget {
    /// Adds the resolved logical prefix root so callers can request the same
    /// effective key space regardless of the underlying endpoint shape.<br>
    /// I.e. AWS prefix_root is "public/" or "election-event-documents/" (both
    /// within the same bucket)  while MinIO prefix_root is None and the
    /// bucket name encodes the scope instead.
    #[instrument(skip_all)]
    fn qualify_prefix(&self, prefix: &str) -> String {
        match &self.prefix_root {
            Some(prefix_root) => join_s3_path(prefix_root, prefix),
            None => prefix.to_string(),
        }
    }
}

/// Joins S3 path fragments while normalizing slashes so generated prefixes stay
/// stable across callers.
#[instrument(skip_all)]
fn join_s3_path(prefix: &str, suffix: &str) -> String {
    let prefix = prefix.trim_matches('/');
    let suffix = suffix.trim_matches('/');

    match (prefix.is_empty(), suffix.is_empty()) {
        (true, true) => String::new(),
        (true, false) => suffix.to_string(),
        (false, true) => prefix.to_string(),
        (false, false) => format!("{prefix}/{suffix}"),
    }
}

/// Detects bucket-hosted (virtual-hosted-style) endpoints — where the bucket
/// name is embedded in the hostname rather than the URL path — and extracts
/// the real service endpoint plus bucket name so list operations can address
/// the endpoint correctly.<br>
/// With `S3EndpointStyle::PathStyleOrAutoDetectedAws`, only AWS's
/// bucket-hosted shape (`<bucket>.s3.[<region>.]amazonaws.com`) is
/// recognized, for backwards compatibility with existing zero-config AWS
/// deployments; anything else is assumed to already be path-style (e.g.
/// MinIO) and is left untouched. With `S3EndpointStyle::VirtualHosted`, any
/// hostname is treated as bucket-hosted with the bucket name as its first
/// label — this covers every S3-compatible provider that addresses buckets
/// this way, without needing to know which provider it is. Bucket names
/// containing dots aren't supported in this mode, since there is no
/// generic way to tell a dotted bucket name apart from a subdomain of the
/// service host without hardcoding a specific provider's shape.
#[instrument(err, skip_all)]
fn parse_bucket_hosted_endpoint(
    endpoint_uri: &str,
    aws_region: Option<&str>,
    endpoint_style: S3EndpointStyle,
) -> Result<Option<(String, String)>> {
    // Parse once so we can reason about the hostname shape without doing any
    // string slicing against the raw env var value.
    let url = reqwest::Url::parse(endpoint_uri)
        .with_context(|| format!("Invalid S3 endpoint URL `{endpoint_uri}`"))?;
    let host = match url.host_str() {
        Some(host) => host,
        None => return Ok(None),
    };

    let (bucket_name, service_host) = match endpoint_style {
        // Virtual-hosted-style addressing is a DNS-hostname convention; a
        // bare IP literal has no bucket label to extract. IPv6 literals are
        // bracketed in `host_str()` (e.g. `[::1]`), so strip that before
        // checking.
        S3EndpointStyle::VirtualHosted
            if host
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<std::net::IpAddr>()
                .is_ok() =>
        {
            return Ok(None);
        }
        S3EndpointStyle::VirtualHosted => match host.split_once('.') {
            Some((bucket_name, service_host)) if !bucket_name.is_empty() => {
                (bucket_name, service_host.to_string())
            }
            _ => return Ok(None),
        },
        S3EndpointStyle::PathStyleOrAutoDetectedAws => {
            // AWS bucket-hosted endpoints look like `<bucket>.s3.amazonaws.com`
            // or `<bucket>.s3.<region>.amazonaws.com`. MinIO and other custom
            // endpoints do not match this shape, so they must be left
            // untouched.
            match host.split_once(AWS_HOSTED_S3_HOST_DELIMITER) {
                Some((bucket_name, suffix)) if !bucket_name.is_empty() => {
                    if !suffix.ends_with(AWS_HOSTED_S3_DOMAIN_SUFFIX) {
                        return Ok(None);
                    }

                    let service_host = if suffix == AWS_HOSTED_S3_DOMAIN_SUFFIX
                    {
                        // The global host form does not encode the bucket
                        // region. Prefer the resolved SDK region so SigV4
                        // targets the correct regional S3 endpoint outside
                        // us-east-1.
                        match aws_region {
                            Some(region) if !region.is_empty() => format!(
                                "{AWS_S3_SERVICE_HOST_PREFIX}.{region}.{AWS_HOSTED_S3_DOMAIN_SUFFIX}"
                            ),
                            _ => format!(
                                "{AWS_S3_SERVICE_HOST_PREFIX}.{AWS_HOSTED_S3_DOMAIN_SUFFIX}"
                            ),
                        }
                    } else {
                        // Regional bucket-hosted endpoints already tell us
                        // which service host to talk to, so we preserve that
                        // region.
                        format!("{AWS_S3_SERVICE_HOST_PREFIX}.{suffix}")
                    };

                    (bucket_name, service_host)
                }
                _ => return Ok(None),
            }
        }
    };

    // Rebuild the endpoint URL without the bucket in the hostname. The caller
    // will use the returned bucket name plus this service endpoint for list and
    // delete operations that require bucket + prefix semantics on the endpoint.
    let mut service_endpoint = format!("{}://{}", url.scheme(), service_host);
    if let Some(port) = url.port() {
        service_endpoint.push_str(&format!(":{port}"));
    }

    Ok(Some((service_endpoint, bucket_name.to_string())))
}

/// Resolves the bucket and prefix semantics for a list-style S3 call without
/// constructing a client so both runtime code and tests share the same
/// rules.<br> When the endpoint is minIO (development/codespaces) the bucket
/// name is the logical bucket, then sevice_endpoint is set to None (the raw env
/// var must be set by the caller) and prefix_root is empty (is already the
/// bucket name).
#[instrument(err, skip_all)]
fn resolve_s3_list_target_parts(
    endpoint_uri: &str,
    logical_bucket: &str,
    aws_region: Option<&str>,
    endpoint_style: S3EndpointStyle,
) -> Result<ResolvedS3ListTargetParts> {
    if let Some((service_endpoint, bucket_name)) =
        parse_bucket_hosted_endpoint(endpoint_uri, aws_region, endpoint_style)?
    {
        return Ok(ResolvedS3ListTargetParts {
            service_endpoint: Some(service_endpoint),
            bucket: bucket_name,
            prefix_root: Some(logical_bucket.trim_matches('/').to_string()),
        });
    }

    Ok(ResolvedS3ListTargetParts {
        service_endpoint: None,
        bucket: logical_bucket.to_string(),
        prefix_root: None,
    })
}

/// Resolves the client, bucket, and optional logical prefix root for a
/// server-side list operation.<br>
/// When `use_server_endpoint` is `false`, the helper uses the client endpoint
/// instead of the server endpoint.
#[instrument(err)]
async fn get_s3_list_target(
    logical_bucket: &str,
    endpoint: S3Endpoint,
) -> Result<ResolvedS3ListTarget> {
    let env_var_name = endpoint.env_var_name();
    let endpoint_uri = env::var(env_var_name)
        .with_context(|| format!("{env_var_name} must be set"))?;
    let sdk_config = get_from_env_aws_config().await?;
    let aws_region = sdk_config.region().map(|region| region.as_ref());
    let endpoint_style = get_s3_endpoint_style()?;
    let target_parts = resolve_s3_list_target_parts(
        &endpoint_uri,
        logical_bucket,
        aws_region,
        endpoint_style,
    )?;
    let resolved_endpoint = target_parts
        .service_endpoint
        .as_deref()
        .unwrap_or(&endpoint_uri);
    let config =
        build_s3_aws_config_for_endpoint(&sdk_config, resolved_endpoint);

    Ok(ResolvedS3ListTarget {
        client: get_s3_client(config).await?,
        bucket: target_parts.bucket,
        prefix_root: target_parts.prefix_root,
    })
}

/// Returns the logical private bucket or root prefix so callers can separate
/// storage scope from endpoint selection.
#[instrument(err, skip_all)]
pub fn get_private_bucket() -> Result<String> {
    let s3_bucket = env::var("AWS_S3_BUCKET")
        .map_err(|err| anyhow!("AWS_S3_BUCKET must be set: {err}"))?;
    Ok(s3_bucket)
}

/// Returns the logical public bucket or root prefix used for public assets and
/// plugin storage.
#[instrument(err, skip_all)]
pub fn get_public_bucket() -> Result<String> {
    let s3_bucket = env::var(AWS_S3_PUBLIC_BUCKET_ENV).map_err(|err| {
        anyhow!("{AWS_S3_PUBLIC_BUCKET_ENV} must be set: {err}")
    })?;
    Ok(s3_bucket)
}

/// Creates a bucket when running against environments that manage buckets
/// directly instead of pre-provisioning them.
#[instrument(skip(client, config))]
async fn create_bucket_if_not_exists(
    client: &s3::Client,
    config: &s3::Config,
    bucket_name: &str,
) -> Result<()> {
    let region = config
        .region()
        .ok_or(anyhow!("Error getting region"))?
        .to_string();
    // Check if the bucket exists
    if client
        .head_bucket()
        .bucket(bucket_name)
        .send()
        .await
        .is_err()
    {
        info!("Bucket {bucket_name} doesn't exist - creating it");
        client
            .create_bucket()
            .create_bucket_configuration(
                s3::types::CreateBucketConfiguration::builder()
                    .location_constraint(
                        s3::types::BucketLocationConstraint::from(
                            region.as_str(),
                        ),
                    )
                    .build(),
            )
            .bucket(bucket_name)
            .send()
            .await
            .with_context(|| {
                format!("Error creating bucket with name={bucket_name}")
            })?;
        println!("Bucket {} created", bucket_name);
    }
    Ok(())
}

/// Wraps S3 client construction so callers rely on one place for config to
/// client conversion.
pub async fn get_s3_client(config: s3::Config) -> Result<s3::Client> {
    let client = s3::Client::from_conf(config);
    Ok(client)
}

/// Reuse clients and the SDK credential cache for the two configured endpoints.
pub async fn get_shared_s3_client(endpoint: S3Endpoint) -> Result<s3::Client> {
    let client = match endpoint {
        S3Endpoint::Server => &SERVER_S3_CLIENT,
        S3Endpoint::Client => &CLIENT_S3_CLIENT,
    };
    client
        .get_or_try_init(|| async {
            get_s3_client(
                get_s3_aws_config(endpoint == S3Endpoint::Server).await?,
            )
            .await
        })
        .await
        .cloned()
}

/// Builds the private document key layout so uploads and downloads use a
/// stable tenant and event-specific hierarchy.
#[instrument(skip_all)]
pub fn get_document_key(
    tenant_id: &str,
    election_event_id: Option<&str>,
    document_id: &str,
    name: &str,
) -> String {
    match election_event_id {
        Some(event_id) => {
            format!("tenant-{tenant_id}/event-{event_id}/document-{document_id}/{name}")
        }
        None => {
            format!("tenant-{tenant_id}/document-{document_id}/{name}")
        }
    }
}

/// Builds the public document key layout so public assets share the same naming
/// convention as private documents.
#[instrument(skip_all)]
pub fn get_public_document_key(
    tenant_id: &str,
    document_id: &str,
    name: &str,
) -> String {
    format!("tenant-{}/document-{}/{}", tenant_id, document_id, name)
}

#[instrument(skip_all)]
/// Builds the public document key for an election event.
/// Used for when the UI does not have access to the document ID.
pub fn get_public_election_event_document_name_key(
    tenant_id: &str,
    election_event_id: &str,
    name: &str,
) -> String {
    format!("tenant-{}/event-{}/{}", tenant_id, election_event_id, name)
}

/// Creates a presigned download URL for a document so clients can fetch files
/// without proxying the bytes through the backend.
#[instrument(err)]
pub async fn get_document_url(
    key: String,
    s3_bucket: String,
) -> Result<String> {
    let config = get_s3_aws_config(/* use_server_endpoint = */ false).await?;
    let client = get_s3_client(config).await?;

    let presigning_config = PresigningConfig::expires_in(Duration::from_secs(
        get_fetch_expiration_secs()?,
    ))?;

    let presigned_request = client
        .get_object()
        .bucket(&s3_bucket)
        .key(&key)
        .presigned(presigning_config)
        .await?;

    Ok(presigned_request.uri().to_string())
}

/// Creates a presigned upload URL and selects the endpoint that the caller can
/// actually reach.
#[instrument(err)]
pub async fn get_upload_url(
    key: String,
    is_public: bool,
    is_local: bool,
) -> Result<String> {
    let s3_bucket = match is_public {
        true => get_public_bucket()?,
        false => get_private_bucket()?,
    };
    // Select the AWS endpoint that the caller can reach: when `is_local` is
    // true we use the server-only endpoint; `is_public` only determines the
    // upload bucket.
    let config =
        get_s3_aws_config(/* use_server_endpoint = */ is_local).await?;
    let client = get_s3_client(config.clone()).await?;

    let presigning_config = PresigningConfig::expires_in(Duration::from_secs(
        get_upload_expiration_secs()?,
    ))?;

    let presigned_request = client
        .put_object()
        .bucket(&s3_bucket)
        .key(&key)
        .presigned(presigning_config)
        .await?;
    Ok(presigned_request.uri().to_string())
}

/// Downloads one object into a temporary file so downstream code can work with
/// a filesystem path instead of holding the full payload in memory.
#[instrument(err(Debug), skip_all)]
pub async fn get_object_into_temp_file(
    s3_bucket: &str,
    key: &str,
    prefix: &str,
    suffix: &str,
) -> anyhow::Result<NamedTempFile> {
    let config = get_s3_aws_config(/* use_server_endpoint = */ true)
        .await
        .with_context(|| "Error obtaining aws config")?;
    let client = get_s3_client(config.clone()).await?;

    let response = client
        .get_object()
        .bucket(s3_bucket)
        .key(key)
        .send()
        .await
        .map_err(|err| {
            anyhow!("Error getting the object from S3: {:?}", err.source())
        })?;

    // Stream the data into a temporary file
    let mut temp_file = generate_temp_file(prefix, suffix)
        .with_context(|| "Error creating temp file")?;
    let mut stream = response.body.into_async_read();
    write_stream(&mut stream, &mut temp_file)
        .await
        .with_context(|| "Error downloading the object from S3")?;

    // The file is now downloaded to a temporary file
    Ok(temp_file)
}

/// Copies a stream to its end, failing if it breaks before that.
async fn write_stream(
    stream: &mut (impl AsyncRead + Unpin),
    file: &mut impl Write,
) -> io::Result<()> {
    let mut buffer = [0u8; 1024]; // Adjust buffer size as needed
    loop {
        let size = stream.read(&mut buffer).await?;
        if size == 0 {
            return Ok(());
        }
        file.write_all(&buffer[..size])?;
    }
}

/// Uploads a file path to S3 and switches to multipart uploads only when the
/// payload is large enough to need chunking.
#[instrument(err, skip_all)]
pub async fn upload_file_to_s3(
    key: String,
    is_public: bool,
    s3_bucket: String,
    media_type: String,
    file_path: String,
    cache_control: Option<String>,
    download_filename: Option<String>,
) -> Result<()> {
    let path = Path::new(&file_path);
    let file_size = tokio::fs::metadata(path)
        .await
        .map_err(|e| anyhow!("Error getting file metadata: {e:?}"))?
        .len();
    info!("Uploading file of size {file_size} bytes to S3");

    if file_size > MAX_CHUNK_SIZE {
        upload_multipart_data_to_s3(
            path,
            key,
            is_public,
            s3_bucket,
            media_type,
            cache_control,
            download_filename,
            file_size,
        )
        .await
    } else {
        let data =
            ByteStream::from_path(&file_path).await.with_context(|| {
                anyhow!("Error creating bytestream from file path={file_path}")
            })?;
        upload_data_to_s3(
            data,
            key,
            is_public,
            s3_bucket,
            media_type,
            cache_control,
            download_filename,
        )
        .await
    }
}

/// Streams a large file through S3 multipart upload so oversized reports and
/// exports do not need to be buffered at once.
#[instrument(err, skip_all)]
pub async fn upload_multipart_data_to_s3(
    path: &Path,
    key: String,
    is_public: bool,
    s3_bucket: String,
    media_type: String,
    cache_control: Option<String>,
    download_filename: Option<String>,
    file_size: u64,
) -> Result<()> {
    let mut chunk_count = (file_size / MAX_CHUNK_SIZE) + 1;
    let mut size_of_last_chunk = file_size % MAX_CHUNK_SIZE;
    if size_of_last_chunk == 0 {
        size_of_last_chunk = MAX_CHUNK_SIZE;
        chunk_count -= 1;
    }

    let config = get_s3_aws_config(!is_public)
        .await
        .with_context(|| "Error getting s3 aws config")?;
    let client = get_s3_client(config.clone())
        .await
        .with_context(|| "Error getting s3 client")?;

    let mut multipart_builder = client
        .create_multipart_upload()
        .bucket(&s3_bucket)
        .key(&key)
        .content_type(media_type);

    if let Some(filename) = download_filename {
        let disposition = format!("attachment; filename=\"{filename}\"");
        multipart_builder = multipart_builder.content_disposition(disposition);
    }

    let multipart_builder = if let Some(cache_control_value) = cache_control {
        multipart_builder.cache_control(cache_control_value)
    } else {
        multipart_builder
    };

    // First we need to get the id to send it with each part.
    let multipart_upload_res: CreateMultipartUploadOutput = multipart_builder
        .send()
        .await
        .map_err(|e| anyhow!("Error uploading file to S3: {e:?}"))?;

    let upload_id = multipart_upload_res
        .upload_id()
        .ok_or(anyhow!("Missing upload_id after CreateMultipartUpload",))?;

    let mut upload_parts: Vec<aws_sdk_s3::types::CompletedPart> = Vec::new();
    for chunk_index in 0..chunk_count {
        info!("chunk {}", chunk_index);
        let this_chunk = if chunk_index == chunk_count - 1 {
            size_of_last_chunk
        } else {
            MAX_CHUNK_SIZE
        };
        let stream = ByteStream::read_from()
            .path(path)
            .offset(chunk_index * MAX_CHUNK_SIZE)
            .length(Length::Exact(this_chunk))
            .build()
            .await
            .unwrap();

        // Chunk index needs to start at 0, but part numbers start at 1.
        let part_number = (chunk_index as i32) + 1;
        let upload_part_res = client
            .upload_part()
            .key(&key)
            .bucket(&s3_bucket)
            .upload_id(upload_id)
            .body(stream)
            .part_number(part_number)
            .send()
            .await?;

        upload_parts.push(
            CompletedPart::builder()
                .e_tag(upload_part_res.e_tag.unwrap_or_default())
                .part_number(part_number)
                .build(),
        );
    }

    let completed_multipart_upload: CompletedMultipartUpload =
        CompletedMultipartUpload::builder()
            .set_parts(Some(upload_parts))
            .build();

    let _complete_multipart_upload_res = client
        .complete_multipart_upload()
        .bucket(&s3_bucket)
        .key(&key)
        .multipart_upload(completed_multipart_upload)
        .upload_id(upload_id)
        .send()
        .await?;

    Ok(())
}

/// Uploads a single in-memory body to S3 for smaller files where multipart
/// upload would add unnecessary overhead.
#[instrument(err, skip_all)]
pub async fn upload_data_to_s3(
    data: ByteStream,
    key: String,
    is_public: bool,
    s3_bucket: String,
    media_type: String,
    cache_control: Option<String>,
    download_filename: Option<String>,
) -> Result<()> {
    let config = get_s3_aws_config(!is_public)
        .await
        .with_context(|| "Error getting s3 aws config")?;
    let client = get_s3_client(config.clone())
        .await
        .with_context(|| "Error getting s3 client")?;

    let mut request = client
        .put_object()
        .bucket(s3_bucket)
        .key(key)
        .content_type(media_type)
        .body(data);

    if let Some(filename) = download_filename {
        // e.g. "attachment; filename=\"myfile.ezip\""
        let disposition = format!("attachment; filename=\"{filename}\"");
        request = request.content_disposition(disposition);
    }

    let request = if let Some(cache_control_value) = cache_control {
        request.cache_control(cache_control_value)
    } else {
        request
    };

    request.send().await.context("Error uploading file to S3")?;

    Ok(())
}

/// Returns the server-side MinIO URL used by backend services when they need a
/// direct path to the public bucket.
pub fn get_minio_url() -> Result<String> {
    let minio_private_uri = env::var(AWS_S3_PRIVATE_URI_ENV)
        .map_err(|_err| anyhow!("AWS_S3_PRIVATE_URI must be set"))?;
    let bucket = get_public_bucket()?;

    Ok(format!("{}/{}", minio_private_uri, bucket))
}

/// Returns the client-facing MinIO URL used when generated links must be
/// reachable from outside the backend network.
pub fn get_minio_public_url() -> Result<String> {
    let minio_public_uri = env::var(AWS_S3_PUBLIC_URI_ENV)
        .map_err(|_err| anyhow!("AWS_S3_PUBLIC_URI must be set"))?;
    let bucket = get_public_bucket()?;

    Ok(format!("{}/{}", minio_public_uri, bucket))
}

/// Builds the URL for a public asset stored in S3 or MinIO so templates can
/// reference it directly.
pub fn get_public_asset_file_path(filename: &str) -> Result<String> {
    let minio_endpoint_base =
        get_minio_url().with_context(|| "Error fetching get_minio_url")?;
    let public_asset_path = get_public_assets_path_env_var()?;

    Ok(format!(
        "{}/{}/{}",
        minio_endpoint_base, public_asset_path, filename
    ))
}

/// Downloads a file via HTTP into a string for flows that consume public text
/// assets rather than raw S3 SDK responses.
#[instrument(err)]
pub async fn download_s3_file_to_string(file_url: &str) -> Result<String> {
    let client = reqwest::Client::new();

    info!("Requesting HTTP GET {:?}", file_url);
    let response = client.get(file_url).send().await?;

    let unwrapped_response = if response.status() != reqwest::StatusCode::OK {
        return Err(anyhow!(
            "Error during download_s3_file_to_string: {:?}",
            response
        ));
    } else {
        response
    };
    let bytes = unwrapped_response.bytes().await?;
    Ok(String::from_utf8(bytes.to_vec())?)
}

/// Deletes every object under a prefix and resolves AWS bucket-hosted endpoints
/// into the real bucket plus key prefix before listing.
#[instrument(err, ret)]
pub async fn delete_files_from_s3(
    s3_bucket: String,
    prefix: String,
    endpoint: S3Endpoint,
) -> Result<()> {
    let resolved_target = get_s3_list_target(&s3_bucket, endpoint)
        .await
        .with_context(|| "Error getting s3 list target")?;
    info!("S3 list target acquired");
    let list_prefix = resolved_target.qualify_prefix(&prefix);
    let client = resolved_target.client;
    let bucket_name = resolved_target.bucket;

    // First, collect all keys to delete
    let mut all_keys: Vec<String> = Vec::new();
    let mut token: Option<String> = None;

    loop {
        info!("Listing objects");
        let list_output = match client
            .list_objects_v2()
            .bucket(bucket_name.clone())
            .prefix(list_prefix.clone())
            .max_keys(S3_LIST_MAX_KEYS)
            .set_continuation_token(token.clone())
            .send()
            .await
        {
            Ok(list) => list,
            Err(err) => {
                let code = err.code();
                if let Some(c) = code {
                    warn!(code = c, "S3 list_objects_v2 returned error code");
                }
                return Err(anyhow!(
                    "Error \"{}\" when listing objects for deletion in bucket '{bucket_name}' with prefix '{list_prefix}': {}",
                    code.unwrap_or(""),
                    err.message().unwrap_or(S3_ERR_NO_DETAILS)
                ));
            }
        };

        // Collect keys from this page
        for obj in list_output.contents() {
            if let Some(key) = obj.key() {
                all_keys.push(key.to_string());
            }
        }

        if let Some(next_token) = list_output.next_continuation_token() {
            token = Some(next_token.to_string());
        } else {
            break;
        }
    }

    info!(
        "Collected {} objects to delete from S3 bucket '{}' with prefix '{}'",
        all_keys.len(),
        bucket_name,
        list_prefix
    );

    let deleted = all_keys.len();
    delete_s3_keys(&client, &bucket_name, all_keys)
        .await
        .with_context(|| {
            format!(
                "Error deleting objects in bucket '{bucket_name}' with prefix '{list_prefix}'"
            )
        })?;

    info!("Successfully processed deletion of {deleted} objects from S3");

    Ok(())
}

/// Deletes `keys` with `DeleteObjects`, at most [`S3_DELETE_MAX_KEYS`] per
/// request and [`S3_DELETE_CONCURRENCY`] requests at a time. One request per
/// key took minutes for an election event with ~20k documents.
///
/// Deleting a key that is already gone succeeds, so a retried delete can run
/// over a prefix that was partly deleted. On the first failed batch the
/// remaining batches are cancelled.
async fn delete_s3_keys(
    client: &s3::Client,
    bucket: &str,
    keys: Vec<String>,
) -> Result<()> {
    let mut batches = s3_delete_batches(keys).into_iter();
    let mut in_flight = JoinSet::new();
    loop {
        while in_flight.len() < S3_DELETE_CONCURRENCY {
            let Some(batch) = batches.next() else {
                break;
            };
            let client = client.clone();
            let bucket = bucket.to_owned();
            in_flight.spawn(async move {
                delete_s3_batch(&client, &bucket, batch).await
            });
        }
        match in_flight.join_next().await {
            Some(joined) => {
                joined.context("S3 delete batch task did not complete")??
            }
            None => return Ok(()),
        }
    }
}

/// Splits keys into `DeleteObjects` requests of at most
/// [`S3_DELETE_MAX_KEYS`] keys.
fn s3_delete_batches(keys: Vec<String>) -> Vec<Vec<String>> {
    keys.chunks(S3_DELETE_MAX_KEYS)
        .map(<[String]>::to_vec)
        .collect()
}

/// Sends one `DeleteObjects` request in quiet mode, so the response lists
/// only the keys that could not be deleted.
async fn delete_s3_batch(
    client: &s3::Client,
    bucket: &str,
    keys: Vec<String>,
) -> Result<()> {
    let key_count = keys.len();
    let objects = keys
        .into_iter()
        .map(|key| ObjectIdentifier::builder().key(key).build())
        .collect::<std::result::Result<Vec<_>, _>>()
        .context("Error building S3 object identifiers")?;
    let delete = Delete::builder()
        .set_objects(Some(objects))
        .quiet(true)
        .build()
        .context("Error building S3 delete request")?;
    let output = match client
        .delete_objects()
        .bucket(bucket)
        .delete(delete)
        .send()
        .await
    {
        Ok(output) => output,
        Err(err) => {
            let code = err.code();
            if let Some(c) = code {
                warn!(code = c, "S3 delete_objects returned error code");
            }
            return Err(anyhow!(
                "Error '{}' when deleting {key_count} objects in bucket '{bucket}': {}",
                code.unwrap_or(""),
                err.message().unwrap_or(S3_ERR_NO_DETAILS)
            ));
        }
    };
    check_s3_delete_errors(output.errors())
}

/// Turns the per-key errors of a `DeleteObjects` response into an error.
/// `NoSuchKey` means the object is already gone, which is what was asked.
fn check_s3_delete_errors(errors: &[s3::types::Error]) -> Result<()> {
    let failed: Vec<String> = errors
        .iter()
        .filter(|error| error.code() != Some(S3_NO_SUCH_KEY))
        .map(|error| {
            format!(
                "'{}': {} {}",
                error.key().unwrap_or("<no key>"),
                error.code().unwrap_or(""),
                error.message().unwrap_or(S3_ERR_NO_DETAILS)
            )
        })
        .collect();
    match failed.first() {
        None => Ok(()),
        Some(first) => {
            warn!(count = failed.len(), "S3 delete_objects left objects");
            Err(anyhow!(
                "S3 could not delete {} objects, the first one {first}",
                failed.len()
            ))
        }
    }
}

/// Downloads one object into memory when callers need its bytes immediately.
#[instrument(err)]
pub async fn get_file_from_s3(
    s3_bucket: String,
    path: String,
) -> Result<Vec<u8>> {
    let config = get_s3_aws_config(true)
        .await
        .with_context(|| "Error getting s3 aws config")?;
    let client = get_s3_client(config.clone())
        .await
        .with_context(|| "Error getting s3 client")?;

    let mut object = client
        .get_object()
        .bucket(s3_bucket.clone())
        .key(path)
        .send()
        .await?;

    let mut result: Vec<u8> = Vec::new();
    while let Some(bytes) = object.body.try_next().await.map_err(|err| {
        anyhow!("Failed to read from S3 download stream: {err:?}")
    })? {
        result.extend(&bytes);
    }

    Ok(result)
}

/// Lists a prefix and streams each matching file into a temporary path so
/// export code can package files without buffering them all in memory.
/// Document objects must be allowlisted from trusted access metadata first.
#[instrument(err, skip(exportable_document_ids))]
pub async fn get_files_from_s3(
    s3_bucket: String,
    prefix: String,
    exportable_document_ids: &std::collections::HashSet<String>,
) -> Result<Vec<TempPath>> {
    let resolved_target = get_s3_list_target(&s3_bucket, S3Endpoint::Server)
        .await
        .with_context(|| "Error getting s3 list target")?;
    let list_prefix = format!(
        "{}/",
        resolved_target
            .qualify_prefix(&prefix)
            .trim_end_matches('/')
    );
    let client = resolved_target.client;
    let bucket_name = resolved_target.bucket;
    let mut file_paths = Vec::new();
    let mut continuation_token = None;

    loop {
        let result = client
            .list_objects_v2()
            .bucket(&bucket_name)
            .prefix(&list_prefix)
            .set_continuation_token(continuation_token)
            .send()
            .await?;

        for object in result.contents() {
            let key =
                object.key().ok_or(anyhow!("s3 object key is missing"))?;
            let Some((document_id, file_name)) = exportable_document_key(
                key,
                &list_prefix,
                exportable_document_ids,
            ) else {
                continue;
            };
            let s3_object = client
                .get_object()
                .bucket(&bucket_name)
                .key(key)
                .send()
                .await?;
            let name = format!("document_{document_id}_{file_name}");
            let temp_file = generate_temp_file("", &name)
                .context("generating temp file")?;
            let std_file = temp_file
                .reopen()
                .context("reopening temp file for async I/O")?;
            let mut async_file = tokio::fs::File::from_std(std_file);
            let mut reader = s3_object.body.into_async_read();
            io::copy(&mut reader, &mut async_file)
                .await
                .context("stream-copy from S3 to temp file")?;
            file_paths.push(temp_file.into_temp_path());
        }

        if !result.is_truncated().unwrap_or(false) {
            break;
        }
        continuation_token = Some(
            result
                .next_continuation_token()
                .context(
                    "Truncated S3 document listing has no continuation token",
                )?
                .to_owned(),
        );
    }
    Ok(file_paths)
}

fn is_exportable_document(
    document_id: Option<&str>,
    allowed_ids: &std::collections::HashSet<String>,
) -> bool {
    document_id.is_some_and(|id| allowed_ids.contains(id))
}

fn exportable_document_key<'a>(
    key: &'a str,
    prefix: &str,
    allowed_ids: &std::collections::HashSet<String>,
) -> Option<(&'a str, &'a str)> {
    let (directory, name) = key.strip_prefix(prefix)?.split_once('/')?;
    let id = directory.strip_prefix("document-")?;
    let file_name = name.rsplit('/').next().filter(|name| !name.is_empty())?;
    is_exportable_document(Some(id), allowed_ids).then_some((id, file_name))
}

#[instrument(err)]
/// Lists a prefix and returns each file as name plus bytes for startup paths,
/// such as plugin loading, that need the content in memory.
pub async fn get_files_names_bytes_from_s3(
    s3_bucket: String,
    prefix: String,
) -> Result<Vec<(String, Vec<u8>)>> {
    let resolved_target = get_s3_list_target(&s3_bucket, S3Endpoint::Server)
        .await
        .with_context(|| "Error getting S3 list target")?;
    let list_prefix = resolved_target.qualify_prefix(&prefix);
    let client = resolved_target.client;
    let bucket_name = resolved_target.bucket;

    let mut files_data: Vec<(String, Vec<u8>)> = Vec::new();

    // List objects under the given prefix
    let list_output = client
        .list_objects_v2()
        .bucket(&bucket_name)
        .prefix(&list_prefix)
        .send()
        .await
        .with_context(|| {
            format!(
                "Error listing objects in bucket `{}` with prefix `{}`",
                bucket_name, list_prefix
            )
        })?;

    // For each object, fetch and collect its bytes
    if let Some(contents) = list_output.contents {
        for object in contents {
            if let Some(key) = object.key {
                let file_name = key.split('/').last().unwrap();

                let get_obj_output = client
                    .get_object()
                    .bucket(&bucket_name)
                    .key(&key)
                    .send()
                    .await
                    .with_context(|| {
                        format!("Error getting object `{}`", key)
                    })?;

                // ByteStream -> Bytes -> Vec<u8>
                let bytes = ByteStream::collect(get_obj_output.body)
                    .await
                    .with_context(|| {
                        format!("Error streaming object `{}` body", key)
                    })?
                    .into_bytes()
                    .to_vec();

                files_data.push((file_name.to_string(), bytes));
            }
        }
    }

    Ok(files_data)
}

#[cfg(test)]
mod tests {
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use tokio::io::{self, AsyncRead, AsyncReadExt, ReadBuf};

    struct BrokenConnection;

    impl AsyncRead for BrokenConnection {
        fn poll_read(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            Poll::Ready(Err(io::ErrorKind::ConnectionReset.into()))
        }
    }

    #[tokio::test]
    async fn a_download_that_breaks_is_an_error() {
        let rows = b"key,value\n1,a\n".repeat(200);

        let mut file = Vec::new();
        super::write_stream(&mut rows.as_slice(), &mut file)
            .await
            .unwrap();
        assert_eq!(file, rows);

        let mut broken = rows.as_slice().chain(BrokenConnection);
        let error = super::write_stream(&mut broken, &mut Vec::new())
            .await
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::ConnectionReset);
    }

    #[test]
    fn event_archive_skips_secret_and_uncommitted_documents_before_download() {
        let allowed = std::collections::HashSet::from(["ordinary".to_string()]);
        assert!(super::is_exportable_document(Some("ordinary"), &allowed));
        assert!(!super::is_exportable_document(Some("secret"), &allowed));
        assert!(!super::is_exportable_document(
            Some("uncommitted"),
            &allowed
        ));
        assert!(!super::is_exportable_document(None, &allowed));
    }

    #[test]
    fn event_archive_accepts_only_document_keys_in_its_scope() {
        let allowed = std::collections::HashSet::from(["ordinary".to_owned()]);
        let prefix = "tenant-t/event-e/";
        assert_eq!(
            super::exportable_document_key(
                "tenant-t/event-e/document-ordinary/export.json",
                prefix,
                &allowed,
            ),
            Some(("ordinary", "export.json"))
        );
        for key in [
            "tenant-t/event-other/document-ordinary/data.json",
            "tenant-t/event-e/publication-p/attempt/style-s.json",
            "tenant-t/event-e/publication-p/attempt/document-ordinary/data.json",
            "tenant-t/event-e/event.json",
            "tenant-t/event-e/document-secret/data.json",
            "tenant-t/event-e/document-ordinary/",
        ] {
            assert_eq!(super::exportable_document_key(key, prefix, &allowed), None, "{key}");
        }
    }

    #[test]
    fn s3_delete_batches_respect_the_delete_objects_limit() {
        let keys: Vec<String> = (0..2_501).map(|i| format!("k{i}")).collect();
        let batches = super::s3_delete_batches(keys.clone());
        assert_eq!(
            batches.iter().map(Vec::len).collect::<Vec<_>>(),
            vec![1_000, 1_000, 501]
        );
        assert_eq!(batches.concat(), keys);
        assert!(super::s3_delete_batches(Vec::new()).is_empty());
    }

    #[test]
    fn s3_delete_errors_fail_except_for_keys_already_gone() {
        use aws_sdk_s3::types::Error as DeleteError;
        let error = |key: &str, code: &str| {
            DeleteError::builder()
                .key(key)
                .code(code)
                .message("details")
                .build()
        };
        assert!(super::check_s3_delete_errors(&[]).is_ok());
        assert!(
            super::check_s3_delete_errors(&[error("a", "NoSuchKey")]).is_ok()
        );
        let failure = super::check_s3_delete_errors(&[
            error("a", "NoSuchKey"),
            error("b", "AccessDenied"),
            error("c", "InternalError"),
        ])
        .unwrap_err()
        .to_string();
        assert!(failure.contains("2 objects"), "{failure}");
        assert!(failure.contains("'b': AccessDenied"), "{failure}");
    }

    use super::{
        get_s3_endpoint_style, join_s3_path, parse_bucket_hosted_endpoint,
        resolve_s3_list_target_parts, ResolvedS3ListTargetParts, S3Endpoint,
        S3EndpointStyle, AWS_S3_ENDPOINT_STYLE_ENV,
    };
    use crate::util::aws::{AWS_S3_PRIVATE_URI_ENV, AWS_S3_PUBLIC_URI_ENV};
    use std::env;
    use std::ffi::OsString;
    use std::sync::{Mutex, MutexGuard};

    /// Serializes the tests in this module that change the environment.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    /// Takes `ENV_LOCK`, ignoring poisoning left by a failed test.
    fn lock_env() -> MutexGuard<'static, ()> {
        ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// Sets environment variables and restores their previous values on drop.
    struct EnvGuard(Vec<(&'static str, Option<OsString>)>);

    impl EnvGuard {
        /// Sets each variable to its value, or removes it when the value is
        /// `None`.
        fn set(variables: &[(&'static str, Option<&str>)]) -> Self {
            let previous = variables
                .iter()
                .map(|&(name, value)| {
                    let previous = env::var_os(name);
                    match value {
                        Some(value) => env::set_var(name, value),
                        None => env::remove_var(name),
                    }
                    (name, previous)
                })
                .collect();
            Self(previous)
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (name, previous) in self.0.iter().rev() {
                match previous {
                    Some(value) => env::set_var(name, value),
                    None => env::remove_var(name),
                }
            }
        }
    }

    #[test]
    fn s3_endpoint_selects_the_expected_uri() {
        assert_eq!(S3Endpoint::Server.env_var_name(), AWS_S3_PRIVATE_URI_ENV);
        assert_eq!(S3Endpoint::Client.env_var_name(), AWS_S3_PUBLIC_URI_ENV);
    }

    #[test]
    fn s3_endpoint_style_defaults_to_path_style_or_auto_detected_aws() {
        assert_eq!(
            S3EndpointStyle::default(),
            S3EndpointStyle::PathStyleOrAutoDetectedAws
        );
    }

    #[test]
    fn s3_endpoint_style_parses_virtual_hosted() {
        assert_eq!(
            "virtual-hosted".parse::<S3EndpointStyle>().unwrap(),
            S3EndpointStyle::VirtualHosted
        );
    }

    #[test]
    fn s3_endpoint_style_rejects_unknown_value() {
        assert!("bogus".parse::<S3EndpointStyle>().is_err());
    }

    #[test]
    fn get_s3_endpoint_style_reads_env_var() {
        // Combined into one test (rather than three) because these cases all
        // mutate the same process-global env var, which isn't safe to do
        // from separately/concurrently run #[test] functions.
        let _lock = lock_env();
        let _env = EnvGuard::set(&[(AWS_S3_ENDPOINT_STYLE_ENV, None)]);
        assert_eq!(
            get_s3_endpoint_style().unwrap(),
            S3EndpointStyle::PathStyleOrAutoDetectedAws
        );

        env::set_var(AWS_S3_ENDPOINT_STYLE_ENV, "virtual-hosted");
        assert_eq!(
            get_s3_endpoint_style().unwrap(),
            S3EndpointStyle::VirtualHosted
        );

        env::set_var(AWS_S3_ENDPOINT_STYLE_ENV, "bogus");
        let err = get_s3_endpoint_style().unwrap_err();
        assert!(err.to_string().contains(AWS_S3_ENDPOINT_STYLE_ENV));
        assert!(err.to_string().contains("virtual-hosted"));
    }

    #[test]
    fn join_s3_path_handles_empty_segments() {
        assert_eq!(join_s3_path("public", "plugins/"), "public/plugins");
        assert_eq!(join_s3_path("public/", "/plugins/"), "public/plugins");
        assert_eq!(join_s3_path("", "plugins/"), "plugins");
        assert_eq!(join_s3_path("public", ""), "public");
    }

    #[test]
    fn parse_region_aware_aws_bucket_endpoint() {
        let parsed = parse_bucket_hosted_endpoint(
            "https://sequent-dev-bucket-eu-west-1-123.s3.eu-west-1.amazonaws.com",
            Some("eu-west-1"),
            S3EndpointStyle::PathStyleOrAutoDetectedAws,
        )
        .unwrap();

        assert_eq!(
            parsed,
            Some((
                "https://s3.eu-west-1.amazonaws.com".to_string(),
                "sequent-dev-bucket-eu-west-1-123".to_string(),
            ))
        );
    }

    #[test]
    fn parse_global_aws_bucket_endpoint() {
        let parsed = parse_bucket_hosted_endpoint(
            "https://sequent-dev-bucket-eu-west-1-123.s3.amazonaws.com",
            Some("eu-west-1"),
            S3EndpointStyle::PathStyleOrAutoDetectedAws,
        )
        .unwrap();

        assert_eq!(
            parsed,
            Some((
                "https://s3.eu-west-1.amazonaws.com".to_string(),
                "sequent-dev-bucket-eu-west-1-123".to_string(),
            ))
        );
    }

    #[test]
    fn parse_global_aws_bucket_endpoint_without_region_keeps_global_host() {
        let parsed = parse_bucket_hosted_endpoint(
            "https://sequent-dev-bucket-eu-west-1-123.s3.amazonaws.com",
            None,
            S3EndpointStyle::PathStyleOrAutoDetectedAws,
        )
        .unwrap();

        assert_eq!(
            parsed,
            Some((
                "https://s3.amazonaws.com".to_string(),
                "sequent-dev-bucket-eu-west-1-123".to_string(),
            ))
        );
    }

    #[test]
    fn parse_aws_bucket_endpoint_with_dotted_bucket_name() {
        // AWS bucket names may contain dots; the AWS host delimiter (`.s3.`)
        // must anchor the split rather than the first `.` in the host.
        let parsed = parse_bucket_hosted_endpoint(
            "https://my.dotted.bucket.s3.eu-west-1.amazonaws.com",
            Some("eu-west-1"),
            S3EndpointStyle::PathStyleOrAutoDetectedAws,
        )
        .unwrap();

        assert_eq!(
            parsed,
            Some((
                "https://s3.eu-west-1.amazonaws.com".to_string(),
                "my.dotted.bucket".to_string(),
            ))
        );
    }

    #[test]
    fn ignores_non_aws_endpoints() {
        let parsed = parse_bucket_hosted_endpoint(
            "http://minio:9000",
            Some("eu-west-1"),
            S3EndpointStyle::PathStyleOrAutoDetectedAws,
        )
        .unwrap();

        assert_eq!(parsed, None);
    }

    #[test]
    fn ignores_localhost_non_aws_endpoints() {
        let parsed = parse_bucket_hosted_endpoint(
            "http://127.0.0.1:9000",
            Some("eu-west-1"),
            S3EndpointStyle::PathStyleOrAutoDetectedAws,
        )
        .unwrap();

        assert_eq!(parsed, None);
    }

    #[test]
    fn parse_virtual_hosted_bucket_endpoint_for_any_provider() {
        // With the style explicitly configured as virtual-hosted, any
        // provider's bucket-hosted endpoint is recognized generically, using
        // the first hostname label as the bucket name. No provider needs to
        // be known by name.
        let parsed = parse_bucket_hosted_endpoint(
            "https://real-bucket-name.storage.example-provider.test",
            Some("eu-de"),
            S3EndpointStyle::VirtualHosted,
        )
        .unwrap();

        assert_eq!(
            parsed,
            Some((
                "https://storage.example-provider.test".to_string(),
                "real-bucket-name".to_string(),
            ))
        );
    }

    #[test]
    fn virtual_hosted_style_ignores_host_without_a_bucket_label() {
        // A bare, single-label host has no room for a bucket label before a
        // service host, so it can't be bucket-hosted.
        let parsed = parse_bucket_hosted_endpoint(
            "http://storage-provider:9000",
            Some("eu-de"),
            S3EndpointStyle::VirtualHosted,
        )
        .unwrap();

        assert_eq!(parsed, None);
    }

    #[test]
    fn virtual_hosted_style_ignores_ipv4_literal_hosts() {
        // Virtual-hosted-style addressing is a DNS-hostname convention; an
        // IP literal has no bucket label to extract, even though it happens
        // to contain dots.
        let parsed = parse_bucket_hosted_endpoint(
            "http://10.0.0.1:9000",
            Some("eu-de"),
            S3EndpointStyle::VirtualHosted,
        )
        .unwrap();

        assert_eq!(parsed, None);
    }

    #[test]
    fn virtual_hosted_style_ignores_ipv6_literal_hosts() {
        // `Url::host_str()` keeps the brackets around IPv6 literals (e.g.
        // `[::1]`); the bracket-stripping must still recognize them as IPs.
        let parsed = parse_bucket_hosted_endpoint(
            "http://[2001:db8::1]:9000",
            Some("eu-de"),
            S3EndpointStyle::VirtualHosted,
        )
        .unwrap();

        assert_eq!(parsed, None);
    }

    #[test]
    fn resolves_local_private_bucket_without_rewriting() {
        let resolved = resolve_s3_list_target_parts(
            "http://minio:9000",
            "election-event-documents",
            Some("us-east-1"),
            S3EndpointStyle::PathStyleOrAutoDetectedAws,
        )
        .unwrap();

        assert_eq!(
            resolved,
            ResolvedS3ListTargetParts {
                service_endpoint: None,
                bucket: "election-event-documents".to_string(),
                prefix_root: None,
            }
        );
    }

    #[test]
    fn resolves_local_public_bucket_without_rewriting() {
        let resolved = resolve_s3_list_target_parts(
            "http://127.0.0.1:9000",
            "public",
            Some("us-east-1"),
            S3EndpointStyle::PathStyleOrAutoDetectedAws,
        )
        .unwrap();

        assert_eq!(
            resolved,
            ResolvedS3ListTargetParts {
                service_endpoint: None,
                bucket: "public".to_string(),
                prefix_root: None,
            }
        );
    }

    #[test]
    fn resolves_production_public_bucket_to_real_bucket_and_prefix() {
        let resolved = resolve_s3_list_target_parts(
            "https://sequent-dev-bucket-eu-west-1-133529410358.s3.amazonaws.com",
            "public",
            Some("eu-west-1"),
            S3EndpointStyle::PathStyleOrAutoDetectedAws,
        )
        .unwrap();

        assert_eq!(
            resolved,
            ResolvedS3ListTargetParts {
                service_endpoint: Some(
                    "https://s3.eu-west-1.amazonaws.com".to_string(),
                ),
                bucket: "sequent-dev-bucket-eu-west-1-133529410358".to_string(),
                prefix_root: Some("public".to_string()),
            }
        );
    }

    #[test]
    fn resolves_production_private_bucket_to_real_bucket_and_prefix() {
        let resolved = resolve_s3_list_target_parts(
            "https://sequent-dev-bucket-eu-west-1-133529410358.s3.amazonaws.com",
            "election-event-documents",
            Some("eu-west-1"),
            S3EndpointStyle::PathStyleOrAutoDetectedAws,
        )
        .unwrap();

        assert_eq!(
            resolved,
            ResolvedS3ListTargetParts {
                service_endpoint: Some(
                    "https://s3.eu-west-1.amazonaws.com".to_string(),
                ),
                bucket: "sequent-dev-bucket-eu-west-1-133529410358".to_string(),
                prefix_root: Some("election-event-documents".to_string(),),
            }
        );
    }

    #[test]
    fn resolves_virtual_hosted_provider_bucket_to_real_bucket_and_prefix() {
        let resolved = resolve_s3_list_target_parts(
            "https://real-bucket-name.storage.example-provider.test",
            "election-event-documents",
            Some("eu-de"),
            S3EndpointStyle::VirtualHosted,
        )
        .unwrap();

        assert_eq!(
            resolved,
            ResolvedS3ListTargetParts {
                service_endpoint: Some(
                    "https://storage.example-provider.test".to_string(),
                ),
                bucket: "real-bucket-name".to_string(),
                prefix_root: Some("election-event-documents".to_string()),
            }
        );
    }

    // The lock is held across awaits on purpose: it only serializes this
    // module's tests, and this test runs on a current-thread runtime.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn get_upload_url_logs_no_presigned_url() {
        use crate::util::log_capture::LogCapture;

        let _lock = lock_env();
        let _env = EnvGuard::set(&[
            ("AWS_REGION", Some("us-east-1")),
            (AWS_S3_PRIVATE_URI_ENV, Some("http://127.0.0.1:9000")),
            ("AWS_S3_BUCKET", Some("documents")),
            ("AWS_S3_UPLOAD_EXPIRATION_SECS", Some("60")),
            ("AWS_S3_ACCESS_KEY", Some("access-key")),
            ("AWS_S3_ACCESS_SECRET", Some("access-secret")),
        ]);
        let (capture, _guard) = LogCapture::install();

        let url = super::get_upload_url(
            "tenant-t/document-d/upload.zip".to_string(),
            false,
            true,
        )
        .await
        .expect("upload url");

        assert!(url.contains("X-Amz-Signature"), "{url}");
        let logs = capture.contents();
        assert!(logs.contains("get_upload_url"), "{logs}");
        assert!(!logs.contains(&url), "upload URL in logs: {logs}");
    }
}
