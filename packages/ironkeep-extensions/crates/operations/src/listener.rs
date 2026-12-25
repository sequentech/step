// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Tells the log of the platform what users and administrators do.

use crate::{
    log::Log,
    network::{self, Browser, Evidence},
    queue::{self, Policy, Problem, Queue},
    task::{AdminChange, UserEvent, envelope},
};
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{
        App, Error, Realm,
        event::{AdminEvent, Event, EventKind},
        extend::{Listener, News, Note, Refusal},
        session::new_id,
    },
    ik_web::Web,
};
use sequent_messaging::contacts::is_contact;
use serde_json::Value;
use std::{
    borrow::Cow,
    env,
    sync::{LazyLock, OnceLock},
};

/// The task of the workers that writes into the log, unless the environment names another.
const TASK: &str = "enqueue_electoral_log_event";

static TASK_NAME: LazyLock<String> = LazyLock::new(|| {
    let given = env::var("ELECTORAL_LOG_TASK").unwrap_or_default();
    if given.trim().is_empty() { TASK.to_owned() } else { given.trim().to_owned() }
});

const AGENT: &str = "user-agent";
/// The country of the address, from the proxy in front of the server.
const COUNTRY: &str = "cf-ipcountry";

/// So many events can wait for the queue, about 1 KB each. Afterwards requests that cause new ones fail.
const MOST: u32 = 500_000;

static POLICY: LazyLock<Result<Policy, Problem>> = LazyLock::new(Policy::from_env);
static QUEUE: OnceLock<Result<Queue, Problem>> = OnceLock::new();

fn queue() -> &'static Result<Queue, Problem> {
    QUEUE.get_or_init(Queue::from_env)
}

/// The server does not start if a realm wants its events in the log of the platform, and the settings for that are missing or
/// make no sense.
pub fn check(web: &Web) -> BoxFuture<'_, Result<(), String>> {
    Box::pin(async {
        let Some(problem) = POLICY.as_ref().err().or(queue().as_ref().err()) else { return Ok(()) };
        let realms = async { web.store.get().await?.realms_that_tell(ID, 1).await };
        match realms.await.map_err(|error| error.to_string())?.first() {
            Some(realm) => Err(format!("{problem}, and the realm {realm} has the listener {ID}")),
            None => Ok(()),
        }
    })
}

/// Says at the start, and not only with the first login, that something is wrong with the queue.
pub fn start(_: &Web) {
    tokio::spawn(async {
        let problem = match queue() {
            Ok(queue) => queue.check().await.err().map(|problem| problem.to_string()),
            Err(problem) => Some(problem.to_string()),
        };
        if let Some(problem) = problem {
            tracing::warn!(problem, "the task queue cannot take events yet");
        }
    });
}

const ID: &str = "custom-event-listener";

pub struct ElectoralLog;

impl Listener for ElectoralLog {
    fn id(&self) -> &'static str {
        ID
    }

    /// What it hears here may come in any order. Most of the time goes into waiting for the queue.
    fn at_once(&self) -> usize {
        64
    }

    fn headers(&self) -> &'static [&'static str] {
        &[AGENT, COUNTRY]
    }

    fn heard<'a>(&'a self, app: &'a App, realm: &'a Realm, event: &'a Event) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            note_network(app, Log::of(&realm.name), event);
            if !self.insists() {
                try_to_send(told(app, realm, event).await).await;
            }
        })
    }

    fn heard_admin<'a>(&'a self, app: &'a App, realm: &'a Realm, event: &'a AdminEvent) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if !self.insists() {
                try_to_send(changed(app, realm, event).await).await;
            }
        })
    }

    fn insists(&self) -> bool {
        !matches!(&*POLICY, Ok(Policy::LogAndContinue))
    }

    fn note<'a>(
        &'a self,
        app: &'a App,
        realm: &'a Realm,
        news: News<'a>,
    ) -> BoxFuture<'a, Result<Option<String>, Error>> {
        Box::pin(async move {
            let task = match news {
                News::User(event) => told(app, realm, event).await,
                News::Admin(event) => changed(app, realm, event).await,
            };
            Ok(task.map(|task| task.to_string()))
        })
    }

    fn take<'a>(&'a self, _: &'a App, _: &'a Realm, notes: &'a [Note]) -> BoxFuture<'a, Result<(), Refusal>> {
        Box::pin(take(notes))
    }

    /// The queue is the same for all realms, and the event names the election.
    fn take_late<'a>(&'a self, app: &'a App, _: &'a str, notes: &'a [Note]) -> BoxFuture<'a, Result<(), Refusal>> {
        let _ = app;
        Box::pin(take(notes))
    }

    /// The task, but not how to reach somebody.
    fn loggable(&self, note: &str) -> Option<String> {
        let mut task = serde_json::from_str(note).ok()?;
        leave_out_contacts(&mut task);
        Some(task.to_string())
    }

    fn most(&self) -> u32 {
        MOST
    }
}

