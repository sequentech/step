// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Client for the `INSTREAM` command of ClamAV's `clamd`.

use anyhow::{bail, Context, Result};
use std::env;
use std::path::Path;
use std::time::Duration;
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const CLAMD_ADDRESS_ENV: &str = "CLAMD_ADDRESS";
const CLAMD_TIMEOUT_SECS_ENV: &str = "CLAMD_TIMEOUT_SECS";
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(300);

const CHUNK_BYTES: usize = 64 * 1024;
const MAX_REPLY_BYTES: u64 = 4 * 1024;
const MAX_SIGNATURE_CHARS: usize = 120;

const REPLY_CLEAN: &str = "stream: OK";
const REPLY_TOO_LARGE: &str = "INSTREAM size limit exceeded. ERROR";
/// What clamd reports, with `AlertExceedsMax`, for a file it did not scan
/// whole. It is not malware.
const LIMITS_SIGNATURE: &str = "Heuristics.Limits.Exceeded";

/// Where `clamd` listens. Files travel there unencrypted, so it has to be
/// reached over a private network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clamd {
    /// `host:port`.
    pub address: String,
    /// For the whole scan, connecting included.
    pub timeout: Duration,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Clean,
    Found(String),
    TooLarge,
}

impl Clamd {
    /// `None` when the deployment has no scanner.
    pub fn from_env() -> Result<Option<Self>> {
        Self::from_settings(
            env::var(CLAMD_ADDRESS_ENV).ok(),
            env::var(CLAMD_TIMEOUT_SECS_ENV).ok(),
        )
    }

