// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Reads the middle name from the photo of a document. The machine-readable part has all given names in one, so only what is
//! printed says which of them is the middle name. This is a help: whatever goes wrong, people type the name themselves.

use crate::{
    reading::Reading,
    report::{Report, Trouble},
    services::send,
    sessions::Picture,
};
use ironkeep::{ik_core::App, ik_crypto::digest::sha256};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};
use tokio::{
    sync::Semaphore,
    task::AbortHandle,
    time::{timeout, timeout_at},
};
use url::Url;

const USUAL_URL: &str = "http://viz-ocr:5080";
const USUAL_TIMEOUT: Duration = Duration::from_secs(4);
const MIDDLE_NAME: &str = "middle_name";

/// How sure the service is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    A,
    /// Not that sure. People see the name and can say no, so it is used too.
    B,
    /// Not used.
    C,
}

impl Tier {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
        }
    }
}

/// A name as it is printed. An empty one says that the document has none.
#[derive(Clone, PartialEq, Eq)]
pub struct Name {
    pub value: String,
    /// In plain letters, as the service reads them.
    pub folded: String,
}

/// What came out, with how it went, which has nothing of the person.
#[derive(Clone, PartialEq, Eq)]
pub struct Found {
    /// None if the service is not sure.
    pub name: Option<Name>,
    tier: Tier,
    outcome: &'static str,
    /// How much the names in the machine-readable part differ from the printed ones.
    distances: BTreeMap<String, u64>,
    service_ms: Option<u64>,
    elapsed_ms: u64,
    reason: Option<String>,
}

impl Found {
    fn nothing(outcome: &'static str) -> Self {
        let distances = BTreeMap::new();
        Self { name: None, tier: Tier::C, outcome, distances, service_ms: None, elapsed_ms: 0, reason: None }
    }

    /// Nothing is used without a name, however sure the service is of it.
    pub fn tier(&self) -> Tier {
        if self.name.is_some() { self.tier } else { Tier::C }
    }

    /// Whether the document has such a name, as far as we know.
    pub fn presence(&self) -> &'static str {
        match &self.name {
            None => "unknown",
            Some(name) if name.value.is_empty() => "false",
            Some(_) => "true",
        }
    }

    pub fn tell(&self, report: &mut Report) {
        report.set("viz_outcome", self.outcome);
        report.set("viz_tier", self.tier().as_str());
        report.set("viz_present", self.presence());
        report.set("viz_ms", self.elapsed_ms.to_string());
        if let Some(time) = self.service_ms {
            report.set("viz_service_ms", time.to_string());
        }
        if let Some(reason) = &self.reason {
            report.set("viz_reason", reason);
        }
        for (name, distance) in &self.distances {
            report.set(&format!("viz_distance_{name}"), distance.to_string());
        }
    }

    pub fn log(&self, case: &str) {
        tracing::info!(
            case,
            outcome = self.outcome,
            tier = self.tier().as_str(),
            present = self.presence(),
            elapsed_ms = self.elapsed_ms,
            "the middle name was looked for"
        );
    }
}

/// The service, which is set up for the whole server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reader {
    url: String,
    timeout: Duration,
}

impl Reader {
    /// None if it is switched off, or if its address is none.
    pub fn of(environment: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let get = |name: &str| environment(name).map(|value| value.trim().to_owned()).filter(|value| !value.is_empty());
        if get("VIZ_OCR_ENABLED").is_some_and(|value| value.eq_ignore_ascii_case("false")) {
            return None;
        }
        let url = get("VIZ_OCR_URL").unwrap_or_else(|| USUAL_URL.to_owned());
        if Url::parse(&url).is_err() {
            tracing::warn!("VIZ_OCR_URL is no address, so middle names are not read");
            return None;
        }
        let timeout = get("VIZ_OCR_TIMEOUT_MS").and_then(|time| time.parse().ok()).filter(|time| *time > 0);
        let timeout = timeout.map_or(USUAL_TIMEOUT, Duration::from_millis);
        Some(Self { url: format!("{}/v1/read", url.trim_end_matches('/')), timeout })
    }

