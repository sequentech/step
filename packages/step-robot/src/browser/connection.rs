// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The WebSocket connection to a Playwright server and its object tree.
//!
//! Playwright's protocol is JSON over the socket: the client sends
//! `{id, guid, method, params, metadata}`, the server answers `{id, result}`
//! or `{id, error, log}`, and sends events `{guid, method, params}`, among
//! them `__create__`, `__adopt__` and `__dispose__`, which build the tree of
//! remote objects (Playwright → BrowserType → Browser → BrowserContext →
//! Page → Frame …). Ported from the Python client's `connection.py`.
//!
//! Everything is synchronous, like the Python sync API: a call sends its
//! message and reads the socket until its answer comes, dispatching every
//! event that arrives meanwhile to the listeners. Waiting for an event reads
//! the socket until a deadline. Listeners run during those reads; one may make
//! calls of its own (each answer is kept by id until its caller takes it).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::net::{TcpStream, ToSocketAddrs};
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tungstenite::client::IntoClientRequest;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

use super::error::{Error, Result};
use super::protocol::{format_call_log, patch_error_message};

/// The Playwright release whose protocol this client speaks. The server checks
/// the major and minor version of the `User-Agent` against its own.
pub const PLAYWRIGHT_VERSION: &str = "1.65.3";

/// How long a call may go unanswered beyond the timeout the server enforces on
/// it (all of it for a call without one): a frozen Playwright server then fails
/// the call instead of holding the lane until its watchdog.
pub(crate) const UNANSWERED_CALL_LIMIT: Duration = Duration::from_secs(600);

/// A listener of protocol events: the object's guid and the event's params.
pub(crate) type Handler = Rc<RefCell<dyn FnMut(&str, &Value)>>;

struct Listener {
    id: u64,
    /// The object whose events it hears; `None` for every object.
    guid: Option<String>,
    method: String,
    handler: Handler,
}

/// A remote object, as `__create__` described it.
struct Object {
    kind: String,
    parent: String,
    initializer: Value,
    children: Vec<String>,
}

/// An answer to a call.
enum Reply {
    Result(Value),
    Error(Error),
}

/// The connection.
pub(crate) struct Connection {
    socket: RefCell<Option<WebSocket<TcpStream>>>,
    objects: RefCell<HashMap<String, Object>>,
    replies: RefCell<HashMap<String, Reply>>,
    listeners: RefCell<Vec<Listener>>,
    next_id: Cell<u64>,
    next_listener: Cell<u64>,
    prefix: String,
    closed: RefCell<Option<Error>>,
    /// [`UNANSWERED_CALL_LIMIT`], shorter in tests.
    unanswered_limit: Cell<Duration>,
}

