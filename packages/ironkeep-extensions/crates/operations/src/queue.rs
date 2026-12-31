// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The queue in which the workers of the platform find what they have to write into the log: PGMQ, in a database of its
//! own.

use ironkeep::{
    ik_crypto::Secret,
    ik_store::{Connector, Proof, Trust},
};
use serde_json::Value;
use std::{
    env, fmt,
    path::PathBuf,
    str::FromStr,
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{
    sync::Semaphore,
    time::{Instant, timeout},
};
use tokio_postgres::{Client, Config, config::SslMode};

pub const NAME: &str = "electoral_log_event_queue";
/// All messages or none, in their order. They go as text: without that word the database would ask us for its own form of JSON.
const SEND: &str = "SELECT count(sent) FROM unnest($2::text[]) WITH ORDINALITY AS given(message, place) \
                    CROSS JOIN LATERAL pgmq.send($1, CAST(given.message AS jsonb)) AS sent";
/// Which environment the queue belongs to.
const OWNER: &str = "SELECT environment FROM step_queue.installation";

const CONNECT: Duration = Duration::from_secs(5);
/// The database gives up on a statement before we do.
const STATEMENT: &str = "-c statement_timeout=5s";
const ANSWER: Duration = Duration::from_secs(10);
/// So long an event waits for a connection.
const TURN: Duration = Duration::from_secs(5);
/// After a failure that has taken longer than this, nobody waits for the queue for a while, except for one who tries again.
const SLOW: Duration = Duration::from_secs(2);
const REST: Duration = Duration::from_secs(10);
/// Connections that nobody has used for so long, or that are so old, are closed.
const IDLE: Duration = Duration::from_secs(300);
const LIFETIME: Duration = Duration::from_secs(1800);

#[derive(Debug, thiserror::Error)]
pub enum Problem {
    #[error("{0} is required for electoral-log events")]
    Missing(&'static str),
    #[error("{0} must be a positive number")]
    NotPositive(&'static str),
    #[error("QUEUE_DB__SSL_MODE must be Disable, Prefer or Require, got {0}")]
    SslMode(String),
    #[error("ELECTORAL_LOG_PUBLISH_FAILURE_POLICY must be fail-request or log-and-continue, got {0}")]
    Policy(String),
    #[error("the certificates in {0} cannot be used: {1}")]
    Certificates(PathBuf, String),
    #[error("the task queue belongs to the environment {found}, and not to {wanted}")]
    OtherOwner { found: String, wanted: String },
    #[error("the database of the task queue is not set up")]
    NoOwner,
    #[error("the database of the task queue does not answer in time")]
    Slow,
    #[error("the database of the task queue did not answer a moment ago")]
    Resting,
    #[error("the database of the task queue refuses: {}", describe(.0))]
    Database(#[from] tokio_postgres::Error),
}

/// What the library says about itself leaves out what the database has said.
fn describe(error: &tokio_postgres::Error) -> String {
    error
        .as_db_error()
        .map_or_else(|| error.to_string(), |error| format!("{} ({})", error.message(), error.code().code()))
}

impl Problem {
    /// Whether the messages are at fault. With anything else the queue takes no others either.
    pub fn is_about_messages(&self) -> bool {
        let Self::Database(error) = self else { return false };
        // A value that cannot be stored, or one that is too large.
        error.code().is_some_and(|code| code.code().starts_with("22") || code.code().starts_with("54"))
    }
}

/// What happens with an event that the queue does not take.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Policy {
    /// It waits in the database of the server until the queue takes it. A request whose event cannot be written down there
    /// fails.
    #[default]
    FailRequest,
    /// The log of the server gets it at once.
    LogAndContinue,
}

impl Policy {
    pub fn from_env() -> Result<Self, Problem> {
        env::var("ELECTORAL_LOG_PUBLISH_FAILURE_POLICY").unwrap_or_default().parse()
    }
}

impl FromStr for Policy {
    type Err = Problem;

    fn from_str(name: &str) -> Result<Self, Problem> {
        match name.trim().to_ascii_lowercase().as_str() {
            "" | "fail-request" => Ok(Self::FailRequest),
            "log-and-continue" => Ok(Self::LogAndContinue),
            _ => Err(Problem::Policy(name.to_owned())),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Encryption {
    Disable,
    Prefer,
    Require,
}

/// Where the queue is.
#[derive(Clone)]
pub struct Settings {
    host: String,
    port: u16,
    database: String,
    user: String,
    password: Secret,
    encryption: Encryption,
    /// The certificates of those who vouch for the database. Without them nobody checks who it is.
    authorities: Option<PathBuf>,
    connections: usize,
    /// The name of our environment.
    environment: String,
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}:{}/{}", self.user, self.host, self.port, self.database)
    }
}

impl Settings {
    pub fn from_env() -> Result<Self, Problem> {
        Self::read(|name| env::var(name).ok())
    }

    /// `value` finds a variable of the environment.
    pub fn read(value: impl Fn(&str) -> Option<String>) -> Result<Self, Problem> {
        let given = |name: &str| value(name).filter(|text| !text.trim().is_empty());
        let needed = |name: &'static str| given(name).ok_or(Problem::Missing(name));
        let mode = given("QUEUE_DB__SSL_MODE").unwrap_or_else(|| "Prefer".to_owned());
        let encryption = match mode.to_ascii_lowercase().as_str() {
            "disable" => Encryption::Disable,
            "prefer" => Encryption::Prefer,
            "require" => Encryption::Require,
            _ => return Err(Problem::SslMode(mode)),
        };
        Ok(Self {
            host: needed("QUEUE_DB__HOST")?,
            port: positive("QUEUE_DB__PORT", given("QUEUE_DB__PORT"), 5432)?,
            database: needed("QUEUE_DB__DBNAME")?,
            user: needed("QUEUE_DB__USER")?,
            password: Secret::new(needed("QUEUE_DB__PASSWORD")?),
            encryption,
            authorities: given("QUEUE_DB_CA_PATH").map(PathBuf::from),
            connections: positive("QUEUE_DB__POOL__MAX_SIZE", given("QUEUE_DB__POOL__MAX_SIZE"), 10_u16)?.into(),
            environment: needed("ENV_SLUG")?,
        })
    }

    fn config(&self) -> Config {
        let mut config = Config::new();
        config.host(&self.host).port(self.port).dbname(&self.database).user(&self.user);
        config.password(self.password.expose()).application_name("ironkeep-electoral-log");
        config.options(STATEMENT).connect_timeout(CONNECT);
        config.ssl_mode(match self.encryption {
            Encryption::Disable => SslMode::Disable,
            Encryption::Prefer => SslMode::Prefer,
            Encryption::Require => SslMode::Require,
        });
        config
    }

    fn connector(&self) -> Result<Connector, Problem> {
        // A connection that need not be encrypted at all proves nothing, whoever vouches for it.
        let Some(path) = self.authorities.as_ref().filter(|_| self.encryption == Encryption::Require) else {
            let unusable = |error| Problem::Certificates(PathBuf::new(), format!("{error}"));
            return Connector::new(Proof::Nothing).map_err(unusable);
        };
        let unusable = |why: String| Problem::Certificates(path.clone(), why);
        let pem = std::fs::read(path).map_err(|error| unusable(error.to_string()))?;
        let trust = Trust::only(&pem).map_err(|error| unusable(error.to_string()))?;
        Connector::new(Proof::Host(trust)).map_err(|error| unusable(error.to_string()))
    }
}

fn positive(name: &'static str, given: Option<String>, usual: u16) -> Result<u16, Problem> {
    let Some(given) = given else { return Ok(usual) };
    given.trim().parse().ok().filter(|number| *number > 0).ok_or(Problem::NotPositive(name))
}

struct Connection {
    client: Client,
    since: Instant,
    used: Instant,
}

impl Connection {
    fn is_good(&self) -> bool {
        !self.client.is_closed() && self.used.elapsed() < IDLE && self.since.elapsed() < LIFETIME
    }
}

pub struct Queue {
    settings: Settings,
    connector: Connector,
    turns: Semaphore,
    idle: Mutex<Vec<Connection>>,
    /// When somebody may try again, since it does not answer.
    rests_until: Mutex<Option<Instant>>,
}

impl Queue {
    pub fn from_env() -> Result<Self, Problem> {
        Self::new(Settings::from_env()?)
    }

    pub fn new(settings: Settings) -> Result<Self, Problem> {
        let (connector, turns) = (settings.connector()?, Semaphore::new(settings.connections));
        Ok(Self { settings, connector, turns, idle: Mutex::default(), rests_until: Mutex::default() })
    }

    /// Whether the queue is there, and ours.
    pub async fn check(&self) -> Result<(), Problem> {
        self.with(async |_| Ok(())).await
    }

    /// Puts messages into the queue, all of them or none.
    pub async fn send(&self, messages: &[Value]) -> Result<(), Problem> {
        let messages: Vec<_> = messages.iter().map(Value::to_string).collect();
        self.with(async |client| Ok(client.query_one(SEND, &[&NAME, &messages]).await.map(drop)?)).await
    }

    /// Tries once to put a message into the queue. If that does not work, the log of the server gets it, also when nobody
    /// waits any more for the end of this. While the queue does not answer, it goes there at once: if each message waited for
    /// that, more would come than go.
    pub async fn try_to_send(&self, message: Value) {
        if self.rests() {
            return lose(&message, &Problem::Resting.to_string());
        }
        let mut letter = Letter { message, why: "the server has no more time for it".to_owned(), arrived: false };
        match self.send(std::slice::from_ref(&letter.message)).await {
            Ok(()) => letter.arrived = true,
            Err(problem) => letter.why = problem.to_string(),
        }
    }

    /// Whether the queue is left alone right now. After each rest one caller gets a no, and finds out if it answers again.
    fn rests(&self) -> bool {
        let (mut until, now) = (lock(&self.rests_until), Instant::now());
        let rests = until.is_some_and(|until| now < until);
        if until.is_some() && !rests {
            *until = Some(now + REST);
        }
        rests
    }

    /// Does something with a connection. One with which something went wrong is not used again.
    async fn with(&self, work: impl AsyncFnOnce(&Client) -> Result<(), Problem>) -> Result<(), Problem> {
        let turn = timeout(TURN, self.turns.acquire()).await.map_err(|_| Problem::Slow)?;
        let start = Instant::now();
        let done = self.with_connection(work).await;
        match &done {
            Ok(()) => *lock(&self.rests_until) = None,
            // Whatever fails at once holds up nobody.
            Err(_) if start.elapsed() >= SLOW => *lock(&self.rests_until) = Some(Instant::now() + REST),
            Err(_) => {}
        }
        drop(turn);
        done
    }

    async fn with_connection(&self, work: impl AsyncFnOnce(&Client) -> Result<(), Problem>) -> Result<(), Problem> {
        let known = {
            let mut idle = lock(&self.idle);
            idle.retain(Connection::is_good);
            idle.pop()
        };
        let mut connection = match known {
            Some(connection) => connection,
            None => timeout(CONNECT + ANSWER, self.connect()).await.map_err(|_| Problem::Slow)??,
        };
        timeout(ANSWER, work(&connection.client)).await.map_err(|_| Problem::Slow)??;
        connection.used = Instant::now();
        lock(&self.idle).push(connection);
        Ok(())
    }

    async fn connect(&self) -> Result<Connection, Problem> {
        let (client, connection) = self.settings.config().connect(self.connector.clone()).await?;
        // Ends with the client.
        tokio::spawn(connection);
        let owner: Option<String> = match client.query_opt(OWNER, &[]).await? {
            Some(row) => Some(row.try_get(0)?),
            None => None,
        };
        let wanted = &self.settings.environment;
        match owner {
            Some(found) if found == *wanted => Ok(Connection { client, since: Instant::now(), used: Instant::now() }),
            Some(found) => Err(Problem::OtherOwner { found, wanted: wanted.clone() }),
            None => Err(Problem::NoOwner),
        }
    }
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A message on its way. One that has not arrived when it is dropped goes into the log.
struct Letter {
    message: Value,
    why: String,
    arrived: bool,
}

impl Drop for Letter {
    fn drop(&mut self) {
        if !self.arrived {
            lose(&self.message, &self.why);
        }
    }
}

/// The last place for a message that the queue does not get.
pub fn lose(message: &Value, why: &str) {
    tracing::error!(queue = NAME, why, payload = %message, "an event did not reach the task queue");
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use futures_util::StreamExt;
    use ik_testkit::{Database, Log};
    use serde_json::json;

    const GIVEN: [(&str, &str); 5] = [
        ("QUEUE_DB__HOST", "queue.internal"),
        ("QUEUE_DB__DBNAME", "tasks"),
        ("QUEUE_DB__USER", "keycloak"),
        ("QUEUE_DB__PASSWORD", "hunter2"),
        ("ENV_SLUG", "dev"),
    ];

    /// The settings with one that differs.
    fn read(name: &str, value: Option<&str>) -> Result<Settings, String> {
        let find = |wanted: &str| GIVEN.iter().find(|(name, _)| *name == wanted).map(|(_, value)| (*value).to_owned());
        let settings = Settings::read(|wanted| if wanted == name { value.map(str::to_owned) } else { find(wanted) });
        settings.map_err(|problem| problem.to_string())
    }

    #[test]
    fn settings_of_the_environment() {
        let usual = read("", None).unwrap();
        assert_eq!((usual.port, usual.connections, usual.encryption), (5432, 10, Encryption::Prefer));
        assert_eq!(format!("{usual:?}"), "keycloak@queue.internal:5432/tasks");
        assert!(!format!("{:?}", usual.config()).contains("hunter2"));
        for (name, _) in GIVEN {
            for value in [None, Some(" ")] {
                assert_eq!(read(name, value).unwrap_err(), format!("{name} is required for electoral-log events"));
            }
        }
        for name in ["QUEUE_DB__PORT", "QUEUE_DB__POOL__MAX_SIZE"] {
            for value in ["0", "-1", "many"] {
                assert_eq!(read(name, Some(value)).unwrap_err(), format!("{name} must be a positive number"));
            }
        }
        for (mode, wanted) in [("Disable", Encryption::Disable), ("require", Encryption::Require)] {
            assert_eq!(read("QUEUE_DB__SSL_MODE", Some(mode)).unwrap().encryption, wanted);
        }
        let error = read("QUEUE_DB__SSL_MODE", Some("verify-full")).unwrap_err();
        assert_eq!(error, "QUEUE_DB__SSL_MODE must be Disable, Prefer or Require, got verify-full");
    }

    #[test]
    fn what_happens_when_the_queue_is_away() {
        let policy = |name: &str| name.parse::<Policy>().ok();
        assert_eq!(policy(""), Some(Policy::FailRequest));
        assert_eq!(policy("fail-request"), Some(Policy::FailRequest));
        assert_eq!(policy("LOG-and-continue "), Some(Policy::LogAndContinue));
        assert_eq!(policy("ignore"), None);
    }

    /// A database with the part of the queue that we use. It takes no messages with a member `poison`.
    pub async fn database(environment: &str) -> (Database, Settings) {
        let database = Database::new().await;
        let (client, connection) = tokio_postgres::connect(&database.url, tokio_postgres::NoTls).await.unwrap();
        tokio::spawn(connection);
        let sql = format!(
            "create schema pgmq; create schema step_queue; \
             create table pgmq.sent (place serial, queue text, message jsonb); \
             create function pgmq.send(text, jsonb) returns setof bigint language plpgsql as $$ begin \
             if $2 ? 'poison' or $2 #>> '{{headers,id}}' = 'poison' then raise data_exception; end if; \
             return query insert into pgmq.sent (queue, message) values ($1, $2) returning place::bigint; end $$; \
             create table step_queue.installation (environment text); \
             insert into step_queue.installation values ('{environment}')"
        );
        client.batch_execute(&sql).await.unwrap();
        let config: Config = database.url.parse().unwrap();
        let [tokio_postgres::config::Host::Tcp(host)] = config.get_hosts() else { panic!("a host") };
        let password = config.get_password().map(|text| String::from_utf8_lossy(text).into_owned());
        let settings = Settings {
            host: host.clone(),
            port: config.get_ports().first().copied().unwrap_or(5432),
            database: config.get_dbname().unwrap().to_owned(),
            user: config.get_user().unwrap().to_owned(),
            password: Secret::new(password.unwrap_or_default()),
            encryption: Encryption::Prefer,
            authorities: None,
            connections: 2,
            environment: "dev".to_owned(),
        };
        (database, settings)
    }

    const SENT: &str = "select count(*) from pgmq.sent";

    #[tokio::test]
    async fn messages_arrive_in_their_order_and_connections_are_used_again() {
        let (database, settings) = database("dev").await;
        let queue = Queue::new(settings).unwrap();
        queue.check().await.unwrap();
        let batch = |from: i64| (from..from + 50).map(|number| json!({ "number": number })).collect::<Vec<_>>();
        for from in [1, 51] {
            queue.send(&batch(from)).await.unwrap();
        }
        let ordered = "select count(*) from pgmq.sent where queue = 'electoral_log_event_queue' \
                       and (message ->> 'number')::int = place";
        assert_eq!((database.number(ordered).await, database.number(SENT).await), (100, 100));
        assert_eq!(lock(&queue.idle).len(), 1);
    }

    #[tokio::test]
    async fn a_batch_arrives_as_a_whole_or_not_at_all() {
        let (database, settings) = database("dev").await;
        let queue = Queue::new(settings).unwrap();
        let problem = queue.send(&[json!({}), json!({ "poison": 1 })]).await.unwrap_err();
        assert!(problem.is_about_messages(), "{problem}");
        assert_eq!(database.number(SENT).await, 0);
        queue.send(&[json!({})]).await.unwrap();
        // This also ends the connection that the queue has.
        database.set_read_only(true).await;
        for _ in 0..2 {
            let problem = queue.send(&[json!({})]).await.unwrap_err();
            assert!(!problem.is_about_messages(), "{problem}");
        }
    }

    /// So many events can wait for a listener, and this many more come in the meantime.
    const CROWD: usize = 4096 + 200;

    #[tokio::test(start_paused = true)]
    async fn while_the_queue_does_not_answer_the_log_gets_everything_at_once() {
        // It takes connections, and says nothing.
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = silent.local_addr().unwrap().port().to_string();
        let mut settings = read("QUEUE_DB__PORT", Some(&port)).unwrap();
        settings.host = "127.0.0.1".to_owned();
        let queue = Queue::new(settings).unwrap();
        let (log, start) = (Log::start(), Instant::now());
        let crowd = futures_util::stream::iter(0..CROWD);
        crowd.for_each_concurrent(64, |number| queue.try_to_send(json!({ "number": number }))).await;
        // Without the rest it would be most of an hour.
        assert!(start.elapsed() < Duration::from_secs(60), "{:?}", start.elapsed());
        let text = log.text();
        let missing: Vec<_> =
            (0..CROWD).filter(|number| !text.contains(&format!(r#"{{"number":{number}}}"#))).collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[tokio::test]
    async fn after_a_rest_one_message_finds_out_whether_the_queue_answers_again() {
        let (database, settings) = database("dev").await;
        let queue = Queue::new(settings).unwrap();
        *lock(&queue.rests_until) = Some(Instant::now() + REST);
        queue.try_to_send(json!({ "number": 1 })).await;
        assert_eq!(database.number(SENT).await, 0);
        *lock(&queue.rests_until) = Some(Instant::now());
        assert_eq!((queue.rests(), queue.rests()), (false, true));
        *lock(&queue.rests_until) = Some(Instant::now());
        queue.try_to_send(json!({ "number": 2 })).await;
        queue.try_to_send(json!({ "number": 3 })).await;
        assert_eq!(database.number(SENT).await, 2);
        // What fails at once holds up nobody, so nobody rests.
        queue.try_to_send(json!({ "poison": 1 })).await;
        assert!(!queue.rests());
    }

    #[tokio::test]
    async fn the_queue_of_others_gets_nothing() {
        let (database, settings) = database("production").await;
        let queue = Queue::new(settings).unwrap();
        let error = queue.check().await.unwrap_err();
        assert_eq!(error.to_string(), "the task queue belongs to the environment production, and not to dev");
        assert!(!error.is_about_messages());
        let log = Log::start();
        queue.try_to_send(json!({ "lost": 1 })).await;
        assert!(log.text().contains(r#"{"lost":1}"#), "{}", log.text());
        assert_eq!(database.number(SENT).await, 0);
    }
}
