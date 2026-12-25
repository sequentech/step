// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Helpers for unit tests that need a lane's environment or a running keyword.

use std::cell::RefCell;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

use crate::exec::Ctx;
use crate::library::{Failure, KeywordDef, KwFn, KwResult, LibraryDef, Scope};
use crate::output::Status;
use crate::registry::Registry;

const CHILD: &str = "STEP_ROBOT_TEST_CHILD";

/// Whether this process is a test's child (see [`in_child`]).
pub(crate) fn is_child() -> bool {
    std::env::var_os(CHILD).is_some()
}

/// Runs the calling test again in a child process with `env` added (an empty
/// value removes the variable), so the test reads its environment as a lane
/// does without changing this process's environment, which other tests read
/// at the same time. True in the child, which runs the test's body; the
/// parent returns false once the child passed.
#[allow(clippy::expect_used, clippy::panic)]
pub(crate) fn in_child(module: &str, test: &str, env: &[(&str, &OsStr)]) -> bool {
    if is_child() {
        return true;
    }
    let module = module.split_once("::").map_or(module, |(_, rest)| rest);
    let name = format!("{module}::{test}");
    let mut command = Command::new(std::env::current_exe().expect("the test binary"));
    command
        .args([name.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, "1");
    for (key, value) in env {
        if value.is_empty() {
            command.env_remove(key);
        } else {
            command.env(key, value);
        }
    }
    let output = command.output().expect("running the test binary");
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() || !stdout.contains("test result: ok. 1 passed") {
        panic!(
            "{name} failed in its child process:\n{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    false
}

/// A lane for step-cli sessions under one temporary directory: `bin/step-cli`
/// (`STEP_E2E_BIN_DIR`), the run root `step-e2e-core` (`STEP_E2E_TMP_ROOT`)
/// and `out` (`STEP_E2E_OUTPUT_DIR`). In the parent it makes the directory and
/// runs the test in a child with the lane's environment and `env`, and returns
/// `None`; in the child it returns the directory.
#[allow(clippy::expect_used)]
pub(crate) fn step_cli_lane(module: &str, test: &str, env: &[(&str, &OsStr)]) -> Option<PathBuf> {
    if is_child() {
        let bin = PathBuf::from(std::env::var_os("STEP_E2E_BIN_DIR").expect("STEP_E2E_BIN_DIR"));
        return bin.parent().map(PathBuf::from);
    }
    let directory = tempfile::tempdir().expect("temporary directory");
    let bin = directory.path().join("bin");
    std::fs::create_dir(&bin).expect("bin");
    let mut binary = b"\x7fELF".to_vec();
    binary.extend([b'0'; 4096]);
    std::fs::write(bin.join("step-cli"), binary).expect("step-cli");
    let root = directory.path().join("step-e2e-core");
    let out = directory.path().join("out");
    let mut all = vec![
        ("STEP_E2E_BIN_DIR", bin.as_os_str()),
        ("STEP_E2E_TMP_ROOT", root.as_os_str()),
        ("STEP_E2E_OUTPUT_DIR", out.as_os_str()),
    ];
    all.extend_from_slice(env);
    in_child(module, test, &all);
    None
}

/// Runs `body` as the only keyword of a one-test suite and returns the test's
/// status and message: a keyword's view of the runner for library methods that log.
#[allow(clippy::expect_used)]
pub(crate) fn run_keyword(body: KwFn) -> (Status, String) {
    let probe = LibraryDef {
        name: "Probe".into(),
        scope: Scope::Global,
        create: crate::library::no_state,
        keywords: vec![KeywordDef::native("Probe Body", &[], body)],
    };
    let results = run_robot(
        "*** Settings ***\nLibrary    Probe\n\n*** Test Cases ***\nProbe\n    Probe Body\n",
        vec![probe],
    );
    let test = results.first().expect("the probe test");
    (test.status, test.message.clone())
}

/// One test of a suite run by [`run_suite`].
#[derive(Debug)]
pub(crate) struct Outcome {
    pub status: Status,
    pub message: String,
}

/// A step a test runs inside a suite, with the keyword context, as Python's
/// tests set a library's attributes or called its methods directly.
pub(crate) type Probe = Box<dyn FnMut(&mut Ctx<'_>) -> Result<(), Failure>>;

thread_local! {
    static PROBES: RefCell<Vec<(String, Probe)>> = RefCell::new(Vec::new());
}

fn run_probe(ctx: &mut Ctx<'_>, args: &crate::library::Args) -> KwResult {
    let name = args.string("name")?;
    let mut probe = PROBES
        .with(|probes| {
            let mut probes = probes.borrow_mut();
            let index = probes.iter().position(|(known, _)| *known == name)?;
            Some(probes.remove(index))
        })
        .ok_or_else(|| Failure::fail(format!("No probe '{name}'")))?;
    let result = (probe.1)(ctx);
    PROBES.with(|probes| probes.borrow_mut().push(probe));
    result.map(|()| crate::value::Value::None)
}

/// Runs the suite `text` with the standard libraries and `Probes`, whose
/// keyword `Probe ${name}` runs the probe of that name; one outcome per test.
pub(crate) fn run_suite(text: &str, probes: Vec<(&str, Probe)>) -> Vec<Outcome> {
    PROBES.with(|known| {
        *known.borrow_mut() = probes
            .into_iter()
            .map(|(name, probe)| (name.to_string(), probe))
            .collect();
    });
    let library = LibraryDef {
        name: "Probes".into(),
        scope: Scope::Global,
        create: crate::library::no_state,
        keywords: vec![KeywordDef::native("Probe ${name}", &[], run_probe)],
    };
    let results = run_robot(text, vec![library]);
    PROBES.with(|known| known.borrow_mut().clear());
    results
}

/// Runs `body` as the one keyword of a one-test suite: a keyword context for a
/// library value the test owns. A panic in `body` fails the test.
pub(crate) fn run_with_ctx(
    body: impl FnMut(&mut Ctx<'_>) -> Result<(), Failure> + 'static,
) -> Outcome {
    let mut outcomes = run_suite(
        "*** Settings ***\nLibrary    Probes\n\n*** Test Cases ***\nCase\n    Probe body\n",
        vec![("body", Box::new(body))],
    );
    outcomes.remove(0)
}

/// Runs the suite `text` with the standard libraries and `extra`.
#[allow(clippy::expect_used)]
fn run_robot(text: &str, extra: Vec<LibraryDef>) -> Vec<Outcome> {
    let directory = tempfile::tempdir().expect("temporary directory");
    let suite = directory.path().join("probe.robot");
    std::fs::write(&suite, text).expect("suite");
    let mut libraries = crate::libraries::all();
    libraries.extend(extra);
    let registry = Rc::new(Registry::standard(libraries));
    let mut errors = crate::suite::BuildErrors::default();
    let mut root =
        crate::suite::build(std::slice::from_ref(&suite), None, &mut errors).expect("suite builds");
    let mut runner = crate::exec::Runner::new(
        registry,
        crate::exec::RunOptions {
            dry_run: false,
            variables: Vec::new(),
            metadata: Vec::new(),
            output_dir: directory.path().to_path_buf(),
            output_file: None,
            require_ported: false,
            verbose_console: false,
        },
    );
    let result = runner.run(&mut root);
    result
        .tests
        .iter()
        .map(|test| Outcome {
            status: test.status,
            message: test.message.clone(),
        })
        .collect()
}

// Synthetic credentials of FailureSummaryTests and its neighbours in scripts/e2e/test_robot.py.

/// A credential value no output may keep.
pub(crate) const SYNTHETIC_SECRET: &str = "Qz7Xw9Kp3Lm2Vb8NcR4t";
/// A token no output may keep any segment of.
pub(crate) const SYNTHETIC_JWT: &str =
    "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJyb2JvdC1wcm9iZSJ9.U2lnbmF0dXJlT2ZUaGVQcm9iZQ";

/// Every run of five characters of `secret` that survives in `text`.
pub(crate) fn fragments_left(text: &str, secret: &str) -> Vec<String> {
    const SIZE: usize = 5;
    let chars: Vec<char> = secret.chars().collect();
    (0..(chars.len() + 1).saturating_sub(SIZE))
        .map(|start| chars[start..start + SIZE].iter().collect::<String>())
        .filter(|fragment| text.contains(fragment.as_str()))
        .collect()
}

/// A request [`FakeHttp`] answered.
#[derive(Clone, Debug)]
pub(crate) struct Request {
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    /// A header's value, its name in any case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// The body as JSON, `null` when it is not.
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or_default()
    }

    /// A GraphQL request's query text.
    pub fn query(&self) -> String {
        self.json()["query"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }
}

/// How [`FakeHttp`] answers a request: a status and a body.
pub(crate) type Answer = Box<dyn Fn(&Request) -> (u16, String) + Send + Sync>;

/// The stack's HTTP services faked on 127.0.0.1, one thread per connection;
/// keeps every request it answered.
pub(crate) struct FakeHttp {
    /// `http://127.0.0.1:port`.
    pub base: String,
    requests: std::sync::Arc<std::sync::Mutex<Vec<Request>>>,
}

impl FakeHttp {
    /// Serves `answer`, whose body is text or bytes.
    #[allow(clippy::expect_used)]
    pub fn serve<B: Into<Vec<u8>>>(
        answer: impl Fn(&Request) -> (u16, B) + Send + Sync + 'static,
    ) -> Self {
        use std::sync::{Arc, Mutex};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let base = format!(
            "http://127.0.0.1:{}",
            listener.local_addr().expect("address").port()
        );
        let requests: Arc<Mutex<Vec<Request>>> = Arc::default();
        let answer = Arc::new(answer);
        let kept = requests.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (answer, kept) = (answer.clone(), kept.clone());
                std::thread::spawn(move || {
                    if let Some(request) = read_request(&stream) {
                        let (status, body) = answer(&request);
                        let body: Vec<u8> = body.into();
                        kept.lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .push(request);
                        let mut stream = stream;
                        let mut reply = format!(
                            "HTTP/1.1 {status} Fake\r\nContent-Type: application/json\r\n\
                             Content-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                        .into_bytes();
                        reply.extend(body);
                        let _ = std::io::Write::write_all(&mut stream, &reply);
                    }
                });
            }
        });
        Self { base, requests }
    }

    /// Every request answered so far.
    pub fn requests(&self) -> Vec<Request> {
        self.requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// The GraphQL query texts answered so far.
    pub fn queries(&self) -> Vec<String> {
        self.requests().iter().map(Request::query).collect()
    }

    /// Points the journeys' clients at this server: Hasura, Keycloak and S3 with
    /// a synthetic tenant and administrator. Only in a test's child process
    /// (see [`in_child`]), whose one test is the only thread reading the environment.
    pub fn point_the_stack_here(&self) {
        assert!(is_child(), "the stack's environment is set only in a child");
        for (name, value) in [
            ("HASURA_ENDPOINT", format!("{}/v1/graphql", self.base)),
            ("HASURA_ADMIN_SECRET", "synthetic-admin-secret".into()),
            ("KEYCLOAK_URL", self.base.clone()),
            ("AWS_S3_PRIVATE_URI", self.base.clone()),
            ("VOTING_PORTAL_URL", self.base.clone()),
            ("SUPER_ADMIN_TENANT_ID", "tenant".into()),
            ("ADMIN_USERNAME", "admin".into()),
            ("ADMIN_PASSWORD", "synthetic-admin-password".into()),
            (
                "API_KEY_CLIENT_SECRET",
                "synthetic-api-client-secret".into(),
            ),
        ] {
            std::env::set_var(name, value);
        }
    }
}

fn read_request(stream: &std::net::TcpStream) -> Option<Request> {
    use std::io::{BufRead, Read};
    let mut reader = std::io::BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let path = parts.nth(1)?.to_string();
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
            break;
        }
        if let Some((name, value)) = header.trim_end().split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    let length = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).ok()?;
    Some(Request {
        path,
        headers,
        body,
    })
}

/// A step-cli stand-in for [`step_cli_lane`]'s `bin/step-cli`: a shell script
/// that appends its arguments to `calls` and prints what `script` (shell
/// `case` arms on `$2`, the step command) prints, exiting 0 otherwise.
#[allow(clippy::expect_used)]
pub(crate) fn fake_step_cli(binary: &std::path::Path, calls: &std::path::Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    let text = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\ncase \"$2\" in\n{script}\nesac\nexit 0\n",
        calls.display()
    );
    std::fs::write(binary, text).expect("step-cli");
    std::fs::set_permissions(binary, std::fs::Permissions::from_mode(0o755)).expect("mode");
}