impl Connection {
    /// Opens the socket to `endpoint` with extra upgrade `headers`.
    ///
    /// # Errors
    /// When the endpoint cannot be reached or refuses the upgrade (the server
    /// answers 428 when the client's Playwright version differs from its own).
    pub(crate) fn open(
        endpoint: &str,
        headers: &[(String, String)],
        timeout: Duration,
    ) -> Result<Rc<Self>> {
        let url = url::Url::parse(endpoint)
            .map_err(|error| Error::new(format!("Invalid endpoint {endpoint}: {error}")))?;
        let host = url
            .host_str()
            .ok_or_else(|| Error::new(format!("Invalid endpoint {endpoint}: no host")))?;
        let port = url.port_or_known_default().unwrap_or(80);
        let addresses = (host, port)
            .to_socket_addrs()
            .map_err(|error| Error::new(format!("WebSocket error: {endpoint}: {error}")))?;
        let mut last = None;
        let mut stream = None;
        for address in addresses {
            match TcpStream::connect_timeout(&address, timeout) {
                Ok(connected) => {
                    stream = Some(connected);
                    break;
                }
                Err(error) => last = Some(error),
            }
        }
        let stream = stream.ok_or_else(|| {
            Error::new(format!(
                "WebSocket error: connect {endpoint}: {}",
                last.map_or_else(|| "no address".to_string(), |error| error.to_string())
            ))
        })?;
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(timeout));
        let mut request = endpoint
            .into_client_request()
            .map_err(|error| Error::new(format!("WebSocket error: {endpoint}: {error}")))?;
        let user_agent = format!(
            "Playwright/{PLAYWRIGHT_VERSION} ({}; {}) step-robot/{}",
            std::env::consts::ARCH,
            std::env::consts::OS,
            env!("CARGO_PKG_VERSION")
        );
        let mut all = vec![
            ("User-Agent".to_string(), user_agent),
            ("x-playwright-proxy".to_string(), String::new()),
        ];
        all.extend(headers.iter().cloned());
        for (name, value) in all {
            let name = tungstenite::http::HeaderName::from_bytes(name.as_bytes())
                .map_err(|error| Error::new(format!("Invalid header {name}: {error}")))?;
            let value = tungstenite::http::HeaderValue::from_str(&value)
                .map_err(|error| Error::new(format!("Invalid header value for {name}: {error}")))?;
            request.headers_mut().insert(name, value);
        }
        let config = WebSocketConfig {
            max_message_size: Some(512 << 20),
            max_frame_size: Some(512 << 20),
            ..WebSocketConfig::default()
        };
        let (socket, _) = tungstenite::client::client_with_config(request, stream, Some(config))
            .map_err(|error| match error {
                tungstenite::HandshakeError::Failure(tungstenite::Error::Http(response)) => {
                    let body = response
                        .body()
                        .as_ref()
                        .map(|body| String::from_utf8_lossy(body).trim().to_string())
                        .unwrap_or_default();
                    Error::new(format!(
                        "WebSocket error: {endpoint} {}\n{body}",
                        response.status()
                    ))
                }
                other => Error::new(format!("WebSocket error: {endpoint}: {other}")),
            })?;
        let _ = socket.get_ref().set_read_timeout(None);
        let mut objects = HashMap::new();
        objects.insert(
            String::new(),
            Object {
                kind: "Root".into(),
                parent: String::new(),
                initializer: json!({}),
                children: Vec::new(),
            },
        );
        let prefix: String = (0..4)
            .map(|_| char::from(b'a' + rand::random::<u8>() % 26))
            .collect();
        Ok(Rc::new(Self {
            socket: RefCell::new(Some(socket)),
            objects: RefCell::new(objects),
            replies: RefCell::new(HashMap::new()),
            listeners: RefCell::new(Vec::new()),
            next_id: Cell::new(0),
            next_listener: Cell::new(0),
            prefix,
            closed: RefCell::new(None),
            unanswered_limit: Cell::new(UNANSWERED_CALL_LIMIT),
        }))
    }

    /// The error every call raises once the connection is gone.
    pub(crate) fn closed_error(&self) -> Option<Error> {
        self.closed.borrow().clone()
    }

    fn close_with(&self, reason: &str) {
        if self.closed.borrow().is_none() {
            *self.closed.borrow_mut() = Some(Error::target_closed(Some(reason)));
        }
        if let Ok(mut socket) = self.socket.try_borrow_mut() {
            *socket = None;
        }
    }

    /// Closes the socket; the server then closes the browser it launched for it.
    pub(crate) fn close(&self) {
        if let Ok(mut socket) = self.socket.try_borrow_mut() {
            if let Some(mut open) = socket.take() {
                let _ = open.close(None);
                let _ = open.flush();
            }
        }
        if self.closed.borrow().is_none() {
            *self.closed.borrow_mut() = Some(Error::target_closed(None));
        }
    }

    /// Sends `method` to the object `guid` and waits for its answer. The
    /// server enforces `timeout` (milliseconds, 0 for none); the error keeps
    /// the server's message and call log, without the API name. A call left
    /// unanswered [`UNANSWERED_CALL_LIMIT`] past that timeout closes the
    /// connection, as a server that stopped answering.
    ///
    /// # Errors
    /// The server's error, or `TargetClosedError` when the connection is gone
    /// or the server did not answer in time.
    pub(crate) fn call(
        &self,
        guid: &str,
        method: &str,
        params: Value,
        timeout: f64,
    ) -> Result<Value> {
        if let Some(error) = self.closed_error() {
            return Err(error);
        }
        let number = self.next_id.get().saturating_add(1);
        self.next_id.set(number);
        let id = format!("{}@{number}", self.prefix);
        let message = json!({
            "id": id,
            "guid": guid,
            "method": method,
            "params": strip_nulls(params),
            "metadata": {"internal": false, "timeout": timeout},
        });
        self.send(&message)?;
        let allowed = answer_time(timeout, self.unanswered_limit.get());
        let deadline = Instant::now() + allowed;
        loop {
            if let Some(reply) = self.replies.borrow_mut().remove(&id) {
                return match reply {
                    Reply::Result(value) => Ok(value),
                    Reply::Error(error) => Err(error),
                };
            }
            if let Some(error) = self.closed_error() {
                return Err(error);
            }
            if Instant::now() >= deadline {
                self.close_with(&format!(
                    "The Playwright server did not answer {method} within {} s; the connection \
                     was closed",
                    allowed.as_secs_f64()
                ));
                continue;
            }
            self.pump(Some(deadline))?;
        }
    }

    #[cfg(test)]
    pub(crate) fn set_unanswered_limit(&self, limit: Duration) {
        self.unanswered_limit.set(limit);
    }

    /// How long a call or wait without a timeout of its own may go unanswered.
    pub(crate) fn unanswered_limit(&self) -> Duration {
        self.unanswered_limit.get()
    }

    fn send(&self, message: &Value) -> Result<()> {
        let text = message.to_string();
        let mut socket = self
            .socket
            .try_borrow_mut()
            .map_err(|_| Error::new("The Playwright connection is busy"))?;
        let Some(open) = socket.as_mut() else {
            return Err(self
                .closed_error()
                .unwrap_or_else(|| Error::target_closed(None)));
        };
        if let Err(error) = open.send(Message::Text(text)) {
            drop(socket);
            let reason = format!("WebSocket error: {error}");
            self.close_with(&reason);
            return Err(Error::target_closed(Some(&reason)));
        }
        Ok(())
    }

    /// Reads and dispatches one message, waiting until `deadline` (forever
    /// without one). Returns whether a message came.
    ///
    /// # Errors
    /// `TargetClosedError` when the socket closes.
    pub(crate) fn pump(&self, deadline: Option<Instant>) -> Result<bool> {
        let text = {
            let mut socket = self
                .socket
                .try_borrow_mut()
                .map_err(|_| Error::new("The Playwright connection is busy"))?;
            let Some(open) = socket.as_mut() else {
                return Err(self
                    .closed_error()
                    .unwrap_or_else(|| Error::target_closed(None)));
            };
            let wait = match deadline {
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Ok(false);
                    }
                    Some(left)
                }
                None => None,
            };
            let _ = open.get_ref().set_read_timeout(wait);
            match open.read() {
                Ok(Message::Text(text)) => text,
                Ok(Message::Binary(bytes)) => String::from_utf8_lossy(&bytes).into_owned(),
                Ok(Message::Close(frame)) => {
                    drop(socket);
                    let reason = frame
                        .map(|frame| frame.reason.to_string())
                        .unwrap_or_default();
                    self.close_with(&reason);
                    return Err(self
                        .closed_error()
                        .unwrap_or_else(|| Error::target_closed(None)));
                }
                Ok(_) => return Ok(true),
                Err(tungstenite::Error::Io(error))
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    return Ok(false);
                }
                Err(error) => {
                    drop(socket);
                    self.close_with(&format!("WebSocket error: {error}"));
                    return Err(self
                        .closed_error()
                        .unwrap_or_else(|| Error::target_closed(None)));
                }
            }
        };
        let message: Value = match serde_json::from_str(&text) {
            Ok(message) => message,
            Err(_) => serde_json::from_str(&sanitize_surrogates(&text)).map_err(|error| {
                Error::new(format!(
                    "Malformed message from the Playwright server: {error}"
                ))
            })?,
        };
        self.dispatch(message);
        Ok(true)
    }

    /// Reads messages until `check` returns a value or `deadline` passes
    /// (`Ok(None)`). A wait without a deadline (Playwright's timeout 0) still
    /// ends after the [unanswered-call limit](UNANSWERED_CALL_LIMIT): an
    /// event that never comes fails the wait instead of holding the lane.
    ///
    /// # Errors
    /// `TargetClosedError` when the socket closes.
    pub(crate) fn wait_until<T>(
        &self,
        deadline: Option<Instant>,
        mut check: impl FnMut() -> Option<T>,
    ) -> Result<Option<T>> {
        let deadline = deadline.or_else(|| Some(Instant::now() + self.unanswered_limit.get()));
        loop {
            if let Some(found) = check() {
                return Ok(Some(found));
            }
            if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                return Ok(None);
            }
            self.pump(deadline)?;
        }
    }

    fn dispatch(&self, message: Value) {
        if let Some(id) = message.get("id").and_then(Value::as_str) {
            let reply = match message.get("error") {
                Some(error) if message.get("result").is_none() => {
                    let log: Vec<String> = message
                        .get("log")
                        .and_then(Value::as_array)
                        .map(|lines| {
                            lines
                                .iter()
                                .filter_map(Value::as_str)
                                .map(String::from)
                                .collect()
                        })
                        .unwrap_or_default();
                    Reply::Error(parse_error(error, &log))
                }
                _ => Reply::Result(message.get("result").cloned().unwrap_or_else(|| json!({}))),
            };
            self.replies.borrow_mut().insert(id.to_string(), reply);
            return;
        }
        let guid = message
            .get("guid")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let params = message.get("params").cloned().unwrap_or_else(|| json!({}));
        match method.as_str() {
            "__create__" => self.create(&guid, &params),
            "__adopt__" => {
                if let Some(child) = params.get("guid").and_then(Value::as_str) {
                    self.adopt(&guid, child);
                }
            }
            "__dispose__" => self.dispose(&guid),
            _ => {
                self.track(&guid, &method, &params);
                self.emit(&guid, &method, &params);
            }
        }
    }

    fn create(&self, parent: &str, params: &Value) {
        let Some(guid) = params.get("guid").and_then(Value::as_str) else {
            return;
        };
        let mut objects = self.objects.borrow_mut();
        objects.insert(
            guid.to_string(),
            Object {
                kind: params
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                parent: parent.to_string(),
                initializer: params
                    .get("initializer")
                    .cloned()
                    .unwrap_or_else(|| json!({})),
                children: Vec::new(),
            },
        );
        if let Some(owner) = objects.get_mut(parent) {
            owner.children.push(guid.to_string());
        }
    }

    fn adopt(&self, parent: &str, child: &str) {
        let mut objects = self.objects.borrow_mut();
        let previous = match objects.get_mut(child) {
            Some(object) => std::mem::replace(&mut object.parent, parent.to_string()),
            None => return,
        };
        if let Some(owner) = objects.get_mut(&previous) {
            owner.children.retain(|guid| guid != child);
        }
        if let Some(owner) = objects.get_mut(parent) {
            owner.children.push(child.to_string());
        }
    }

    fn dispose(&self, guid: &str) {
        let mut objects = self.objects.borrow_mut();
        let parent = objects.get(guid).map(|object| object.parent.clone());
        if let Some(owner) = parent.and_then(|parent| objects.get_mut(&parent)) {
            owner.children.retain(|child| child != guid);
        }
        let mut doomed = vec![guid.to_string()];
        while let Some(next) = doomed.pop() {
            if let Some(object) = objects.remove(&next) {
                doomed.extend(object.children);
            }
        }
    }

    /// Keeps a frame's URL and load states current, as `Frame.__init__` does.
    fn track(&self, guid: &str, method: &str, params: &Value) {
        let mut objects = self.objects.borrow_mut();
        let Some(object) = objects.get_mut(guid) else {
            return;
        };
        if object.kind != "Frame" {
            return;
        }
        let initializer = &mut object.initializer;
        match method {
            "navigated" => {
                if let Some(url) = params.get("url") {
                    initializer["url"] = url.clone();
                }
                if let Some(name) = params.get("name") {
                    initializer["name"] = name.clone();
                }
            }
            "loadstate" => {
                let mut states: Vec<Value> = initializer
                    .get("loadStates")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if let Some(added) = params.get("add").filter(|state| state.is_string()) {
                    if !states.contains(added) {
                        states.push(added.clone());
                    }
                }
                if let Some(removed) = params.get("remove").filter(|state| state.is_string()) {
                    states.retain(|state| state != removed);
                }
                initializer["loadStates"] = Value::Array(states);
            }
            _ => {}
        }
    }

    fn emit(&self, guid: &str, method: &str, params: &Value) {
        let handlers: Vec<(u64, Handler)> = self
            .listeners
            .borrow()
            .iter()
            .filter(|listener| {
                listener.method == method && listener.guid.as_deref().is_none_or(|own| own == guid)
            })
            .map(|listener| (listener.id, listener.handler.clone()))
            .collect();
        for (id, handler) in handlers {
            if !self
                .listeners
                .borrow()
                .iter()
                .any(|listener| listener.id == id)
            {
                continue;
            }
            if let Ok(mut handler) = handler.try_borrow_mut() {
                handler(guid, params);
            }
        }
    }

    /// Calls `handler` for each `method` event of the object `guid` (of every
    /// object without one) until [`Connection::remove_listener`].
    pub(crate) fn add_listener(&self, guid: Option<&str>, method: &str, handler: Handler) -> u64 {
        let id = self.next_listener.get().saturating_add(1);
        self.next_listener.set(id);
        self.listeners.borrow_mut().push(Listener {
            id,
            guid: guid.map(String::from),
            method: method.to_string(),
            handler,
        });
        id
    }

    /// Stops a listener.
    pub(crate) fn remove_listener(&self, id: u64) {
        self.listeners
            .borrow_mut()
            .retain(|listener| listener.id != id);
    }

    /// The initializer of a live object, with a frame's URL and load states current.
    pub(crate) fn initializer(&self, guid: &str) -> Option<Value> {
        self.objects
            .borrow()
            .get(guid)
            .map(|object| object.initializer.clone())
    }

    /// The type of a live object (`Page`, `Frame`, …).
    pub(crate) fn kind(&self, guid: &str) -> Option<String> {
        self.objects
            .borrow()
            .get(guid)
            .map(|object| object.kind.clone())
    }

    /// Whether the object `guid` lives under `ancestor` in the object tree.
    pub(crate) fn is_under(&self, guid: &str, ancestor: &str) -> bool {
        let objects = self.objects.borrow();
        let mut current = guid.to_string();
        for _ in 0..64 {
            let Some(object) = objects.get(&current) else {
                return false;
            };
            if object.parent == ancestor {
                return true;
            }
            if object.parent.is_empty() {
                return false;
            }
            current = object.parent.clone();
        }
        false
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.close();
    }
}

