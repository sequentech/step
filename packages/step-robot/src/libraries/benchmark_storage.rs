// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! How many bytes the ballot box, the electoral log and the bulletin board
//! hold, for the benchmarks' bytes per ballot.
//!
//! Each store is a set of tables in one PostgreSQL database, plus, for a
//! bulletin board that keeps its message bodies in S3, a bucket. The product's
//! benchmark Compose overlay names them, so this module knows no product:
//!
//! - `STEP_ROBOT_<STORE>_PG_URL`: `postgres://user:password@host:port/database`;
//! - `STEP_ROBOT_<STORE>_PG_EVENT_CATALOG`: for a store kept in one database per
//!   election event, the table of that database (`election_event_id`,
//!   `database_name`) whose event's database is sized instead;
//! - `STEP_ROBOT_<STORE>_TABLES`: comma-separated `LIKE` patterns of table
//!   names, each optionally `schema.`-qualified (`ballot_box_%`,
//!   `sequent_backend.cast_vote`); every table of the database when empty;
//! - `STEP_ROBOT_<STORE>_S3_URL`, `_S3_ACCESS_KEY`, `_S3_SECRET_KEY`: a bucket
//!   (`http://host:port/bucket`, path style) whose objects also count.
//!
//! A table counts with its indexes and TOAST (`pg_total_relation_size`); a
//! partitioned table counts through its partitions.

use anyhow::{anyhow, Context, Result};

use super::pg_wire::{Connection, Target};

/// A store the benchmarks size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Store {
    /// Where cast ballots are kept.
    BallotBox,
    /// The electoral log.
    ElectoralLog,
    /// The tally's bulletin board.
    BulletinBoard,
}

impl Store {
    fn prefix(self) -> &'static str {
        match self {
            Store::BallotBox => "STEP_ROBOT_BALLOT_BOX",
            Store::ElectoralLog => "STEP_ROBOT_ELECTORAL_LOG",
            Store::BulletinBoard => "STEP_ROBOT_BULLETIN_BOARD",
        }
    }

    /// The metric of its bytes per ballot.
    pub fn metric(self) -> &'static str {
        match self {
            Store::BallotBox => "ballot_box_bytes_per_ballot",
            Store::ElectoralLog => "electoral_log_bytes_per_ballot",
            Store::BulletinBoard => "bulletin_board_bytes_per_ballot",
        }
    }
}

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// The bytes `store` holds for election event `event`; `None` when the stack
/// names no database for it.
///
/// # Errors
/// When the database or the bucket cannot be read.
pub fn size(store: Store, event: &str) -> Result<Option<u64>> {
    let prefix = store.prefix();
    let Some(url) = variable(&format!("{prefix}_PG_URL")) else {
        return Ok(None);
    };
    let mut target = Target::parse(&url).with_context(|| format!("{prefix}_PG_URL"))?;
    let patterns = variable(&format!("{prefix}_TABLES")).unwrap_or_default();
    if let Some(catalog) = variable(&format!("{prefix}_PG_EVENT_CATALOG")) {
        let mut connection = Connection::open(&target)?;
        target.database = connection
            .query(&catalog_query(&catalog, event)?)?
            .into_iter()
            .next()
            .and_then(|row| row.into_iter().next().flatten())
            .ok_or_else(|| anyhow!("{catalog} names no database of event {event}"))?;
    }
    let mut connection = Connection::open(&target)?;
    let tables = connection.integer(&size_query(&patterns)?)?;
    let mut total = u64::try_from(tables)?;
    if let Some(bucket) = variable(&format!("{prefix}_S3_URL")) {
        let access = variable(&format!("{prefix}_S3_ACCESS_KEY")).unwrap_or_default();
        let secret = variable(&format!("{prefix}_S3_SECRET_KEY")).unwrap_or_default();
        total += bucket_size(&bucket, &access, &secret)?;
    }
    Ok(Some(total))
}

