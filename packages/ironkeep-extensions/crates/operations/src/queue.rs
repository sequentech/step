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
    time::{Instant, sleep, timeout},
};
use tokio_postgres::{Client, Config, config::SslMode};

pub const NAME: &str = "electoral_log_event_queue";
/// The message goes as text: without that word the database would ask us for its own form of JSON.
const SEND: &str = "SELECT pgmq.send($1, CAST($2::text AS jsonb))";
/// Which environment the queue belongs to.
const OWNER: &str = "SELECT environment FROM step_queue.installation";

const CONNECT: Duration = Duration::from_secs(5);
/// The database gives up on a statement before we do.
const STATEMENT: &str = "-c statement_timeout=5s";
const ANSWER: Duration = Duration::from_secs(10);
/// So long an event waits for a connection.
const TURN: Duration = Duration::from_secs(5);
/// Between attempts. It doubles each time.
const FIRST_PAUSE: Duration = Duration::from_millis(100);
const LONGEST_PAUSE: Duration = Duration::from_secs(5);
/// Afterwards an event is given up. The server allows a listener a minute for each event.
const PATIENCE: Duration = Duration::from_secs(45);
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
    #[error("the database of the task queue refuses: {}", describe(.0))]
    Database(#[from] tokio_postgres::Error),
}

/// What the library says about itself leaves out what the database has said.
fn describe(error: &tokio_postgres::Error) -> String {
    error
        .as_db_error()
        .map_or_else(|| error.to_string(), |error| format!("{} ({})", error.message(), error.code().code()))
}

/// What happens with an event that the queue does not take.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Policy {
    /// It is tried again and again for a while. Requests do not fail: they have their answer by then.
    #[default]
    Insist,
    /// The log of the server gets it at once.
    LogAndContinue,
}

impl FromStr for Policy {
    type Err = Problem;

    fn from_str(name: &str) -> Result<Self, Problem> {
        match name.trim().to_ascii_lowercase().as_str() {
            "" | "fail-request" => Ok(Self::Insist),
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
    policy: Policy,
    turns: Semaphore,
    idle: Mutex<Vec<Connection>>,
}

impl Queue {
    pub fn from_env() -> Result<Self, Problem> {
        let policy = env::var("ELECTORAL_LOG_PUBLISH_FAILURE_POLICY").unwrap_or_default().parse()?;
        Self::new(Settings::from_env()?, policy)
    }

    pub fn new(settings: Settings, policy: Policy) -> Result<Self, Problem> {
        let (connector, turns) = (settings.connector()?, Semaphore::new(settings.connections));
        Ok(Self { settings, connector, policy, turns, idle: Mutex::default() })
    }

    /// Whether the queue is there, and ours.
    pub async fn check(&self) -> Result<(), Problem> {
        self.with(async |_| Ok(())).await
    }

    /// Puts a message into the queue. If that does not work, the log of the server gets it: nothing is lost silently, not
    /// even when nobody waits any more for the end of this.
    pub async fn deliver(&self, message: &Value) {
        let mut letter =
            Letter { message, why: "the server ends or has no more time for it".to_owned(), arrived: false };
        let end = Instant::now() + PATIENCE;
        let mut pause = FIRST_PAUSE;
        loop {
            match self.send(message).await {
                Ok(()) => {
                    letter.arrived = true;
                    return;
                }
                Err(problem) => letter.why = problem.to_string(),
            }
            if self.policy == Policy::LogAndContinue || Instant::now() + pause > end {
                return;
            }
            tracing::warn!(queue = NAME, why = letter.why, "the task queue does not take an event yet");
            sleep(pause).await;
            pause = (pause * 2).min(LONGEST_PAUSE);
        }
    }

    async fn send(&self, message: &Value) -> Result<(), Problem> {
        let message = message.to_string();
        self.with(async |client| Ok(client.query_one(SEND, &[&NAME, &message]).await.map(drop)?)).await
    }

    /// Does something with a connection. One with which something went wrong is not used again.
    async fn with(&self, work: impl AsyncFnOnce(&Client) -> Result<(), Problem>) -> Result<(), Problem> {
        let turn = timeout(TURN, self.turns.acquire()).await.map_err(|_| Problem::Slow)?;
        let known = {
            let mut idle = self.idle();
            idle.retain(Connection::is_good);
            idle.pop()
        };
        let mut connection = match known {
            Some(connection) => connection,
            None => timeout(CONNECT + ANSWER, self.connect()).await.map_err(|_| Problem::Slow)??,
        };
        timeout(ANSWER, work(&connection.client)).await.map_err(|_| Problem::Slow)??;
        connection.used = Instant::now();
        self.idle().push(connection);
        drop(turn);
        Ok(())
    }

    fn idle(&self) -> MutexGuard<'_, Vec<Connection>> {
        self.idle.lock().unwrap_or_else(PoisonError::into_inner)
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

/// A message on its way. One that has not arrived when it is dropped goes into the log.
struct Letter<'a> {
    message: &'a Value,
    why: String,
    arrived: bool,
}

impl Drop for Letter<'_> {
    fn drop(&mut self) {
        if !self.arrived {
            lose(self.message, &self.why);
        }
    }
}

/// The last place for a message that the queue does not get.
pub fn lose(message: &Value, why: &str) {
    tracing::error!(queue = NAME, why, payload = %message, "an event did not reach the task queue");
}

#[cfg(test)]
mod tests {
    use super::*;
    use ik_testkit::Database;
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
        assert_eq!(policy(""), Some(Policy::Insist));
        assert_eq!(policy("fail-request"), Some(Policy::Insist));
        assert_eq!(policy("LOG-and-continue "), Some(Policy::LogAndContinue));
        assert_eq!(policy("ignore"), None);
    }