/// `parse_error`: the serialized error as a Python error, with the call log.
fn parse_error(error: &Value, log: &[String]) -> Error {
    let Some(serialized) = error.get("error") else {
        let value = error.get("value").cloned().unwrap_or(Value::Null);
        return Error::new(format!("{value}"));
    };
    let message = patch_error_message(
        serialized
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    let name = serialized
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| matches!(*name, "TimeoutError" | "TargetClosedError" | "AbortError"))
        .unwrap_or("Error");
    Error {
        name: name.into(),
        message: format!("{message}{}", format_call_log(log)),
    }
}

/// The params without `null` members: the Python client's validator leaves
/// out the options that are `None`.
fn strip_nulls(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter(|(_, item)| !item.is_null())
                .map(|(key, item)| (key, strip_nulls(item)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(strip_nulls).collect()),
        other => other,
    }
}

/// JSON text with each lone UTF-16 surrogate escape (`\ud800`), which
/// JavaScript may send and Rust strings cannot hold, replaced by U+FFFD.
fn sanitize_surrogates(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let hex_at = |at: usize| -> Option<u32> {
        let digits: String = chars.get(at..at.checked_add(4)?)?.iter().collect();
        u32::from_str_radix(&digits, 16).ok()
    };
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        if c == '\\' && chars.get(i + 1) == Some(&'u') {
            if let Some(unit) = hex_at(i + 2) {
                let paired_low = chars.get(i + 6) == Some(&'\\')
                    && chars.get(i + 7) == Some(&'u')
                    && hex_at(i + 8).is_some_and(|low| (0xDC00..=0xDFFF).contains(&low));
                if (0xD800..=0xDBFF).contains(&unit) && paired_low {
                    out.extend(chars.get(i..i + 12).unwrap_or_default());
                    i += 12;
                    continue;
                }
                if (0xD800..=0xDFFF).contains(&unit) {
                    out.push_str("\\ufffd");
                    i += 6;
                    continue;
                }
            }
            out.push(c);
            out.extend(chars.get(i + 1));
            i += 2;
            continue;
        }
        if c == '\\' {
            out.push(c);
            out.extend(chars.get(i + 1));
            i += 2;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// How long a call with the server-enforced `timeout` (milliseconds, 0 for
/// none) may wait for its answer: that timeout and `limit` more.
fn answer_time(timeout: f64, limit: Duration) -> Duration {
    Duration::try_from_secs_f64(timeout / 1000.0).unwrap_or_default() + limit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_waits_its_timeout_and_the_unanswered_limit() {
        let limit = Duration::from_secs(600);
        assert_eq!(answer_time(0.0, limit), limit);
        assert_eq!(answer_time(30_000.0, limit), Duration::from_secs(630));
        assert_eq!(answer_time(f64::NAN, limit), limit);
    }

    /// A server that takes the WebSocket upgrade and never answers a call.
    fn silent_server() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address");
        std::thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                if let Ok(mut socket) = tungstenite::accept(stream) {
                    while socket.read().is_ok() {}
                }
            }
        });
        format!("ws://{address}/")
    }

    #[test]
    fn a_call_the_server_never_answers_fails_and_closes_the_connection() {
        let connection =
            Connection::open(&silent_server(), &[], Duration::from_secs(5)).expect("open");
        connection.set_unanswered_limit(Duration::from_millis(200));
        let started = Instant::now();
        let error = connection
            .call("", "initialize", json!({}), 0.0)
            .expect_err("unanswered");
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(error.is_target_closed(), "{error:?}");
        assert!(
            error
                .message
                .contains("The Playwright server did not answer initialize within 0.2 s"),
            "{error:?}"
        );
        let later = connection
            .call("", "newContext", json!({}), 0.0)
            .expect_err("closed");
        assert!(
            later.message.contains("did not answer initialize"),
            "{later:?}"
        );
    }

    /// Review 10.1 #9: a wait with timeout 0 read the socket forever.
    #[test]
    fn a_wait_without_a_deadline_still_ends() {
        let connection =
            Connection::open(&silent_server(), &[], Duration::from_secs(5)).expect("open");
        connection.set_unanswered_limit(Duration::from_millis(200));
        let started = Instant::now();
        let found = connection
            .wait_until(None, || None::<()>)
            .expect("no error");
        assert!(found.is_none());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn null_options_are_left_out() {
        assert_eq!(
            strip_nulls(
                json!({"selector": "a", "strict": true, "force": null, "position": {"x": 1, "y": null}})
            ),
            json!({"selector": "a", "strict": true, "position": {"x": 1}})
        );
    }

    #[test]
    fn server_errors_read_like_the_python_client() {
        let timeout = parse_error(
            &json!({"error": {"message": "Timeout 500ms exceeded.", "name": "TimeoutError", "stack": "…"}}),
            &["  - waiting for locator(\".x\")".into()],
        );
        assert_eq!(
            timeout.in_call("Locator.click").to_string(),
            "TimeoutError: Locator.click: Timeout 500ms exceeded.\nCall log:\n  - waiting for locator(\".x\")\n"
        );
        let strict = parse_error(
            &json!({"error": {"message": "Error: strict mode violation", "stack": ""}}),
            &[],
        );
        assert_eq!(strict.name, "Error");
        assert_eq!(strict.message, "Error: strict mode violation");
    }

    #[test]
    fn lone_surrogates_become_replacement_characters() {
        let text = r#"{"s": "a\ud800b 💪 \\ud800"}"#;
        assert!(serde_json::from_str::<Value>(text).is_err());
        let fixed: Value = serde_json::from_str(&sanitize_surrogates(text)).unwrap_or_default();
        assert_eq!(fixed["s"], "a\u{fffd}b \u{1f4aa} \\ud800");
    }
}
