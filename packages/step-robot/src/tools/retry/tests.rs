// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `test_robot.py`'s TransientRetryTests (the script and workflow cases are in
//! `tests/harness_tools.rs`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;

const SYNTHETIC_JWT: &str =
    "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJyb2JvdC1wcm9iZSJ9.U2lnbmF0dXJlT2ZUaGVQcm9iZQ";
const REGISTRY_TIMEOUT: &str = concat!(
    "Error response from daemon: Get \"https://auth.docker.io/token?scope=repository%3Alibrary%2Fpostgres",
    "%3Apull&service=registry.docker.io\": context deadline exceeded (Client.Timeout exceeded while awaiting",
    " headers)"
);
const CANCELED: &str = concat!(
    "Error response from daemon: Get \"https://registry-1.docker.io/v2/\": net/http: request canceled",
    " (Client.Timeout exceeded while awaiting headers)"
);
const CANCELED_TOKEN: &str = concat!(
    "Error response from daemon: Get \"https://auth.docker.io/token?scope=repository%3Alibrary%2Frabbitmq",
    "%3Apull&service=registry.docker.io\": net/http: request canceled (Client.Timeout exceeded while",
    " awaiting headers)"
);

fn kind(output: &str) -> &'static str {
    classify(output).0
}

/// Runs `run_with` over scripted results, returning (status, calls, sleeps).
fn scripted(results: &[(i32, &str)], attempts: usize, delays: &[u64]) -> (i32, usize, Vec<u64>) {
    let mut calls = 0;
    let mut slept = Vec::new();
    let status = run_with(
        &["build".to_string()],
        attempts,
        delays,
        &mut |delay| slept.push(delay),
        &mut |_| {
            calls += 1;
            let (status, output) = results[(calls - 1).min(results.len() - 1)];
            (status, output.to_string())
        },
    );
    (status, calls, slept)
}

#[test]
fn rate_limits_server_errors_and_resets_are_transient() {
    for output in [
        "[ERROR] Non-resolvable parent POM: Could not transfer artifact org.keycloak:keycloak-parent:pom:26.5.5 from/to central (https://repo.maven.apache.org/maven2): status code: 429, reason phrase: Too Many Requests (429)",
        "Error response from daemon: toomanyrequests: You have reached your pull rate limit.",
        "error: failed to fetch https://registry.yarnpkg.com/x: 503 Service Unavailable",
        "ERROR: failed to solve: read tcp 10.1.0.4:443: connection reset by peer",
        "E: Failed to fetch http://deb.debian.org/debian/pool/x.deb  Connection timed out",
    ] {
        assert_eq!(kind(output), "transient", "{output}");
    }
}

#[test]
fn missing_artifacts_refused_logins_and_compile_errors_fail_at_once() {
    for output in [
        "[ERROR] Failed to execute goal: Could not find artifact org.example:missing:jar:1.0 in central (https://repo.maven.apache.org/maven2), status code: 404",
        "[ERROR] COMPILATION ERROR : Foo.java:[12,5] cannot find symbol",
        "Error response from daemon: pull access denied for step-backend-e2e-cargo-packages, repository does not exist",
        "error[E0425]: cannot find value `x` in this scope",
        "Error: unauthorized: authentication required",
        "ERROR: failed to solve: process did not complete successfully: exit code: 1",
    ] {
        assert_eq!(kind(output), "permanent", "{output}");
    }
    assert_eq!(kind("#12 0.4 429 files copied\nexit code: 2"), "permanent");
}

#[test]
fn retries_are_bounded_and_only_follow_transient_failures() {
    assert_eq!(
        scripted(&[(1, "ERROR: status code: 429"), (0, "")], 3, &[30, 90]),
        (0, 2, vec![30])
    );
    assert_eq!(
        scripted(&[(1, "ERROR: 503 Service Unavailable")], 3, &[30, 90]),
        (1, 3, vec![30, 90])
    );
    assert_eq!(
        scripted(
            &[(2, "[ERROR] Could not find artifact x, status code: 404")],
            3,
            &[30, 90]
        ),
        (2, 1, vec![])
    );
}

