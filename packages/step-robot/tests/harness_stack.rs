// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! What the Robot battery's stack and scripts promise, read from the checkout:
//! the Compose stack, the shipped JWKS cache policy, the free-space gate, the
//! lane guard and the portal overlay. Ported from StackIsolationTests,
//! JwksCachePolicyTests, FreeSpaceGateTests, LaneGuardTests and
//! PortalOverlayTests in scripts/e2e/test_robot.py.
//!
//! The Compose cases resolve the configuration with `docker compose config`
//! (nothing is started) and are skipped without docker. The resolved
//! configuration holds development credentials: it is never printed.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use regex::Regex;
use serde_json::Value as Json;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout")
}

fn read(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// Whether `docker` is on the PATH, as `shutil.which("docker")`.
fn docker() -> bool {
    let found = std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|directory| directory.join("docker").is_file())
    });
    if !found {
        eprintln!("skipped: needs docker compose to resolve the configuration");
    }
    found
}

/// Python's truthiness of an optional JSON value.
fn truthy(value: Option<&Json>) -> bool {
    match value {
        None | Some(Json::Null) => false,
        Some(Json::Bool(flag)) => *flag,
        Some(Json::String(text)) => !text.is_empty(),
        Some(Json::Array(items)) => !items.is_empty(),
        Some(Json::Object(map)) => !map.is_empty(),
        Some(Json::Number(number)) => number.as_f64() != Some(0.0),
    }
}

/// What Compose resolved: its exit status, the services when it succeeded,
/// and the directory the copy of `.devcontainer` was in.
struct Resolved {
    status: i32,
    services: Option<Json>,
}

/// The backend E2E stack (docker-compose.yml, docker-compose-ci.yml) and
/// `overlays` as Compose resolves them, from a copy of `.devcontainer` so a
/// missing `.env` is never created in the checkout. `environment` sets
/// (`Some`) or removes (`None`) variables.
fn compose_config(overlays: &[&str], environment: &[(&str, Option<&str>)]) -> Resolved {
    let directory = tempfile::tempdir().expect("temporary directory");
    let copy = directory.path().join(".devcontainer");
    std::fs::create_dir(&copy).expect(".devcontainer");
    let devcontainer = root().join(".devcontainer");
    for entry in std::fs::read_dir(&devcontainer)
        .expect(".devcontainer")
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("docker-compose") && name.ends_with(".yml") {
            std::fs::copy(entry.path(), copy.join(&name)).expect("compose file");
        }
    }
    for name in [".env.development", ".env"] {
        std::fs::copy(devcontainer.join(".env.development"), copy.join(name)).expect("env file");
    }
    let path = directory.path().to_string_lossy().into_owned();
    let mut command = Command::new("docker");
    command
        .args(["compose", "-p", "robot-image-test"])
        .args(["--env-file", ".devcontainer/.env.development"])
        .args(["--profile", "full", "--profile", "e2e"]);
    for file in [
        ".devcontainer/docker-compose.yml",
        ".devcontainer/docker-compose-ci.yml",
    ]
    .iter()
    .chain(overlays)
    {
        command.args(["-f", file]);
    }
    command
        .args(["config", "--format", "json"])
        .current_dir(directory.path())
        .env("STEP_E2E_BIN_DIR", &path)
        .env("STEP_E2E_OUTPUT_DIR", &path);
    for (name, value) in environment {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    let output = command.output().expect("running docker compose config");
    let status = output.status.code().unwrap_or(-1);
    let services = (status == 0).then(|| {
        let config: Json = serde_json::from_slice(&output.stdout).expect("Compose's JSON");
        config["services"].clone()
    });
    Resolved { status, services }
}

/// The services, failing (with the status only) when Compose refuses.
fn compose_services(environment: &[(&str, Option<&str>)]) -> Json {
    let resolved = compose_config(&[], environment);
    assert_eq!(
        resolved.status, 0,
        "docker compose config failed with status {}",
        resolved.status
    );
    resolved.services.expect("services")
}

/// A bash array assigned in scripts/e2e/run.sh.
fn run_sh_array(name: &str) -> Vec<String> {
    let text = read("scripts/e2e/run.sh");
    let pattern = Regex::new(&format!(r"(?m)^{name}=\(([^)]*)\)")).expect("pattern");
    pattern.captures(&text).expect("the array")[1]
        .split_whitespace()
        .map(String::from)
        .collect()
}

// ----- StackIsolationTests ----------------------------------------------------------------------

/// Bind mounts that may be written: the driver writes its results;
/// docker-compose-ci.yml keeps the base file's writable checkout mount for b4v6
/// (reported, not changed by this harness).
const WRITABLE_BINDS: [(&str, &str); 2] = [("driver", "/out"), ("b4v6", "/workspaces")];