    pub fn from_env() -> Option<Self> {
        static READER: LazyLock<Option<Reader>> = LazyLock::new(|| Reader::of(|name| std::env::var(name).ok()));
        READER.clone()
    }

    /// Asks once. This never fails: at worst nothing is found.
    async fn read(&self, app: &App, request: &Value) -> Found {
        let start = Instant::now();
        let outcome = match timeout(self.timeout, send(app, &self.url, request, self.timeout)).await {
            Err(_) | Ok(Err(Trouble::Timeout)) => "timeout",
            Ok(Err(Trouble::Malformed)) => "invalid_response",
            Ok(Err(_)) => "io_error",
            Ok(Ok((200, body))) => {
                let found = serde_json::from_slice(&body).ok().and_then(|answer| parse(&answer));
                return Found {
                    elapsed_ms: since(start),
                    ..found.unwrap_or_else(|| Found::nothing("invalid_response"))
                };
            }
            Ok(Ok(_)) => "http_error",
        };
        tracing::warn!(outcome, "the reader of middle names gives no answer");
        Found { elapsed_ms: since(start), ..Found::nothing(outcome) }
    }
}

fn since(start: Instant) -> u64 {
    start.elapsed().as_millis().try_into().unwrap_or(u64::MAX)
}

/// The photo, and what the machine-readable part says, which the service looks for in it.
fn request(photo: &Picture, reading: &Reading, document: Option<&str>) -> Value {
    let text = |name: &str| reading.field(name);
    json!({
        "document_type": document,
        "image": photo.as_base64(),
        "expect": {
            "surname": text("last_name_english"),
            "given_names": text("first_name_english"),
            "date_of_birth": text("date_of_birth").as_deref().and_then(short_date),
            "document_number": text("document_number"),
        },
        "fields": [MIDDLE_NAME],
    })
}

/// A date the way the machine-readable part has it: `1990-02-28` is `900228`.
fn short_date(date: &str) -> Option<String> {
    let is_digits = |text: &str| text.bytes().all(|digit| digit.is_ascii_digit());
    match date.split('-').collect::<Vec<_>>()[..] {
        [year, month, day] if date.len() == 10 && is_digits(year) && is_digits(month) && is_digits(day) => {
            Some(format!("{}{month}{day}", year.get(2..)?)).filter(|date| date.len() == 6)
        }
        [short] if short.len() == 6 && is_digits(short) => Some(short.to_owned()),
        _ => None,
    }
}

fn parse(answer: &Value) -> Option<Found> {
    static WORD: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new("^[a-z0-9_]{1,40}$").ok());
    let is_word = |text: &str| WORD.as_ref().is_some_and(|word| word.is_match(text));
    let tier = match answer.get("tier")?.as_str()? {
        "A" => Tier::A,
        "B" => Tier::B,
        _ => Tier::C,
    };
    let field = answer.pointer("/fields/middle_name").unwrap_or(&Value::Null);
    let text = |name: &str| {
        let text = field.get(name).and_then(Value::as_str).map(str::trim);
        text.filter(|text| !text.is_empty()).map(str::to_owned)
    };
    let name = match field.get("present").and_then(Value::as_bool) {
        Some(true) => {
            text("value").map(|value| Name { folded: text("folded").unwrap_or_else(|| value.clone()), value })
        }
        Some(false) => Some(Name { value: String::new(), folded: String::new() }),
        None => None,
    };
    let distances = answer.get("calibration").and_then(Value::as_object).into_iter().flatten();
    let distances = distances.filter(|(name, _)| is_word(name)).filter_map(|(name, field)| {
        let distance = field.get("distance").filter(|distance| distance.is_i64())?.as_i64()?;
        Some((name.clone(), distance.clamp(0, 99).unsigned_abs()))
    });
    let reason = answer.pointer("/reasons/0").and_then(Value::as_str).filter(|reason| is_word(reason));
    Some(Found {
        name: name.filter(|_| tier != Tier::C),
        tier,
        distances: distances.take(20).collect(),
        service_ms: answer.pointer("/timings_ms/total").and_then(Value::as_f64).map(|time| time.max(0.0) as u64),
        reason: reason.map(str::to_owned),
        ..Found::nothing("read")
    })
}

