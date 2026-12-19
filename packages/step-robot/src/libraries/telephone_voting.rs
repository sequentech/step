// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `TelephoneVoting`: telephone voters calling the pinned Beyond IVR simulator
//! (opt-in). Ported from `scripts/e2e/robot/telephone/TelephoneVoting.py` and
//! `ivr_fixture.py`.
//!
//! Each call runs the operator's `ivr-cli --bundle dev` against this stack's
//! Keycloak and Hasura, the way the public telephone load test driver
//! (`packages/step-cli/scripts/run_telephone_load_test.py`,
//! `place_calls_for_tenant` and `run_one_call`) places one call: the same
//! phone configuration, the same rendered input script, the same environment
//! and the same "ballot locator" success marker. Nothing stands in for the
//! client.

use std::net::{TcpStream, ToSocketAddrs};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use regex::RegexBuilder;
use serde_json::{json, Map, Value as Json};

use super::battery_election::BatteryElection;
use super::fixtures;
use super::journeys::client::{self, event_realm, Body, Http};
use super::process::{self, NotFinished};
use super::py::{self, assertion, value_error};
use crate::exec::Ctx;
use crate::library::{
    Args, Failure, FailureKind, KeywordDef, KwResult, Library, LibraryDef, Scope,
};
use crate::value::Value;

const SIMULATOR: &str = "STEP_ROBOT_IVR_CLI";
const SECRETS: [&str; 2] = [
    "KEYCLOAK_IVR_SERVICE_CLIENT_SECRET",
    "KEYCLOAK_IVR_VOTING_CLIENT_SECRET",
];
const SERVICE_CLIENT: &str = "ivr-service";
const VOTING_CLIENT: &str = "ivr-voting";
const SYSTEM_NUMBER: &str = "+111111111111";
const CALL_TIMEOUT_SECS: u64 = 300;
const FIRST_USERNAME: i64 = 9001;
const FIRST_PIN: i64 = 4801;
/// Printed by the BallotReceipt prompt only after a ballot has been cast.
const SUCCESS_MARKER: &str = "ballot locator";
/// The IVR's prompt key for a call while telephone voting is not open (Beyond
/// ivr-core `PromptKey::ElectionClosed`), read from the event's `ivr:prompts`.
const CLOSED_PROMPT_KEY: &str = "election_closed";
/// The language the calls select, whose prompts the call log holds.
const CALL_LANGUAGE: &str = "en";
/// ivr-core's built-in `election_closed` prompt, played when the event sets none.
const BUILTIN_CLOSED_PROMPT: &str = "Telephone voting is not currently open for this election";
/// The line ivr-cli prints when a call ends normally.
const SESSION_ENDED: &str = "[IVR session ended]";
/// `ivr_fixture.probe`'s `timeout=30`, for each of its two requests.
const PROBE_TIMEOUT: Duration = Duration::from_secs(30);
const VALKEY_CONTAINER_NAME: &str = "ivr-load-test-valkey";
const VALKEY_IMAGE: &str = "valkey/valkey:8-alpine";
const VALKEY_PORT: u16 = 6379;

// ----- ivr_fixture.py ---------------------------------------------------------------------------

const CANONICAL_NAME: &str = "election-event.json";
const CLIENT_IDS: [&str; 2] = ["ivr-service", "ivr-voting"];
const SERVICE_USER: &str = "service-account-ivr-service";
const EVENT_ANNOTATIONS: [&str; 3] = ["ivr:config", "ivr:prompts", "ivr:phone-number"];
const CLIENT_VOLATILE: [&str; 1] = ["secret"];
const CLIENT_VOLATILE_ATTRIBUTES: [&str; 1] = ["client.secret.creation.time"];
const USER_VOLATILE: [&str; 3] = ["id", "createdTimestamp", "credentials"];

fn canonical_path() -> PathBuf {
    fixtures::repository_root()
        .join("packages/step-cli/scripts/telephone-load-test-inputs")
        .join(CANONICAL_NAME)
}

fn canonical() -> Result<Json, Failure> {
    let text = std::fs::read_to_string(canonical_path())
        .map_err(|error| client::named("FileNotFoundError", error))?;
    py::json_loads(&text)
}

fn truthy(value: Option<&Json>) -> Option<&Json> {
    value.filter(|value| !super::settings::is_falsy(value))
}

fn ivr_clients(document: &Json) -> Vec<Json> {
    document["keycloak_event_realm"]["clients"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| {
            c.get("clientId")
                .and_then(Json::as_str)
                .is_some_and(|id| CLIENT_IDS.contains(&id))
        })
        .cloned()
        .collect()
}

fn service_user(document: &Json) -> Option<Json> {
    truthy(document["keycloak_event_realm"].get("users"))
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .find(|u| u.get("username") == Some(&json!(SERVICE_USER)))
        .cloned()
}

fn without(value: &Json, keys: &[&str]) -> Map<String, Json> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| !keys.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn kept_client(client: &Json) -> Json {
    let mut kept = without(client, &CLIENT_VOLATILE);
    let attributes = truthy(client.get("attributes"))
        .map(|a| without(a, &CLIENT_VOLATILE_ATTRIBUTES))
        .unwrap_or_default();
    kept.insert("attributes".into(), Json::Object(attributes));
    Json::Object(kept)
}

/// The flows the IVR clients bind and every subflow they reach, and the
/// authenticator configs those flows use.
fn flows(document: &Json) -> Result<Json, Failure> {
    let realm = &document["keycloak_event_realm"];
    let all: Vec<Json> = truthy(realm.get("authenticationFlows"))
        .and_then(Json::as_array)
        .cloned()
        .unwrap_or_default();
    let by_id = |id: &Json| all.iter().rev().find(|f| f.get("id") == Some(id)).cloned();
    let by_alias = |alias: &Json| {
        all.iter()
            .rev()
            .find(|f| f.get("alias") == Some(alias))
            .cloned()
    };
    let mut todo = Vec::new();
    for client in ivr_clients(document) {
        for id in truthy(client.get("authenticationFlowBindingOverrides"))
            .and_then(Json::as_object)
            .into_iter()
            .flatten()
            .map(|(_, v)| v)
        {
            todo.push(by_id(id).ok_or_else(|| py::key_error(&py::str(id)))?);
        }
    }
    let mut seen = Map::new();
    while let Some(flow) = todo.pop() {
        let alias = py::str(py::at(&flow, "alias")?);
        if seen.contains_key(&alias) {
            continue;
        }
        for execution in truthy(flow.get("authenticationExecutions"))
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(sub) = truthy(execution.get("flowAlias")) {
                todo.push(by_alias(sub).ok_or_else(|| py::key_error(&py::str(sub)))?);
            }
        }
        seen.insert(alias, flow);
    }
    let configs: Vec<Json> = truthy(realm.get("authenticatorConfig"))
        .and_then(Json::as_array)
        .cloned()
        .unwrap_or_default();
    let mut used = Map::new();
    for flow in seen.values() {
        for execution in truthy(flow.get("authenticationExecutions"))
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(alias) = truthy(execution.get("authenticatorConfig")) {
                let config = configs
                    .iter()
                    .rev()
                    .find(|c| c.get("alias") == Some(alias))
                    .cloned()
                    .unwrap_or(Json::Null);
                used.insert(py::str(alias), config);
            }
        }
    }
    Ok(json!([Json::Object(seen), Json::Object(used)]))
}