#[test]
fn services_own_their_data_and_publish_no_host_ports() {
    if !docker() {
        return;
    }
    let services = compose_services(&[]);
    let mut visited = BTreeSet::new();
    let mut pending = run_sh_array("SERVICES");
    pending.push("driver".into());
    while let Some(name) = pending.pop() {
        if !visited.insert(name.clone()) {
            continue;
        }
        let service = &services[name.as_str()];
        assert!(service.is_object(), "{name} is not a service");
        assert!(!truthy(service.get("ports")), "{name} publishes ports");
        assert!(
            !truthy(service.get("container_name")),
            "{name} has a container name"
        );
        assert_ne!(
            service.get("network_mode"),
            Some(&Json::from("host")),
            "{name}"
        );
        for mount in service["volumes"].as_array().into_iter().flatten() {
            let target = mount["target"].as_str().unwrap_or_default();
            if mount["type"] == "bind" && !WRITABLE_BINDS.contains(&(name.as_str(), target)) {
                assert!(truthy(mount.get("read_only")), "{name}: {target}");
            }
            if mount["type"] == "volume" {
                let source = mount["source"].as_str().unwrap_or_default();
                assert!(!source.starts_with('/'), "{name}: {target}");
            }
        }
        if let Some(depends) = service["depends_on"].as_object() {
            pending.extend(depends.keys().cloned());
        }
    }
    // Native trustees and B4; nothing of 10.1's B3, Braid board, immudb or RabbitMQ.
    for name in [
        "b4v6",
        "postgres-b4v6",
        "trustee1",
        "trustee2",
        "harvest",
        "windmill",
    ] {
        assert!(visited.contains(name), "{name} is not in the stack");
    }
    for name in ["immudb", "immudb-init", "rabbitmq", "b3", "postgres-b3"] {
        assert!(services.get(name).is_none(), "{name} is in the stack");
    }
}

// ----- JwksCachePolicyTests ---------------------------------------------------------------------
// Signing-key freshness: Hasura re-reads the published realm keys when their
// Cache-Control expires, and refuses a fresh event realm's tokens (invalid-jwt) until then.

const JWKS_POLICY: &str = "AWS_S3_JWKS_CACHE_POLICY";

#[test]
fn shipped_defaults_cache_the_key_document_for_one_second() {
    for name in [
        ".devcontainer/.env.development",
        ".devcontainer/.env.remote-deployment.example",
        "scripts/airgap-files/.env",
    ] {
        let values: Vec<String> = read(name)
            .lines()
            .map(str::trim)
            .filter_map(|line| line.strip_prefix(&format!("{JWKS_POLICY}=")))
            .map(|value| value.trim().trim_matches(['"', '\'']).to_string())
            .collect();
        assert_eq!(values, ["max-age=1"], "{name}");
    }
}

#[test]
fn standalone_guide_uploads_certs_with_one_second_policy() {
    let guide = "docs/docusaurus/docs/10-try_it_out/01-full-standalone-deployment/01-full-standalone-deployment.md";
    let text = read(guide);
    let uploads: Vec<&str> = text
        .lines()
        .filter(|line| {
            line.contains("mc cp") && line.contains("certs.json") && line.contains("Cache-Control")
        })
        .map(str::trim)
        .collect();
    assert!(!uploads.is_empty(), "{guide}");
    for line in uploads {
        assert!(
            line.contains("--attr Cache-Control=max-age=1 "),
            "{guide}: {line}"
        );
    }
}

#[test]
fn windmill_and_the_driver_receive_the_operator_policy() {
    if !docker() {
        return;
    }
    let services = compose_services(&[(JWKS_POLICY, Some("max-age=7"))]);
    assert_eq!(
        services["windmill"]["environment"][JWKS_POLICY],
        "max-age=7"
    );
    assert_eq!(services["driver"]["environment"][JWKS_POLICY], "max-age=7");
}

#[test]
fn the_stack_publishes_with_the_shipped_policy_by_default() {
    if !docker() {
        return;
    }
    let services = compose_services(&[(JWKS_POLICY, None)]);
    assert_eq!(
        services["windmill"]["environment"][JWKS_POLICY],
        "max-age=1"
    );
}

// ----- FreeSpaceGateTests -----------------------------------------------------------------------