/// The query of the database of `event` in `catalog`.
fn catalog_query(catalog: &str, event: &str) -> Result<String> {
    let identifier = |text: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'))
    };
    if !identifier(catalog) {
        return Err(anyhow!("invalid event catalog {catalog}"));
    }
    let event = uuid::Uuid::parse_str(event).context("the election event is not a UUID")?;
    Ok(format!(
        "SELECT database_name FROM {catalog} WHERE election_event_id = '{event}'"
    ))
}

/// The query of the tables' total size. Patterns are SQL `LIKE` patterns of
/// letters, digits, `_`, `%` and one optional `schema.` qualifier.
fn size_query(patterns: &str) -> Result<String> {
    let mut conditions = Vec::new();
    for pattern in patterns
        .split(',')
        .map(str::trim)
        .filter(|pattern| !pattern.is_empty())
    {
        if !pattern
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '%' | '.'))
        {
            return Err(anyhow!("invalid table pattern {pattern}"));
        }
        conditions.push(match pattern.split_once('.') {
            Some((schema, table)) => {
                format!("(n.nspname LIKE '{schema}' AND c.relname LIKE '{table}')")
            }
            None => format!("c.relname LIKE '{pattern}'"),
        });
    }
    let chosen = if conditions.is_empty() {
        String::new()
    } else {
        format!(" AND ({})", conditions.join(" OR "))
    };
    Ok(format!(
        "SELECT COALESCE(SUM(pg_total_relation_size(c.oid)), 0)::bigint FROM pg_class c \
         JOIN pg_namespace n ON n.oid = c.relnamespace WHERE c.relkind IN ('r', 'm') \
         AND n.nspname NOT IN ('pg_catalog', 'information_schema') \
         AND n.nspname NOT LIKE 'pg_toast%'{chosen}"
    ))
}

/// How long one listing of a bucket may take: a store that does not answer
/// fails the case instead of holding it until the lane's budget runs out.
const BUCKET_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// The total size of a bucket's objects (S3 ListObjectsV2, Signature V4, path style).
fn bucket_size(bucket_url: &str, access: &str, secret: &str) -> Result<u64> {
    let url = url::Url::parse(bucket_url).context("STEP_ROBOT_*_S3_URL")?;
    let host = match url.port() {
        Some(port) => format!("{}:{port}", url.host_str().unwrap_or_default()),
        None => url.host_str().unwrap_or_default().to_string(),
    };
    let path = url.path().trim_end_matches('/').to_string();
    let size_pattern = regex::Regex::new(r"<Size>(\d+)</Size>")?;
    let token_pattern =
        regex::Regex::new(r"<NextContinuationToken>([^<]+)</NextContinuationToken>")?;
    let mut total = 0u64;
    let mut token: Option<String> = None;
    loop {
        let mut query = vec![("list-type".to_string(), "2".to_string())];
        if let Some(token) = &token {
            query.push(("continuation-token".to_string(), token.clone()));
        }
        let now = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let request = SignedRequest {
            host: &host,
            path: &path,
            query: &query,
            date: &now,
            region: "us-east-1",
        };
        let (canonical_query, authorization) = request.sign(access, secret);
        let response = ureq::get(&format!(
            "{}://{host}{path}?{canonical_query}",
            url.scheme()
        ))
        .timeout(BUCKET_TIMEOUT)
        .set("x-amz-date", &now)
        .set("x-amz-content-sha256", EMPTY_SHA256)
        .set("Authorization", &authorization)
        .call()
        .map_err(|error| anyhow!("listing {bucket_url}: {error}"))?;
        let body = response.into_string()?;
        for found in size_pattern.captures_iter(&body) {
            total += found[1].parse::<u64>()?;
        }
        token = token_pattern
            .captures(&body)
            .map(|found| xml_unescape(&found[1]));
        if token.is_none() || !body.contains("<IsTruncated>true</IsTruncated>") {
            return Ok(total);
        }
    }
}

fn xml_unescape(text: &str) -> String {
    text.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// SHA-256 of an empty payload.
const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// A GET request to sign with AWS Signature Version 4.
struct SignedRequest<'a> {
    host: &'a str,
    path: &'a str,
    query: &'a [(String, String)],
    /// `YYYYMMDDTHHMMSSZ`.
    date: &'a str,
    region: &'a str,
}

