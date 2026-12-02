// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! A local Keycloak stand-in that knows which realms exist: `GET` and
//! `DELETE /admin/realms/<realm>`. Include it with
//! `#[path = "support/fake_realms.rs"] mod fake_realms;`.

use reqwest::Url;
use sequent_core::services::keycloak::PubKeycloakAdmin;
use serde_json::json;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// The realms on the server.
#[derive(Default)]
struct Realms {
    names: BTreeSet<String>,
}

impl Realms {
    fn handle(&mut self, method: &str, url: &Url) -> (u16, String) {
        let Some(name) = url.path().strip_prefix("/admin/realms/") else {
            return (500, json!({"error": "unexpected test request"}).to_string());
        };
        let found = self.names.contains(name);
        match (method, found) {
            ("GET", true) => (200, json!({"realm": name}).to_string()),
            ("DELETE", true) => {
                self.names.remove(name);
                (204, String::new())
            }
            ("GET" | "DELETE", false) => (404, json!({"error": "Realm not found."}).to_string()),
            _ => (500, json!({"error": "unexpected test request"}).to_string()),
        }
    }
}

pub struct FakeKeycloak {
    url: String,
    realms: Arc<Mutex<Realms>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

fn read_request(stream: &TcpStream) -> (String, Url) {
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    reader.read_line(&mut first).unwrap();
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap().to_string();
    let url = Url::parse(&format!("http://localhost{}", parts.next().unwrap())).unwrap();
    let mut length = 0;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        if line == "\r\n" {
            break;
        }
        let (name, value) = line.split_once(':').unwrap();
        if name.eq_ignore_ascii_case("content-length") {
            length = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    (method, url)
}

impl FakeKeycloak {
    pub fn start(names: impl IntoIterator<Item = String>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let realms = Arc::new(Mutex::new(Realms {
            names: names.into_iter().collect(),
            ..Default::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (state, stopped) = (realms.clone(), stop.clone());
        let worker = thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        stream
                            .set_read_timeout(Some(Duration::from_secs(3)))
                            .unwrap();
                        let (method, url) = read_request(&stream);
                        let (status, body) = state.lock().unwrap().handle(&method, &url);
                        write!(
                            stream,
                            "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                            body.len()
                        )
                        .unwrap();
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(1));
                    }
                    Err(error) => panic!("local HTTP listener failed: {error}"),
                }
            }
        });
        Self {
            url,
            realms,
            stop,
            worker: Some(worker),
        }
    }

    pub fn client(&self) -> PubKeycloakAdmin {
        PubKeycloakAdmin {
            url: self.url.clone(),
            client: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap(),
            token_supplier: serde_json::from_value(json!({
                "access_token": "synthetic-access-token", "expires_in": 300,
                "scope": "openid", "token_type": "Bearer"
            }))
            .unwrap(),
        }
    }

    /// What an import does in Keycloak before its transaction fails.
    pub fn create(&self, realm: String) {
        self.realms.lock().unwrap().names.insert(realm);
    }

    pub fn names(&self) -> BTreeSet<String> {
        self.realms.lock().unwrap().names.clone()
    }
}

impl Drop for FakeKeycloak {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
