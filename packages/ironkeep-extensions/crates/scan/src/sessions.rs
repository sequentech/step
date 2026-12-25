// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Sessions at the scanner. The page of a login gets a token for each of its services, which the scanner shows us before it
//! starts and with what it has found. Whether somebody passed is only ever decided from what the scanner sends us with its
//! secret, and never from what the browser says.

use crate::{
    reading::{self, Reading},
    report,
};
use ironkeep::{
    ik_core::{App, Result},
    ik_crypto::{
        digest::{ct_eq, sha256},
        encoding::{b64, from_b64, hex},
        random,
    },
    ik_store::Conn,
};
use jiff::civil::Date;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fmt::{self, Debug},
    time::Duration,
};

/// How long a token counts, and how long anything stays that was sent with it. Each message begins it anew.
const LIFESPAN: i64 = 30 * 60 * 1000;
/// How often somebody can start over in the page of the scanner.
const MOST_STARTS: u32 = 3;
/// How often we look for a result that is on its way.
const PAUSE: Duration = Duration::from_millis(500);
/// How many characters of a token nobody can guess. The rest is the id of the realm.
const RANDOM: usize = 43;

/// A service of the scanner that people see.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    /// Reads the document.
    Ocr,
    /// Checks that there is a living person in front of the camera, and takes a picture.
    Liveness,
}

impl Service {
    pub const fn path(self) -> &'static str {
        match self {
            Self::Ocr => "ocr",
            Self::Liveness => "liveness",
        }
    }

    pub fn parse(path: &str) -> Option<Self> {
        [Self::Ocr, Self::Liveness].into_iter().find(|service| service.path() == path)
    }

    const fn kind(self) -> &'static str {
        match self {
            Self::Ocr => "scan-ocr",
            Self::Liveness => "scan-liveness",
        }
    }
}

/// Whether a realm insists on the check that the camera is a real one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InjectionPolicy {
    #[default]
    Required,
    /// The result is noted, and everything else still has to pass.
    Advisory,
}

impl InjectionPolicy {
    /// The attribute of realms.
    pub const ATTRIBUTE: &str = "scanovate-injection-check-policy";

    /// What nobody knows is not a way around the check.
    pub fn parse(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some(name) if name.eq_ignore_ascii_case("advisory") => Self::Advisory,
            None | Some("") => Self::Required,
            Some(name) if name.eq_ignore_ascii_case("required") => Self::Required,
            Some(_) => {
                tracing::warn!("{} has a value that nobody knows, so the check is required", Self::ATTRIBUTE);
                Self::Required
            }
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Required => "required",
            Self::Advisory => "advisory",
        }
    }
}

/// A picture, in Base64. It is about a person, so it is in no log.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Picture(String);

impl Picture {
    pub fn new(bytes: &[u8]) -> Self {
        Self(b64(bytes))
    }

    /// Only if it is Base64. Some services write it with line breaks.
    fn parse(text: &str) -> Option<Self> {
        let text: String = text.split_ascii_whitespace().collect();
        from_b64(&text).map(|_| Self(text))
    }

    pub fn as_base64(&self) -> &str {
        &self.0
    }
}

impl Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a picture of {} characters", self.0.len())
    }
}

/// What the scanner has found.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    pub status: String,
    /// The session has ended well, and everything is here that comes next.
    pub passed: bool,
    /// The person in front of the camera, or the portrait in the document.
    pub face: Option<Picture>,
    pub reading: Option<Reading>,
    /// The photo of the document from which it was read.
    pub document: Option<Picture>,
    /// What the scanner says about each side of the document.
    pub sides: BTreeMap<String, String>,
    /// The check that the camera is a real one, for events: its verdict and its score.
    pub injection: String,
    pub injection_score: String,
}

impl Debug for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Outcome").field("passed", &self.passed).finish_non_exhaustive()
    }
}

