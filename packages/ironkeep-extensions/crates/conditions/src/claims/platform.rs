// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The elections of an election event and of its areas, as Hasura knows them.

use super::kept::Kept;
use ironkeep::ik_core::App;
use sequent_common::{
    realm_name::EventRealm,
    remote::{Answer, Failure, exchange},
    service::{Account, NoToken, ServiceTokens},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    env,
    sync::{Arc, LazyLock},
    time::Duration,
};

/// For the token and the question. People wait for it.
const TIMEOUT: Duration = Duration::from_secs(8);
/// The same for the areas, of which an event can have thousands. The question goes on when people have stopped waiting for
/// it, so that the next ones have the answer.
const TIMEOUT_OF_AREAS: Duration = Duration::from_secs(30);
/// Bytes. An event can have thousands of areas.
const LARGEST: usize = 32 << 20;

/// The ids of the elections by the name that the attributes of voters have: the external id, or the id if there is none.
pub(super) type Names = BTreeMap<String, String>;
/// The ids of the elections by the id of the area, one for each contest.
pub(super) type Areas = HashMap<String, Vec<String>>;

pub(super) static PLATFORM: LazyLock<Platform> = LazyLock::new(|| {
    let read = |name: &str| env::var(name).ok().filter(|value| !value.trim().is_empty());
    let asker =
        Asker { endpoint: read("HASURA_ENDPOINT"), tokens: ServiceTokens::new(Account::from_environment(read)) };
    Platform { asker: Arc::new(asker), elections: Kept::default(), areas: Kept::default() }
});

/// What Hasura has said about the realms of election events.
pub(super) struct Platform {
    asker: Arc<Asker>,
    elections: Kept<Names>,
    areas: Kept<Areas>,
}

struct Asker {
    endpoint: Option<String>,
    tokens: ServiceTokens,
}

#[derive(Debug, thiserror::Error)]
enum Problem {
    #[error("HASURA_ENDPOINT is not set")]
    NotConfigured,
    #[error("the realm is not one of an election event")]
    NoEvent,
    #[error(transparent)]
    Token(#[from] NoToken),
    #[error(transparent)]
    Failed(#[from] Failure),
    #[error("Hasura answers with status {0}")]
    Refused(u16),
    #[error("Hasura gives an answer that nobody can read")]
    Unreadable,
}

impl Platform {
    /// What is known about the elections of a realm, after [`Self::read_elections`].
    pub(super) fn elections(&self, realm: &str) -> Option<Arc<Names>> {
        self.elections.get(realm)
    }

    pub(super) fn areas(&self, realm: &str) -> Option<Arc<Areas>> {
        self.areas.get(realm)
    }

    pub(super) async fn read_elections(&self, app: &App, realm: &str) {
        let ask = Asker::rows::<Election>(Arc::clone(&self.asker), app.clone(), realm.to_owned(), ELECTIONS);
        let realm_name = realm.to_owned();
        self.elections.refresh(app, realm, async move { Ok::<_, Problem>(names(&realm_name, ask.await?)) }).await;
    }

    pub(super) async fn read_areas(&self, app: &App, realm: &str) {
        let ask = Asker::rows::<AreaContest>(Arc::clone(&self.asker), app.clone(), realm.to_owned(), AREAS);
        let answer = self.areas.refresh(app, realm, async move { Ok::<_, Problem>(by_area(ask.await?)) });
        // Whoever comes too early has no answer, as if there was none.
        let _ = tokio::time::timeout(TIMEOUT, answer).await;
    }
}

/// A question about the rows of one table that belong to an event.
#[derive(Clone, Copy)]
struct Question {
    table: &'static str,
    text: &'static str,
    timeout: Duration,
}

const ELECTIONS: Question = Question {
    table: "sequent_backend_election",
    text: "query GetAllElectionsFromEvent($event: uuid!, $tenant: uuid!) {
  sequent_backend_election(where: {election_event_id: {_eq: $event}, tenant_id: {_eq: $tenant}}) { id external_id }
}",
    timeout: TIMEOUT,
};
const AREAS: Question = Question {
    table: "sequent_backend_area_contest",
    text: "query GetElectionsByArea($event: uuid!, $tenant: uuid!) {
  sequent_backend_area_contest(where: {election_event_id: {_eq: $event}, tenant_id: {_eq: $tenant}}) {
    area_id contest { election_id }
  }
}",
    timeout: TIMEOUT_OF_AREAS,
};

#[derive(Deserialize)]
struct Election {
    id: String,
    external_id: Option<String>,
}

#[derive(Deserialize)]
struct AreaContest {
    area_id: Option<String>,
    contest: Option<Contest>,
}

#[derive(Deserialize)]
struct Contest {
    election_id: Option<String>,
}

impl Asker {
    async fn rows<T: DeserializeOwned>(
        self: Arc<Self>,
        app: App,
        realm: String,
        ask: Question,
    ) -> Result<Vec<T>, Problem> {
        let answer = tokio::time::timeout(ask.timeout, self.answer(&app, &realm, ask)).await;
        let answer = answer.map_err(|_| Failure::TimedOut)??;
        if answer.status != 200 {
            return Err(Problem::Refused(answer.status));
        }
        let mut answer: Value = answer.json().ok_or(Problem::Unreadable)?;
        let rows = answer.get_mut("data").and_then(|data| data.get_mut(ask.table)).map(Value::take);
        serde_json::from_value(rows.ok_or(Problem::Unreadable)?).map_err(|_| Problem::Unreadable)
    }

    async fn answer(&self, app: &App, realm: &str, ask: Question) -> Result<Answer, Problem> {
        let endpoint = self.endpoint.as_deref().ok_or(Problem::NotConfigured)?;
        let EventRealm { tenant, event } = EventRealm::parse(realm).ok_or(Problem::NoEvent)?;
        let token = self.tokens.token(app, &format!("tenant-{tenant}")).await?;
        let body = json!({"query": ask.text, "variables": {"event": event, "tenant": tenant}}).to_string();
        let request = app.http.post(endpoint).bearer_auth(token.expose()).header("content-type", "application/json");
        // Otherwise the server has a shorter limit for all that it asks.
        Ok(exchange(request.body(body).timeout(ask.timeout), LARGEST).await?)
    }
}

fn names(realm: &str, elections: Vec<Election>) -> Names {
    let mut names = Names::new();
    for Election { id, external_id } in elections {
        let name = external_id.filter(|name| !name.is_empty()).unwrap_or_else(|| id.clone());
        if let Some(other) = names.insert(name.clone(), id.clone()) {
            tracing::warn!(
                realm,
                name,
                other,
                id,
                "two elections have the same external id: voters get only the second"
            );
        }
    }
    names
}

fn by_area(contests: Vec<AreaContest>) -> Areas {
    let mut areas = Areas::new();
    for AreaContest { area_id, contest } in contests {
        if let (Some(area), Some(election)) = (area_id, contest.and_then(|contest| contest.election_id)) {
            areas.entry(area).or_default().push(election);
        }
    }
    areas
}