/// scripts/e2e/free_space.sh for the "stack lane" phase.
fn gate(
    minimum: &str,
    warning: Option<&str>,
    paths: &[&Path],
    github: bool,
) -> std::process::Output {
    let mut command = Command::new("bash");
    command
        .arg(root().join("scripts/e2e/free_space.sh"))
        .arg("stack lane")
        .args(paths)
        .env_remove("GITHUB_ACTIONS")
        .env_remove("STEP_E2E_WARN_FREE_GB")
        .env("STEP_E2E_MIN_FREE_GB", minimum);
    if let Some(warning) = warning {
        command.env("STEP_E2E_WARN_FREE_GB", warning);
    }
    if github {
        command.env("GITHUB_ACTIONS", "true");
    }
    command.output().expect("running free_space.sh")
}

/// Whole free GB under `path`, as `shutil.disk_usage(path).free // 1024**3`.
fn free_gb(path: &Path) -> u64 {
    let output = Command::new("df")
        .args(["-Pk", "--"])
        .arg(path)
        .output()
        .expect("df");
    let text = String::from_utf8_lossy(&output.stdout);
    let kilobytes: u64 = text
        .lines()
        .nth(1)
        .and_then(|line| line.split_whitespace().nth(3))
        .and_then(|value| value.parse().ok())
        .expect("df's available column");
    kilobytes / 1024 / 1024
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn enough_space_passes_and_prints_what_it_measured() {
    let directory = tempfile::tempdir().expect("tempdir");
    let free = free_gb(directory.path());
    let result = gate("0", Some("0"), &[directory.path()], false);
    assert_eq!(result.status.code(), Some(0), "{}", text(&result.stderr));
    let expected = format!(
        "Free space for the stack lane under {}: {free}.",
        directory.path().display()
    );
    assert!(
        text(&result.stdout).contains(&expected),
        "{}",
        text(&result.stdout)
    );
    assert_eq!(text(&result.stderr), "");
}

#[test]
fn less_than_the_minimum_fails_and_names_the_path() {
    let directory = tempfile::tempdir().expect("tempdir");
    let needed = free_gb(directory.path()) + 1;
    let result = gate(&needed.to_string(), None, &[directory.path()], false);
    assert_eq!(result.status.code(), Some(1));
    let expected = format!(
        "under {}; the stack lane needs {needed} GB",
        directory.path().display()
    );
    assert!(
        text(&result.stderr).contains(&expected),
        "{}",
        text(&result.stderr)
    );
}

#[test]
fn less_than_the_warning_level_only_warns() {
    let directory = tempfile::tempdir().expect("tempdir");
    let warning = (free_gb(directory.path()) + 1).to_string();
    let result = gate("0", Some(&warning), &[directory.path()], false);
    assert_eq!(result.status.code(), Some(0));
    assert!(text(&result.stderr).contains("Warning: Only"));
    let result = gate("0", Some(&warning), &[directory.path()], true);
    assert_eq!(result.status.code(), Some(0));
    assert!(text(&result.stdout).contains("::warning::Only"));
}

#[test]
fn missing_paths_are_skipped_and_bad_thresholds_refused() {
    let directory = tempfile::tempdir().expect("tempdir");
    let absent = directory.path().join("absent");
    let result = gate("1000000", None, &[&absent, Path::new("")], false);
    assert_eq!(
        (result.status.code(), text(&result.stdout)),
        (Some(0), String::new())
    );
    let result = gate("3.5", None, &[directory.path()], false);
    assert_eq!(result.status.code(), Some(2));
}

#[test]
fn run_battery_knows_its_stack_lanes_before_the_gate_reads_them() {
    let script = read("scripts/e2e/run-battery.sh");
    let lines: Vec<&str> = script.lines().collect();
    let assigned = lines
        .iter()
        .position(|line| line.starts_with("stack_lanes=false"))
        .expect("stack_lanes=false");
    let read = lines
        .iter()
        .position(|line| line.contains("$stack_lanes"))
        .expect("$stack_lanes");
    assert!(assigned < read);
}

// ----- LaneGuardTests ---------------------------------------------------------------------------

/// A test of output.xml: its name, status and message.
type TestResult = (String, String, String);

/// Runs two one-case suites with the lane guard and `STEP_E2E_SUITE_MIN_FREE_MB`;
/// returns the first child suite's message, every test, and whether the run root is left.
fn run_lane(minimum_mb: &str) -> (String, Vec<TestResult>, bool) {
    let directory = tempfile::tempdir().expect("tempdir");
    let base = directory.path();
    let root = base.join("step-e2e-core");
    let suites = base.join("suites");
    std::fs::create_dir(&suites).expect("suites");
    for name in ["a", "b"] {
        std::fs::write(
            suites.join(format!("{name}.robot")),
            format!("*** Test Cases ***\nCase {name}\n    No Operation\n"),
        )
        .expect("suite");
    }
    let output = base.join("output.xml");
    Command::new(env!("CARGO_BIN_EXE_step-robot"))
        .args(["--listener", "LaneGuard"])
        .arg("--output")
        .arg(&output)
        .args(["--log", "NONE", "--report", "NONE", "--console", "none"])
        .arg(&suites)
        .env("STEP_E2E_TMP_ROOT", &root)
        .env("TMPDIR", &root)
        .env("STEP_E2E_SUITE_MIN_FREE_MB", minimum_mb)
        .output()
        .expect("running step-robot");
    let xml = std::fs::read_to_string(&output).expect("output.xml");
    let document = roxmltree::Document::parse(&xml).expect("output.xml parses");
    let status = |node: roxmltree::Node<'_, '_>| -> (String, String) {
        let status = node
            .children()
            .rev()
            .find(|child| child.has_tag_name("status"))
            .expect("status");
        (
            status.attribute("status").unwrap_or_default().to_string(),
            status.text().unwrap_or_default().to_string(),
        )
    };
    let top = document
        .root_element()
        .children()
        .find(|node| node.has_tag_name("suite"))
        .expect("the top suite");
    let first = top
        .children()
        .find(|node| node.has_tag_name("suite"))
        .expect("the first suite");
    let tests = document
        .descendants()
        .filter(|node| node.has_tag_name("test"))
        .map(|test| {
            let (status, message) = status(test);
            (
                test.attribute("name").unwrap_or_default().to_string(),
                status,
                message,
            )
        })
        .collect();
    (status(first).1, tests, root.exists())
}

#[test]
fn the_run_root_is_removed_at_lane_end() {
    let (_, tests, root_left) = run_lane("0");
    let statuses: Vec<&str> = tests.iter().map(|test| test.1.as_str()).collect();
    assert_eq!(statuses, ["PASS", "PASS"]);
    assert!(!root_left);
}

#[test]
fn a_full_disk_stops_the_lane_once_with_a_clear_message() {
    let (first, tests, _) = run_lane("1000000000");
    assert!(first.contains("MiB free under the run root"), "{first}");
    let statuses: Vec<&str> = tests.iter().map(|test| test.1.as_str()).collect();
    assert_eq!(statuses, ["FAIL", "FAIL"]);
    for test in &tests {
        assert!(!test.2.contains("No space left on device"), "{}", test.2);
    }
}

// ----- PortalOverlayTests -----------------------------------------------------------------------

const PORTAL_OVERLAY: &str = ".devcontainer/docker-compose-robot-portal.yml";

#[test]
fn every_compose_call_in_run_battery_follows_the_env_file() {
    let script = read("scripts/e2e/run-battery.sh");
    let body = script
        .find("\nif $dry_only; then")
        .expect("the dry-run branch");
    let first_call = [
        "\ncompose ",
        " compose ",
        "docker compose",
        "image_plan ",
        "image-plan ",
    ]
    .iter()
    .filter_map(|call| script[body..].find(call).map(|index| body + index))
    .min()
    .expect("a Compose call");
    let env_file = script
        .find("[[ -f .devcontainer/.env ]] || cp .devcontainer/.env.development")
        .expect("the env file");
    assert!(env_file < first_call);
    assert!(!script.contains("/nonexistent"));
    // No overlay needs a variable only run-battery.sh provides.
    assert!(!script.contains("STEP_E2E_ROBOT_LIBRARIES"));
}

/// The text of `script` from `start` to the first `end` after it.
fn section<'a>(script: &'a str, start: &str, end: &str) -> &'a str {
    let from = script.find(start).unwrap_or_else(|| panic!("{start:?}"));
    let rest = &script[from..];
    &rest[..rest.find(end).unwrap_or_else(|| panic!("{end:?}"))]
}