/// What a login wants from a service.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Order {
    /// The id of the attempt, which the scanner sends back.
    pub case: String,
    pub policy: InjectionPolicy,
    /// The type of the document that somebody chose.
    pub document: Option<String>,
    /// Whether the middle name is wanted from the photo, which can be read as soon as the photo is there.
    pub wants_name: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Session {
    order: Order,
    /// Of the secret.
    hash: String,
    starts: u32,
    outcome: Option<Outcome>,
}

/// What became of a message of the scanner.
#[derive(Debug)]
pub enum Recorded {
    /// With the outcome, if this was the end of a session.
    Done(Option<Box<(Order, Outcome)>>),
    /// It is about something that we do not need to know.
    Ignored,
    Unauthorized,
    Invalid,
}

/// Makes a token for a page. The scanner has to come with `secret`.
pub async fn open(app: &App, realm: &str, service: Service, order: Order, secret: &str) -> Result<String> {
    let token = new_token(realm);
    let session = Session { order, hash: hash(secret), starts: 0, outcome: None };
    put(&app.store.get().await?, service.kind(), &token, &session, app.clock.millis()).await?;
    Ok(token)
}

/// Whether the scanner may start a session with this token. That counts as a start.
pub async fn start(app: &App, service: Service, token: &str, secret: &str, case: Option<&str>) -> Result<bool> {
    let started = change(app, service.kind(), token, |session: &mut Session| {
        let is_right = session.is_of(secret) && case.is_none_or(|case| case == session.order.case);
        if is_right && session.starts >= MOST_STARTS {
            tracing::warn!(service = service.path(), case = report::id(&session.order.case), "too many sessions");
        }
        let may = is_right && session.starts < MOST_STARTS;
        session.starts += 1;
        may.then_some(())
    });
    Ok(started.await?.is_some())
}

/// Whether a message with this token and this secret is from the scanner. This is known before its body is read.
pub async fn is_known(app: &App, service: Service, token: &str, secret: &str) -> Result<bool> {
    let session = get::<Session>(app, service.kind(), token).await?;
    Ok(session.is_some_and(|session| session.is_of(secret)))
}

/// Takes a message of the scanner: that a session has started, or how it ended.
pub async fn record(app: &App, service: Service, token: &str, secret: &str, message: &Value) -> Result<Recorded> {
    let today = today(app);
    let mut recorded = Recorded::Unauthorized;
    change(app, service.kind(), token, |session: &mut Session| {
        recorded = session.take(service, secret, message, today);
        matches!(recorded, Recorded::Done(_)).then_some(())
    })
    .await?;
    Ok(recorded)
}

/// Whether the last session has passed. Nothing while there is no result, or for a token that nobody knows.
pub async fn verdict(app: &App, service: Service, token: &str) -> Result<Option<bool>> {
    let session = get::<Session>(app, service.kind(), token).await?;
    Ok(session.and_then(|session| session.outcome).map(|outcome| outcome.passed))
}

/// Takes the outcome, which is gone then. The browser may hear that a session has ended before we do, so this waits for a
/// while. Nothing if no result came: the token still counts.
pub async fn outcome(app: &App, service: Service, token: &str, wait: Duration) -> Result<Option<Outcome>> {
    let mut left = wait.as_millis() / PAUSE.as_millis();
    loop {
        if let Some(outcome) = get::<Session>(app, service.kind(), token).await?.and_then(|session| session.outcome) {
            // Only one request gets it.
            return Ok(forget(app, service.kind(), token).await?.then_some(outcome));
        }
        if left == 0 {
            return Ok(None);
        }
        left -= 1;
        tokio::time::sleep(PAUSE).await;
    }
}

/// Forgets a token, and everything that came with it.
pub async fn close(app: &App, service: Service, token: &str) -> Result<()> {
    forget(app, service.kind(), token).await.map(drop)
}

impl Session {
    fn is_of(&self, secret: &str) -> bool {
        ct_eq(self.hash.as_bytes(), hash(secret).as_bytes())
    }

