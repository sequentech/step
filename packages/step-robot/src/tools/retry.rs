// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot retry`: run an image build or pull, and repeat it only after a
//! transient network failure. Ported from `scripts/e2e/transient_retry.py`.
//!
//! ```text
//! step-robot retry [--attempts N] [--delays S,S] [--jitter S --jitter-seed TEXT] -- COMMAND...
//! ```
//!
//! The command's output passes through. When it fails, its last lines decide: a
//! rate limit, a 5xx answer, a reset connection or a timeout is transient and
//! the command runs again after the next delay; anything else, such as a
//! missing artifact, a refused login or a compile error, fails at once, and so
//! does output that holds both. An HTTP status counts only where a tool prints
//! one (`status 503`, `HTTP/1.1 429`, `503 Service Unavailable`), never as any
//! number on an error line. Exhausted attempts fail with the command's own exit
//! status and its last error line. Output is read until the command exits and
//! then for at most [`DRAIN_GRACE`], so a process it left in the background
//! holding the output open cannot hold the run.

use std::collections::VecDeque;
use std::io::{BufRead as _, Write as _};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use anyhow::Result;
use regex::{Captures, Regex};
use sha2::{Digest as _, Sha256};

use crate::libraries::journeys::diagnostics;
use crate::libraries::py::splitlines;

#[allow(clippy::expect_used)]
fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid pattern")
}

static TRANSIENT: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"(?i)too many requests|toomanyrequests|rate limit",
        r"|bad gateway|service unavailable|gateway time-?out",
        r"|connection reset|econnreset|connection refused|connection timed out|etimedout|i/o timeout",
        r"|tls handshake timeout|read timed out|temporary failure in name resolution|eai_again",
        r"|unexpected eof|network is unreachable",
    ))
});
static PERMANENT: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"(?i)not found|could not find artifact|unauthori[sz]ed|access denied|pull access denied",
        r"|compilation (error|failure)|error\[e\d+\]|could not compile|syntax error|no such file",
        r"|manifest unknown|invalid reference format|incorrect username or password",
        r"|requested access to the resource is denied|\bforbidden\b|no space left on device|\benospc\b",
    ))
});
/// HTTP statuses of a rate limit or a server failure, and of a refused or missing request.
const TRANSIENT_STATUSES: &str = "429|50[0234]";
const PERMANENT_STATUSES: &str = "40[134]";
static TRANSIENT_STATUS: LazyLock<Regex> = LazyLock::new(|| http_status(TRANSIENT_STATUSES));
static PERMANENT_STATUS: LazyLock<Regex> = LazyLock::new(|| http_status(PERMANENT_STATUSES));

/// One of `codes` where a tool prints an HTTP status: after "status", "status code",
/// "response code" or an HTTP version, after "error", "returned", "received" or "got"
/// and a space, after curl's "returned error:", or before its reason phrase. A number
/// elsewhere on an error line, such as a count of tests or files, is not a status.
fn http_status(codes: &str) -> Regex {
    regex(&format!(
        concat!(
            r"(?i)(?:\b(?:status(?:\s+code)?|response\s+code|http/[0-9.]+)\s*[:=]?\s*",
            r"|\breturned\s+error\s*:\s*",
            r"|\b(?:error|returned|received|got)\s+)(?P<code>{codes})\b",
            r"|\b(?P<phrased>{codes})\s+(?:too many requests|internal server error|bad gateway",
            r"|service unavailable|gateway time-?out|unauthori[sz]ed|forbidden|not found)\b",
        ),
        codes = codes
    ))
}

/// The earliest of `signatures` in `text`, as the text it matched.
fn earliest(text: &str, signatures: &[&Regex]) -> Option<String> {
    signatures
        .iter()
        .filter_map(|signature| signature.captures(text))
        .filter_map(|found| {
            let whole = found.get(0)?;
            let shown = found
                .name("code")
                .or_else(|| found.name("phrased"))
                .unwrap_or(whole);
            Some((whole.start(), shown.as_str().to_string()))
        })
        .min_by_key(|(start, _)| *start)
        .map(|(_, shown)| shown)
}

