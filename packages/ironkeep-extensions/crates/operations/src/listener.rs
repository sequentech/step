// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Tells the log of the platform what users and administrators do.

use crate::{
    log::Log,
    network::{self, Browser, Evidence},
    queue::{self, Queue},
    task::{AdminChange, UserEvent, envelope},
};
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{
        App, Error, Realm,
        event::{AdminEvent, Event, EventKind},
        extend::Listener,
        session::new_id,
    },
    ik_web::Web,
};
use serde_json::Value;
use std::{env, sync::LazyLock};

/// The task of the workers that writes into the log, unless the environment names another.
const TASK: &str = "enqueue_electoral_log_event";

static TASK_NAME: LazyLock<String> = LazyLock::new(|| {
    let given = env::var("ELECTORAL_LOG_TASK").unwrap_or_default();
    if given.trim().is_empty() { TASK.to_owned() } else { given.trim().to_owned() }
});

const AGENT: &str = "user-agent";
/// The country of the address, from the proxy in front of the server.
const COUNTRY: &str = "cf-ipcountry";

/// None if the settings are missing or make no sense. The log of the server says why.
static QUEUE: LazyLock<Option<Queue>> = LazyLock::new(|| match Queue::from_env() {
    Ok(queue) => Some(queue),
    Err(problem) => {
        tracing::error!(%problem, "there is no task queue: events only go into the log of the server");
        None
    }
});

/// Says at the start, and not only with the first login, that something is wrong with the queue.
pub fn start(_: &Web) {
    tokio::spawn(async {
        let Some(queue) = &*QUEUE else { return };
        if let Err(problem) = queue.check().await {
            tracing::warn!(%problem, "the task queue cannot take events yet");
        }
    });
}

pub struct ElectoralLog;

impl Listener for ElectoralLog {
    fn id(&self) -> &'static str {
        "custom-event-listener"
    }

    /// Each event has its time, so they need no order. Most of the time goes into waiting for the queue.
    fn at_once(&self) -> usize {
        64
    }

    fn headers(&self) -> &'static [&'static str] {
        &[AGENT, COUNTRY]
    }

    fn heard<'a>(&'a self, app: &'a App, realm: &'a Realm, event: &'a Event) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            note_network(app, Log::of(&realm.name), event);
            if let Some(task) = told(app, realm, event).await {
                send(&task).await;
            }
        })
    }

    fn heard_admin<'a>(&'a self, app: &'a App, realm: &'a Realm, event: &'a AdminEvent) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(task) = changed(app, realm, event).await {
                send(&task).await;
            }
        })
    }
}

/// What the log gets to know about an event. None if it is not for the log.
async fn told(app: &App, realm: &Realm, event: &Event) -> Option<Value> {
    let log = Log::of(&realm.name);
    let told = UserEvent {
        kind: event.kind.name(event.error.is_some()),
        error: event.error.as_deref(),
        client: event.client.as_deref(),
        user: event.user.as_deref(),
        username: None,
        time: event.at,
        details: &event.details,
    };
    if !told.is_for(log) {
        return None;
    }
    let username = username(app, &realm.id, event.user.as_deref()).await;
    Some(UserEvent { username: username.as_deref(), ..told }.task(log))
}

/// The same for what an administrator has changed.
async fn changed(app: &App, realm: &Realm, event: &AdminEvent) -> Option<Value> {
    let log = Log::of(&realm.name);
    if log == Log::Nobody {
        return None;
    }
    let actor = &event.actor;
    let username = username(app, &actor.realm, Some(&actor.user)).await;
    let client = known(app.client_by_id(&actor.realm, &actor.client).await, "the client of an administrator");
    let home = known(app.realm_by_id(&actor.realm).await, "the realm of an administrator");
    let change = AdminChange {
        operation: event.operation.as_str(),
        resource: event.resource,
        path: &event.path,
        representation: event.representation.clone().filter(|_| realm.settings.events.admin_details),
        error: None,
        user: Some(&actor.user),
        username: username.as_deref(),
        // Something is known about who is gone by now too: the id.
        client: Some(client.as_ref().map_or(actor.client.as_str(), |client| &client.client_id)),
        realm: Some(home.as_ref().map_or(actor.realm.as_str(), |realm| &realm.name)),
        time: event.at,
    };
    Some(change.task(log))
}

/// The log must not have it, so it goes another way.
fn note_network(app: &App, log: Log<'_>, event: &Event) {
    if event.kind != EventKind::Login || event.error.is_some() {
        return;
    }
    let header = |name: &str| event.headers.get(name).map(String::as_str);
    let browser = Browser { agent: header(AGENT), country: header(COUNTRY) };
    let user = event.user.as_deref().unwrap_or_default();
    if let Some(evidence) = Evidence::of(log, user, new_id(), event.at, event.ip, browser) {
        network::note(app, evidence);
    }
}