fn uri_encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(byte).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}

fn hex_sha256(data: &[u8]) -> String {
    hex::encode(ring::digest::digest(&ring::digest::SHA256, data))
}

fn hmac(key: &[u8], message: &str) -> Vec<u8> {
    ring::hmac::sign(
        &ring::hmac::Key::new(ring::hmac::HMAC_SHA256, key),
        message.as_bytes(),
    )
    .as_ref()
    .to_vec()
}

impl SignedRequest<'_> {
    /// The canonical query string and the Authorization header.
    fn sign(&self, access: &str, secret: &str) -> (String, String) {
        let mut pairs: Vec<(String, String)> = self
            .query
            .iter()
            .map(|(name, value)| (uri_encode(name), uri_encode(value)))
            .collect();
        pairs.sort();
        let canonical_query = pairs
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("&");
        let path = if self.path.is_empty() { "/" } else { self.path };
        let signed_headers = "host;x-amz-content-sha256;x-amz-date";
        let canonical = format!(
            "GET\n{path}\n{canonical_query}\nhost:{}\nx-amz-content-sha256:{EMPTY_SHA256}\nx-amz-date:{}\n\n{signed_headers}\n{EMPTY_SHA256}",
            self.host, self.date
        );
        let day = &self.date[..8];
        let scope = format!("{day}/{}/s3/aws4_request", self.region);
        let to_sign = format!(
            "AWS4-HMAC-SHA256\n{}\n{scope}\n{}",
            self.date,
            hex_sha256(canonical.as_bytes())
        );
        let mut key = hmac(format!("AWS4{secret}").as_bytes(), day);
        for part in [self.region, "s3", "aws4_request"] {
            key = hmac(&key, part);
        }
        let signature = hex::encode(hmac(&key, &to_sign));
        (
            canonical_query,
            format!(
                "AWS4-HMAC-SHA256 Credential={access}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_v4_matches_the_aws_list_objects_example() {
        let query = [
            ("max-keys".to_string(), "2".to_string()),
            ("prefix".to_string(), "J".to_string()),
        ];
        let request = SignedRequest {
            host: "examplebucket.s3.amazonaws.com",
            path: "",
            query: &query,
            date: "20130524T000000Z",
            region: "us-east-1",
        };
        let (canonical_query, authorization) = request.sign(
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        );
        assert_eq!(canonical_query, "max-keys=2&prefix=J");
        assert!(
            authorization.ends_with(
                "Signature=34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7"
            ),
            "{authorization}"
        );
    }

    #[test]
    fn table_patterns_become_like_conditions() {
        let query = size_query("ballot_box_%, sequent_backend.cast_vote").unwrap();
        assert!(query.contains(
            "AND (c.relname LIKE 'ballot_box_%' OR (n.nspname LIKE 'sequent_backend' AND c.relname LIKE 'cast_vote'))"
        ));
        assert!(!size_query("").unwrap().contains("AND (c.relname"));
        assert!(size_query("x'; DROP TABLE y; --").is_err());
    }

    #[test]
    fn a_store_without_a_database_is_not_measured() {
        // No test sets STEP_ROBOT_ELECTORAL_LOG_PG_URL.
        assert_eq!(
            size(Store::ElectoralLog, "4e7ab6a2-5e4b-4d34-9f0e-0c4f7c1f3a11").unwrap(),
            None
        );
    }

    #[test]
    fn an_event_catalog_names_the_events_database() {
        assert_eq!(
            catalog_query(
                "electoral_log_events",
                "4E7AB6A2-5E4B-4D34-9F0E-0C4F7C1F3A11"
            )
            .unwrap(),
            "SELECT database_name FROM electoral_log_events WHERE election_event_id = \
             '4e7ab6a2-5e4b-4d34-9f0e-0c4f7c1f3a11'"
        );
        assert!(catalog_query("events; DROP", "4e7ab6a2-5e4b-4d34-9f0e-0c4f7c1f3a11").is_err());
        assert!(catalog_query("electoral_log_events", "x' OR '1'='1").is_err());
    }
}