#[test]
fn a_kept_run_is_removed_only_through_a_configuration_compose_can_read() {
    // Compose's down on an unreadable configuration removes the project named in
    // .devcontainer/.env instead: a developer's stack. The overlays require no variable
    // (`${NAME:?...}`), so the down path reads them as the run did.
    let battery = read("scripts/e2e/run-battery.sh");
    let down = section(&battery, "\nif $down; then", "\nfi\n");
    assert!(down.contains("scripts/e2e/run.sh --down"));
    for overlay in [
        PORTAL_OVERLAY,
        ".devcontainer/docker-compose-robot-credential-issuer.yml",
    ] {
        assert!(!read(overlay).contains(":?"), "{overlay}");
    }
    let run = read("scripts/e2e/run.sh");
    let teardown = section(&run, "\nteardown() {", "\n}\n");
    let check = teardown.find("compose config --quiet").expect("the check");
    assert!(check < teardown.find("compose down").expect("the down"));
    assert!(run.contains("teardown || exit 1"));
}

#[test]
fn the_browser_service_runs_the_playwright_image_s_own_server() {
    // The image and the server it runs are one Playwright release, whose major.minor the
    // server requires of step-robot's client.
    let overlay = read(PORTAL_OVERLAY);
    let release =
        Regex::new(r"mcr\.microsoft\.com/playwright:v(\d+\.\d+\.\d+)-noble@sha256:[0-9a-f]{64}")
            .expect("pattern")
            .captures(&overlay)
            .expect("the pinned Playwright image")[1]
            .to_string();
    let minor = |version: &str| version.rsplit_once('.').expect("a version").0.to_string();
    assert_eq!(
        minor(&release),
        minor(step_robot::browser::PLAYWRIGHT_VERSION)
    );
    if !docker() {
        return;
    }
    assert_eq!(compose_config(&[], &[]).status, 0);
    let resolved = compose_config(&[PORTAL_OVERLAY], &[]);
    assert_eq!(resolved.status, 0);
    let services = resolved.services.expect("services");
    let browser = &services["portal-browser"];
    assert!(!truthy(browser.get("volumes")), "{browser}");
    assert!(!truthy(browser.get("environment")), "{browser}");
    assert_eq!(
        browser["entrypoint"],
        serde_json::json!([
            "npx",
            "--yes",
            format!("playwright-core@{release}"),
            "run-server",
            "--host",
            "0.0.0.0",
            "--port",
            "3333"
        ])
    );
    for name in ["voting-portal", "admin-portal", "portal-browser"] {
        assert!(!truthy(services[name].get("ports")), "{name}");
        assert!(!truthy(services[name].get("container_name")), "{name}");
    }
    assert_eq!(
        services["admin-portal"]["network_mode"],
        "service:voting-portal"
    );
    let driver = &services["driver"]["environment"];
    assert_eq!(
        driver["PORTAL_BROWSER_WS_ENDPOINT"],
        "ws://voting-portal:3333/"
    );
    assert_eq!(driver["ADMIN_PORTAL_URL"], "http://localhost:3002");
}