async fn take(notes: &[Note]) -> Result<(), Refusal> {
    // It waits until somebody starts the server with other settings.
    let queue = queue().as_ref().map_err(|problem| Refusal::Away(problem.to_string()))?;
    put(queue, notes).await
}

fn leave_out_contacts(value: &mut Value) {
    let is_one = |name: &str, value: &Value| is_contact(name, value.as_str().unwrap_or_default());
    match value {
        Value::Object(members) => {
            members.retain(|name, value| !is_one(name, value));
            members.values_mut().for_each(leave_out_contacts);
        }
        Value::Array(list) => {
            list.retain(|value| !is_one("", value));
            list.iter_mut().for_each(leave_out_contacts);
        }
        _ => {}
    }
}

/// Whoever reads the queue knows by the id if a message came twice.
async fn put(queue: &Queue, notes: &[Note]) -> Result<(), Refusal> {
    let messages: Vec<_> = notes.iter().map(|note| envelope(&note.id, &TASK_NAME, &note.text)).collect();
    queue.send(&messages).await.map_err(|problem| {
        let refusal = if problem.is_about_messages() { Refusal::Bad } else { Refusal::Away };
        refusal(problem.to_string())
    })
}

/// What the log gets to know about an event. None if it is not for the log.
async fn told(app: &App, realm: &Realm, event: &Event) -> Option<Value> {
    let log = Log::of(&realm.name);
    let mut details = Cow::Borrowed(&event.details);
    // How to reach somebody is not for the log, whoever has written the form.
    if event.kind == EventKind::Register {
        details.to_mut().retain(|name, value| !is_contact(name, value));
    }
    let told = UserEvent {
        kind: event.kind.name(event.error.is_some()),
        error: event.error.as_deref(),
        client: event.client.as_deref(),
        user: event.user.as_deref(),
        username: None,
        time: event.at,
        details: &details,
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

async fn try_to_send(task: Option<Value>) {
    let Some(task) = task else { return };
    let message = envelope(&new_id(), &TASK_NAME, &task.to_string());
    match queue() {
        Ok(queue) => queue.try_to_send(message).await,
        Err(problem) => queue::lose(&message, &problem.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ik_testkit::{Log as ServerLog, TestApp};
    use ironkeep::{
        ik_core::event::{self, Actor, Operation},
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

    /// What a person does who asks for something, and what they get to know.
    async fn request(app: &App, realm: &Realm, event: Event) -> bool {
        event::answering(Map::new(), app.record(realm, event)).await.is_ok()
    }

    #[tokio::test]
    async fn events_wait_for_the_queue_and_arrive_in_their_order() {
        let (tasks, settings) = queue::tests::database("dev").await;
        QUEUE.set(Queue::new(settings)).ok().unwrap();
        let app = app(EVENT).await;
        let realm = app.load(EVENT).await;
        tasks.set_read_only(true).await;
        assert!(request(&app, &realm, login().detail("number", "0")).await);
        app.serve_outbox().await.unwrap();
        // The server ends, and another one goes on. The queue is still away.
        let other = app.node().await;
        assert!(request(&other, &realm, login().detail("number", "1")).await);
        // No queue takes this one.
        let poison = "with new as (insert into outbox (listener, realm_id, id, created_at, body) \
                      select listener, realm_id, 'poison', 0, '' from outbox limit 1 returning 1) select count(*) from new";
        assert_eq!(app.database.number(poison).await, 1);
        assert!(request(&other, &realm, login().detail("number", "2")).await);
        tasks.set_read_only(false).await;
        other.clock.advance(5);
        other.serve_outbox().await.unwrap();
        let sent = "select count(distinct message #>> '{headers,id}') from pgmq.sent where \
                    convert_from(decode(message ->> 'body', 'base64'), 'UTF8')::jsonb \
                    #>> '{1,input,details,details,number}' = (place - (select min(place) from pgmq.sent))::text";
        // Those that were taken back have used up numbers, but the order is that of the requests.
        assert_eq!(tasks.number("select count(*) from pgmq.sent").await, 3);
        assert_eq!(tasks.number(sent).await, 3);
        assert_eq!(app.database.number("select count(*) from outbox where tries = 1 and id = 'poison'").await, 1);
        assert_eq!(app.database.number("select count(*) from outbox").await, 1);
    }

    #[tokio::test]
    async fn events_of_a_deleted_election_arrive_too() {
        let (tasks, settings) = queue::tests::database("dev").await;
        QUEUE.set(Queue::new(settings)).ok().unwrap();
        let app = app(EVENT).await;
        assert!(request(&app, &*app.load(EVENT).await, login()).await);
        assert!(app.delete_realm(EVENT).await.unwrap());
        app.serve_outbox().await.unwrap();
        assert_eq!(tasks.number("select count(*) from pgmq.sent").await, 1);
        assert_eq!(app.database.number("select count(*) from outbox").await, 0);
    }

    #[test]
    fn the_log_of_the_server_gets_no_contacts() {
        let task = json!([[], { "input": {
            "user_id": USER, "username": "ada@example.org", "message_type": "UPDATE_EMAIL",
            "details": { "client_id": "voting-portal", "details": {
                "previous_email": "ada@example.org", "updated_email": "bob@example.org", "context": "UPDATE_PROFILE",
            } },
            "admin_event": { "representation": { "attributes": {
                "phones": ["600111222"], "notes": ["call +34600111222", "tall"],
            } } },
        } }]);
        let wanted = json!([[], { "input": {
            "user_id": USER, "message_type": "UPDATE_EMAIL",
            "details": { "client_id": "voting-portal", "details": { "context": "UPDATE_PROFILE" } },
            "admin_event": { "representation": { "attributes": { "notes": ["tall"] } } },
        } }]);
        assert_eq!(ElectoralLog.loggable(&task.to_string()), Some(wanted.to_string()));
        assert_eq!(ElectoralLog.loggable("ada@example.org"), None);
    }

    #[tokio::test]
    async fn a_request_fails_if_its_event_cannot_be_written_down() {
        let log = ServerLog::start();
        let app = app(EVENT).await;
        let realm = app.load(EVENT).await;
        app.database.set_read_only(true).await;
        let changed = Event::new(EventKind::UpdateEmail, PLACE).user(USER).detail("updated_email", "ada@example.org");
        assert!(!request(&app, &realm, changed).await);
        let text = log.text();
        assert!(text.contains(USER) && text.contains("UPDATE_EMAIL") && !text.contains("example.org"), "{text}");
        app.database.set_read_only(false).await;
        // This has ended the connections of the server, which notices it a moment later.
        let mut tries = 0;
        while !request(&app, &realm, login()).await {
            tries += 1;
            assert!(tries < 100, "the database is back");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        // Without settings it waits.
        app.serve_outbox().await.unwrap();
        assert_eq!(app.database.number("select count(*) from outbox").await, 1);
        let text = "select count(*) from outbox where body like '%192.0.2.7%'";
        assert_eq!(app.database.number(text).await, 0, "nobody writes down from where somebody comes");
    }

    #[tokio::test]
    async fn a_realm_with_the_listener_needs_the_settings_of_the_queue() {
        let app = app("shop").await;
        let web = Web::new(app.clone(), ironkeep::ik_web::Options::default());
        let problem = check(&web).await.unwrap_err();
        assert_eq!(
            problem,
            "QUEUE_DB__HOST is required for electoral-log events, and the realm shop has the listener \
             custom-event-listener"
        );
        app.create(json!({ "realm": "other", "enabled": true })).await;
        let config = serde_json::from_value(json!({ "eventsListeners": [] })).unwrap();
        app.configure_events(&*app.load("shop").await, config).await.unwrap();
        assert_eq!(check(&web).await, Ok(()));
    }

    #[tokio::test]
    async fn registrations_leave_no_contacts_in_the_log() {
        let app = app(EVENT).await;
        let realm = app.load(EVENT).await;
        let event = Event::new(EventKind::Register, PLACE).error("invalid_registration");
        let event = event.detail("email", "ada@example.org").detail("username", "ada@example.org");
        let event = event.detail("homePhone", "600111222").detail("note", "+34600111222").detail("post", "Madrid");
        let task = told(&app, &realm, &event).await.unwrap().to_string();
        assert!(task.contains("Madrid"), "{task}");
        assert!(!task.contains("example.org") && !task.contains("600111222"), "{task}");
    }

    #[tokio::test]
    async fn other_realms_have_no_log() {
        let app = app("shop").await;
        assert_eq!(told(&app, &*app.load("shop").await, &login()).await, None);
    }
}
