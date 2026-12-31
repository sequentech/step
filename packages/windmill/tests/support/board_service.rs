// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! A board service with its storage for tests: boards kept in memory and
//! served over HTTP on a local port, with the requests and answers of b4. It
//! leaves it to the client to close a connection, and runs on threads of its
//! own, so a test can hold any runtime. Include it with
//! `#[path = "support/board_service.rs"] mod board_service;`.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use wbraid_b4::api_types::{
    ContentType, CreateBoardRequest, GetBlobsResponse, InitiateMessageResponse, MessageBlob,
    MessageBlobWithUrl,
};

/// The version of the wire messages the platform accepts.
const MESSAGE_VERSION: &str = "2";

#[derive(Default)]
struct State {
    /// The messages of each board, in the order they were posted.
    boards: HashMap<String, Vec<Vec<u8>>>,
    /// Uploaded messages that no board lists yet, by id.
    staged: HashMap<String, Vec<u8>>,
    next_id: usize,
    /// The boards whose messages can't be listed.
    unreachable: HashSet<String>,
    /// The boards that take no messages.
    read_only: HashSet<String>,
    /// How many connections clients opened.
    connections: usize,
}

/// The running service.
pub struct BoardService {
    pub base_url: String,
    state: Arc<Mutex<State>>,
}

impl BoardService {
    pub fn start() -> BoardService {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
        let base_url = format!("http://{}", listener.local_addr().expect("its address"));
        let state = Arc::new(Mutex::new(State::default()));
        let (url, shared) = (base_url.clone(), Arc::clone(&state));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                shared.lock().expect("the boards").connections += 1;
                let (url, shared) = (url.clone(), Arc::clone(&shared));
                std::thread::spawn(move || {
                    // The client gave up: there is nobody left to answer.
                    let _ = serve(stream, &url, &shared);
                });
            }
        });
        BoardService { base_url, state }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("the boards")
    }

    /// Puts `message` on `board`, after the ones it has.
    pub fn post(&self, board: &str, message: Vec<u8>) {
        self.state()
            .boards
            .entry(board.to_string())
            .or_default()
            .push(message);
    }

    /// The messages `board` serves.
    pub fn messages(&self, board: &str) -> Vec<Vec<u8>> {
        self.state().boards.get(board).cloned().unwrap_or_default()
    }

    /// Answers every listing of `board` with an error.
    pub fn stop_serving(&self, board: &str) {
        self.state().unreachable.insert(board.to_string());
    }

    /// Serves `board` again.
    pub fn serve_again(&self, board: &str) {
        self.state().unreachable.remove(board);
    }

    /// Refuses every message for `board`.
    pub fn stop_posting(&self, board: &str) {
        self.state().read_only.insert(board.to_string());
    }

    /// How many connections clients have opened so far.
    pub fn connections(&self) -> usize {
        self.state().connections
    }
}

/// Answers the requests of a connection until the client closes it.
fn serve(stream: TcpStream, base_url: &str, state: &Mutex<State>) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut stream = stream;
    while serve_request(&mut reader, &mut stream, base_url, state)? {}
    Ok(())
}

/// Answers one request; false when there are no more.
fn serve_request(
    reader: &mut impl BufRead,
    stream: &mut TcpStream,
    base_url: &str,
    state: &Mutex<State>,
) -> std::io::Result<bool> {
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(false);
    }
    let mut length = 0;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;

    let mut words = request_line.split_whitespace();
    let method = words.next().unwrap_or_default();
    let path: Vec<&str> = words
        .next()
        .unwrap_or_default()
        .trim_start_matches('/')
        .split('/')
        .collect();
    let (status, answer) = answer(method, &path, body, base_url, state);
    // In one write, or the body would wait for the client's delayed
    // acknowledgement of the head.
    let mut response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        answer.len()
    )
    .into_bytes();
    response.extend(answer);
    stream.write_all(&response)?;
    Ok(true)
}

fn answer(
    method: &str,
    path: &[&str],
    body: Vec<u8>,
    base_url: &str,
    state: &Mutex<State>,
) -> (&'static str, Vec<u8>) {
    const OK: &str = "200 OK";
    const BAD_REQUEST: &str = "400 Bad Request";
    const NOT_FOUND: &str = "404 Not Found";
    const UNAVAILABLE: &str = "503 Service Unavailable";
    let mut state = state.lock().expect("the boards");
    match (method, path) {
        ("POST", ["boards"]) => {
            let Ok(request) = serde_json::from_slice::<CreateBoardRequest>(&body) else {
                return (BAD_REQUEST, vec![]);
            };
            if state.boards.contains_key(&request.name) {
                return (BAD_REQUEST, vec![]);
            }
            state.boards.insert(request.name, vec![]);
            (OK, vec![])
        }
        ("GET", ["boards", board, "messages"]) => {
            if state.unreachable.contains(*board) {
                return (UNAVAILABLE, vec![]);
            }
            let count = state.boards.get(*board).map(Vec::len).unwrap_or_default();
            let messages = (0..count)
                .map(|index| MessageBlobWithUrl {
                    message: MessageBlob {
                        id: index.to_string(),
                        content_type: ContentType::S3 {
                            key: format!("{board}/messages/{index}"),
                        },
                        version: MESSAGE_VERSION.to_string(),
                    },
                    download_url: Some(format!("{base_url}/storage/{board}/{index}")),
                })
                .collect();
            let listing = serde_json::to_vec(&GetBlobsResponse { messages }).expect("a listing");
            (OK, listing)
        }
        ("GET", ["storage", board, index]) => {
            let message = index
                .parse::<usize>()
                .ok()
                .and_then(|index| state.boards.get(*board)?.get(index).cloned());
            message.map_or((NOT_FOUND, vec![]), |message| (OK, message))
        }
        ("POST", ["boards", board, "messages", "initiate"]) => {
            if state.read_only.contains(*board) {
                return (UNAVAILABLE, vec![]);
            }
            if !state.boards.contains_key(*board) {
                return (NOT_FOUND, vec![]);
            }
            state.next_id += 1;
            let message_id = state.next_id.to_string();
            let answer = InitiateMessageResponse {
                upload_url: Some(format!("{base_url}/staged/{message_id}")),
                message_id,
                should_upload: true,
            };
            (OK, serde_json::to_vec(&answer).expect("an upload"))
        }
        ("PUT", ["staged", id]) => {
            state.staged.insert(id.to_string(), body);
            (OK, vec![])
        }
        ("POST", ["boards", board, "messages", id, "confirm"]) => {
            let Some(message) = state.staged.remove(*id) else {
                return (NOT_FOUND, vec![]);
            };
            state
                .boards
                .entry(board.to_string())
                .or_default()
                .push(message);
            (OK, br#"{"success":true}"#.to_vec())
        }
        // The public files of the object storage, such as report templates.
        ("GET", ["public", ..]) => (OK, b"{}".to_vec()),
        _ => (NOT_FOUND, vec![]),
    }
}