fn kept_user(user: &Json, tenant_id: &str) -> Json {
    let mut kept = without(user, &USER_VOLATILE);
    let mut attributes = truthy(kept.get("attributes"))
        .and_then(Json::as_object)
        .cloned()
        .unwrap_or_default();
    attributes.shift_remove("tenant-id");
    attributes.insert("tenant-id".into(), json!([tenant_id]));
    kept.insert("attributes".into(), Json::Object(attributes));
    Json::Object(kept)
}

/// What must equal the canonical fixture: clients, flows, the service user, its roles.
fn parts(document: &Json, tenant_id: &str) -> Result<Vec<(&'static str, Json)>, Failure> {
    let realm = &document["keycloak_event_realm"];
    let user = service_user(document);
    let roles: Vec<Json> = truthy(realm.get("roles"))
        .and_then(|r| truthy(r.get("realm")))
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| r.get("name").cloned())
        .collect();
    let mut clients: Vec<Json> = ivr_clients(document).iter().map(kept_client).collect();
    clients.sort_by_key(|c| py::str(&c["clientId"]));
    let mut defined: Vec<String> = user
        .as_ref()
        .and_then(|u| truthy(u.get("realmRoles")))
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter(|r| roles.contains(r))
        .map(py::str)
        .collect();
    defined.sort();
    Ok(vec![
        ("clients", Json::Array(clients)),
        ("flows", flows(document)?),
        (
            "service_user",
            user.as_ref()
                .map_or(Json::Null, |u| kept_user(u, tenant_id)),
        ),
        ("service_roles_defined", json!(defined)),
    ])
}

/// Adds the canonical service-account user (for this tenant) and the event's IVR annotations.
fn apply_parts(document: &mut Json, source: &Json, tenant_id: &str) -> Result<(), Failure> {
    let user = kept_user(
        &service_user(source)
            .ok_or_else(|| Failure::fail("TypeError: 'NoneType' object is not subscriptable"))?,
        tenant_id,
    );
    let realm = py::at_mut(document, "keycloak_event_realm")?;
    let mut users: Vec<Json> = truthy(realm.get("users"))
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter(|u| u.get("username") != Some(&json!(SERVICE_USER)))
        .cloned()
        .collect();
    users.push(user);
    py::set(realm, "users", Json::Array(users))?;
    let event = py::at_mut(document, "election_event")?;
    if !truthy(event.get("annotations")).is_some_and(Json::is_object) {
        py::set(event, "annotations", json!({}))?;
    }
    for key in EVENT_ANNOTATIONS {
        let value = py::at(
            py::at(py::at(source, "election_event")?, "annotations")?,
            key,
        )?
        .clone();
        py::set(py::at_mut(event, "annotations")?, key, value)?;
    }
    Ok(())
}