#[test]
fn a_registry_request_that_timed_out_is_transient() {
    for output in [
        REGISTRY_TIMEOUT,
        "Error response from daemon: Get \"https://registry-1.docker.io/v2/\": net/http: request canceled while waiting for connection (Client.Timeout exceeded while awaiting headers)",
        "failed to resolve reference \"docker.io/library/rabbitmq:3\": failed to do request: Head \"https://registry-1.docker.io/v2/library/rabbitmq/manifests/3\": context deadline exceeded",
        "Error response from daemon: Get \"https://registry-1.docker.io/v2/\": net/http: TLS handshake timeout",
        "Error: dial tcp 54.1.2.3:443: i/o timeout",
    ] {
        assert_eq!(kind(output), "transient", "{output}");
    }
}

#[test]
fn a_request_canceled_without_a_deadline_is_transient_unless_a_permanent_failure_is_beside_it() {
    let marked = format!(" ✘ rabbitmq Error {}", &CANCELED[27..]);
    for output in [CANCELED, CANCELED_TOKEN, marked.as_str()] {
        assert_eq!(
            classify(output),
            ("transient", "request timed out".to_string()),
            "{output}"
        );
    }
    for permanent in [
        "Error response from daemon: pull access denied for robot/missing",
        "Error: unauthorized: incorrect username or password",
    ] {
        assert_eq!(kind(&format!("{CANCELED}\n{permanent}")), "permanent");
    }
    for unnamed in [
        "Error: net/http: request canceled (Client.Timeout exceeded while awaiting headers)",
        "Error response from daemon: Get \"https://registry-1.docker.io/v2/\":\nError: net/http: request canceled (Client.Timeout exceeded while awaiting headers)",
    ] {
        assert_eq!(
            classify(unnamed),
            ("permanent", "no transient network signature".to_string())
        );
    }
}

#[test]
fn a_full_disk_beside_a_registry_timeout_is_never_retried() {
    for full in [
        "Error response from daemon: write /var/lib/docker/tmp/x: no space left on device",
        "ERROR: failed to solve: failed to copy: write /var/lib/buildkit/x: no space left on device",
        "Error: ENOSPC: write /tmp/step-e2e-core/x",
    ] {
        assert_eq!(kind(full), "permanent", "{full}");
        assert_eq!(kind(&format!("{REGISTRY_TIMEOUT}\n{full}")), "permanent", "{full}");
    }
}

#[test]
fn the_last_error_is_printed_without_credentials_query_or_colour() {
    let line = format!(
        "\x1b[31mError response from daemon: Get \"https://robot:SyntheticPull9@registry.example.invalid/v2/?probe=QueryValue77&service=x\": token {SYNTHETIC_JWT} context deadline exceeded\x1b[0m"
    );
    // The redaction reads the environment: a child process sets the credential variable.
    if crate::test_support::in_child(
        module_path!(),
        "the_last_error_is_printed_without_credentials_query_or_colour",
        &[(
            "ROBOT_PROBE_PASSWORD",
            std::ffi::OsStr::new("SyntheticPull9"),
        )],
    ) {
        let printed = last_error(&format!("Pulling\n{line}\n"), 300);
        assert!(printed
            .starts_with("Error response from daemon: Get \"https://registry.example.invalid/v2/"));
        for fragment in ["\x1b", "robot:", "SyntheticPull9", "QueryValue77", "probe="] {
            assert!(!printed.contains(fragment), "{fragment}");
        }
        assert!(printed.contains("<redacted token>"));
    }
    assert!(
        last_error(&format!("Error {}", "x".repeat(5000)), 300)
            .chars()
            .count()
            <= 300
    );
    assert_eq!(
        &last_error(&format!("Error {SYNTHETIC_JWT} {}", "y".repeat(400)), 300)[..24],
        "Error <redacted token> y"
    );
}

#[test]
fn a_pathological_line_is_classified_quickly_and_a_real_line_is_unaffected() {
    let started = std::time::Instant::now();
    let verdict = classify(&format!(
        "Error {} context deadline exceeded",
        "get \"http://x\": ".repeat(12500)
    ));
    assert!(started.elapsed() < std::time::Duration::from_millis(500));
    assert_eq!(
        verdict,
        ("permanent", "no transient network signature".to_string())
    );
    assert_eq!(
        classify(REGISTRY_TIMEOUT),
        ("transient", "request timed out".to_string())
    );
    assert_eq!(
        classify(CANCELED_TOKEN),
        ("transient", "request timed out".to_string())
    );
}