    fn take(&mut self, service: Service, secret: &str, message: &Value, today: Date) -> Recorded {
        if !self.is_of(secret) {
            return Recorded::Unauthorized;
        }
        if !message.is_object() {
            return Recorded::Invalid;
        }
        let case = message.pointer("/onprem_params/case_id");
        if case.is_some_and(|case| case.as_str() != Some(&self.order.case)) {
            return Recorded::Unauthorized;
        }
        let text = |name: &str| message.get(name).and_then(Value::as_str);
        let is_end = match text("message_type") {
            Some("start") => false,
            Some("result") => true,
            _ => return Recorded::Ignored,
        };
        let Some(status) = text("status").filter(|status| !status.trim().is_empty()) else { return Recorded::Invalid };
        let is_running = !is_end || matches!(status, "pending" | "session_started");
        // Whatever an earlier session has found counts no more.
        self.outcome = None;
        if is_running {
            return Recorded::Done(None);
        }
        let outcome = match service {
            Service::Ocr => read_document(status, message, today),
            Service::Liveness => read_person(status, message, self.order.policy),
        };
        let Some(outcome) = outcome else { return Recorded::Invalid };
        self.log(service, message, &outcome);
        self.outcome = Some(outcome.clone());
        Recorded::Done(Some(Box::new((self.order.clone(), outcome))))
    }

    /// Fixed words and scores, and nothing of the person.
    fn log(&self, service: Service, message: &Value, outcome: &Outcome) {
        let (service_name, case) = (service.path(), report::id(&self.order.case));
        let (status, passed) = (report::status(&outcome.status), outcome.passed);
        match service {
            Service::Ocr => tracing::info!(service = service_name, case, status, passed, "a session has ended"),
            Service::Liveness => {
                let scores: Vec<_> =
                    scores(message).into_iter().map(|(name, score)| format!("{name}={score:.4}")).collect();
                let failed = if passed { Vec::new() } else { failed_checks(&outcome.status, message) };
                tracing::info!(
                    service = service_name,
                    case,
                    status,
                    passed,
                    injection = outcome.injection,
                    scores = scores.join(","),
                    policy = self.order.policy.as_str(),
                    failed = failed.join(","),
                    "a session has ended"
                );
            }
        }
    }
}

const PERSON: &str = "/scan/processing_result";
const INJECTION: &str = "injection_attack_check_passed";

/// The person passes with a session that has ended well, all three checks and a picture. A realm that only wants to know
/// about the injection check lets a session pass without it, and without the verdict on everything, which includes it.
/// Nothing if the picture is no Base64.
fn read_person(status: &str, message: &Value, policy: InjectionPolicy) -> Option<Outcome> {
    let checks = message.pointer(PERSON).unwrap_or(&Value::Null);
    let face = match picture_of(checks) {
        Some(text) => Some(Picture::parse(text)?),
        None => None,
    };
    let is_real = if is_true(checks, INJECTION) {
        is_true(checks, "liveness_check_passed")
    } else {
        policy == InjectionPolicy::Advisory
    };
    let passed = status == reading::COMPLETED
        && is_true(checks, "presentation_attack_check_passed")
        && is_real
        && face.is_some();
    Some(Outcome {
        status: status.to_owned(),
        passed,
        face: face.filter(|_| passed),
        reading: None,
        document: None,
        sides: BTreeMap::new(),
        injection: report::check(checks.get(INJECTION)).to_owned(),
        injection_score: scores(message)
            .first_key_value()
            .map_or_else(|| report::MISSING.to_owned(), |(_, score)| report::score(*score)),
    })
}