/// The name of an account, if there is one with this id.
async fn username(app: &App, realm: &str, user: Option<&str>) -> Option<String> {
    let user = user?;
    let find = async { Ok(app.store.get().await?.user(realm, user).await?) };
    known(find.await, "the name of a user").map(|user| user.username)
}

/// The event counts more than what else could be said about it.
fn known<T>(found: Result<Option<T>, Error>, what: &str) -> Option<T> {
    found.unwrap_or_else(|error| {
        tracing::warn!(%error, "{what} is missing in an event for the task queue");
        None
    })
}

async fn send(task: &Value) {
    let message = envelope(&new_id(), &TASK_NAME, task);
    match &*QUEUE {
        Some(queue) => queue.deliver(&message).await,
        None => queue::lose(&message, "there is no task queue"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ik_testkit::TestApp;
    use ironkeep::{
        ik_core::event::{Actor, Operation},
        ik_model::Map,
        ik_store::{AdminEventFilter, EventFilter, Page},
    };
    use serde_json::json;
    use std::net::{IpAddr, Ipv4Addr};

    const TENANT: &str = "tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
    const EVENT: &str = "tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5-event-6f1c3a6e-2a61-4d6b-9a52-3f0f8a3c2b10";
    const USER: &str = "0b9f6c5e-7d3a-4a1e-8c2f-5e4d3c2b1a09";
    const PLACE: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7));

    async fn app(realm: &str) -> TestApp {
        ironkeep::install(vec![crate::EXTENSION]);
        let app = TestApp::new().await;
        app.create(json!({
            "realm": realm, "enabled": true, "eventsEnabled": true, "adminEventsEnabled": true,
            "adminEventsDetailsEnabled": true, "eventsListeners": ["custom-event-listener"],
            "users": [{ "id": USER, "username": "ada", "enabled": true }],
        }))
        .await;
        app
    }

    fn login() -> Event {
        let event = Event::new(EventKind::Login, PLACE).user(USER).client("voting-portal");
        event
            .detail("auth_method", "openid-connect")
            .detail("redirect_uri", "https://vote.example.org/")
            .detail("ip_address", "192.0.2.7")
    }

    #[tokio::test]
    async fn the_log_of_an_election_event_knows_who_and_the_server_does_not_know_from_where() {
        let app = app(EVENT).await;
        let realm = app.load(EVENT).await;
        let task = told(&app, &realm, &login()).await.unwrap();
        let input = &task[1]["input"];
        assert_eq!((&input["user_id"], &input["username"]), (&json!(USER), &json!("ada")));
        assert_eq!(input["details"]["details"], json!({ "redirect_uri": "https://vote.example.org/" }));
        assert!(!task.to_string().contains("192.0.2.7"), "{task}");

        app.record(&realm, login()).await;
        app.flush_events().await;
        let conn = app.store.get().await.unwrap();
        let kept = conn.events(&realm.id, &EventFilter::default(), Page::ALL).await.unwrap();
        let details = kept[0].details.as_ref().map(|details| &details.0);
        assert_eq!((&kept[0].ip, details), (&None, Some(&Map::from([("auth_method", "openid-connect")].map(own)))));
    }

    fn own((name, value): (&str, &str)) -> (String, String) {
        (name.to_owned(), value.to_owned())
    }

    #[tokio::test]
    async fn the_log_of_a_tenant_knows_what_administrators_change() {
        let app = app(TENANT).await;
        let realm = app.load(TENANT).await;
        let actor =
            Actor { realm: realm.id.clone(), client: "gone".to_owned(), user: USER.to_owned(), ip: Some(PLACE) };
        let event = || AdminEvent {
            operation: Operation::Create,
            resource: "USER",
            path: "users/1".to_owned(),
            actor: actor.clone(),
            representation: Some(json!({ "username": "bob", "credentials": [{ "value": "hunter2" }] })),
            details: Map::new(),
            at: 5,
        };
        let task = changed(&app, &realm, &event()).await.unwrap();
        let change = &task[1]["input"]["admin_event"];
        let wanted = json!({ "user_id": USER, "username": "ada", "client_id": "gone", "realm": TENANT });
        assert_eq!((&change["actor"], &change["representation"]["username"]), (&wanted, &json!("bob")));
        assert!(!task.to_string().contains("hunter2"), "{task}");

        // Only election events are discreet.
        app.record_admin(&realm, event()).await.unwrap();
        let conn = app.store.get().await.unwrap();
        let kept = conn.admin_events(&realm.id, &AdminEventFilter::default(), Page::ALL).await.unwrap();
        assert_eq!(kept[0].auth_ip.as_deref(), Some("192.0.2.7"));
    }

    #[tokio::test]
    async fn other_realms_have_no_log() {
        let app = app("shop").await;
        assert_eq!(told(&app, &*app.load("shop").await, &login()).await, None);
    }
}