/// Reads that began when the document was read, while its owner is still in front of the camera. This is only in the memory of
/// one node: another one, or a restarted one, reads again.
struct Early {
    /// What was asked. The answer is only used for the same photo and the same data.
    hash: [u8; 32],
    until: Instant,
    answer: tokio::sync::oneshot::Receiver<Found>,
    started: tokio::sync::watch::Receiver<Option<tokio::time::Instant>>,
    task: AbortHandle,
}

impl Drop for Early {
    fn drop(&mut self) {
        self.task.abort();
    }
}

static EARLY: LazyLock<Mutex<HashMap<String, Early>>> = LazyLock::new(Mutex::default);
/// How many ask at the same time.
static RUNNING: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(2)));
/// How many ask or wait for that. More than this would not be done in time.
static WAITING: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(2 + 16)));
const EARLY_LIFESPAN: Duration = Duration::from_secs(10 * 60);
const MOST_EARLY: usize = 512;
/// What an answer that is on its way gets more than the service.
const GRACE: Duration = Duration::from_millis(250);

fn early<T>(work: impl FnOnce(&mut HashMap<String, Early>) -> T) -> T {
    work(&mut EARLY.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Begins to read, for the login with this token.
pub fn begin(app: &App, token: &str, photo: &Picture, reading: &Reading, document: Option<&str>) {
    let Some(reader) = Reader::from_env() else { return };
    begin_with(reader, app, token, &request(photo, reading, document));
}

fn begin_with(reader: Reader, app: &App, token: &str, request: &Value) {
    let Ok(place) = WAITING.clone().try_acquire_owned() else { return };
    let (app, request, hash) = (app.clone(), request.clone(), hash(request));
    let (send_answer, answer) = tokio::sync::oneshot::channel();
    let (send_start, started) = tokio::sync::watch::channel(None);
    let task = tokio::spawn(async move {
        let _place = place;
        let Ok(_turn) = RUNNING.acquire().await else { return };
        send_start.send_replace(Some(tokio::time::Instant::now()));
        // Nobody may want it any more.
        drop(send_answer.send(reader.read(&app, &request).await));
    });
    let now = Instant::now();
    let read = Early { hash, until: now + EARLY_LIFESPAN, answer, started, task: task.abort_handle() };
    early(|all| {
        all.retain(|_, read| read.until > now);
        if all.len() < MOST_EARLY {
            all.insert(token.to_owned(), read);
        }
    });
}

/// Forgets what was read for a login, and stops if it is not done.
pub fn discard(token: &str) {
    early(|all| all.remove(token));
}

/// The middle name on the photo.
pub async fn read(app: &App, token: &str, photo: &Picture, reading: &Reading, document: Option<&str>) -> Found {
    match Reader::from_env() {
        Some(reader) => read_with(&reader, app, token, &request(photo, reading, document)).await,
        None => Found::nothing("disabled"),
    }
}

async fn read_with(reader: &Reader, app: &App, token: &str, request: &Value) -> Found {
    let known = early(|all| all.remove(token)).filter(|read| read.hash == hash(request));
    if let Some(mut read) = known {
        // One that waits for its turn would take longer than to ask now.
        let started = *read.started.borrow();
        if let Some(started) = started
            && let Ok(Ok(found)) = timeout_at(started + reader.timeout + GRACE, &mut read.answer).await
        {
            return found;
        }
    }
    reader.read(app, request).await
}

fn hash(request: &Value) -> [u8; 32] {
    sha256(request.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(value: &str, folded: &str) -> Option<Name> {
        Some(Name { value: value.to_owned(), folded: folded.to_owned() })
    }

    #[test]
    fn only_a_sure_answer_has_a_name() {
        let answer = |tier: &str, field: Value| json!({"tier": tier, "fields": {"middle_name": field}});
        for (tier, field, expected, presence) in [
            ("A", json!({"present": true, "value": " Peña ", "folded": "PENA"}), name("Peña", "PENA"), "true"),
            ("B", json!({"present": true, "value": "Cruz"}), name("Cruz", "Cruz"), "true"),
            ("A", json!({"present": false, "value": "Cruz"}), name("", ""), "false"),
            ("C", json!({"present": true, "value": "Cruz"}), None, "unknown"),
            ("D", json!({"present": true, "value": "Cruz"}), None, "unknown"),
            ("A", json!({"present": true, "value": " "}), None, "unknown"),
            ("A", json!({"present": "true", "value": "Cruz"}), None, "unknown"),
            ("A", json!(null), None, "unknown"),
        ] {
            let found = parse(&answer(tier, field.clone())).unwrap();
            assert!(found.name == expected, "{tier} {field}");
            assert_eq!(found.presence(), presence, "{tier} {field}");
            assert_eq!(found.tier() == Tier::C, expected.is_none(), "{tier} {field}");
        }
        for wrong in [json!([]), json!({}), json!({"tier": 1})] {
            assert!(parse(&wrong).is_none(), "{wrong}");
        }
    }

    #[test]
    fn events_get_numbers_and_words_only() {
        let answer = json!({
            "tier": "C", "reasons": ["name_not_found", "x"], "timings_ms": {"total": 12.7},
            "calibration": {"surname": {"distance": 120}, "Bad Name": {"distance": 1}, "given_names": {"distance": "1"}},
        });
        let mut report = Report::default();
        parse(&answer).unwrap().tell(&mut report);
        let expected = [
            ("scanovate_viz_distance_surname", "99"),
            ("scanovate_viz_ms", "0"),
            ("scanovate_viz_outcome", "read"),
            ("scanovate_viz_present", "unknown"),
            ("scanovate_viz_reason", "name_not_found"),
            ("scanovate_viz_service_ms", "12"),
            ("scanovate_viz_tier", "C"),
        ];
        let all: Vec<_> = report.all().collect();
        assert_eq!(all.iter().map(|(name, value)| (name.as_str(), *value)).collect::<Vec<_>>(), expected);
    }

    #[test]
    fn the_request_has_what_the_document_says() {
        let reading = crate::reading::tests::reading();
        let request = request(&Picture::new(b"frame"), &reading, Some("licence"));
        assert_eq!(request["document_type"], "licence");
        assert_eq!(request["image"], "ZnJhbWU=");
        assert_eq!(request["fields"], json!(["middle_name"]));
        assert_eq!(request["expect"].as_object().unwrap().len(), 4);
        for (date, expected) in [
            ("1990-02-28", Some("900228")),
            ("900228", Some("900228")),
            ("28.02.1990", None),
            ("199-002-28", None),
            ("", None),
        ] {
            assert_eq!(short_date(date).as_deref(), expected, "{date}");
        }
    }

    #[test]
    fn the_environment_can_switch_it_off() {
        let reader = |pairs: &'static [(&str, &str)]| {
            Reader::of(|name| pairs.iter().find(|(known, _)| *known == name).map(|(_, value)| (*value).to_owned()))
        };
        let usual = reader(&[]).unwrap();
        assert_eq!((usual.url.as_str(), usual.timeout), ("http://viz-ocr:5080/v1/read", USUAL_TIMEOUT));
        let own = reader(&[("VIZ_OCR_URL", " http://a:1/b/ "), ("VIZ_OCR_TIMEOUT_MS", "100")]).unwrap();
        assert_eq!((own.url.as_str(), own.timeout), ("http://a:1/b/v1/read", Duration::from_millis(100)));
        assert_eq!(reader(&[("VIZ_OCR_TIMEOUT_MS", "-1")]).unwrap().timeout, USUAL_TIMEOUT);
        assert_eq!(reader(&[("VIZ_OCR_ENABLED", "False")]), None);
        assert_eq!(reader(&[("VIZ_OCR_URL", "nowhere")]), None);
    }
}