/// The document passes with a session that has ended well, if every side was read and the portrait and the photo are there.
/// Nothing if one of those is no Base64.
fn read_document(status: &str, message: &Value, today: Date) -> Option<Outcome> {
    let sides = reading::sides(message);
    let states =
        sides.map(|(name, side)| (name.to_owned(), text(side, "status").unwrap_or_default().to_owned())).collect();
    let images = |(_, side): (_, &Value)| {
        let images = side.get("images")?;
        Some((text(images, "face_image")?.to_owned(), text(images, "input_image").map(str::to_owned)))
    };
    let (face, document) = match reading::sides(message).find_map(images) {
        Some((face, document)) => {
            let document = match document {
                Some(document) => Some(Picture::parse(&document)?),
                None => None,
            };
            (Some(Picture::parse(&face)?), document)
        }
        None => (None, None),
    };
    let read = Some(status).filter(|status| *status == reading::COMPLETED).and_then(|_| Reading::of(message, today));
    let passed = read.is_some() && face.is_some() && document.is_some();
    Some(Outcome {
        status: status.to_owned(),
        passed,
        face: face.filter(|_| passed),
        reading: read.filter(|_| passed),
        document: document.filter(|_| passed),
        sides: states,
        injection: report::MISSING.to_owned(),
        injection_score: report::MISSING.to_owned(),
    })
}

fn picture_of(checks: &Value) -> Option<&str> {
    text(checks, "image").or_else(|| text(checks, "face_image"))
}

fn text<'a>(object: &'a Value, name: &str) -> Option<&'a str> {
    object.get(name).and_then(Value::as_str).filter(|text| !text.trim().is_empty())
}

fn is_true(object: &Value, name: &str) -> bool {
    object.get(name) == Some(&Value::Bool(true))
}

fn failed_checks(status: &str, message: &Value) -> Vec<&'static str> {
    let checks = message.pointer(PERSON).unwrap_or(&Value::Null);
    let all = [
        ("status", status == reading::COMPLETED),
        ("liveness", is_true(checks, "liveness_check_passed")),
        ("PAD", is_true(checks, "presentation_attack_check_passed")),
        ("IAD", is_true(checks, INJECTION)),
        ("image", picture_of(checks).is_some()),
    ];
    all.into_iter().filter(|(_, passed)| !passed).map(|(name, _)| name).collect()
}

/// The numbers below any name that speaks of an injection. Which names a version of the scanner uses is not written down.
fn scores(message: &Value) -> BTreeMap<String, f64> {
    let mut scores = BTreeMap::new();
    if let Some(checks) = message.pointer(PERSON) {
        collect_scores(checks, "", 0, &mut scores);
    }
    scores
}

fn collect_scores(object: &Value, path: &str, depth: usize, scores: &mut BTreeMap<String, f64>) {
    const MOST: usize = 8;
    const DEEPEST: usize = 3;
    let is_word = |name: &str| {
        (1..=64).contains(&name.len()) && name.bytes().all(|letter| letter.is_ascii_alphanumeric() || letter == b'_')
    };
    if depth > DEEPEST {
        return;
    }
    for (name, value) in object.as_object().into_iter().flatten().filter(|(name, _)| is_word(name)) {
        let path = if path.is_empty() { name.clone() } else { format!("{path}.{name}") };
        if scores.len() >= MOST || path == INJECTION {
            continue;
        }
        match value.as_f64() {
            Some(score) if path.to_ascii_lowercase().contains("injection") => drop(scores.insert(path, score)),
            Some(_) => {}
            None => collect_scores(value, &path, depth + 1, scores),
        }
    }
}

/// The photo of somebody with their document, which the browser sends us itself. It is too large for a form.
pub mod holding {
    use super::{App, Deserialize, Picture, Result, Serialize, change, forget, get, new_token, put};

    pub const LARGEST: usize = 8 * 1024 * 1024;
    const KIND: &str = "scan-holding";
    const JPEG: [u8; 3] = [0xff, 0xd8, 0xff];

    #[derive(Clone, Debug, Default, Serialize, Deserialize)]
    struct Holding {
        photo: Option<Picture>,
    }

    pub async fn open(app: &App, realm: &str) -> Result<String> {
        let token = new_token(realm);
        put(&app.store.get().await?, KIND, &token, &Holding::default(), app.clock.millis()).await?;
        Ok(token)
    }