fn check_parts(document: &Json, source: &Json, tenant_id: &str) -> Result<(), Failure> {
    let (mine, theirs) = (parts(document, tenant_id)?, parts(source, tenant_id)?);
    let differing: Vec<&str> = theirs
        .iter()
        .zip(&mine)
        .filter(|((_, a), (_, b))| !py::eq(a, b))
        .map(|((name, _), _)| *name)
        .collect();
    if !differing.is_empty() {
        return Err(assertion(format!(
            "The telephone event's IVR {} differ from {CANONICAL_NAME}",
            differing.join(", ")
        )));
    }
    let mut wanted: Vec<String> = service_user(source)
        .and_then(|u| u.get("realmRoles").cloned())
        .and_then(|r| r.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .map(py::str)
        .collect();
    wanted.sort();
    if theirs[3].1 != json!(wanted) {
        return Err(assertion(
            "The canonical service account names realm roles its realm does not define",
        ));
    }
    Ok(())
}

/// A setup finding when the ivr-service client cannot read the event, else `None`.
/// Only status codes and error codes are named; no message text, token or body.
fn diagnose(
    token_status: u16,
    token_error: Option<&Json>,
    read_status: Option<u16>,
    body: Option<&Json>,
) -> Option<String> {
    if token_status != 200 {
        let error = token_error
            .filter(|e| !super::settings::is_falsy(e))
            .map_or_else(|| "no error code".to_string(), py::str);
        return Some(format!(
            "The ivr-service token was refused (HTTP {token_status}, {error}): check the client secret the operator \
             supplied against the one windmill gave this realm."
        ));
    }
    let empty = json!({});
    let body = body
        .filter(|b| !super::settings::is_falsy(b))
        .unwrap_or(&empty);
    let errors: Vec<Json> = truthy(body.get("errors"))
        .and_then(Json::as_array)
        .cloned()
        .unwrap_or_default();
    let code = regex::Regex::new(r"^[a-z][a-z0-9-]{0,63}$").expect("valid pattern");
    let mut codes: Vec<String> = errors
        .iter()
        .filter_map(|e| {
            truthy(e.get("extensions"))
                .and_then(|x| x.get("code"))
                .cloned()
        })
        .chain(body.get("code").cloned())
        .filter_map(|c| c.as_str().map(str::to_string))
        .filter(|c| code.is_match(c))
        .collect();
    codes.sort();
    codes.dedup();
    let status = read_status.map_or_else(|| "None".to_string(), |s| s.to_string());
    if codes.iter().any(|c| c == "invalid-jwt") {
        return Some(format!(
            "Hasura refused the ivr-service token as invalid-jwt (HTTP {status}): its signing key is not yet in the \
             published key set Hasura reads; a permission error would say access-denied."
        ));
    }
    if read_status != Some(200) || !errors.is_empty() {
        let shown = if codes.is_empty() {
            "none".to_string()
        } else {
            py::repr_list(&codes)
        };
        return Some(format!(
            "The ivr-service read of the election event failed (HTTP {status}, codes {shown}): check the service \
             account's roles and tenant-id (see the telephone README)."
        ));
    }
    if truthy(body.get("election_event")).is_none() {
        return Some(
            "The ivr-service read of the election event returned no row: the token's tenant or role does not reach \
             this event."
                .into(),
        );
    }
    None
}

fn answer(response: &client::Response) -> Result<Json, Failure> {
    if response.body.is_empty() {
        return Ok(json!({}));
    }
    match response.json() {
        Ok(json) => Ok(json),
        Err(_) if response.status >= 400 => Ok(json!({})),
        Err(error) => Err(error),
    }
}

/// Reads the event the way the IVR does: a client-credentials token from the
/// event realm, then Hasura's IvrGetElectionEvent REST endpoint.
fn probe(
    keycloak_url: &str,
    realm: &str,
    client_id: &str,
    secret: &str,
    hasura_url: &str,
    event_id: &str,
) -> Result<Option<String>, Failure> {
    let token_url = format!(
        "{}/realms/{realm}/protocol/openid-connect/token",
        keycloak_url.trim_end_matches('/')
    );
    let form = vec![
        ("grant_type".to_string(), "client_credentials".to_string()),
        ("client_id".to_string(), client_id.to_string()),
        ("client_secret".to_string(), secret.to_string()),
    ];
    let response =
        Http::with_timeout(PROBE_TIMEOUT).request("POST", &token_url, Body::Form(&form), &[])?;
    let token = answer(&response)?;
    if response.status != 200 {
        return Ok(diagnose(response.status, token.get("error"), None, None));
    }
    let access = py::str(py::at(&token, "access_token")?);
    let base = hasura_url
        .strip_suffix("/v1/graphql")
        .unwrap_or(hasura_url)
        .trim_end_matches('/');
    let authorization = format!("Bearer {access}");
    let read = Http::with_timeout(PROBE_TIMEOUT).request(
        "GET",
        &format!("{base}/api/rest/ivr/election-events/{event_id}"),
        Body::None,
        &[
            ("Authorization", &authorization),
            ("X-Hasura-Role", "election-event-read"),
        ],
    )?;
    let body = answer(&read)?;
    Ok(diagnose(200, None, Some(read.status), Some(&body)))
}

// ----- TelephoneVoting.py helpers ---------------------------------------------------------------

/// What the operator has not supplied; empty when the case may run.
fn missing_inputs(env: impl Fn(&str) -> Option<String>) -> String {
    let missing: Vec<&str> = [SIMULATOR, SECRETS[0], SECRETS[1]]
        .into_iter()
        .filter(|name| env(name).unwrap_or_default().trim().is_empty())
        .collect();
    if missing.is_empty() {
        return String::new();
    }
    format!(
        "Opt-in telephone case: set {} (the pinned Beyond ivr-cli and the ivr-service / ivr-voting client secrets \
         this stack's windmill gives imported realms)",
        missing.join(", ")
    )
}

struct Voter {
    username: String,
    password: String,
    date_of_birth: String,
}

/// Synthetic voters a keypad can identify: numeric username and PIN, distinct birth dates.
fn telephone_voters(count: i64) -> Result<Vec<Voter>, Failure> {
    if !(1..=31).contains(&count) {
        return Err(value_error("Between 1 and 31 telephone voters"));
    }
    Ok((0..count)
        .map(|i| Voter {
            username: (FIRST_USERNAME + i).to_string(),
            password: (FIRST_PIN + i).to_string(),
            date_of_birth: format!("1970-01-{:02}", i + 1),
        })
        .collect())
}

/// One CSV field as Python's `csv.writer` writes it (minimal quoting).
fn csv_field(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

/// The voters file for step-cli import-voters, with the columns the public driver reads.
fn census_csv(voters: &[Voter], area: &str, authorized: &str) -> String {
    let mut out = String::from(
        "username,area_name,email,email_verified,password,dateOfBirth,authorized-election-ids\n",
    );
    for voter in voters {
        let email = format!("{}@example.invalid", voter.username);
        let row = [
            voter.username.as_str(),
            area,
            &email,
            "true",
            &voter.password,
            &voter.date_of_birth,
            authorized,
        ];
        out.push_str(
            &row.iter()
                .map(|f| csv_field(f))
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push('\n');
    }
    out
}

/// The key of a candidate in a contest ordered alphabetically.
fn candidate_key(name: &str, names: &[String]) -> Result<String, Failure> {
    let mut ordered = names.to_vec();
    ordered.sort();
    match ordered.iter().position(|known| known == name) {
        Some(index) => Ok((index + 1).to_string()),
        None => Err(value_error(format!(
            "{} is not one of {}",
            py::repr_str(name),
            py::repr_list(&ordered)
        ))),
    }
}

/// One call's keys, in the steps of the public template (step-cli scripts/dtmf-template.example.txt).
fn call_script(candidate: &str) -> String {
    [
        "// Language select: English",
        "1",
        "// Authentication: date of birth then PIN",
        "{{DOB}}",
        "{{PIN}}",
        "// Eligibility declaration",
        "2",
        "// The only election on offer",
        "1",
        "// The election's language: English",
        "1",
        "// The contest: the chosen candidate, then confirm",
        candidate,
        "1",
        "// Ballot summary: submit",
        "0",
        "// Continue past the ballot receipt",
        "1",
        "",
    ]
    .join("\n")
}

/// One channel name per counted voter, sorted: `{"TELEPHONE": 2}` reads `["TELEPHONE", "TELEPHONE"]`.
/// A ballot that names no channel (release 10.1 annotations without `voting_channel`) reads "None".
fn stored_channels(voters_by_channel: &[(Json, Json)]) -> Result<Vec<String>, Failure> {
    let mut channels = Vec::new();
    for (name, count) in voters_by_channel {
        let count = match count {
            Json::String(text) => py::int(&Value::Str(text.clone()))?,
            other => other.as_i64().unwrap_or(0),
        };
        channels.extend(std::iter::repeat_n(py::str(name), count.max(0) as usize));
    }
    channels.sort();
    Ok(channels)
}

fn executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

/// The public driver's way out: `common.die` prints `Error: …` to standard
/// error and exits 1, which `_driven` reports as the case's failure.
fn driver_stopped(ctx: &mut Ctx<'_>, message: impl std::fmt::Display) -> Failure {
    let line = format!("Error: {message}");
    eprintln!("{line}");
    ctx.info(line);
    assertion("The public telephone driver stopped (1); see its messages above")
}

/// `common.log`: a `==> ` line on standard error.
fn driver_log(ctx: &mut Ctx<'_>, message: impl std::fmt::Display) {
    let line = format!("==> {message}");
    eprintln!("{line}");
    ctx.info(line);
}

fn find_ivr_cli(ctx: &mut Ctx<'_>, configured: &str) -> Result<String, Failure> {
    let path = Path::new(configured);
    if path.is_file() && executable(path) {
        return Ok(configured.to_string());
    }
    Err(driver_stopped(
        ctx,
        format!("telephone_run.ivr_cli_bin '{configured}' is not an executable file"),
    ))
}

fn port_open(host: &str, port: u16) -> bool {
    (host, port).to_socket_addrs().is_ok_and(|mut addresses| {
        addresses
            .any(|address| TcpStream::connect_timeout(&address, Duration::from_secs(1)).is_ok())
    })
}

/// `subprocess.run(["docker", *args])`; a missing `docker` raises as Python's does.
fn docker(args: &[&str], capture_stderr: bool) -> Result<std::process::Output, Failure> {
    let mut command = std::process::Command::new("docker");
    command
        .args(args)
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::piped());
    if !capture_stderr {
        command.stderr(std::process::Stdio::inherit());
    }
    command.output().map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => client::named(
            "FileNotFoundError",
            "[Errno 2] No such file or directory: 'docker'",
        ),
        _ => client::named("OSError", error),
    })
}