#[test]
fn a_malformed_url_in_the_last_error_still_returns_the_command_status() {
    let malformed =
        "Error response from daemon: Get \"http://[bad/v2/?probe=QueryValue77\": context deadline exceeded";
    assert_eq!(
        printable(malformed, 300),
        "Error response from daemon: Get \"http://<unreadable URL>\": context deadline exceeded"
    );
    let mut calls = 0;
    let status = run_with(
        &["docker".into(), "compose".into(), "pull".into()],
        2,
        &[30],
        &mut |_| {},
        &mut |_| {
            calls += 1;
            (18, format!("{malformed}\n"))
        },
    );
    assert_eq!((status, calls), (18, 2));
}

#[test]
fn a_server_error_then_a_canceled_request_then_success_returns_success() {
    assert_eq!(
        scripted(
            &[
                (18, "Error response from daemon: received unexpected HTTP status: 500 Internal Server Error"),
                (18, CANCELED_TOKEN),
                (0, "Pulled"),
            ],
            3,
            &[30, 90]
        ),
        (0, 3, vec![30, 90])
    );
    assert_eq!(
        classify("Error response from daemon: received unexpected HTTP status: 500 Internal Server Error"),
        ("transient", "500".to_string())
    );
}

#[test]
fn a_timeout_beside_a_permanent_failure_or_without_a_request_is_permanent() {
    let with_denied = format!(
        "{REGISTRY_TIMEOUT}\nError response from daemon: pull access denied for robot/missing"
    );
    let with_unauthorized =
        format!("{REGISTRY_TIMEOUT}\nError: unauthorized: authentication required");
    for output in [
        "Error response from daemon: pull access denied for robot/missing, repository does not exist",
        "Error response from daemon: Get \"https://registry-1.docker.io/v2/\": unauthorized: incorrect username or password",
        "Error response from daemon: denied: requested access to the resource is denied",
        "Error response from daemon: manifest for postgres:99.robot not found: manifest unknown",
        "Error response from daemon: Head \"https://registry.example.invalid/v2/x\": 403 Forbidden",
        "ERROR: failed to solve: process did not complete successfully: exit code: 1",
        "service \"robot\" refers to undefined volume data: invalid compose project",
        &with_denied,
        &with_unauthorized,
    ] {
        assert_eq!(kind(output), "permanent", "{output}");
    }
    assert_eq!(
        classify("Error: health check failed: context deadline exceeded"),
        ("permanent", "no transient network signature".to_string())
    );
}

#[test]
fn a_registry_timeout_is_retried_to_the_bound_and_then_fails_with_its_last_error() {
    let output = format!("Pulling postgres\n{REGISTRY_TIMEOUT}\n");
    assert_eq!(
        scripted(&[(18, &output)], 3, &[30, 90]),
        (18, 3, vec![30, 90])
    );
    assert!(last_error(&output, 300)
        .starts_with("Error response from daemon: Get \"https://auth.docker.io/token"));
    assert_eq!(
        scripted(
            &[(1, "Error: pull access denied for robot/x")],
            3,
            &[30, 90]
        ),
        (1, 1, vec![])
    );
}

#[test]
fn a_seeded_jitter_spreads_shards_and_always_waits_the_same() {
    let delays = [30, 90, 180, 300];
    let shards = [
        "core-plurality",
        "stack-event",
        "stack-election-access-ballot",
        "stack-tally",
        "browser-admin-event",
        "browser-portal-layout",
        "browser-portal-voter",
    ];
    let mut firsts = std::collections::BTreeSet::new();
    for shard in shards {
        let wait = jittered(&delays, 60, shard);
        let extra = wait[0] - 30;
        assert!(extra <= 60);
        assert_eq!(wait, delays.iter().map(|d| d + extra).collect::<Vec<_>>());
        assert_eq!(jittered(&delays, 60, shard), wait);
        firsts.insert(wait[0]);
    }
    assert!(firsts.len() > 1);
    assert_eq!(jittered(&delays, 0, "any"), delays);
    // Python: int(sha256(b"stack-tally").hexdigest(), 16) % 61.
    assert_eq!(
        jittered(&[0], 60, "stack-tally"),
        [python_jitter("stack-tally", 60)]
    );
}

