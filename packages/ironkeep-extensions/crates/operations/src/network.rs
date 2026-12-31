// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! From where voters log in, for election events whose rules want it for the investigation of fraud. It goes to a store of
//! its own, encrypted and with few readers, and never into the log. Nothing in this file writes down where somebody was:
//! neither messages nor errors have more than a count or a status.

use crate::log::{Log, is_uuid};
use ironkeep::ik_core::App;
use sequent_common::{
    remote::{Failure, exchange},
    service::{Account, NoToken, ServiceTokens},
};
use serde::{Deserialize, Serialize};
use std::{
    env, fmt,
    net::IpAddr,
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::{sync::Semaphore, time::sleep};
use url::Url;

/// Logins that are on their way or wait for another attempt. More are dropped.
const PLACES: usize = 1024;
/// Requests at the same time.
const AT_ONCE: usize = 4;
const ATTEMPTS: u32 = 6;
/// Before the second attempt. It doubles each time.
const FIRST_PAUSE: Duration = Duration::from_secs(1);
const TIMEOUT: Duration = Duration::from_secs(10);
const POLICY_TIMEOUT: Duration = Duration::from_secs(2);
/// Bytes of an answer.
const LARGEST: usize = 64 << 10;
/// Bytes of the name that a browser gives itself. A longer one is no browser.
const LONGEST_AGENT: usize = 1024;
/// The rule of an election event that allows this at all.
const WANTED: &str = "forensic-store";

/// One login. The names are those of the receiver.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Evidence {
    tenant_id: String,
    election_event_id: String,
    voter_id: String,
    /// The same for each attempt, so that the receiver keeps it once.
    delivery_id: String,
    occurred_at_ms: i64,
    ip: String,
    country: Option<String>,
    user_agent: Option<String>,
}

/// Says nothing about the voter.
impl fmt::Debug for Evidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Evidence")
    }
}

/// What a request says about the browser.
#[derive(Clone, Copy, Debug, Default)]
pub struct Browser<'a> {
    pub agent: Option<&'a str>,
    /// Two letters, from the proxy in front of the server.
    pub country: Option<&'a str>,
}