fn docker_inspect(name: &str, format: &str) -> Result<Option<String>, Failure> {
    let output = docker(&["inspect", name, "--format", format], true)?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok((output.status.success() && !text.is_empty()).then_some(text))
}

/// `shutil.which("docker")`.
fn docker_on_path() -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|directory| {
            let candidate = directory.join("docker");
            candidate.is_file() && executable(&candidate)
        })
    })
}

/// `subprocess.run([...], check=True, stdout=subprocess.DEVNULL)`.
fn docker_checked(args: &[&str]) -> Result<(), Failure> {
    let output = docker(args, false)?;
    if output.status.success() {
        return Ok(());
    }
    let code = output.status.code().unwrap_or_else(|| {
        use std::os::unix::process::ExitStatusExt;
        -output.status.signal().unwrap_or(0)
    });
    let command: Vec<String> = std::iter::once("docker")
        .chain(args.iter().copied())
        .map(str::to_string)
        .collect();
    Err(client::named(
        "CalledProcessError",
        process::called_process_error(&command, code),
    ))
}

/// The driver's session store: `VALKEY_URL`, a local one, or one it starts on
/// the compose stack's network.
fn resolve_valkey_url(ctx: &mut Ctx<'_>, configured: Option<String>) -> Result<String, Failure> {
    if let Some(configured) = configured.filter(|c| !c.is_empty()) {
        return Ok(configured);
    }
    if port_open("127.0.0.1", VALKEY_PORT) {
        return Ok(format!("redis://127.0.0.1:{VALKEY_PORT}"));
    }
    let Some(network) = docker_inspect(
        "keycloak",
        "{{range $k,$v := .NetworkSettings.Networks}}{{$k}}{{end}}",
    )?
    else {
        return Err(driver_stopped(
            ctx,
            format!(
                "no Redis-compatible session store reachable at 127.0.0.1:{VALKEY_PORT}, and couldn't find the \
                 compose network (no running 'keycloak' container) to start one on; set telephone_run.valkey_url"
            ),
        ));
    };
    let state = docker_inspect(VALKEY_CONTAINER_NAME, "{{.State.Status}}")?;
    if state.as_deref() != Some("running") {
        // start_valkey is True here, as TelephoneVoting passes it.
        if !docker_on_path() {
            return Err(driver_stopped(
                ctx,
                "no session store reachable and auto-start is disabled (telephone_run.start_valkey: false) \
                 or docker is unavailable; set telephone_run.valkey_url",
            ));
        }
        if state.is_some() {
            driver_log(
                ctx,
                format!("Restarting existing, stopped {VALKEY_CONTAINER_NAME}"),
            );
            docker_checked(&["start", VALKEY_CONTAINER_NAME])?;
        } else {
            driver_log(
                ctx,
                format!("Starting {VALKEY_CONTAINER_NAME} ({VALKEY_IMAGE}) on network {network}"),
            );
            docker_checked(&[
                "run",
                "-d",
                "--name",
                VALKEY_CONTAINER_NAME,
                "--network",
                &network,
                VALKEY_IMAGE,
            ])?;
        }
    }
    for _ in 0..30 {
        if port_open(VALKEY_CONTAINER_NAME, VALKEY_PORT) {
            return Ok(format!("redis://{VALKEY_CONTAINER_NAME}:{VALKEY_PORT}"));
        }
        ctx.check_timeout()?;
        std::thread::sleep(Duration::from_secs(1));
    }
    Err(driver_stopped(
        ctx,
        format!("{VALKEY_CONTAINER_NAME} did not become reachable on {network}"),
    ))
}

fn write_json(path: &Path, value: &Json) -> Result<(), Failure> {
    let text = py::Dumps {
        indent: Some(2),
        ..py::Dumps::DEFAULT
    }
    .write(value)
        + "\n";
    std::fs::write(path, text).map_err(|error| client::named("OSError", error))
}

fn os_error(error: std::io::Error) -> Failure {
    client::named("OSError", error)
}

// ----- The library ------------------------------------------------------------------------------

#[derive(Default)]
struct TelephoneVoting {
    voters: Vec<Voter>,
    calls: usize,
    valkey: Option<String>,
    census: Option<PathBuf>,
}