/// The jitter Python computes, from the big-endian digest as one integer.
fn python_jitter(seed: &str, jitter: u64) -> u64 {
    let digest = Sha256::digest(seed.as_bytes());
    digest
        .iter()
        .fold(0u128, |rest, byte| {
            (rest * 256 + u128::from(*byte)) % u128::from(jitter + 1)
        })
        .try_into()
        .unwrap()
}

#[test]
fn the_pull_takes_its_own_bound_and_jitter_while_builds_keep_the_defaults() {
    let strings = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    let options = parse(&strings(&[
        "--attempts",
        "5",
        "--delays",
        "30,90,180,300",
        "--jitter",
        "60",
        "--jitter-seed",
        "stack-tally",
        "--",
        "true",
    ]))
    .unwrap();
    assert_eq!(
        (options.attempts, options.delays),
        (5, jittered(&[30, 90, 180, 300], 60, "stack-tally"))
    );
    let options = parse(&strings(&["--", "true"])).unwrap();
    assert_eq!((options.attempts, options.delays), (3, vec![30, 90]));
    for arguments in [
        &["--jitter", "121", "--jitter-seed", "x", "--", "true"][..],
        &["--jitter", "10", "--", "true"],
        &[
            "--delays",
            "600",
            "--jitter",
            "10",
            "--jitter-seed",
            "x",
            "--",
            "true",
        ],
        &["--attempts", "6", "--", "true"],
    ] {
        assert!(parse(&strings(arguments)).is_err(), "{arguments:?}");
    }
}

#[test]
fn the_command_line_bounds_attempts_and_delays() {
    let strings = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    for arguments in [
        &["--attempts", "9", "--", "true"][..],
        &["--delays", "9999", "--", "true"],
        &[],
    ] {
        assert_eq!(run(&strings(arguments)).unwrap(), 2, "{arguments:?}");
    }
    assert_eq!(run(&strings(&["--", "true"])).unwrap(), 0);
    assert_eq!(
        run(&strings(&["--attempts", "1", "--", "false"])).unwrap(),
        1
    );
    assert_eq!(
        run(&strings(&[
            "--attempts",
            "1",
            "--delays",
            "0",
            "--",
            "/bin/sh",
            "-c",
            "exit 7"
        ]))
        .unwrap(),
        7
    );
}

#[test]
fn a_number_on_an_error_line_is_not_an_http_status() {
    for output in [
        "error: test result: FAILED. 500 passed; 1 failed",
        "Error: 429 files failed to copy",
        "Error: 503 of 600 steps failed",
    ] {
        assert_eq!(kind(output), "permanent", "{output}");
    }
    for (output, status) in [
        ("Error: unexpected status 503 from the registry", "503"),
        ("error: HTTP/1.1 504", "504"),
        ("Error: the registry returned 429", "429"),
        ("error 502 from the proxy", "502"),
        ("ERROR: status code: 500", "500"),
        // Review F12: curl's own wording.
        ("curl: (22) The requested URL returned error: 503", "503"),
    ] {
        assert_eq!(
            classify(output),
            ("transient", status.to_string()),
            "{output}"
        );
    }
    assert_eq!(
        classify("Error: the registry returned 401"),
        ("permanent", "401".to_string())
    );
    assert_eq!(
        classify("curl: (22) The requested URL returned error: 404"),
        ("permanent", "404".to_string())
    );
    assert_eq!(
        kind("error: 404 tests failed: connection reset by peer"),
        "transient"
    );
}

#[test]
fn a_process_left_holding_the_output_does_not_hold_the_run() {
    let started = std::time::Instant::now();
    let command = ["sh", "-c", "sleep 30 & echo done; exit 3"].map(String::from);
    let (status, output) = run_once(&command);
    assert_eq!(status, 3);
    assert!(output.contains("done"), "{output}");
    assert!(
        started.elapsed() < DRAIN_GRACE + std::time::Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}