impl Evidence {
    /// None if this is no login of a voter in an election event, or nobody knows where it came from.
    pub fn of(
        log: Log<'_>,
        user: &str,
        id: String,
        time: i64,
        ip: Option<IpAddr>,
        browser: Browser<'_>,
    ) -> Option<Self> {
        let Log::Election { tenant, event } = log else { return None };
        if ![tenant, event, user].into_iter().all(is_uuid) {
            return None;
        }
        let is_country = |text: &&str| text.len() == 2 && text.bytes().all(|byte| byte.is_ascii_alphabetic());
        let agent = browser.agent.filter(|agent| !agent.trim().is_empty() && agent.len() <= LONGEST_AGENT);
        Some(Self {
            tenant_id: tenant.to_owned(),
            election_event_id: event.to_owned(),
            voter_id: user.to_owned(),
            delivery_id: id,
            occurred_at_ms: time,
            ip: ip?.to_canonical().to_string(),
            country: browser.country.filter(is_country).map(str::to_owned),
            user_agent: agent.map(str::to_owned),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
enum Problem {
    #[error("{0}")]
    Token(#[from] NoToken),
    #[error("{0}")]
    NoAnswer(#[from] Failure),
    #[error("the answer has the status {0}")]
    Status(u16),
}

impl Problem {
    /// Whether another attempt could go better.
    fn may_pass(self) -> bool {
        match self {
            Self::NoAnswer(_) | Self::Token(NoToken::NoAnswer(_)) => true,
            Self::Status(status) | Self::Token(NoToken::Refused(status)) => status == 429 || status >= 500,
            Self::Token(NoToken::NotConfigured | NoToken::Unreadable) => false,
        }
    }
}

#[derive(Deserialize)]
struct Policy {
    network_data_policy: Option<String>,
}

/// Brings logins to the store.
pub struct Sender {
    /// Without a slash at the end.
    base: String,
    tokens: ServiceTokens,
    places: Arc<Semaphore>,
    turns: Semaphore,
    first_pause: Duration,
}

/// None if this installation has no such store.
static SENDER: LazyLock<Option<Sender>> = LazyLock::new(|| {
    let read = |name: &str| env::var(name).ok();
    let domain = read("HARVEST_DOMAIN").filter(|domain| !domain.trim().is_empty())?;
    let Some(base) = origin(&domain) else {
        tracing::error!("HARVEST_DOMAIN is not the address of a server: no login goes to the store for investigations");
        return None;
    };
    Some(Sender::new(base, Account::from_environment(read), FIRST_PAUSE))
});

/// Only the address of a server, without anything else that would end up in requests.
fn origin(domain: &str) -> Option<String> {
    let domain = domain.trim();
    let address = if domain.contains("://") { domain.to_owned() } else { format!("http://{domain}") };
    let url = Url::parse(&address).ok()?;
    let is_bare = url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.path() == "/";
    let is_web = matches!(url.scheme(), "http" | "https") && url.host().is_some();
    (is_bare && is_web).then(|| url.as_str().trim_end_matches('/').to_owned())
}

/// Sends a login on its way. Never waits.
pub fn note(app: &App, evidence: Evidence) {
    if let Some(sender) = &*SENDER {
        sender.take(app, evidence);
    }
}

impl Sender {
    fn new(base: String, account: Option<Account>, first_pause: Duration) -> Self {
        let (tokens, places) = (ServiceTokens::new(account), Arc::new(Semaphore::new(PLACES)));
        Self { base, tokens, places, turns: Semaphore::new(AT_ONCE), first_pause }
    }

    fn take(&'static self, app: &App, evidence: Evidence) {
        let Ok(place) = Arc::clone(&self.places).try_acquire_owned() else {
            tracing::warn!("a login does not go to the store for investigations: too many are waiting");
            return;
        };
        let app = app.clone();
        tokio::spawn(async move {
            self.deliver(&app, &evidence).await;
            drop(place);
        });
    }

    async fn deliver(&self, app: &App, evidence: &Evidence) {
        let mut pause = self.first_pause;
        for attempt in 1..=ATTEMPTS {
            let sent = {
                let _turn = self.turns.acquire().await;
                self.send(app, evidence).await
            };
            let Err(problem) = sent else { return };
            if !problem.may_pass() || attempt == ATTEMPTS {
                tracing::warn!(%problem, attempt, "a login did not reach the store for investigations");
                return;
            }
            sleep(pause).await;
            pause *= 2;
        }
    }

    /// The rule is asked for each time: it may have changed since the login.
    async fn send(&self, app: &App, evidence: &Evidence) -> Result<(), Problem> {
        let token = self.tokens.token(app, &format!("tenant-{}", evidence.tenant_id)).await?;
        let place = format!("{}/privacy/sign-in-network", self.base);
        // Both are UUIDs.
        let (tenant, event) = (&evidence.tenant_id, &evidence.election_event_id);
        let rule = app.http.get(format!("{place}/policy?tenant_id={tenant}&election_event_id={event}"));
        let answer = exchange(rule.timeout(POLICY_TIMEOUT).bearer_auth(token.expose()), LARGEST).await?;
        if answer.status != 200 {
            return Err(Problem::Status(answer.status));
        }
        let rule = answer.json::<Policy>().and_then(|policy| policy.network_data_policy);
        if rule.as_deref() != Some(WANTED) {
            return Ok(());
        }
        let request = app.http.post(place).timeout(TIMEOUT).bearer_auth(token.expose()).json(evidence);
        match exchange(request, LARGEST).await?.status {
            204 => Ok(()),
            status => Err(Problem::Status(status)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Json, Router,
        extract::{RawQuery, State},
        http::{HeaderMap, StatusCode},
        routing::{get, post},
    };
    use ik_testkit::TestApp;
    use ironkeep::ik_crypto::Secret;
    use serde_json::{Value, json};
    use std::{collections::VecDeque, sync::Mutex};

    const T: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
    const E: &str = "6f1c3a6e-2a61-4d6b-9a52-3f0f8a3c2b10";
    const U: &str = "0b9f6c5e-7d3a-4a1e-8c2f-5e4d3c2b1a09";
    const LOG: Log<'static> = Log::Election { tenant: T, event: E };
    const IP: Option<IpAddr> = Some(IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 7)));

    fn evidence(agent: Option<&str>, country: Option<&str>) -> Evidence {
        Evidence::of(LOG, U, "d".to_owned(), 5, IP, Browser { agent, country }).unwrap()
    }

    #[test]
    fn what_is_known_about_a_login() {
        let wanted = json!({
            "tenant_id": T, "election_event_id": E, "voter_id": U, "delivery_id": "d", "occurred_at_ms": 5,
            "ip": "192.0.2.7", "country": "PH", "user_agent": "Firefox",
        });
        assert_eq!(json!(evidence(Some("Firefox"), Some("PH"))), wanted);
        assert_eq!(evidence(Some(&"x".repeat(1025)), Some("PHL")), evidence(Some(" "), Some("1x")));
        assert_eq!(evidence(None, None).user_agent, None);
        assert_eq!(format!("{:?}", evidence(Some("Firefox"), None)), "Evidence");

        let of = |log, user, ip| Evidence::of(log, user, String::new(), 5, ip, Browser::default());
        assert_eq!(of(Log::Tenant(T), U, IP), None);
        assert_eq!(of(Log::Election { tenant: T, event: "x" }, U, IP), None);
        assert_eq!(of(LOG, "x", IP), None);
        assert_eq!(of(LOG, U, None), None);
    }

    #[test]
    fn addresses_of_the_store() {
        let good = [("harvest:8400", "http://harvest:8400"), ("https://h.example/", "https://h.example")];
        for (domain, wanted) in good {
            assert_eq!(origin(domain).as_deref(), Some(wanted));
        }
        for domain in ["http://a@h", "http://h/path", "http://h?q", "http://h#f", "ftp://h", "http://"] {
            assert_eq!(origin(domain), None, "{domain}");
        }
    }

    /// The store and the server for its tokens. It answers with one status after the other, then with 204.
    #[derive(Clone, Default)]
    struct Store {
        rule: Arc<Mutex<Value>>,
        statuses: Arc<Mutex<VecDeque<u16>>>,
        got: Arc<Mutex<Vec<Value>>>,
    }

    async fn token(body: String) -> Json<Value> {
        assert!(body.contains("client_id=api") && body.contains("client_secret=hidden"), "{body}");
        Json(json!({ "access_token": "t", "expires_in": 60 }))
    }

    async fn rule(State(store): State<Store>, RawQuery(query): RawQuery, headers: HeaderMap) -> Json<Value> {
        assert_eq!(query, Some(format!("tenant_id={T}&election_event_id={E}")));
        assert_eq!(headers["authorization"], "Bearer t");
        Json(store.rule.lock().unwrap().clone())
    }

    async fn keep(State(store): State<Store>, Json(body): Json<Value>) -> StatusCode {
        store.got.lock().unwrap().push(body);
        let status = store.statuses.lock().unwrap().pop_front().unwrap_or(204);
        StatusCode::from_u16(status).unwrap()
    }

    /// Delivers one login, and says how often it arrived.
    async fn arrivals(app: &TestApp, policy: &str, statuses: &[u16]) -> usize {
        let store = Store::default();
        *store.rule.lock().unwrap() = json!({ "network_data_policy": policy });
        store.statuses.lock().unwrap().extend(statuses);
        let router = Router::new()
            .route(&format!("/realms/tenant-{T}/protocol/openid-connect/token"), post(token))
            .route("/privacy/sign-in-network/policy", get(rule))
            .route("/privacy/sign-in-network", post(keep))
            .with_state(store.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await });
        let account = Account { base: base.clone(), client_id: "api".to_owned(), secret: Secret::new("hidden") };
        let sender = Sender::new(base, Some(account), Duration::from_millis(1));
        sender.deliver(app, &evidence(None, None)).await;
        let got = store.got.lock().unwrap();
        assert!(got.iter().all(|body| *body == json!(evidence(None, None))));
        got.len()
    }

    #[tokio::test]
    async fn logins_go_to_the_store_if_the_event_wants_it() {
        let app = TestApp::new().await;
        assert_eq!(arrivals(&app, WANTED, &[]).await, 1);
        assert_eq!(arrivals(&app, "none", &[]).await, 0);
        // What may pass is tried again, and what does not is given up.
        assert_eq!(arrivals(&app, WANTED, &[503, 429]).await, 3);
        assert_eq!(arrivals(&app, WANTED, &[400]).await, 1);
        assert_eq!(arrivals(&app, WANTED, &[500; 9]).await, 6);
    }
}