impl Library for TelephoneVoting {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

fn on(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut TelephoneVoting, &mut BatteryElection, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    ctx.on::<TelephoneVoting>(|me, ctx| {
        ctx.with_library::<BatteryElection, _>("BatteryElection", |election, ctx| {
            f(me, election, ctx)
        })?
        .map(|()| Value::None)
    })
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

impl TelephoneVoting {
    fn telephone_status(
        &self,
        ctx: &mut Ctx<'_>,
        election: &mut BatteryElection,
        status: &str,
    ) -> Result<(), Failure> {
        let event = election.event()?;
        election.step(
            ctx,
            &[
                "update-event-voting-status",
                "--election-event-id",
                &event,
                "--voting-status",
                status,
                "--voting-channel",
                "TELEPHONE",
            ],
            true,
        )?;
        let stored = election
            .election_statuses()?
            .get("telephone_voting_status")
            .cloned()
            .unwrap_or(Json::Null);
        if stored != json!(status) {
            return Err(assertion(format!(
                "The election's telephone voting status is {}, not {status}",
                py::str(&stored)
            )));
        }
        ctx.info(format!("Telephone voting is {status}."));
        Ok(())
    }

    /// Places one call.
    fn call(
        &mut self,
        ctx: &mut Ctx<'_>,
        election: &mut BatteryElection,
        number: i64,
        name: &str,
    ) -> Result<Call, Failure> {
        if !(1..=self.voters.len() as i64).contains(&number) {
            return Err(value_error(format!(
                "There are {} telephone voters",
                self.voters.len()
            )));
        }
        if self.valkey.is_none() {
            self.valkey = Some(resolve_valkey_url(ctx, env("VALKEY_URL"))?);
        }
        let valkey = self.valkey.clone().expect("just set");
        self.calls += 1;
        let event = election.event()?;
        let realm = event_realm(&event)?;
        let (keycloak_url, hasura_url) = (client::keycloak_url()?, client::hasura_url()?);
        let census = self.census.clone().ok_or_else(|| {
            Failure::fail("AttributeError: 'TelephoneVoting' object has no attribute 'census'")
        })?;
        let work = election
            .cli()?
            .directory
            .join(format!("telephone-call-{}", self.calls));
        std::fs::create_dir(&work).map_err(os_error)?;
        let summary = json!({
            "election_event_id": event, "keycloak_realm": realm, "keycloak_url": keycloak_url,
            "hasura_url": hasura_url, "voters_csv": census.to_string_lossy(), "voting_channel": "TELEPHONE",
        });
        std::fs::write(
            work.join("event.json"),
            py::Dumps {
                indent: Some(1),
                ..py::Dumps::DEFAULT
            }
            .write(&summary),
        )
        .map_err(os_error)?;
        let names: Vec<String> = election.names.values().map(py::str).collect();
        let template = call_script(&candidate_key(name, &names)?);
        let simulator = env(SIMULATOR).ok_or_else(|| py::key_error(SIMULATOR))?;
        let ivr_cli = find_ivr_cli(ctx, &simulator)?;
        let secrets = [
            env(SECRETS[0]).ok_or_else(|| py::key_error(SECRETS[0]))?,
            env(SECRETS[1]).ok_or_else(|| py::key_error(SECRETS[1]))?,
        ];

        // place_calls_for_tenant, for one call.
        let tenant_id = client::tenant_id()?;
        let hasura_base = hasura_url
            .strip_suffix("/v1/graphql")
            .unwrap_or(&hasura_url)
            .to_string();
        let out = work.join("out");
        std::fs::create_dir_all(out.join("inputs")).map_err(os_error)?;
        std::fs::create_dir_all(out.join("logs")).map_err(os_error)?;
        let phone_config = out.join("phone_config.json");
        let mut entries = Map::new();
        entries.insert(
            SYSTEM_NUMBER.into(),
            json!({
                "tenant_id": tenant_id, "election_event_id": event, "keycloak_realm": realm, "cluster_id": "dev",
                "region": "local", "environment": "dev", "keycloak_url": keycloak_url, "hasura_url": hasura_base,
                "default_language": "en", "enabled": true,
            }),
        );
        write_json(&phone_config, &json!({"entries": entries}))?;
        let mut reader =
            csv::Reader::from_path(&census).map_err(|error| client::named("OSError", error))?;
        let header: Vec<String> = reader
            .headers()
            .map_err(|error| Failure::fail(error.to_string()))?
            .iter()
            .map(str::to_string)
            .collect();
        let column = |name: &str| header.iter().position(|h| h == name);
        let (Some(username_col), Some(password_col)) = (column("username"), column("password"))
        else {
            return Err(driver_stopped(
                ctx,
                format!(
                    "{} has no username/password columns (header: {})",
                    census.display(),
                    header.join(",")
                ),
            ));
        };
        let dob_col = column("dateOfBirth");
        let mut input = None;
        for record in reader.records().skip((number - 1) as usize) {
            let record = record.map_err(|error| Failure::fail(error.to_string()))?;
            let (voter_id, pin) = (
                record.get(username_col).unwrap_or(""),
                record.get(password_col).unwrap_or(""),
            );
            if voter_id.is_empty() || pin.is_empty() {
                continue;
            }
            let dob = dob_col
                .and_then(|c| record.get(c))
                .unwrap_or("")
                .replace('-', "");
            let rendered = template
                .replace("{{VOTER_ID}}", voter_id)
                .replace("{{PIN}}", pin)
                .replace("{{DOB}}", &dob);
            let path = out.join("inputs").join(format!("call-{voter_id}.txt"));
            std::fs::write(&path, rendered).map_err(os_error)?;
            input = Some((voter_id.to_string(), path));
            break;
        }
        let Some((voter_id, input)) = input else {
            return Err(driver_stopped(
                ctx,
                format!(
                    "no voter rows found in {} after skipping voter_offset {}",
                    census.display(),
                    number - 1
                ),
            ));
        };
        let caller = format!(
            "+1555{:07}",
            voter_id
                .parse::<i64>()
                .map_err(|error| client::named("ValueError", error))?
        );
        let rust_log = env("RUST_LOG").unwrap_or_else(|| "info".into());
        let phone_config = phone_config.to_string_lossy().into_owned();
        let call_env = [
            ("PHONE_CONFIG_PATH", phone_config.as_str()),
            ("VALKEY_URL", valkey.as_str()),
            ("KEYCLOAK_IVR_SERVICE_CLIENT_ID", SERVICE_CLIENT),
            ("KEYCLOAK_IVR_SERVICE_CLIENT_SECRET", secrets[0].as_str()),
            ("KEYCLOAK_IVR_VOTING_CLIENT_ID", VOTING_CLIENT),
            ("KEYCLOAK_IVR_VOTING_CLIENT_SECRET", secrets[1].as_str()),
            ("RUST_LOG", rust_log.as_str()),
        ];
        let args: Vec<String> = [
            "--bundle",
            "dev",
            "--system-number",
            SYSTEM_NUMBER,
            "--number",
            &caller,
            "--input-file",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .chain([input.to_string_lossy().into_owned()])
        .collect();
        let log_path = out.join("logs").join(format!("call-{voter_id}.log"));
        let (code, log) = match process::run_merged(
            &*ctx,
            Path::new(&ivr_cli),
            &args,
            Duration::from_secs(CALL_TIMEOUT_SECS),
            &call_env,
        ) {
            Ok(finished) => (finished.code, finished.raw_stdout),
            Err(NotFinished::TimedOut(partial)) => {
                // The driver streams the call to its log, so what the call printed
                // before the kill stays there and is still searched.
                std::fs::write(&log_path, &partial.raw_stdout).map_err(os_error)?;
                ctx.check_timeout()?;
                // match bash `timeout`'s exit code on kill
                (124, partial.raw_stdout)
            }
            Err(NotFinished::Spawn(error)) => return Err(client::named("OSError", error)),
        };
        std::fs::write(&log_path, &log).map_err(os_error)?;
        // The driver reads the log back with `read_text(errors="replace")`.
        let log = process::universal_newlines(&log);
        std::fs::write(out.join("exit_codes.csv"), format!("{voter_id},{code}\n"))
            .map_err(os_error)?;
        let marker = RegexBuilder::new(SUCCESS_MARKER)
            .case_insensitive(true)
            .build()
            .expect("valid pattern");
        let reached = marker.is_match(&log);
        std::fs::write(
            out.join("results.csv"),
            format!("voter_id,exit_code,ballot_cast\n{voter_id},{code},{reached}\n"),
        )
        .map_err(os_error)?;
        let logs_dir = out.join("logs");
        ctx.info(format!(
            "Telephone voter {number}'s call {} the ballot locator; its log is {}.",
            if reached { "reached" } else { "did not reach" },
            logs_dir.display()
        ));
        Ok(Call { code, log, reached })
    }
}

/// What one call did: ivr-cli's exit code, its log and whether it reached the ballot locator.
struct Call {
    code: i32,
    log: String,
    reached: bool,
}

/// The prompt the IVR plays when telephone voting is not open: the event's own
/// `ivr:prompts` text in the call's language, else ivr-core's built-in one.
///
/// # Errors
/// When the event configures an empty prompt: every log contains it, so it
/// could not show the call was turned away.
fn closed_prompt(document: &Json) -> Result<String, Failure> {
    let prompts = match document["election_event"]["annotations"].get(EVENT_ANNOTATIONS[1]) {
        Some(Json::String(text)) => py::json_loads(text)?,
        Some(other) => other.clone(),
        None => Json::Null,
    };
    let prompt = prompts[CALL_LANGUAGE][CLOSED_PROMPT_KEY]
        .as_str()
        .unwrap_or(BUILTIN_CLOSED_PROMPT);
    if prompt.trim().is_empty() {
        return Err(assertion(format!(
            "The event's {} prompt {CLOSED_PROMPT_KEY} in {CALL_LANGUAGE} is empty, so no call \
             log could show it",
            EVENT_ANNOTATIONS[1]
        )));
    }
    Ok(prompt.to_string())
}

/// Why a call that should have been turned away was not: `None` when ivr-cli
/// ended the session cleanly after the closed prompt, without a ballot locator.
fn not_turned_away(call: &Call, prompt: &str) -> Option<String> {
    if call.reached {
        return Some("reached the ballot locator".into());
    }
    if call.code != 0 || !call.log.contains(SESSION_ENDED) {
        return Some(format!(
            "did not end cleanly (ivr-cli exit {}), so it was not turned away",
            call.code
        ));
    }
    // The prompt must be played before the session ends, not after it.
    let ended = call.log.rfind(SESSION_ENDED).unwrap_or(0);
    if !call.log[..ended].contains(prompt) {
        return Some(format!(
            "ended without the closed-voting prompt {} before the session ended",
            py::repr_str(prompt)
        ));
    }
    None
}

fn kw_require(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    let reason = missing_inputs(env);
    if !reason.is_empty() {
        return Err(Failure {
            message: reason,
            kind: FailureKind::Skip,
        });
    }
    let simulator = env(SIMULATOR).unwrap_or_default();
    if !executable(Path::new(simulator.trim())) {
        return Err(assertion(format!(
            "{SIMULATOR} does not name an executable ivr-cli"
        )));
    }
    ctx.info("Using the operator's ivr-cli.");
    Ok(Value::None)
}

fn kw_add_voters(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let count = py::int(args.get("count")?)?;
    on(ctx, |me, election, ctx| {
        me.voters = telephone_voters(count)?;
        let mut authorized: Vec<String> = election
            .elections
            .iter()
            .map(|row| {
                row.get("external_id")
                    .map_or_else(|| "None".into(), py::str)
            })
            .collect();
        authorized.sort();
        let path = election.cli()?.directory.join("telephone-voters.csv");
        std::fs::write(
            &path,
            census_csv(&me.voters, fixtures::AREA_NAME, &authorized.join("|")),
        )
        .map_err(os_error)?;
        let (event, text) = (election.event()?, path.to_string_lossy().into_owned());
        election.step(
            ctx,
            &[
                "import-voters",
                "--election-event-id",
                &event,
                "--file-path",
                &text,
                "--is-local",
            ],
            true,
        )?;
        me.census = Some(path);
        ctx.info(format!("Imported {count} synthetic telephone voters."));
        Ok(())
    })
}

fn kw_apply_ivr(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |_, election, ctx| {
        let source = canonical()?;
        let tenant = client::tenant_id()?;
        apply_parts(&mut election.document, &source, &tenant)?;
        check_parts(&election.document, &source, &tenant)?;
        ctx.info(
            "The event carries the canonical IVR clients, flow, service account and annotations.",
        );
        Ok(())
    })
}

fn kw_probe(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |_, election, ctx| {
        let event = election.event()?;
        let secret = env(SECRETS[0]).ok_or_else(|| py::key_error(SECRETS[0]))?;
        let finding = probe(
            &client::keycloak_url()?,
            &event_realm(&event)?,
            SERVICE_CLIENT,
            &secret,
            &client::hasura_url()?,
            &event,
        )?;
        if let Some(finding) = finding {
            return Err(assertion(format!("Telephone setup: {finding}")));
        }
        ctx.info("The ivr-service client reads the election event.");
        Ok(())
    })
}

fn kw_open(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, election, ctx| {
        me.telephone_status(ctx, election, "OPEN")
    })
}