    pub async fn is_known(app: &App, token: &str) -> Result<bool> {
        Ok(get::<Holding>(app, KIND, token).await?.is_some())
    }

    /// Whether it is a JPEG, whatever the browser says about it.
    pub fn is_photo(bytes: &[u8]) -> bool {
        bytes.starts_with(&JPEG)
    }

    /// Keeps a photo in place of an earlier one. False if the token does not count any more.
    pub async fn keep(app: &App, token: &str, bytes: &[u8]) -> Result<bool> {
        let photo = Picture::new(bytes);
        let kept = change(app, KIND, token, |holding: &mut Holding| {
            holding.photo = Some(photo.clone());
            Some(())
        });
        Ok(kept.await?.is_some())
    }

    /// Takes the photo, which is gone then, like the token.
    pub async fn take(app: &App, token: &str) -> Result<Option<Picture>> {
        let photo = get::<Holding>(app, KIND, token).await?.and_then(|holding| holding.photo);
        Ok(if forget(app, KIND, token).await? { photo } else { None })
    }
}

/// How often somebody has failed in one login. This is not in the notes of the login, since an old link brings old notes back.
pub mod failures {
    use super::{App, Result};

    const KIND: &str = "scan-failures";
    /// Longer than any login.
    const LIFESPAN: i64 = 24 * 60 * 60 * 1000;

    /// `login` is the id of the login.
    pub async fn count(app: &App, realm: &str, login: &str) -> Result<u32> {
        let count = app.store.get().await?.counted(realm, KIND, login, app.clock.millis()).await?;
        Ok(small(count))
    }

    /// Counts one more, and says how many there are.
    pub async fn add(app: &App, realm: &str, login: &str) -> Result<u32> {
        let now = app.clock.millis();
        Ok(small(app.store.get().await?.count(realm, KIND, login, now, now + LIFESPAN).await?))
    }

    fn small(count: i64) -> u32 {
        count.try_into().unwrap_or(u32::MAX)
    }

    pub async fn forget(app: &App, realm: &str, login: &str) -> Result<()> {
        // Counters have the realm in their key.
        app.store.get().await?.delete_ticket(realm, KIND, &format!("{realm} {login}")).await?;
        Ok(())
    }
}

/// The token leads to its realm: the scanner calls one address for all of them, which can belong to any.
fn new_token(realm: &str) -> String {
    format!("{}{realm}", random::token(32))
}

fn realm_of(token: &str) -> Option<&str> {
    token.get(RANDOM..).filter(|realm| !realm.is_empty() && token.len() < 300)
}

fn hash(secret: &str) -> String {
    hex(sha256(secret))
}

/// Today, where the server is. Nobody is that exact about the end of a passport.
pub fn today(app: &App) -> Date {
    let now = jiff::Timestamp::from_second(app.clock.now()).unwrap_or_default();
    jiff::tz::TimeZone::system().to_datetime(now).date()
}

async fn put<T: Serialize + Sync + Debug>(conn: &Conn, kind: &str, token: &str, data: &T, now: i64) -> Result<()> {
    if let Some(realm) = realm_of(token) {
        conn.insert_ticket(realm, kind, token, data, now + LIFESPAN).await?;
    }
    Ok(())
}

async fn get<T: DeserializeOwned>(app: &App, kind: &str, token: &str) -> Result<Option<T>> {
    let Some(realm) = realm_of(token) else { return Ok(None) };
    let ticket = app.store.get().await?.ticket(realm, kind, token, app.clock.millis()).await?;
    Ok(ticket.map(|ticket| ticket.data))
}

async fn forget(app: &App, kind: &str, token: &str) -> Result<bool> {
    let Some(realm) = realm_of(token) else { return Ok(false) };
    Ok(app.store.get().await?.delete_ticket(realm, kind, token).await?)
}