#[test]
fn the_portal_images_take_the_run_tag_and_default_to_local() {
    if !docker() {
        return;
    }
    let image = |tag: &str, service: &str| {
        let resolved = compose_config(&[PORTAL_OVERLAY], &[("STEP_E2E_IMAGE_TAG", Some(tag))]);
        assert_eq!(resolved.status, 0);
        resolved.services.expect("services")[service]["image"].clone()
    };
    assert_eq!(
        image("", "voting-portal"),
        "step-backend-e2e-voting-portal:local"
    );
    assert_eq!(
        image("mine", "admin-portal"),
        "step-backend-e2e-admin-portal:mine"
    );
    // The backend images keep their names whatever the tag.
    assert_eq!(image("mine", "keycloak"), "step-backend-e2e-keycloak:local");
}

#[test]
fn the_portal_nginx_keeps_the_headers_dockerfile_prod_adds() {
    let dockerfile = read("packages/Dockerfile.prod");
    // This branch's overlay mounts the OVCS copies; the release-10.1 copies mirror 10.1's Dockerfile.prod.
    let admin = read("scripts/e2e/robot/battery/portal/nginx-admin-portal.ovcs.conf");
    let voting = read("scripts/e2e/robot/battery/portal/nginx-voting-portal.ovcs.conf");
    let overlay = read(PORTAL_OVERLAY);
    for name in [
        "nginx-admin-portal.ovcs.conf",
        "nginx-voting-portal.ovcs.conf",
    ] {
        assert!(
            overlay.contains(&format!(
                "/battery/portal/{name}:/etc/nginx/conf.d/default.conf:ro"
            )),
            "{name}"
        );
    }
    for header in [
        "Cross-Origin-Opener-Policy same-origin always",
        "Cross-Origin-Embedder-Policy require-corp always",
    ] {
        assert!(dockerfile.contains(header), "{header}");
        assert!(admin.contains(&format!("add_header {header};")), "{header}");
    }
    assert!(dockerfile.contains(r#"Permissions-Policy "display-capture=()" always"#));
    assert!(voting.contains(r#"add_header Permissions-Policy "display-capture=()" always;"#));
    assert!(admin.contains("listen 3002;"));
    assert!(voting.contains("listen 3000;"));
    for conf in [&admin, &voting] {
        assert!(conf.contains("include /etc/nginx/default.d/*.conf;"));
    }
}