fn kw_close(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, election, ctx| {
        me.telephone_status(ctx, election, "CLOSED")
    })
}

fn kw_call(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (number, name) = (py::int(args.get("number")?)?, args.string("name")?);
    on(ctx, |me, election, ctx| {
        if !me.call(ctx, election, number, &name)?.reached {
            return Err(assertion(format!(
                "Telephone voter {number}'s call did not reach the ballot locator"
            )));
        }
        Ok(())
    })
}

fn kw_turned_away(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (number, name) = (py::int(args.get("number")?)?, args.string("name")?);
    on(ctx, |me, election, ctx| {
        let prompt = closed_prompt(&election.document)?;
        let call = me.call(ctx, election, number, &name)?;
        if let Some(finding) = not_turned_away(&call, &prompt) {
            return Err(assertion(format!(
                "Telephone voter {number}'s call {finding}"
            )));
        }
        ctx.info(format!(
            "Telephone voter {number}'s call was told voting is not open and ended."
        ));
        Ok(())
    })
}

fn kw_check_stored(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (count, channel) = (py::int(args.get("count")?)?, args.string("channel")?);
    on(ctx, |_, election, ctx| {
        let channels = stored_channels(&election.channel_counts(&election.election()?)?)?;
        let expected: Vec<String> =
            std::iter::repeat_n(channel.clone(), count.max(0) as usize).collect();
        if channels != expected {
            return Err(assertion(format!(
                "The event stores ballots through {}, expected {}",
                py::repr_list(&channels),
                py::repr_list(&expected)
            )));
        }
        ctx.info(format!(
            "The event stores {count} ballot(s), each cast through the {channel} channel."
        ));
        Ok(())
    })
}