/// Changes what belongs to a token, and lets it live as long as a new one. `edit` says whether the change counts.
async fn change<T: Serialize + DeserializeOwned + Sync + Debug>(
    app: &App,
    kind: &str,
    token: &str,
    mut edit: impl FnMut(&mut T) -> Option<()>,
) -> Result<Option<()>> {
    let (Some(realm), now) = (realm_of(token), app.clock.millis()) else { return Ok(None) };
    // Whoever changes it at the same time puts a new row there, which the second look finds.
    for _ in 0..2 {
        let tx = app.store.begin().await?;
        let Some(mut ticket) = tx.take_ticket::<T>(realm, kind, token, now).await? else { continue };
        if edit(&mut ticket.data).is_none() {
            return Ok(None);
        }
        put(&tx, kind, token, &ticket.data, now).await?;
        tx.commit().await?;
        return Ok(Some(()));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reading::tests::{TODAY, passport};
    use serde_json::json;

    const CASE: &str = "0b9d8f3e-6a56-4c4b-9a3f-0d2f1a7b8c9d";

    fn session(policy: InjectionPolicy) -> Session {
        let order = Order { case: CASE.to_owned(), policy, document: None, wants_name: false };
        Session { order, hash: hash("s3cret"), starts: 0, outcome: None }
    }

    fn person() -> Value {
        json!({
            "message_type": "result", "status": "completed", "onprem_params": {"case_id": CASE},
            "scan": {"processing_result": {
                "liveness_check_passed": true, "presentation_attack_check_passed": true, INJECTION: true,
                "injection_attack_score": 0.98765, "image": "aGVs\nbG8=",
            }},
        })
    }

    fn outcome_of(message: &Value, policy: InjectionPolicy) -> Outcome {
        match session(policy).take(Service::Liveness, "s3cret", message, TODAY) {
            Recorded::Done(Some(end)) => end.1,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_person_passes_with_every_check() {
        let passed = outcome_of(&person(), InjectionPolicy::Required);
        assert!(passed.passed);
        assert_eq!(passed.face.unwrap().as_base64(), "aGVsbG8=");
        assert_eq!((passed.injection.as_str(), passed.injection_score.as_str()), ("true", "0.9877"));
        for (place, value) in [
            ("/scan/processing_result/liveness_check_passed", json!(false)),
            ("/scan/processing_result/liveness_check_passed", json!("true")),
            ("/scan/processing_result/presentation_attack_check_passed", json!(false)),
            ("/scan/processing_result/injection_attack_check_passed", json!(false)),
            ("/scan/processing_result/injection_attack_check_passed", json!(null)),
            ("/scan/processing_result/image", json!(" ")),
            ("/status", json!("expired")),
        ] {
            let mut message = person();
            *message.pointer_mut(place).unwrap() = value.clone();
            let outcome = outcome_of(&message, InjectionPolicy::Required);
            assert!(!outcome.passed && outcome.face.is_none(), "{place} {value}");
        }
    }

    #[test]
    fn a_realm_can_only_note_the_injection_check() {
        for (injection, others, passed) in [(false, true, true), (false, false, false), (true, true, true)] {
            let mut message = person();
            let checks = &mut message["scan"]["processing_result"];
            checks[INJECTION] = json!(injection);
            checks["liveness_check_passed"] = json!(injection);
            checks["presentation_attack_check_passed"] = json!(others);
            assert_eq!(outcome_of(&message, InjectionPolicy::Advisory).passed, passed, "{injection} {others}");
        }
        // The verdict on everything counts again as soon as that check is not the reason for it.
        let mut message = person();
        message["scan"]["processing_result"]["liveness_check_passed"] = json!(false);
        assert!(!outcome_of(&message, InjectionPolicy::Advisory).passed);
        for (value, expected) in [
            (None, InjectionPolicy::Required),
            (Some(" Advisory "), InjectionPolicy::Advisory),
            (Some("off"), InjectionPolicy::Required),
        ] {
            assert_eq!(InjectionPolicy::parse(value), expected);
        }
    }

    #[test]
    fn a_document_passes_with_its_pictures() {
        let read = |message: &Value| read_document(message["status"].as_str().unwrap(), message, TODAY);
        let passed = read(&passport()).unwrap();
        assert!(passed.passed && passed.reading.is_some());
        assert_eq!(passed.face.unwrap().as_base64(), "aGVsbG8=");
        assert_eq!(passed.document.unwrap().as_base64(), "ZnJhbWU=");
        assert_eq!(passed.sides, BTreeMap::from([("front".to_owned(), "success".to_owned())]));
        for (place, value) in [
            ("/status", json!("aborted")),
            ("/front/processing_result/status", json!("card_not_detected")),
            ("/front/processing_result/images/face_image", json!("")),
            ("/front/processing_result/images/input_image", json!(null)),
        ] {
            let mut message = passport();
            *message.pointer_mut(place).unwrap() = value;
            let outcome = read(&message).unwrap();
            assert!(!outcome.passed && outcome.reading.is_none() && outcome.document.is_none(), "{place}");
        }
        let mut message = passport();
        message["front"]["processing_result"]["images"]["input_image"] = json!("no Base64!");
        assert_eq!(read(&message), None);
    }

    #[test]
    fn only_the_scanner_is_heard() {
        let take = |secret: &str, message: &Value| {
            session(InjectionPolicy::Required).take(Service::Liveness, secret, message, TODAY)
        };
        assert!(matches!(take("other", &person()), Recorded::Unauthorized));
        for (name, value, is_expected) in [
            (
                "onprem_params",
                json!({"case_id": "other"}),
                (|it| matches!(it, Recorded::Unauthorized)) as fn(_) -> bool,
            ),
            ("onprem_params", json!({"case_id": 1}), |it| matches!(it, Recorded::Unauthorized)),
            ("onprem_params", json!({}), |it| matches!(it, Recorded::Done(Some(_)))),
            ("message_type", json!("progress"), |it| matches!(it, Recorded::Ignored)),
            ("message_type", json!("start"), |it| matches!(it, Recorded::Done(None))),
            ("status", json!(" "), |it| matches!(it, Recorded::Invalid)),
            ("status", json!(1), |it| matches!(it, Recorded::Invalid)),
            ("status", json!("pending"), |it| matches!(it, Recorded::Done(None))),
        ] {
            let mut message = person();
            message[name] = value.clone();
            assert!(is_expected(take("s3cret", &message)), "{name}={value}");
        }
        assert!(matches!(take("s3cret", &json!([])), Recorded::Invalid));
    }

    #[test]
    fn a_new_session_takes_the_place_of_the_last() {
        let mut session = session(InjectionPolicy::Required);
        session.take(Service::Liveness, "s3cret", &person(), TODAY);
        assert!(session.outcome.is_some());
        let mut start = person();
        start["message_type"] = json!("start");
        session.take(Service::Liveness, "s3cret", &start, TODAY);
        assert!(session.outcome.is_none());
    }

    #[test]
    fn scores_are_found_whatever_their_names() {
        let message = json!({"scan": {"processing_result": {
            INJECTION: 1, "other": 0.1, "bad name injection": 0.2,
            "injection": {"score": 0.3, "deep": {"er": {"yet": {"more": 0.4}}}}, "Injection_probability": 0.5,
        }}});
        let expected = [("Injection_probability", 0.5), ("injection.score", 0.3)];
        assert_eq!(scores(&message), expected.map(|(name, score)| (name.to_owned(), score)).into());
    }

    #[test]
    fn nothing_about_people_is_in_the_log() {
        let outcome = read_document("completed", &passport(), TODAY).unwrap();
        let text = format!("{outcome:?} {:?}", outcome.face);
        assert!(!text.contains("JUAN") && !text.contains("aGVsbG8"), "{text}");
    }

    #[test]
    fn a_token_leads_to_its_realm() {
        let token = new_token("a-realm");
        assert_eq!(realm_of(&token), Some("a-realm"));
        assert_eq!(realm_of(&token[..RANDOM]), None);
        assert_eq!(realm_of("é"), None);
    }
}