    fn from_settings(
        address: Option<String>,
        timeout_secs: Option<String>,
    ) -> Result<Option<Self>> {
        let stated = |value: Option<String>| {
            value
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let Some(address) = stated(address) else {
            return Ok(None);
        };
        let timeout = match stated(timeout_secs) {
            Some(seconds) => Duration::from_secs(
                seconds
                    .parse()
                    .with_context(|| format!("{CLAMD_TIMEOUT_SECS_ENV} is not a number"))?,
            ),
            None => DEFAULT_TIMEOUT,
        };
        Ok(Some(Self { address, timeout }))
    }

    /// Any failure to get an answer is an error, never a clean verdict.
    pub async fn scan(&self, path: &Path) -> Result<Verdict> {
        tokio::time::timeout(self.timeout, self.scan_untimed(path))
            .await
            .context("clamd did not answer in time")?
            .context("the clamd scan failed")
    }

    async fn scan_untimed(&self, path: &Path) -> Result<Verdict> {
        let mut file = File::open(path).await?;
        let mut stream = TcpStream::connect(&self.address).await?;
        let (reader, mut writer) = stream.split();
        let send = async {
            writer.write_all(b"zINSTREAM\0").await?;
            let mut chunk = vec![0; CHUNK_BYTES];
            loop {
                let length = file.read(&mut chunk).await?;
                writer.write_u32(u32::try_from(length)?).await?;
                // An empty chunk ends the stream.
                if length == 0 {
                    return anyhow::Ok(());
                }
                writer.write_all(&chunk[..length]).await?;
            }
        };
        // Read while sending: over its size limit clamd answers and hangs up
        // before it has the whole file.
        let receive = async {
            let mut reply = Vec::new();
            let mut reader = reader.take(MAX_REPLY_BYTES);
            loop {
                match reader.read_u8().await.context("its answer is cut short")? {
                    0 => return anyhow::Ok(reply),
                    byte => reply.push(byte),
                }
            }
        };
        let (sent, reply) = tokio::join!(send, receive);
        let verdict = parse_reply(&reply?)?;
        if verdict == Verdict::Clean {
            // Clean counts only for a file clamd has whole.
            sent?;
        }
        Ok(verdict)
    }
}

fn parse_reply(reply: &[u8]) -> Result<Verdict> {
    let reply = String::from_utf8_lossy(reply);
    let reply = reply.trim();
    if reply == REPLY_CLEAN {
        return Ok(Verdict::Clean);
    }
    if reply == REPLY_TOO_LARGE {
        return Ok(Verdict::TooLarge);
    }
    let Some(signature) = reply
        .strip_prefix("stream: ")
        .and_then(|rest| rest.strip_suffix(" FOUND"))
    else {
        bail!("its answer is not one of an INSTREAM scan");
    };
    if signature.starts_with(LIMITS_SIGNATURE) {
        return Ok(Verdict::TooLarge);
    }
    Ok(Verdict::Found(
        signature
            .chars()
            .filter(char::is_ascii_graphic)
            .take(MAX_SIGNATURE_CHARS)
            .collect(),
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;
    use tokio::net::TcpListener;
    use tokio::task::JoinHandle;

    /// clamd for one connection: reads a whole stream, or stops once it has
    /// `limit` bytes, then answers and hangs up. Returns the file it got.
    pub(crate) async fn fake_clamd(
        reply: &'static [u8],
        limit: usize,
    ) -> (Clamd, JoinHandle<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let clamd = Clamd {
            address: listener.local_addr().unwrap().to_string(),
            timeout: Duration::from_secs(5),
        };
        let received = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut command = [0; 10];
            stream.read_exact(&mut command).await.unwrap();
            assert_eq!(&command, b"zINSTREAM\0");
            let mut file = Vec::new();
            loop {
                let length = stream.read_u32().await.unwrap() as usize;
                if length == 0 || file.len() + length > limit {
                    break;
                }
                let mut chunk = vec![0; length];
                stream.read_exact(&mut chunk).await.unwrap();
                file.extend(chunk);
            }
            stream.write_all(reply).await.unwrap();
            stream.shutdown().await.unwrap();
            // Drained, so that closing does not reset the answer away.
            let _ = tokio::io::copy(&mut stream, &mut tokio::io::sink()).await;
            file
        });
        (clamd, received)
    }

    fn file(content: &[u8]) -> NamedTempFile {
        let mut file = NamedTempFile::new().unwrap();
        file.write_all(content).unwrap();
        file
    }

    #[tokio::test]
    async fn clamd_gets_the_whole_file() {
        let content: Vec<u8> = (0..CHUNK_BYTES * 3 + 7).map(|i| i as u8).collect();
        let (clamd, received) = fake_clamd(b"stream: OK\0", usize::MAX).await;
        let verdict = clamd.scan(file(&content).path()).await.unwrap();
        assert_eq!(verdict, Verdict::Clean);
        assert_eq!(received.await.unwrap(), content);
    }

    #[tokio::test]
    async fn the_size_answer_is_read_though_clamd_stops_listening() {
        let (clamd, _received) =
            fake_clamd(b"INSTREAM size limit exceeded. ERROR\0", CHUNK_BYTES).await;
        let content = vec![7; CHUNK_BYTES * 40];
        assert_eq!(
            clamd.scan(file(&content).path()).await.unwrap(),
            Verdict::TooLarge
        );
    }

    #[tokio::test]
    async fn clean_for_part_of_the_file_is_not_clean() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let clamd = Clamd {
            address: listener.local_addr().unwrap().to_string(),
            timeout: Duration::from_secs(5),
        };
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            stream.write_all(b"stream: OK\0").await.unwrap();
        });
        let content = vec![7; CHUNK_BYTES * 400];
        assert!(clamd.scan(file(&content).path()).await.is_err());
    }

    #[tokio::test]
    async fn a_scanner_that_is_down_or_silent_is_an_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let clamd = Clamd {
            address: listener.local_addr().unwrap().to_string(),
            timeout: Duration::from_millis(100),
        };
        // Connected by the system and never answered.
        assert!(clamd.scan(file(b"a").path()).await.is_err());
        drop(listener);
        assert!(clamd.scan(file(b"a").path()).await.is_err());
    }

    #[test]
    fn an_unset_address_means_no_scanner_and_a_bad_timeout_is_an_error() {
        let settings = |address: &str, timeout: &str| {
            Clamd::from_settings(Some(address.to_string()), Some(timeout.to_string()))
        };
        assert_eq!(Clamd::from_settings(None, None).unwrap(), None);
        assert_eq!(settings(" ", "").unwrap(), None);
        assert_eq!(
            settings("clamd:3310", "").unwrap().unwrap().timeout,
            DEFAULT_TIMEOUT
        );
        assert_eq!(
            settings("clamd:3310", "20").unwrap().unwrap().timeout,
            Duration::from_secs(20)
        );
        assert!(settings("clamd:3310", "soon").is_err());
    }

    /// Against a real scanner, by hand:
    /// `TEST_CLAMD_ADDRESS=host:port cargo test -p windmill a_real_clamd -- --ignored`
    #[tokio::test]
    #[ignore = "needs TEST_CLAMD_ADDRESS, a running clamd"]
    async fn a_real_clamd_tells_the_test_virus_from_a_clean_file() {
        let clamd = Clamd {
            address: env::var("TEST_CLAMD_ADDRESS").unwrap(),
            timeout: Duration::from_secs(60),
        };
        assert_eq!(
            clamd.scan(file(b"username\nana\n").path()).await.unwrap(),
            Verdict::Clean
        );
        // The industry's harmless test file, in halves so that scanners leave
        // this source alone.
        let test_virus = [
            r"X5O!P%@AP[4\PZX54(P^)7CC)7}$EICAR",
            r"-STANDARD-ANTIVIRUS-TEST-FILE!$H+H*",
        ]
        .concat();
        let verdict = clamd
            .scan(file(test_virus.as_bytes()).path())
            .await
            .unwrap();
        assert!(matches!(verdict, Verdict::Found(_)), "{verdict:?}");
    }
}