    /// A database with the part of the queue that we use.
    async fn database(environment: &str) -> (Database, Settings) {
        let database = Database::new().await;
        let (client, connection) = tokio_postgres::connect(&database.url, tokio_postgres::NoTls).await.unwrap();
        tokio::spawn(connection);
        let sql = format!(
            "create schema pgmq; create schema step_queue; create table pgmq.sent (queue text, message jsonb); \
             create function pgmq.send(text, jsonb) returns setof bigint language sql as \
             'insert into pgmq.sent values ($1, $2) returning 1::bigint'; \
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

    #[tokio::test]
    async fn messages_arrive_once_and_connections_are_used_again() {
        let (database, settings) = database("dev").await;
        let queue = Queue::new(settings, Policy::Insist).unwrap();
        queue.check().await.unwrap();
        let messages: Vec<_> = (0..20).map(|number| json!({ "headers": { "id": number } })).collect();
        futures_util::future::join_all(messages.iter().map(|message| queue.deliver(message))).await;
        let count = "select count(distinct message) from pgmq.sent where queue = 'electoral_log_event_queue'";
        assert_eq!(database.number(count).await, 20);
        assert_eq!(database.number("select count(*) from pgmq.sent").await, 20);
        assert!(queue.idle().len() <= 2);
    }

    #[tokio::test]
    async fn a_queue_that_comes_back_gets_what_has_waited() {
        let (database, settings) = database("dev").await;
        let queue = Queue::new(settings, Policy::Insist).unwrap();
        queue.check().await.unwrap();
        // This also ends the connection that the queue has.
        database.set_read_only(true).await;
        let message = json!({ "headers": { "id": "a" } });
        let back = async {
            sleep(Duration::from_millis(400)).await;
            assert_eq!(database.number("select count(*) from pgmq.sent").await, 0);
            database.set_read_only(false).await;
        };
        futures_util::future::join(queue.deliver(&message), back).await;
        assert_eq!(database.number("select count(*) from pgmq.sent").await, 1);
    }

    #[tokio::test]
    async fn the_queue_of_others_gets_nothing() {
        let (database, settings) = database("production").await;
        let queue = Queue::new(settings, Policy::LogAndContinue).unwrap();
        let error = queue.check().await.unwrap_err().to_string();
        assert_eq!(error, "the task queue belongs to the environment production, and not to dev");
        queue.deliver(&json!({})).await;
        assert_eq!(database.number("select count(*) from pgmq.sent").await, 0);
    }
}