// Go's HTTP client, as Docker reports a registry or token request that got no answer in time.
// Only a line that names the request counts; a deadline without one is not known to be the network's.
static REQUEST: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?i)\b(?:get|head|post|put)\s+"?https?://[^\s"]+"?:"#));
static TIMED_OUT: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"(?i)context deadline exceeded|client\.timeout exceeded while awaiting headers",
        r"|request canceled while waiting for connection",
    ))
});
static ERROR_LINE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)error|fail|denied|refused|unauthori[sz]ed|timed out|timeout"));
const TAIL: usize = 400;
// Docker's error lines are a few hundred characters; a longer line is cut before any pattern reads it.
const LINE_LIMIT: usize = 4000;
static ANSI: LazyLock<Regex> = LazyLock::new(|| regex(r"\x1b\[[0-9;]*[A-Za-z]"));
static URL: LazyLock<Regex> = LazyLock::new(|| regex(r#"(?i)\b[a-z][a-z0-9+.-]*://[^\s"'<>]+"#));
const UNREADABLE_URL: &str = "<unreadable URL>";
/// What a line that cannot be printed safely becomes.
pub const UNPRINTABLE: &str = "<line not printable>";
// The schemes urlunsplit writes with `//` even without a host.
const USES_NETLOC: [&str; 27] = [
    "",
    "ftp",
    "http",
    "gopher",
    "nntp",
    "telnet",
    "imap",
    "wais",
    "file",
    "mms",
    "https",
    "shttp",
    "snews",
    "prospero",
    "rtsp",
    "rtsps",
    "rtspu",
    "rsync",
    "svn",
    "svn+ssh",
    "sftp",
    "nfs",
    "git",
    "git+ssh",
    "ws",
    "wss",
    "itms-services",
];

fn head(text: &str, limit: usize) -> &str {
    text.char_indices()
        .nth(limit)
        .map_or(text, |(at, _)| &text[..at])
}

/// A request named before Go's timeout text on the same line.
fn request_timed_out(line: &str) -> bool {
    TIMED_OUT
        .find(line)
        .is_some_and(|timed_out| REQUEST.is_match(&line[..timed_out.start()]))
}

/// `("transient", signature)` or `("permanent", reason)` for a failed command's output.
///
/// Only lines that report an error count, so progress output cannot decide.
pub fn classify(text: &str) -> (&'static str, String) {
    let text = splitlines(text)
        .into_iter()
        .map(|line| head(line, LINE_LIMIT))
        .filter(|line| ERROR_LINE.is_match(line))
        .collect::<Vec<_>>()
        .join("\n");
    if let Some(permanent) = earliest(&text, &[&PERMANENT, &PERMANENT_STATUS]) {
        return ("permanent", permanent);
    }
    if let Some(transient) = earliest(&text, &[&TRANSIENT, &TRANSIENT_STATUS]) {
        return ("transient", transient);
    }
    if splitlines(&text).into_iter().any(request_timed_out) {
        return ("transient", "request timed out".to_string());
    }
    ("permanent", "no transient network signature".to_string())
}

/// A bracketed host urlsplit accepts: an IPv6 address or an IPvFuture.
fn bracketed_host_ok(host: &str) -> bool {
    if let Some(rest) = host.strip_prefix('v') {
        let Some((version, address)) = rest.split_once('.') else {
            return false;
        };
        return !version.is_empty()
            && version.chars().all(|c| c.is_ascii_hexdigit())
            && !address.is_empty();
    }
    // ipaddress.ip_address: an IPv6 address, with a scope after one `%`.
    let (address, scope) = host.split_once('%').unwrap_or((host, "x"));
    !scope.is_empty() && !scope.contains('%') && address.parse::<std::net::Ipv6Addr>().is_ok()
}

/// The URL without user information, query or fragment, as Python's urlsplit and
/// urlunsplit write it; None where urlsplit refuses the URL.
fn bare(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once(':')?;
    let scheme = scheme.to_lowercase();
    let rest = rest.strip_prefix("//")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (netloc, rest) = rest.split_at(end);
    if netloc.contains('[') != netloc.contains(']') {
        return None;
    }
    if netloc.contains('[') {
        let inside = netloc.split_once('[').map_or("", |(_, after)| {
            after.split_once(']').map_or("", |(host, _)| host)
        });
        if !bracketed_host_ok(inside) {
            return None;
        }
    }
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    let host = netloc.rsplit_once('@').map_or(netloc, |(_, host)| host);
    let mut out = path.to_string();
    if !host.is_empty() || USES_NETLOC.contains(&scheme.as_str()) {
        if !out.is_empty() && !out.starts_with('/') {
            out.insert(0, '/');
        }
        out = format!("//{host}{out}");
    }
    if !scheme.is_empty() {
        out = format!("{scheme}:{out}");
    }
    Some(out)
}

fn bare_url(capture: &Captures<'_>) -> String {
    let url = &capture[0];
    bare(url).unwrap_or_else(|| {
        let scheme = url.split_once("://").map_or(url, |(scheme, _)| scheme);
        format!("{scheme}://{UNREADABLE_URL}")
    })
}

/// A line this tool prints: no colour codes, URLs without user information or
/// query, redacted, at most `limit` characters. It never fails: the command's
/// own status must reach the caller whatever the line holds.
pub fn printable(text: &str, limit: usize) -> String {
    std::panic::catch_unwind(|| {
        let text = ANSI.replace_all(head(text, LINE_LIMIT), "");
        let text = URL.replace_all(&text, bare_url);
        head(&diagnostics::redact(&text), limit).to_string()
    })
    .unwrap_or_else(|_| UNPRINTABLE.to_string())
}

/// The last error line of the output, printable.
pub fn last_error(text: &str, limit: usize) -> String {
    splitlines(text)
        .into_iter()
        .filter(|line| ERROR_LINE.is_match(head(line, LINE_LIMIT)))
        .map(|line| head(line, LINE_LIMIT).trim())
        .next_back()
        .map_or_else(
            || "no error line".to_string(),
            |line| printable(line, limit),
        )
}

/// How long the output of a command that has exited is still read.
pub const DRAIN_GRACE: Duration = Duration::from_secs(5);
/// How often a command that writes nothing is checked for its exit.
const EXIT_POLL: Duration = Duration::from_millis(100);

/// Runs the command once, passing its output (stdout and stderr together)
/// through, and returns its status and its last lines.
fn run_once(command: &[String]) -> (i32, String) {
    let spawned = std::io::pipe().and_then(|(reader, writer)| {
        let mut child = std::process::Command::new(&command[0]);
        child
            .args(&command[1..])
            .stdout(writer.try_clone()?)
            .stderr(writer);
        let process = child.spawn()?;
        drop(child);
        Ok((reader, process))
    });
    let (reader, mut process) = match spawned {
        Ok(running) => running,
        Err(error) => {
            // Python's Popen raises, so the run ends with a traceback and status 1.
            let message = format!("Error: cannot run {}: {error}", command[0]);
            eprintln!("{message}");
            return (1, message);
        }
    };
    // The pipe is read on its own thread: a process the command left running can keep
    // it open after the command exits, and that thread is then left behind.
    let (sender, lines) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut reader = std::io::BufReader::new(reader);
        let mut line = Vec::new();
        while matches!(reader.read_until(b'\n', &mut line), Ok(read) if read > 0) {
            if sender.send(std::mem::take(&mut line)).is_err() {
                break;
            }
        }
    });
    let mut tail: VecDeque<String> = VecDeque::with_capacity(TAIL);
    let mut stdout = std::io::stdout();
    let mut exited = None;
    let mut deadline = None;
    loop {
        if exited.is_none() {
            if let Ok(Some(status)) = process.try_wait() {
                exited = Some(status);
                deadline = Some(Instant::now() + DRAIN_GRACE);
            }
        }
        let wait = deadline.map_or(EXIT_POLL, |deadline: Instant| {
            deadline.saturating_duration_since(Instant::now())
        });
        match lines.recv_timeout(wait) {
            Ok(line) => {
                let _ = stdout.write_all(&line);
                let _ = stdout.flush();
                if tail.len() == TAIL {
                    tail.pop_front();
                }
                tail.push_back(String::from_utf8_lossy(&line).into_owned());
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            break;
        }
    }
    let status = exited
        .map_or_else(|| process.wait(), Ok)
        .map_or(1, |status| {
            use std::os::unix::process::ExitStatusExt as _;
            status
                .code()
                .unwrap_or_else(|| -status.signal().unwrap_or(1))
        });
    (status, tail.into_iter().collect())
}

/// Runs the command up to `attempts` times, sleeping `delays` between transient failures.
pub fn run_with(
    command: &[String],
    attempts: usize,
    delays: &[u64],
    sleep: &mut dyn FnMut(u64),
    once: &mut dyn FnMut(&[String]) -> (i32, String),
) -> i32 {
    for attempt in 1..=attempts {
        let (status, output) = once(command);
        if status == 0 {
            return 0;
        }
        let (kind, why) = classify(&output);
        let why = printable(&why, 300);
        if kind != "transient" {
            eprintln!(
                "Attempt {attempt} of {attempts} failed ({why}); not a transient error, not retried"
            );
            return status;
        }
        if attempt == attempts {
            eprintln!(
                "Attempt {attempt} of {attempts} failed ({why}); no attempts left. Last error: {}",
                last_error(&output, 300)
            );
            return status;
        }
        let delay = delays[(attempt - 1).min(delays.len() - 1)];
        eprintln!(
            "Attempt {attempt} of {attempts} failed with a transient error ({why}); retrying in {delay} s"
        );
        sleep(delay);
    }
    1
}

/// The delays, each lengthened by the same 0..=jitter seconds chosen from the seed.
///
/// Shards that start together and fail together would otherwise retry together; a
/// seed such as the shard name spreads them, and the same seed always waits the same.
pub fn jittered(delays: &[u64], jitter: u64, seed: &str) -> Vec<u64> {
    if jitter == 0 {
        return delays.to_vec();
    }
    // int(sha256(seed).hexdigest(), 16) % (jitter + 1), digit by digit.
    let extra = Sha256::digest(seed.as_bytes())
        .iter()
        .fold(0u64, |rest, byte| {
            (rest * 256 + u64::from(*byte)) % (jitter + 1)
        });
    delays.iter().map(|delay| delay + extra).collect()
}

/// The options, or the message of a refused command line.
struct Options {
    attempts: usize,
    delays: Vec<u64>,
    command: Vec<String>,
}

fn parse_int(option: &str, value: Option<&String>) -> std::result::Result<i64, String> {
    let value = value.ok_or_else(|| format!("argument {option}: expected one argument"))?;
    value
        .trim()
        .parse()
        .map_err(|_| format!("argument {option}: invalid int value: '{value}'"))
}

fn parse(arguments: &[String]) -> std::result::Result<Options, String> {
    let (mut attempts, mut delays, mut jitter, mut seed) =
        (3, "30,90".to_string(), 0, String::new());
    let mut index = 0;
    while index < arguments.len() {
        let argument = &arguments[index];
        let (name, inline) = match argument.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
            _ => (argument.as_str(), None),
        };
        let value = |index: &mut usize| -> Option<String> {
            inline.clone().or_else(|| {
                *index += 1;
                arguments.get(*index).cloned()
            })
        };
        match name {
            "--" => {
                index += 1;
                break;
            }
            "--attempts" => attempts = parse_int(name, value(&mut index).as_ref())?,
            "--delays" => {
                delays = value(&mut index).ok_or("argument --delays: expected one argument")?;
            }
            "--jitter" => jitter = parse_int(name, value(&mut index).as_ref())?,
            "--jitter-seed" => {
                seed = value(&mut index).ok_or("argument --jitter-seed: expected one argument")?;
            }
            _ if name.starts_with('-') && name.len() > 1 => {
                return Err(format!("unrecognized arguments: {argument}"));
            }
            _ => break,
        }
        index += 1;
    }
    let command = arguments[index.min(arguments.len())..].to_vec();
    if command.is_empty() {
        return Err("give the command after --".into());
    }
    if !(1..=5).contains(&attempts) {
        return Err("--attempts must be between 1 and 5".into());
    }
    let delays: Vec<i64> = delays
        .split(',')
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .trim()
                .parse()
                .map_err(|_| format!("invalid literal for int() with base 10: '{value}'"))
        })
        .collect::<std::result::Result<_, _>>()?;
    if delays.is_empty() || delays.iter().any(|delay| !(0..=600).contains(delay)) {
        return Err("--delays must be seconds between 0 and 600".into());
    }
    if !(0..=120).contains(&jitter) {
        return Err("--jitter must be seconds between 0 and 120".into());
    }
    if jitter != 0 && seed.is_empty() {
        return Err("--jitter needs --jitter-seed".into());
    }
    let delays: Vec<u64> = delays.iter().map(|delay| delay.unsigned_abs()).collect();
    let delays = jittered(&delays, jitter.unsigned_abs(), &seed);
    if delays.iter().any(|delay| *delay > 600) {
        return Err("a delay with its jitter must stay within 600 seconds".into());
    }
    Ok(Options {
        attempts: usize::try_from(attempts).unwrap_or(1),
        delays,
        command,
    })
}

const USAGE: &str = "usage: step-robot retry [-h] [--attempts ATTEMPTS] [--delays DELAYS] [--jitter JITTER] [--jitter-seed JITTER_SEED] -- COMMAND...";

/// `step-robot retry ARGS...`.
///
/// # Errors
/// Never: a refused command line exits 2, and the command's status is returned.
pub fn run(arguments: &[String]) -> Result<u8> {
    if arguments
        .first()
        .is_some_and(|first| first == "-h" || first == "--help")
    {
        println!("{USAGE}\n\nRun an image build or pull, and repeat it only after a transient network failure.");
        return Ok(0);
    }
    let options = match parse(arguments) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{USAGE}\nstep-robot retry: error: {message}");
            return Ok(2);
        }
    };
    let status = run_with(
        &options.command,
        options.attempts,
        &options.delays,
        &mut |delay| std::thread::sleep(std::time::Duration::from_secs(delay)),
        &mut run_once,
    );
    // sys.exit(status): a negative status (a signal) wraps around as the shell sees it.
    Ok(u8::try_from(status.rem_euclid(256)).unwrap_or(1))
}

#[cfg(test)]
mod tests;