/// The library definition.
pub fn library() -> LibraryDef {
    LibraryDef {
        name: "TelephoneVoting".into(),
        scope: Scope::Test,
        create: || Box::new(TelephoneVoting::default()),
        keywords: vec![
            KeywordDef::native("the operator has supplied the pinned Beyond telephone simulator", &[], kw_require),
            KeywordDef::native("${count:\\d+} telephone voters with a date of birth and a PIN join the census", &[], kw_add_voters),
            KeywordDef::native("the event carries the public telephone fixture's IVR configuration", &[], kw_apply_ivr),
            KeywordDef::native("the ivr-service client should read the election event", &[], kw_probe),
            KeywordDef::native("the administrator opens telephone voting", &[], kw_open),
            KeywordDef::native("the administrator closes telephone voting", &[], kw_close),
            KeywordDef::native("telephone voter ${number:\\d+} calls and chooses ${name}", &[], kw_call),
            KeywordDef::native(
                "telephone voter ${number:\\d+} calls to choose ${name} and is turned away before the ballot locator",
                &[],
                kw_turned_away,
            ),
            KeywordDef::native(
                "the event should store ${count:\\d+} ballots, each cast through the ${channel} channel",
                &[],
                kw_check_stored,
            ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_is_turned_away_only_by_a_clean_end_after_the_closed_prompt() {
        let closed = "> Voting is closed.\n[IVR session ended]\n";
        let call = |code: i32, log: &str, reached: bool| Call {
            code,
            log: log.into(),
            reached,
        };
        assert_eq!(
            not_turned_away(&call(0, closed, false), "Voting is closed."),
            None
        );
        for (turned, finding) in [
            (call(0, closed, true), "reached the ballot locator"),
            (
                call(124, "> Voting is closed.\n", false),
                "ivr-cli exit 124",
            ),
            (
                call(101, "thread 'main' panicked", false),
                "ivr-cli exit 101",
            ),
            (call(0, "> Welcome\n", false), "did not end cleanly"),
            (
                call(0, "> System error\n[IVR session ended]\n", false),
                "without the closed-voting prompt",
            ),
            // Review N4: the prompt after the session ended is not the call's.
            (
                call(
                    0,
                    "> Welcome\n[IVR session ended]\n> Voting is closed.\n",
                    false,
                ),
                "before the session ended",
            ),
        ] {
            let found = not_turned_away(&turned, "Voting is closed.").expect(finding);
            assert!(found.contains(finding), "{found}");
        }
    }

    #[test]
    fn the_closed_prompt_is_the_event_s_own_or_the_built_in_one() {
        let prompts = json!({"en": {"election_closed": "The period is closed."}}).to_string();
        let document = json!({"election_event": {"annotations": {"ivr:prompts": prompts}}});
        assert_eq!(closed_prompt(&document).unwrap(), "The period is closed.");
        assert_eq!(
            closed_prompt(&json!({"election_event": {"annotations": {}}})).unwrap(),
            BUILTIN_CLOSED_PROMPT
        );
        let canonical = canonical().unwrap();
        assert!(closed_prompt(&canonical)
            .unwrap()
            .contains("voting period is closed"));
        // Review N4: an empty prompt is in every log.
        let empty = json!({"en": {"election_closed": " "}}).to_string();
        let document = json!({"election_event": {"annotations": {"ivr:prompts": empty}}});
        assert!(closed_prompt(&document).is_err());
    }

    #[test]
    fn missing_inputs_names_what_is_unset() {
        let none = missing_inputs(|_| None);
        assert!(none.starts_with(&format!(
            "Opt-in telephone case: set {SIMULATOR}, {}, {}",
            SECRETS[0], SECRETS[1]
        )));
        assert_eq!(missing_inputs(|_| Some("x".into())), "");
    }

    #[test]
    fn voters_census_and_keys() {
        let voters = telephone_voters(2).unwrap();
        assert_eq!(
            (
                voters[1].username.as_str(),
                voters[1].password.as_str(),
                voters[1].date_of_birth.as_str()
            ),
            ("9002", "4802", "1970-01-02")
        );
        assert!(telephone_voters(32).is_err());
        let csv = census_csv(&voters, "Council district", "a|b");
        assert_eq!(
            csv.lines().nth(1),
            Some("9001,Council district,9001@example.invalid,true,4801,1970-01-01,a|b")
        );
        let names = vec!["Carol".to_string(), "Alice".to_string(), "Bob".to_string()];
        assert_eq!(candidate_key("Bob", &names).unwrap(), "2");
        assert!(candidate_key("Dave", &names).is_err());
        assert!(call_script("2").contains("\n2\n1\n// Ballot summary"));
        assert_eq!(
            stored_channels(&[
                (json!("TELEPHONE"), json!(2)),
                (json!("ONLINE"), json!("1")),
                (json!("KIOSK"), json!(0))
            ])
            .unwrap(),
            ["ONLINE", "TELEPHONE", "TELEPHONE"]
        );
        assert!(stored_channels(&[]).unwrap().is_empty());
        assert_eq!(
            stored_channels(&[(json!("TELEPHONE"), json!(1)), (Json::Null, json!(1))]).unwrap(),
            ["None", "TELEPHONE"]
        );
    }

    #[test]
    fn diagnose_names_codes_only() {
        assert!(
            diagnose(401, Some(&json!("unauthorized_client")), None, None)
                .unwrap()
                .contains("HTTP 401, unauthorized_client")
        );
        let jwt = json!({"errors": [{"extensions": {"code": "invalid-jwt"}}]});
        assert!(diagnose(200, None, Some(400), Some(&jwt))
            .unwrap()
            .contains("invalid-jwt"));
        let denied = json!({"code": "access-denied"});
        assert!(diagnose(200, None, Some(403), Some(&denied))
            .unwrap()
            .contains("codes ['access-denied']"));
        assert!(
            diagnose(200, None, Some(200), Some(&json!({"election_event": []})))
                .unwrap()
                .contains("no row")
        );
        assert_eq!(
            diagnose(
                200,
                None,
                Some(200),
                Some(&json!({"election_event": [{"id": 1}]}))
            ),
            None
        );
    }

    /// From `Probe.test_the_probe_reads_with_the_simulators_election_event_role`.
    #[test]
    fn the_probe_reads_with_the_simulators_election_event_role() {
        let http =
            crate::test_support::FakeHttp::serve(|request: &crate::test_support::Request| {
                if request.path.ends_with("/protocol/openid-connect/token") {
                    (200, json!({"access_token": "test"}).to_string())
                } else {
                    (
                        200,
                        json!({"election_event": [{"id": "event"}]}).to_string(),
                    )
                }
            });
        let base = http.base.clone();
        assert_eq!(
            probe(
                &base,
                "realm",
                "client",
                "secret",
                &format!("{base}/v1/graphql"),
                "event"
            )
            .unwrap(),
            None
        );
        let requests = http.requests();
        assert_eq!(
            requests[0].path,
            "/realms/realm/protocol/openid-connect/token"
        );
        let read = &requests[1];
        assert_eq!(read.header("X-Hasura-Role"), Some("election-event-read"));
        assert_eq!(read.header("Authorization"), Some("Bearer test"));
        assert_eq!(read.path, "/api/rest/ivr/election-events/event");
    }

    /// From `Probe.test_a_rest_error_names_the_code_without_the_message`.
    #[test]
    fn a_rest_error_names_the_code_without_the_message() {
        let body = json!({"code": "validation-failed", "error": "private text"});
        let finding = diagnose(200, None, Some(400), Some(&body)).unwrap();
        assert!(finding.contains("validation-failed"), "{finding}");
        assert!(!finding.contains("private text"), "{finding}");
    }

    /// From `Probe.test_a_refused_service_token`.
    #[test]
    fn a_refused_service_token() {
        let found = diagnose(401, Some(&json!("unauthorized_client")), None, None).unwrap();
        assert!(found.contains("ivr-service token"), "{found}");
        assert!(found.contains("unauthorized_client"), "{found}");
    }

    /// From `Probe.test_an_invalid_jwt_is_told_apart`.
    #[test]
    fn an_invalid_jwt_is_told_apart() {
        let body = json!({"errors": [{"extensions": {"code": "invalid-jwt"}, "message": "x"}]});
        let found = diagnose(200, None, Some(200), Some(&body)).unwrap();
        assert!(found.contains("invalid-jwt"), "{found}");
        assert!(found.contains("signing key"), "{found}");
    }

    /// From `Probe.test_an_unexpected_status_names_it_without_the_body`.
    #[test]
    fn an_unexpected_status_names_it_without_the_body() {
        let body = json!({"errors": [{"extensions": {"code": "access-denied"}, "message": "secret detail"}]});
        let found = diagnose(200, None, Some(401), Some(&body)).unwrap();
        assert!(found.contains("401"), "{found}");
        assert!(found.contains("access-denied"), "{found}");
        assert!(!found.contains("secret detail"), "{found}");
    }

    #[test]
    fn the_canonical_fixture_has_the_ivr_parts() {
        let source = canonical().unwrap();
        let mut document = source.clone();
        apply_parts(&mut document, &source, "tenant").unwrap();
        check_parts(&document, &source, "tenant").unwrap();
        let mut battery = fixtures::council_event("http://127.0.0.1:3000", "t").unwrap();
        apply_parts(&mut battery, &source, "tenant").unwrap();
        check_parts(&battery, &source, "tenant").unwrap();
    }

    // Ported from test_ivr_fixture.py: the telephone case's event carries the public
    // telephone fixture's IVR parts, field for field.

    fn battery_event() -> Json {
        fixtures::council_event("http://127.0.0.1:3000", "telephone-test").unwrap()
    }

    /// CanonicalParts.test_the_battery_event_alone_lacks_the_service_account
    #[test]
    fn the_battery_event_alone_lacks_the_service_account() {
        assert!(check_parts(&battery_event(), &canonical().unwrap(), "tenant").is_err());
    }

    /// CanonicalParts.test_the_prepared_event_matches_the_canonical_parts
    #[test]
    fn the_prepared_event_matches_the_canonical_parts() {
        let source = canonical().unwrap();
        let mut document = battery_event();
        apply_parts(&mut document, &source, "tenant").unwrap();
        check_parts(&document, &source, "tenant").unwrap();
        let users: Vec<&Json> = document["keycloak_event_realm"]["users"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|user| user["username"] == json!(SERVICE_USER))
            .collect();
        assert_eq!(users.len(), 1);
        assert_eq!(users[0]["attributes"]["tenant-id"], json!(["tenant"]));
        assert_eq!(
            users[0]["realmRoles"],
            service_user(&source).unwrap()["realmRoles"]
        );
        let annotations = &document["election_event"]["annotations"];
        for key in EVENT_ANNOTATIONS {
            assert_eq!(
                annotations[key], source["election_event"]["annotations"][key],
                "{key}"
            );
        }
    }

    /// CanonicalParts.test_drift_in_a_service_role_fails
    #[test]
    fn drift_in_a_service_role_fails() {
        let source = canonical().unwrap();
        let mut document = battery_event();
        apply_parts(&mut document, &source, "tenant").unwrap();
        let mut drifted = source.clone();
        let user = drifted["keycloak_event_realm"]["users"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|user| user["username"] == json!(SERVICE_USER))
            .unwrap();
        let roles = user["realmRoles"].as_array_mut().unwrap();
        let read = roles
            .iter()
            .position(|role| role == "election-event-read")
            .expect("the canonical service account reads election events");
        roles.remove(read);
        assert!(check_parts(&document, &drifted, "tenant").is_err());
    }

    /// CanonicalParts.test_no_client_secret_is_carried
    #[test]
    fn no_client_secret_is_carried() {
        let mut document = battery_event();
        apply_parts(&mut document, &canonical().unwrap(), "tenant").unwrap();
        for client in ivr_clients(&document) {
            let secret = client
                .get("secret")
                .filter(|secret| !super::super::settings::is_falsy(secret))
                .map_or("*".to_string(), py::str);
            assert!(secret.chars().all(|c| c == '*'), "{}", client["clientId"]);
        }
        assert!(service_user(&document)
            .unwrap_or_else(|| json!({}))
            .get("credentials")
            .is_none());
    }

    // Ported from CensusTests and KeysTests in test_telephone_voting.py.

    /// CensusTests.test_telephone_voters_have_numeric_usernames_pins_and_distinct_birth_dates
    #[test]
    fn telephone_voters_have_numeric_usernames_pins_and_distinct_birth_dates() {
        let voters = telephone_voters(3).unwrap();
        let field = |read: fn(&Voter) -> &str| voters.iter().map(read).collect::<Vec<_>>();
        assert_eq!(field(|v| &v.username), ["9001", "9002", "9003"]);
        assert_eq!(field(|v| &v.password), ["4801", "4802", "4803"]);
        assert_eq!(
            field(|v| &v.date_of_birth),
            ["1970-01-01", "1970-01-02", "1970-01-03"]
        );
    }

    /// CensusTests.test_the_census_file_has_the_columns_import_voters_and_the_public_driver_read
    #[test]
    fn the_census_file_has_the_columns_import_voters_and_the_public_driver_read() {
        let text = census_csv(&telephone_voters(1).unwrap(), "Area", "e1|e2");
        let mut reader = csv::Reader::from_reader(text.as_bytes());
        let header = reader.headers().unwrap().clone();
        let rows: Vec<std::collections::BTreeMap<String, String>> = reader
            .records()
            .map(|record| {
                header
                    .iter()
                    .zip(record.unwrap().iter())
                    .map(|(key, value)| (key.to_string(), value.to_string()))
                    .collect()
            })
            .collect();
        let expected: std::collections::BTreeMap<String, String> = [
            ("username", "9001"),
            ("area_name", "Area"),
            ("email", "9001@example.invalid"),
            ("email_verified", "true"),
            ("password", "4801"),
            ("dateOfBirth", "1970-01-01"),
            ("authorized-election-ids", "e1|e2"),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
        assert_eq!(rows, [expected]);
    }

    /// KeysTests.test_candidates_are_numbered_in_alphabetical_order_from_one
    #[test]
    fn candidates_are_numbered_in_alphabetical_order_from_one() {
        let names = ["Carol", "Alice", "Bob"].map(String::from);
        let keys: Vec<String> = ["Alice", "Bob", "Carol"]
            .iter()
            .map(|name| candidate_key(name, &names).unwrap())
            .collect();
        assert_eq!(keys, ["1", "2", "3"]);
        assert!(candidate_key("Dave", &["Alice", "Bob"].map(String::from)).is_err());
    }

    /// KeysTests.test_one_call_keys_the_documented_steps_with_the_choice_in_the_contest
    /// and test_the_script_keeps_the_placeholders_the_public_driver_fills
    #[test]
    fn one_call_keys_the_documented_steps_with_the_choice_in_the_contest() {
        let script = call_script("2");
        let keys: Vec<&str> = script
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with("//"))
            .collect();
        assert_eq!(
            keys,
            ["1", "{{DOB}}", "{{PIN}}", "2", "1", "1", "2", "1", "0", "1"]
        );
        let script = call_script("1");
        assert!(script.contains("{{DOB}}") && script.contains("{{PIN}}"));
    }
}
