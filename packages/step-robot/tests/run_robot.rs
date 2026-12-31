// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! scripts/e2e/run.sh --suite robot with a fake Docker, a fake step-robot and
//! a `python3` that fails: no daemon, no stack, and no Python on the
//! battery's path. Ported from RobotRun and MissingTools in
//! scripts/e2e/test_run_robot.py.
//!
//! Every selected lane must run, and a run whose lanes select no case must
//! fail: a replay of one browser case must never end in success having run
//! nothing. The harness tools the fake step-robot does not stand in for
//! (`project-lock`, `product`, `background-seed`, `image-plan`, `select`,
//! `retry`) are this crate's step-robot. Every fake is a shell script.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long one run of run.sh may take.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The overlay run.sh adds for the browser lane when none is named.
const PORTAL_OVERLAY: &str = ".devcontainer/docker-compose-robot-portal.yml";

/// Docker: each call appends one record to FAKE_DOCKER_LOG, its arguments separated by \x1f and
/// ended by \x1e. Compose's configuration names the stack's services (FAKE_SERVICES and the
/// driver; the portals' too when the portal overlay is given); a lane writes an output.xml with
/// FAKE_LANE_SELECTED cases (default 1), or none at all with FAKE_DOCKER_MODE=no-output; with
/// FAKE_DOCKER_MODE=overrun it runs until the watchdog interrupts it. With FAKE_PROJECT_LOCK,
/// every Compose call checks that it runs under the run's claim of that lock file.
const FAKE_DOCKER: &str = r#"#!/usr/bin/env bash
us=$'\037' rs=$'\036'
record= separator=
for arg in "$@"; do record+="$separator$arg"; separator=$us; done
printf '%s%s' "$record" "$rs" >> "$FAKE_DOCKER_LOG"
mode=${FAKE_DOCKER_MODE:-success}
if [[ $1 == compose && -n ${FAKE_PROJECT_LOCK:-} ]]; then
    # The inherited descriptor is the lock file's and holds its lock (as step-robot checks it),
    # and no other run can claim the project meanwhile.
    [[ /dev/fd/${STEP_E2E_PROJECT_LOCK_FD:-none} -ef $FAKE_PROJECT_LOCK ]] || exit 102
    "$FAKE_REAL_STEP_ROBOT" project-lock --check "$STEP_E2E_PROJECT" || exit 102
    if env -u STEP_E2E_PROJECT_LOCK_FD "$FAKE_REAL_STEP_ROBOT" project-lock "$STEP_E2E_PROJECT" true 2> /dev/null; then
        exit 103
    fi
fi
has() {
    local wanted=$1 arg
    shift
    for arg in "$@"; do [[ $arg == "$wanted" ]] && return 0; done
    return 1
}
if [[ $1 == info ]]; then
    echo "$FAKE_DOCKER_ROOT"
    exit 0
fi
if [[ $1 == kill && $mode == overrun ]]; then
    # The watchdog's SIGINT reaches the lane's runner, which stops after its running case
    # while docker kill is still returning.
    printf '%s' "$*" > "$FAKE_DOCKER_ROOT/interrupted"
    sleep 1
elif [[ $1 == kill && $mode == overrun-flaky ]] && has --signal "$@" && [[ ! -e $FAKE_DOCKER_ROOT/kill-failed ]]; then
    # The first interrupt fails while the container runs on.
    : > "$FAKE_DOCKER_ROOT/kill-failed"
    exit 1
elif [[ $1 == kill && $mode == overrun-stuck ]] && has --signal "$@"; then
    # Every interrupt fails while the container runs on.
    exit 1
elif [[ $1 == kill && $mode == overrun-blind ]] && has --signal "$@"; then
    # Every interrupt fails, and so does every inspect: Docker cannot say the container runs.
    exit 1
elif [[ $1 == inspect && $mode == overrun-blind ]]; then
    echo "Cannot connect to the Docker daemon" >&2
    exit 1
elif [[ $1 == kill && $mode == overrun-* ]]; then
    printf '%s' "$*" > "$FAKE_DOCKER_ROOT/interrupted"
elif [[ $1 == inspect && $mode == overrun-* ]]; then
    echo true
    exit 0
fi
# The lane's container is already gone: the interrupt reaches nothing.
[[ $1 == kill && $mode == ended ]] && exit 1
if [[ $1 == inspect && $mode == ended ]]; then
    echo "Error: No such object: ${!#}" >&2
    exit 1
fi
[[ $1 == compose ]] || exit 0
if has ps "$@" && [[ $mode == sampled ]] && has --quiet "$@"; then
    # The stack's running containers: harvest has none.
    service=${!#}
    [[ $service == harvest ]] || echo "id-$service"
    exit 0
fi
if has ps "$@" && [[ $mode == sampled ]] && has '{{.Service}} {{.ID}}' "$@"; then
    for service in windmill graphql-engine beat; do echo "$service id-$service"; done
    exit 0
fi
if has run "$@" && has bootstrap "$@" && [[ $mode == hasura-restart* ]]; then
    # The bootstrap's exit 3: Hasura still rejects the tenant's tokens. Once, or every time.
    if [[ $mode == hasura-restart-always || ! -e $FAKE_DOCKER_ROOT/bootstrapped-once ]]; then
        : > "$FAKE_DOCKER_ROOT/bootstrapped-once"
        exit 3
    fi
    exit 0
fi
read -r -a names <<< "$FAKE_SERVICES"
names+=(driver)
for arg in "$@"; do
    if [[ $arg == *robot-portal* ]]; then
        names+=(voting-portal admin-portal portal-browser)
        break
    fi
done
if has config "$@" && has --services "$@"; then
    printf '%s\n' "${names[@]}"
elif has config "$@" && has json "$@"; then
    json='{"services": {' separator=
    for name in "${names[@]}"; do
        case $name in
            harvest) service='{"image": "runtime:local", "build": {"context": "."}}' ;;
            keycloak) service='{"image": "keycloak:pinned"}' ;;
            *) service='{"image": "runtime:local"}' ;;
        esac
        json+="$separator\"$name\": $service"
        separator=', '
    done
    printf '%s}}\n' "$json"
elif has run "$@" && has --outputdir "$@"; then
    lane= previous=
    for arg in "$@"; do
        if [[ -z $lane && $previous == --outputdir ]]; then lane=${arg##*/}; fi
        previous=$arg
    done
    # The mock lane can finish before the background sampler has even started.
    # Wait for this run's first sample before run.sh stops the sampler.
    if [[ $mode == sampled && $lane == plurality ]]; then
        samples=$STEP_E2E_OUTPUT_DIR/benchmarks/memory.tsv
        end=$((SECONDS + 5))
        while [[ ! -s $samples ]] && ((SECONDS < end)); do sleep 0.02; done
        [[ -s $samples ]] || { echo "Sampler did not write $samples" >&2; exit 1; }
    fi
    # A lane that ends just after its budget: the watchdog's interrupt finds no container.
    [[ $mode != ended ]] || sleep 3
    if [[ $mode == overrun || $mode == overrun-* ]]; then
        # A lane that runs until the watchdog interrupts it, then passes every case it ran.
        interrupted=$FAKE_DOCKER_ROOT/interrupted
        started=$FAKE_DOCKER_ROOT/lane-started
        printf '%s' "$$" > "$started.tmp" && mv -- "$started.tmp" "$started"
        end=$((SECONDS + 25))
        while [[ ! -e $interrupted ]] && ((SECONDS < end)); do sleep 0.05; done
    fi
    if [[ $mode != no-output ]]; then
        mkdir -p "$STEP_E2E_OUTPUT_DIR/robot/$lane"
        printf '<robot><statistics><total><stat pass="%s" fail="0" skip="0">All Tests</stat></total></statistics></robot>' \
            "${FAKE_LANE_SELECTED-1}" > "$STEP_E2E_OUTPUT_DIR/robot/$lane/output.xml"
    fi
fi
exit 0
"#;

/// The battery runs no Python: `python3` logs its arguments and fails.
const FAKE_PYTHON: &str = r#"#!/bin/sh
echo "$*" >> "$FAKE_PYTHON_LOG"
exit 127
"#;

/// The host's step-robot (STEP_E2E_STEP_ROBOT), each call logged: a dry run writes Robot's
/// statistics with FAKE_SELECTED cases (default 1), FAKE_EMPTY_LANE's none (its --name), where
/// it is asked to; the checks and reports only log; every other tool is the real one.
const FAKE_STEP_ROBOT: &str = r#"#!/bin/sh
echo "$*" >> "$FAKE_STEP_ROBOT_LOG"
case "$1" in
    --dryrun)
        output=
        previous=
        selected=${FAKE_SELECTED:-1}
        for arg in "$@"; do
            if [ "$previous" = --output ]; then output=$arg; fi
            if [ "$previous" = --name ] && [ "$arg" = "${FAKE_EMPTY_LANE:-}" ]; then selected=0; fi
            previous=$arg
        done
        if [ -n "$output" ] && [ "$output" != NONE ]; then
            printf '<robot><statistics><total><stat pass="%s" fail="0" skip="0">All Tests</stat></total></statistics></robot>' \
                "$selected" > "$output"
        fi
        exit 0 ;;
    check-harness|coverage|scan-artifacts|--version) exit 0 ;;
esac
exec "$FAKE_REAL_STEP_ROBOT" "$@"
"#;

/// run.sh started with its output captured; killed if dropped while it runs.
struct Running {
    child: Option<Child>,
    outputs: mpsc::Receiver<(usize, Vec<u8>)>,
}

impl Running {
    fn start(mut command: Command) -> Self {
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("starting run.sh");
        let (sender, outputs) = mpsc::channel();
        let streams: [(usize, Box<dyn Read + Send>); 2] = [
            (0, Box::new(child.stdout.take().unwrap())),
            (1, Box::new(child.stderr.take().unwrap())),
        ];
        for (index, mut stream) in streams {
            let sender = sender.clone();
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                let _ = stream.read_to_end(&mut bytes);
                let _ = sender.send((index, bytes));
            });
        }
        Self {
            child: Some(child),
            outputs,
        }
    }

    fn id(&self) -> i32 {
        i32::try_from(self.child.as_ref().unwrap().id()).unwrap()
    }

    /// Waits for run.sh and its output, failing the test past `timeout`.
    fn finish(mut self, timeout: Duration) -> Output {
        let deadline = Instant::now() + timeout;
        let mut child = self.child.take().unwrap();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("run.sh ran past {timeout:?}");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let mut streams = [Vec::new(), Vec::new()];
        for _ in 0..2 {
            let left = deadline.saturating_duration_since(Instant::now());
            let (index, bytes) = self
                .outputs
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("run.sh's output stayed open past {timeout:?}"));
            streams[index] = bytes;
        }
        let [stdout, stderr] = streams;
        Output {
            status,
            stdout,
            stderr,
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn code(output: &Output) -> i32 {
    output.status.code().unwrap_or(-1)
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Asserts the run passed, showing its error output otherwise.
fn passed(output: &Output) {
    assert_eq!(code(output), 0, "{}", stderr(output));
}

fn has(args: &[String], wanted: &str) -> bool {
    args.iter().any(|arg| arg == wanted)
}

/// The argument after the first `flag`.
fn after<'a>(args: &'a [String], flag: &str) -> &'a str {
    let index = args
        .iter()
        .position(|arg| arg == flag)
        .unwrap_or_else(|| panic!("no {flag} in {args:?}"));
    &args[index + 1]
}

/// Every file or directory under `directory` whose name starts with `prefix`.
fn named_under(directory: &Path, prefix: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(directory).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with(prefix) {
            found.push(path.clone());
        }
        if entry.file_type().unwrap().is_dir() {
            found.extend(named_under(&path, prefix));
        }
    }
    found
}

/// What run.sh starts: its services list.
fn run_sh_services() -> String {
    let text = std::fs::read_to_string(support::root().join("scripts/e2e/run.sh")).unwrap();
    let opening = "\nservices=(";
    let start = text.find(opening).expect("services in run.sh") + opening.len();
    let end = start + text[start..].find(')').expect("the end of services");
    text[start..end]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

type Environment = BTreeMap<OsString, OsString>;

/// A copy of run.sh in a temporary checkout, with the fakes on its PATH.
struct Robot {
    _temporary: tempfile::TempDir,
    root: PathBuf,
    /// The fake Docker's calls.
    log: PathBuf,
    /// The calls of python3, which nothing may make.
    python_log: PathBuf,
    env: Environment,
}

impl Robot {
    /// The checkout, or `None` (and the test skips) when the host lacks a tool run.sh needs.
    fn new() -> Option<Self> {
        if support::missing_any(&["bash", "env", "awk", "comm", "df"]) {
            return None;
        }
        let temporary = tempfile::Builder::new()
            .prefix("step-e2e-robot-run-test-")
            .tempdir()
            .unwrap();
        let root = temporary.path().to_path_buf();
        for name in ["run.sh", "free_space.sh", "product", "flock-claim.sh"] {
            support::copy_from_checkout(&format!("scripts/e2e/{name}"), &root);
        }
        let e2e = root.join("scripts/e2e");
        let battery = e2e.join("robot/battery");
        for family in ["ballot", "portal"] {
            std::fs::create_dir_all(battery.join(family)).unwrap();
            std::fs::write(
                battery.join(family).join("cases.robot"),
                "*** Test Cases ***\n",
            )
            .unwrap();
        }
        std::fs::write(e2e.join("robot/plurality.robot"), "*** Test Cases ***\n").unwrap();
        let devcontainer = root.join(".devcontainer");
        std::fs::create_dir(&devcontainer).unwrap();
        std::fs::write(
            devcontainer.join(".env.development"),
            "# synthetic test environment\n",
        )
        .unwrap();
        for name in [
            "docker-compose.yml",
            "docker-compose-robot.yml",
            "docker-compose-robot-portal.yml",
            "docker-compose-robot-benchmark.yml",
        ] {
            std::fs::write(devcontainer.join(name), "services: {}\n").unwrap();
        }
        let fakebin = root.join("fakebin");
        support::executable(&fakebin.join("docker"), FAKE_DOCKER);
        support::executable(&fakebin.join("python3"), FAKE_PYTHON);
        let step_robot = root.join("fake-step-robot");
        support::executable(&step_robot, FAKE_STEP_ROBOT);
        let bin_dir = root.join("bin");
        for name in [
            "harvest",
            "windmill",
            "beat",
            "step-cli",
            "server",
            "bb_helper",
            "trustee",
            "gen_trustee_config",
            "step-robot",
        ] {
            support::executable(&bin_dir.join(name), "#!/bin/sh\n");
        }
        let log = root.join("docker.log");
        let python_log = root.join("python.log");
        let mut env: Environment = std::env::vars_os()
            .filter(|(key, _)| {
                let key = key.to_string_lossy();
                !["STEP_E2E_", "STEP_ROBOT_", "GITHUB_"]
                    .iter()
                    .any(|prefix| key.starts_with(prefix))
            })
            .collect();
        let mut path = vec![fakebin];
        if let Some(host) = std::env::var_os("PATH") {
            path.extend(std::env::split_paths(&host));
        }
        let settings: [(&str, OsString); 12] = [
            ("PATH", std::env::join_paths(path).unwrap()),
            ("FAKE_DOCKER_LOG", log.clone().into()),
            ("FAKE_DOCKER_ROOT", root.clone().into()),
            ("FAKE_SERVICES", run_sh_services().into()),
            ("FAKE_PYTHON_LOG", python_log.clone().into()),
            ("FAKE_STEP_ROBOT_LOG", root.join("step-robot.log").into()),
            ("FAKE_REAL_STEP_ROBOT", support::step_robot().into()),
            ("STEP_E2E_STEP_ROBOT", step_robot.into()),
            ("STEP_E2E_BIN_DIR", bin_dir.into()),
            ("STEP_E2E_IMAGE_TAG", "test".into()),
            ("STEP_E2E_MIN_FREE_GB", "0".into()),
            ("STEP_E2E_WARN_FREE_GB", "0".into()),
        ];
        for (key, value) in settings {
            env.insert(key.into(), value);
        }
        Some(Self {
            _temporary: temporary,
            root,
            log,
            python_log,
            env,
        })
    }

    /// A Compose project name of this test alone: the project lock directory under /tmp is
    /// shared by every checkout, and the temporary root's random name keeps runs apart.
    fn project(&self, name: &str) -> String {
        let unique = self
            .root
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_lowercase();
        format!("{name}-{unique}")
    }

    /// `run.sh --suite robot ARGS...` in the checkout, with `extra` added to the environment
    /// (STEP_E2E_PROJECT defaults to this test's own).
    fn command(&self, args: &[&str], extra: &[(&str, &str)]) -> Command {
        let mut command = Command::new(self.root.join("scripts/e2e/run.sh"));
        command
            .args(["--suite", "robot"])
            .args(args)
            .current_dir(&self.root)
            .env_clear()
            .envs(&self.env)
            .env("STEP_E2E_PROJECT", self.project("robot-run-test"));
        for (key, value) in extra {
            command.env(key, value);
        }
        command
    }

    fn run_sh(&self, args: &[&str], extra: &[(&str, &str)]) -> Output {
        Running::start(self.command(args, extra)).finish(TIMEOUT)
    }

    fn calls(&self) -> Vec<Vec<String>> {
        let Ok(text) = std::fs::read_to_string(&self.log) else {
            return Vec::new();
        };
        text.split('\u{1e}')
            .filter(|record| !record.is_empty())
            .map(|record| record.split('\u{1f}').map(str::to_string).collect())
            .collect()
    }

    /// The lanes' runs: the calls that write a lane's output.
    fn lane_runs(&self) -> Vec<Vec<String>> {
        self.calls()
            .into_iter()
            .filter(|call| has(call, "--outputdir"))
            .collect()
    }

    /// The only lane's run.
    fn lane_run(&self) -> Vec<String> {
        let mut lanes = self.lane_runs();
        assert_eq!(lanes.len(), 1, "{lanes:?}");
        lanes.remove(0)
    }

    fn lanes_run(&self) -> Vec<String> {
        self.lane_runs()
            .iter()
            .filter(|call| call[0] == "compose")
            .map(|call| {
                after(call, "--outputdir")
                    .rsplit('/')
                    .next()
                    .unwrap()
                    .to_string()
            })
            .collect()
    }

    /// Nothing called python3.
    fn assert_no_python(&self) {
        let logged = std::fs::read_to_string(&self.python_log).unwrap_or_default();
        assert!(logged.is_empty(), "python3 ran: {logged}");
    }
}

/// Ported from test_a_browser_replay_without_an_overlay_runs_the_browser_lane_with_the_portals:
/// the Explorer's replay of a browser case names no overlay, and the lane must still run. The
/// driver's step-robot bootstraps the stack, not a Python module.
#[test]
fn a_browser_replay_without_an_overlay_runs_the_browser_lane_with_the_portals() {
    let Some(t) = Robot::new() else { return };
    let result = t.run_sh(
        &[
            "--lanes",
            "browser",
            "--test",
            "A browser case",
            "--skip-build",
            "--skip-images",
        ],
        &[],
    );
    passed(&result);
    let printed = stdout(&result) + &stderr(&result);
    assert!(!printed.contains("skipped"), "{printed}");
    assert_eq!(t.lanes_run(), ["browser"]);
    let lane = t.lane_run();
    assert!(has(&lane, PORTAL_OVERLAY), "{lane:?}");
    assert!(has(&lane, "A browser case"), "{lane:?}");
    let calls = t.calls();
    let ups: Vec<_> = calls
        .iter()
        .filter(|call| call[0] == "compose" && has(call, "up") && has(call, "--wait"))
        .collect();
    assert_eq!(ups.len(), 1, "{ups:?}");
    assert!(has(ups[0], PORTAL_OVERLAY));
    for portal in ["voting-portal", "admin-portal", "portal-browser"] {
        assert!(has(ups[0], portal), "{portal}");
    }
    let bootstraps: Vec<_> = calls
        .iter()
        .filter(|call| call[0] == "compose" && call.last().unwrap() == "bootstrap")
        .collect();
    assert_eq!(bootstraps.len(), 1, "{bootstraps:?}");
    assert_eq!(
        after(bootstraps[0], "--entrypoint"),
        "/opt/step-e2e/bin/step-robot"
    );
    assert!(
        bootstraps[0].ends_with(&["driver".to_string(), "bootstrap".to_string()]),
        "{:?}",
        bootstraps[0]
    );
    t.assert_no_python();
}

/// The bootstrap's exit 3 (the tenant's keys are published but Hasura still rejects its
/// tokens) restarts graphql-engine once and bootstraps again with the driver's step-robot; a
/// second exit 3 fails the run before any lane, and the stack is still removed.
#[test]
fn a_hasura_that_rejects_tenant_tokens_is_restarted_once() {
    let Some(t) = Robot::new() else { return };
    let args = ["--lanes", "stack", "--skip-build", "--skip-images"];
    let result = t.run_sh(&args, &[("FAKE_DOCKER_MODE", "hasura-restart")]);
    passed(&result);
    let calls = t.calls();
    let at = |wanted: &dyn Fn(&Vec<String>) -> bool| {
        calls
            .iter()
            .enumerate()
            .filter(|(_, call)| call[0] == "compose" && wanted(call))
            .map(|(index, _)| index)
            .collect::<Vec<_>>()
    };
    let bootstraps = at(&|call| call.last().unwrap() == "bootstrap");
    assert_eq!(bootstraps.len(), 2, "{calls:?}");
    for index in &bootstraps {
        assert_eq!(
            after(&calls[*index], "--entrypoint"),
            "/opt/step-e2e/bin/step-robot"
        );
    }
    let restarts =
        at(&|call| call.ends_with(&["restart".to_string(), "graphql-engine".to_string()]));
    let ups = at(&|call| has(call, "up") && call.last().unwrap() == "graphql-engine");
    assert_eq!(restarts.len(), 1, "{calls:?}");
    assert_eq!(ups.len(), 1, "{calls:?}");
    assert!(bootstraps[0] < restarts[0] && restarts[0] < ups[0] && ups[0] < bootstraps[1]);
    assert_eq!(t.lanes_run(), ["stack"]);
    t.assert_no_python();

    let t = Robot::new().unwrap();
    let result = t.run_sh(&args, &[("FAKE_DOCKER_MODE", "hasura-restart-always")]);
    assert_eq!(code(&result), 3, "{}", stderr(&result));
    assert!(t.lanes_run().is_empty());
    let downs = t
        .calls()
        .into_iter()
        .filter(|call| call[0] == "compose" && has(call, "down"))
        .count();
    assert_eq!(downs, 1);
    t.assert_no_python();
}

/// Ported from test_an_operator_overlay_is_kept_for_the_browser_lane.
#[test]
fn an_operator_overlay_is_kept_for_the_browser_lane() {
    let Some(t) = Robot::new() else { return };
    let overlay = t.root.join("mine.yml");
    std::fs::write(&overlay, "services: {}\n").unwrap();
    let overlay = overlay.display().to_string();
    let result = t.run_sh(
        &["--lanes", "browser", "--skip-build", "--skip-images"],
        &[("STEP_E2E_COMPOSE_OVERLAY", &overlay)],
    );
    passed(&result);
    assert!(has(&t.lane_run(), &overlay));
    t.assert_no_python();
}

/// Ported from test_a_selection_of_no_case_fails_even_unfiltered.
#[test]
fn a_selection_of_no_case_fails_even_unfiltered() {
    let Some(t) = Robot::new() else { return };
    let result = t.run_sh(
        &[
            "--lanes",
            "browser",
            "--test",
            "No such case",
            "--skip-build",
            "--skip-images",
        ],
        &[("FAKE_LANE_SELECTED", "0")],
    );
    let printed = stderr(&result);
    assert_eq!(code(&result), 1, "{printed}");
    assert!(printed.contains("Failed: empty-selection"), "{printed}");
    assert!(printed.contains("selected no case"), "{printed}");
    let result = t.run_sh(
        &[
            "--lanes",
            "core",
            "--paths",
            "ballot",
            "--skip-build",
            "--skip-images",
        ],
        &[("FAKE_LANE_SELECTED", "0")],
    );
    let printed = stderr(&result);
    assert_eq!(code(&result), 1, "{printed}");
    assert!(
        printed.contains("--lanes core --paths ballot selected no case"),
        "{printed}"
    );
    t.assert_no_python();
}

/// Ported from test_a_lane_the_watchdog_interrupts_fails_even_when_its_cases_passed.
/// Review round 5: past its budget a lane was interrupted, and its cases' outcome alone
/// decided the run: a lane stopped after a passing case passed.
#[test]
fn a_lane_the_watchdog_interrupts_fails_even_when_its_cases_passed() {
    let Some(t) = Robot::new() else { return };
    let project = t.project("robot-run-overrun");
    let result = t.run_sh(
        &["--lanes", "core", "--skip-build", "--skip-images"],
        &[
            ("STEP_E2E_PROJECT", &project),
            ("FAKE_DOCKER_MODE", "overrun"),
            ("STEP_E2E_LANE_SECONDS", "1"),
        ],
    );
    let interrupted = t.root.join("interrupted");
    assert_eq!(
        std::fs::read_to_string(&interrupted).unwrap(),
        format!("kill --signal INT {project}-robot-core")
    );
    let printed = stderr(&result);
    assert_eq!(code(&result), 1, "{printed}");
    assert!(
        printed.contains("Lane core used its budget of 1 seconds"),
        "{printed}"
    );
    assert!(
        printed.contains("Lane core ran past its budget: it fails"),
        "{printed}"
    );
    assert!(printed.contains("Failed: core"), "{printed}");
    let overran = named_under(&t.root, ".lane-overran-");
    assert!(overran.is_empty(), "{overran:?}");
    // Within its budget the same lane passes.
    std::fs::write(&interrupted, "").unwrap();
    let result = t.run_sh(
        &["--lanes", "core", "--skip-build", "--skip-images"],
        &[
            ("STEP_E2E_PROJECT", &project),
            ("FAKE_DOCKER_MODE", "overrun"),
            ("STEP_E2E_LANE_SECONDS", "60"),
        ],
    );
    passed(&result);
    assert!(!stderr(&result).contains("Failed"), "{}", stderr(&result));
    // Review round 6: the mark was written before the interrupt, so a lane that ended as its
    // budget ran out failed though nothing interrupted it.
    let result = t.run_sh(
        &["--lanes", "core", "--skip-build", "--skip-images"],
        &[
            ("STEP_E2E_PROJECT", &project),
            ("FAKE_DOCKER_MODE", "ended"),
            ("STEP_E2E_LANE_SECONDS", "1"),
        ],
    );
    let printed = stderr(&result);
    assert_eq!(code(&result), 0, "{printed}");
    assert!(
        printed.contains("Lane core used its budget of 1 seconds"),
        "{printed}"
    );
    assert!(!printed.contains("ran past its budget"), "{printed}");
    let overran = named_under(&t.root, ".lane-overran-");
    assert!(overran.is_empty(), "{overran:?}");
    // Review round 7: an interrupt that failed while the lane ran on left no mark and no
    // hard kill. It is tried again; one that keeps failing kills the container, and the
    // lane fails either way.
    let container = format!("{project}-robot-core");
    for (mode, killed) in [
        ("overrun-flaky", format!("kill --signal INT {container}")),
        ("overrun-stuck", format!("kill {container}")),
        // Review round 8: an inspect that failed too ended the watchdog with no mark and no
        // kill.
        ("overrun-blind", format!("kill {container}")),
    ] {
        let _ = std::fs::remove_file(&interrupted);
        let result = t.run_sh(
            &["--lanes", "core", "--skip-build", "--skip-images"],
            &[
                ("STEP_E2E_PROJECT", &project),
                ("FAKE_DOCKER_MODE", mode),
                ("STEP_E2E_LANE_SECONDS", "1"),
            ],
        );
        let printed = stderr(&result);
        assert_eq!(code(&result), 1, "{mode}: {printed}");
        assert_eq!(std::fs::read_to_string(&interrupted).unwrap(), killed);
        assert!(
            printed.contains("interrupting its container failed (attempt 1)"),
            "{mode}: {printed}"
        );
        assert!(
            printed.contains("Lane core ran past its budget: it fails"),
            "{mode}: {printed}"
        );
    }
    t.assert_no_python();
}

/// Ported from test_a_run_interrupted_mid_lane_leaves_no_watchdog_behind.
/// Review round 4: a run interrupted mid-lane left the watchdog to kill a container later;
/// finish stops it. The lane's budget passes after the run has ended.
#[test]
fn a_run_interrupted_mid_lane_leaves_no_watchdog_behind() {
    use rustix::process::{kill_process, Pid, Signal};

    let Some(t) = Robot::new() else { return };
    let project = t.project("robot-run-stopped");
    let run = Running::start(t.command(
        &["--lanes", "core", "--skip-build", "--skip-images"],
        &[
            ("STEP_E2E_PROJECT", &project),
            ("FAKE_DOCKER_MODE", "overrun"),
            ("STEP_E2E_LANE_SECONDS", "8"),
        ],
    ));
    let started = t.root.join("lane-started");
    let deadline = Instant::now() + TIMEOUT;
    while !started.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(started.exists(), "the lane never started");
    std::thread::sleep(Duration::from_millis(200));
    // The run is stopped, and its lane's runner dies with it: the watchdog is left.
    kill_process(Pid::from_raw(run.id()).unwrap(), Signal::TERM).unwrap();
    let lane: i32 = std::fs::read_to_string(&started)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    kill_process(Pid::from_raw(lane).unwrap(), Signal::KILL).unwrap();
    let output = run.finish(TIMEOUT);
    assert_eq!(code(&output), 143, "{}", stderr(&output));
    // Past the budget, a watchdog still alive would have sent the lane its SIGINT.
    std::thread::sleep(Duration::from_secs(10));
    assert!(!t.root.join("interrupted").exists());
    let kills: Vec<_> = t
        .calls()
        .into_iter()
        .filter(|call| call[0] == "kill")
        .collect();
    assert!(kills.is_empty(), "{kills:?}");
    t.assert_no_python();
}

/// Ported from test_a_lane_that_writes_no_output_fails.
#[test]
fn a_lane_that_writes_no_output_fails() {
    let Some(t) = Robot::new() else { return };
    let result = t.run_sh(
        &["--lanes", "core", "--skip-build", "--skip-images"],
        &[("FAKE_DOCKER_MODE", "no-output")],
    );
    assert_eq!(code(&result), 1, "{}", stderr(&result));
    assert!(
        stderr(&result).contains("Failed: core"),
        "{}",
        stderr(&result)
    );
    t.assert_no_python();
}

/// Ported from test_the_dry_run_fails_a_selection_of_no_case.
#[test]
fn the_dry_run_fails_a_selection_of_no_case() {
    let Some(t) = Robot::new() else { return };
    let dry = t.root.join("dry").display().to_string();
    let result = t.run_sh(
        &[
            "--dry-run-only",
            "--lanes",
            "browser",
            "--test",
            "No such case",
        ],
        &[("FAKE_SELECTED", "0"), ("STEP_E2E_OUTPUT_DIR", &dry)],
    );
    let printed = stderr(&result);
    assert_eq!(code(&result), 1, "{printed}");
    assert!(
        printed.contains("--lanes browser --test 'No such case' selected no case"),
        "{printed}"
    );
    assert!(t.calls().is_empty(), "{:?}", t.calls());
    let result = t.run_sh(
        &["--dry-run-only", "--lanes", "browser", "--test", "A case"],
        &[("STEP_E2E_OUTPUT_DIR", &dry)],
    );
    passed(&result);
    t.assert_no_python();
}

/// Ported from test_each_lane_named_must_select_a_case. Review round 4: a lane that selected
/// nothing passed when another lane selected a case.
#[test]
fn each_lane_named_must_select_a_case() {
    let Some(t) = Robot::new() else { return };
    let dry = t.root.join("dry").display().to_string();
    let result = t.run_sh(
        &[
            "--dry-run-only",
            "--lanes",
            "core,stack",
            "--paths",
            "ballot",
        ],
        &[
            ("FAKE_EMPTY_LANE", "Stack lane"),
            ("STEP_E2E_OUTPUT_DIR", &dry),
        ],
    );
    let printed = stderr(&result);
    assert_eq!(code(&result), 1, "{printed}");
    assert!(
        printed.contains("selected no case in the stack lane"),
        "{printed}"
    );
    // Without --lanes, a filter may select its cases in any of the lanes.
    let result = t.run_sh(
        &["--dry-run-only", "--paths", "ballot"],
        &[
            ("FAKE_EMPTY_LANE", "Stack lane"),
            ("STEP_E2E_OUTPUT_DIR", &dry),
        ],
    );
    passed(&result);
    t.assert_no_python();
}

/// Ported from test_a_lane_list_of_only_commas_runs_nothing_and_fails.
#[test]
fn a_lane_list_of_only_commas_runs_nothing_and_fails() {
    let Some(t) = Robot::new() else { return };
    let dry = t.root.join("dry").display().to_string();
    for lanes in [",", ",,"] {
        let result = t.run_sh(
            &["--dry-run-only", "--lanes", lanes],
            &[("STEP_E2E_OUTPUT_DIR", &dry)],
        );
        assert_eq!(code(&result), 2, "{lanes}");
        assert!(stderr(&result).contains("names no lane"), "{lanes}");
    }
    assert!(t.calls().is_empty(), "{:?}", t.calls());
    t.assert_no_python();
}

/// Ported from test_a_lane_list_with_spaces_is_refused_rather_than_dropping_a_lane. Review
/// round 5: "core, stack" ran core alone, since " stack" matched no lane.
#[test]
fn a_lane_list_with_spaces_is_refused_rather_than_dropping_a_lane() {
    let Some(t) = Robot::new() else { return };
    let dry = t.root.join("dry").display().to_string();
    // Review round 6: read stopped at a newline, so "core<newline>stack" ran core alone.
    for lanes in [
        "core, stack",
        " core",
        "core ,stack",
        " , ",
        "core,stack ",
        "core\nstack",
        "Core",
    ] {
        let result = t.run_sh(
            &["--dry-run-only", "--lanes", lanes],
            &[("STEP_E2E_OUTPUT_DIR", &dry)],
        );
        assert_eq!(code(&result), 2, "{lanes:?}: {}", stderr(&result));
        assert!(stderr(&result).contains("without spaces"), "{lanes:?}");
    }
    assert!(t.calls().is_empty(), "{:?}", t.calls());
    t.assert_no_python();
}

/// Ported from test_the_plurality_lane_gets_its_electorate_for_the_explorer.
#[test]
fn the_plurality_lane_gets_its_electorate_for_the_explorer() {
    let Some(t) = Robot::new() else { return };
    let result = t.run_sh(
        &["--lanes", "plurality", "--skip-build", "--skip-images"],
        &[("STEP_ROBOT_ELECTORATE", "1000")],
    );
    passed(&result);
    let lane = t.lane_run();
    assert!(has(&lane, "STEP_ROBOT_ELECTORATE=1000"), "{lane:?}");
    assert!(has(&lane, "ELECTORATE:1000"), "{lane:?}");
    t.assert_no_python();
}

/// Review round 6: the sampler covers every container of the stack, names a required service
/// that has none, and an OOM kill it counted fails the run even after the last case.
#[test]
fn the_plurality_lane_samples_the_whole_stack_and_fails_on_its_oom_kills() {
    let Some(t) = Robot::new() else { return };
    support::executable(
        &t.root.join("scripts/e2e/sample-memory.sh"),
        "#!/bin/sh\necho \"$@\" > \"$FAKE_DOCKER_ROOT/sampler-args\"\n\
         mkdir -p \"$(dirname \"$1\")\"\nprintf \"%b\" \"$FAKE_SAMPLES\" > \"$1\"\n",
    );
    let samples =
        "#\\tinterval\\t1\\n1000\\twindmill\\t100\\t200\\t0\\t5\\n1000\\tbeat\\tcpu\\t7\\n";
    for (kills, expected) in [("0", 0), ("1", 1)] {
        let output = t.root.join(format!("out-{kills}"));
        let all = format!("{samples}2000\\twindmill\\t100\\t200\\t{kills}\\t9\\n");
        let result = t.run_sh(
            &["--lanes", "plurality", "--skip-build", "--skip-images"],
            &[
                ("STEP_E2E_OUTPUT_DIR", output.to_str().unwrap()),
                ("FAKE_DOCKER_MODE", "sampled"),
                ("FAKE_SAMPLES", &all),
            ],
        );
        let printed = stderr(&result);
        assert_eq!(code(&result), expected, "{printed}");
        let arguments: Vec<String> = std::fs::read_to_string(t.root.join("sampler-args"))
            .unwrap()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        assert_eq!(
            arguments[0],
            output.join("benchmarks/memory.tsv").to_str().unwrap()
        );
        assert!(has(&arguments, "harvest="), "{arguments:?}");
        assert!(has(&arguments, "immudb=id-immudb"), "{arguments:?}");
        let split = arguments.iter().position(|arg| arg == "--").unwrap();
        assert_eq!(
            arguments[split + 1..],
            ["graphql-engine=id-graphql-engine", "beat=id-beat"]
        );
        if expected == 1 {
            assert!(
                printed.contains("for lack of memory since their containers started: windmill"),
                "{printed}"
            );
            assert!(printed.contains("plurality-oom"), "{printed}");
        }
    }
    t.assert_no_python();
}

/// Ported from test_the_explorer_records_the_commit_it_is_given.
#[test]
fn the_explorer_records_the_commit_it_is_given() {
    let Some(t) = Robot::new() else { return };
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let result = t.run_sh(
        &["--lanes", "core", "--skip-build", "--skip-images"],
        &[("STEP_E2E_COMMIT", commit)],
    );
    passed(&result);
    assert!(has(&t.lane_run(), &format!("STEP_E2E_COMMIT={commit}")));
    t.assert_no_python();
}

/// Ported from MissingTools.test_a_missing_step_robot_skips_locally_and_fails_under_ci (review
/// round 5: without a built step-robot these tests skipped, under CI too). The step-robot is
/// now always this crate's; the rule is support's, for any tool the tests need.
#[test]
fn a_missing_step_robot_skips_locally_and_fails_under_ci() {
    let failure = std::panic::catch_unwind(|| support::lacking_under(Some("1"), "bash"))
        .expect_err("passed without the tool under CI");
    let message = failure
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| {
            failure
                .downcast_ref::<&str>()
                .map(|text| (*text).to_string())
        })
        .expect("a panic message");
    assert!(
        message.contains("which STEP_E2E_REQUIRE_TOOLS=1 requires"),
        "{message}"
    );
    assert!(support::lacking_under(None, "bash"));
    assert!(support::lacking_under(Some(""), "bash"));
}

/// A step-robot built before `project-lock`: it runs, answers `--version`, and takes any other
/// word for a suite path that does not exist.
const OLD_STEP_ROBOT: &str = "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\nexit 252\n";

impl Robot {
    /// A `cargo` that fails, each call logged: `--down` must not need a build.
    fn failing_cargo(&self) -> PathBuf {
        let log = self.root.join("cargo.log");
        support::executable(
            &self.root.join("fakebin/cargo"),
            &format!("#!/bin/sh\necho \"$*\" >> '{}'\nexit 1\n", log.display()),
        );
        log
    }

    /// The results directory of this test's run.
    fn output(&self) -> PathBuf {
        self.root
            .join(".cache/robot-election")
            .join(self.project("robot-run-test"))
    }

    /// Keeps a stack lane's stack and returns the printed "To remove:" line.
    fn keep(&self) -> String {
        let result = self.run_sh(
            &[
                "--lanes",
                "stack",
                "--keep",
                "--skip-build",
                "--skip-images",
            ],
            &[],
        );
        passed(&result);
        stdout(&result)
            .lines()
            .find(|line| line.starts_with("Retained "))
            .unwrap_or_else(|| panic!("no Retained line: {}", stdout(&result)))
            .to_string()
    }

    /// The fake step-robot's calls.
    fn step_robot_logged(&self) -> String {
        std::fs::read_to_string(self.root.join("step-robot.log")).unwrap_or_default()
    }

    /// The Compose calls that remove the stack.
    fn downs(&self) -> usize {
        self.calls()
            .iter()
            .filter(|call| call[0] == "compose" && has(call, "down"))
            .count()
    }
}

/// Review round 7: a kept run names its step-robot in the "To remove:" line and records it
/// beside .robot-project, so --down finds a step-robot with project-lock without
/// STEP_E2E_BIN_DIR, the image tag or a cargo build; one that predates project-lock is not
/// taken for one. Review round 8: the record is run only from this checkout's cargo target or
/// bin directory.
#[test]
fn a_kept_run_records_the_step_robot_its_down_uses() {
    let Some(t) = Robot::new() else { return };
    let cargo = t.failing_cargo();
    let fake = t.root.join("packages/target/debug/step-robot");
    support::executable(&fake, FAKE_STEP_ROBOT);
    let result = t.run_sh(
        &[
            "--lanes",
            "stack",
            "--keep",
            "--skip-build",
            "--skip-images",
        ],
        &[("STEP_E2E_STEP_ROBOT", fake.to_str().unwrap())],
    );
    passed(&result);
    let line = stdout(&result);
    assert!(
        line.contains(&format!("STEP_E2E_STEP_ROBOT={}", fake.display())),
        "{line}"
    );
    assert_eq!(
        std::fs::read_to_string(t.output().join(".robot-step-robot")).unwrap(),
        format!("{}\n", fake.display())
    );
    assert_eq!(t.downs(), 0);
    // The image tag's binaries hold a step-robot from before project-lock.
    support::executable(&t.root.join("bin/step-robot"), OLD_STEP_ROBOT);
    let _ = std::fs::remove_file(t.root.join("step-robot.log"));
    let result = t.run_sh(&["--down"], &[("STEP_E2E_STEP_ROBOT", "")]);
    passed(&result);
    assert_eq!(t.downs(), 1);
    let logged = t.step_robot_logged();
    assert!(
        logged.contains(&format!(
            "project-lock --check {}",
            t.project("robot-run-test")
        )),
        "the recorded step-robot holds the lock: {logged}"
    );
    assert!(!cargo.exists(), "--down built step-robot");
    assert!(!t.output().join(".robot-step-robot").exists());
    assert!(!t.output().join(".robot-project").exists());
    t.assert_no_python();
}

/// Review round 7: with no step-robot that has project-lock (the recorded one gone, the image
/// tag's too old) and no cargo, --down still removes the stack, under the same claim taken
/// with flock(1), which no other run can take meanwhile.
#[test]
fn down_without_a_step_robot_claims_the_project_with_flock_and_removes_the_stack() {
    let Some(t) = Robot::new() else { return };
    if support::missing_any(&["flock"]) {
        return;
    }
    let cargo = t.failing_cargo();
    t.keep();
    std::fs::remove_file(t.output().join(".robot-step-robot")).unwrap();
    support::executable(&t.root.join("bin/step-robot"), OLD_STEP_ROBOT);
    let lock = support::project_lock_path(&t.project("robot-run-test"));
    let result = t.run_sh(
        &["--down"],
        &[
            ("STEP_E2E_STEP_ROBOT", ""),
            ("FAKE_PROJECT_LOCK", lock.to_str().unwrap()),
        ],
    );
    passed(&result);
    assert!(
        stderr(&result).contains("with flock(1)"),
        "{}",
        stderr(&result)
    );
    assert_eq!(t.downs(), 1);
    assert!(!cargo.exists(), "--down built step-robot");
    assert!(!t.output().join(".robot-project").exists());
    t.assert_no_python();
}

/// Review round 7: the flock(1) claim excludes a run that holds the project, as step-robot's.
#[test]
fn down_without_a_step_robot_refuses_a_project_another_run_holds() {
    let Some(t) = Robot::new() else { return };
    if support::missing_any(&["flock"]) {
        return;
    }
    let cargo = t.failing_cargo();
    t.keep();
    std::fs::remove_file(t.output().join(".robot-step-robot")).unwrap();
    std::fs::remove_file(&t.log).unwrap();
    let holder = support::hold_project_lock(&t.project("robot-run-test"));
    let result = t.run_sh(&["--down"], &[("STEP_E2E_STEP_ROBOT", "")]);
    drop(holder);
    assert_eq!(code(&result), 1, "{}", stderr(&result));
    assert!(
        stderr(&result).contains("already claimed"),
        "{}",
        stderr(&result)
    );
    assert!(t.calls().is_empty());
    assert!(!cargo.exists());
    t.assert_no_python();
}

/// Review round 7: a named step-robot that predates project-lock passes a `--version` probe
/// but cannot hold the lock: the run refuses it before Docker.
#[test]
fn a_step_robot_without_project_lock_is_refused() {
    let Some(t) = Robot::new() else { return };
    let old = t.root.join("old-step-robot");
    support::executable(&old, OLD_STEP_ROBOT);
    let result = t.run_sh(
        &["--lanes", "core", "--skip-build"],
        &[("STEP_E2E_STEP_ROBOT", old.to_str().unwrap())],
    );
    assert_eq!(code(&result), 2, "{}", stderr(&result));
    assert!(
        stderr(&result).contains("has no project-lock"),
        "{}",
        stderr(&result)
    );
    assert!(t.calls().is_empty());
    t.assert_no_python();
}

/// Review round 9: a step-robot recorded in the run's own output directory is never run, even
/// when that directory is also a bin directory (a project named `bin`).
#[test]
fn down_runs_no_step_robot_from_the_output_directory() {
    let Some(t) = Robot::new() else { return };
    let cargo = t.failing_cargo();
    t.keep();
    let ran = t.root.join("planted-ran");
    let planted = t.output().join("tool");
    support::executable(
        &planted,
        &format!("#!/bin/sh\ntouch '{}'\nexit 2\n", ran.display()),
    );
    std::fs::write(
        t.output().join(".robot-step-robot"),
        format!("{}\n", planted.display()),
    )
    .unwrap();
    let output = t.output();
    let result = t.run_sh(
        &["--down"],
        &[
            ("STEP_E2E_STEP_ROBOT", ""),
            ("STEP_E2E_BIN_DIR", output.to_str().unwrap()),
        ],
    );
    assert!(!ran.exists(), "the step-robot in the output directory ran");
    assert!(
        stderr(&result).contains("is in the run's output directory"),
        "{}",
        stderr(&result)
    );
    assert!(!cargo.exists(), "--down built step-robot");
}

/// Review round 8: a --down given a step-robot with project-lock uses it and leaves the kept
/// run's record alone: it neither runs nor reports it.
#[test]
fn down_with_a_named_step_robot_ignores_the_record() {
    let Some(t) = Robot::new() else { return };
    let cargo = t.failing_cargo();
    t.keep();
    let ran = t.root.join("planted-ran");
    let planted = t.output().join("planted");
    support::executable(
        &planted,
        &format!("#!/bin/sh\ntouch '{}'\nexit 2\n", ran.display()),
    );
    std::fs::write(
        t.output().join(".robot-step-robot"),
        format!("{}\n", planted.display()),
    )
    .unwrap();
    let fake = t.root.join("packages/target/debug/step-robot");
    support::executable(&fake, FAKE_STEP_ROBOT);
    let _ = std::fs::remove_file(t.root.join("step-robot.log"));
    let result = t.run_sh(
        &["--down"],
        &[("STEP_E2E_STEP_ROBOT", fake.to_str().unwrap())],
    );
    passed(&result);
    assert!(!ran.exists(), "the planted step-robot ran");
    assert!(
        !stderr(&result).contains("recorded in"),
        "{}",
        stderr(&result)
    );
    let logged = t.step_robot_logged();
    assert!(
        logged.contains(&format!(
            "project-lock --check {}",
            t.project("robot-run-test")
        )),
        "{logged}"
    );
    assert_eq!(t.downs(), 1);
    assert!(!cargo.exists(), "--down built step-robot");
}

/// Review round 8: --down ran the path recorded in the output directory, which the driver
/// container mounts read-write, before it even checked the project's name. Now the name is
/// checked first, and a record is run only when it and the file it names are the user's own
/// and the file lies in this checkout's bin or cargo target directory.
#[test]
fn down_checks_the_project_first_and_runs_no_planted_step_robot() {
    let Some(t) = Robot::new() else { return };
    if support::missing_any(&["flock"]) {
        return;
    }
    let cargo = t.failing_cargo();
    t.keep();
    let ran = t.root.join("planted-ran");
    let planted = t.output().join("planted");
    support::executable(
        &planted,
        &format!("#!/bin/sh\ntouch '{}'\nexit 2\n", ran.display()),
    );
    std::fs::write(
        t.output().join(".robot-step-robot"),
        format!("{}\n", planted.display()),
    )
    .unwrap();
    support::executable(&t.root.join("bin/step-robot"), OLD_STEP_ROBOT);
    let output = t.output();
    for (name, why) in [
        (None, "requires an explicit STEP_E2E_PROJECT"),
        (Some("Not A Project"), "Invalid Compose project"),
    ] {
        let mut command = t.command(
            &["--down"],
            &[
                ("STEP_E2E_STEP_ROBOT", ""),
                ("STEP_E2E_OUTPUT_DIR", output.to_str().unwrap()),
            ],
        );
        match name {
            Some(name) => command.env("STEP_E2E_PROJECT", name),
            None => command.env_remove("STEP_E2E_PROJECT"),
        };
        let result = Running::start(command).finish(TIMEOUT);
        assert_eq!(code(&result), 2, "{}", stderr(&result));
        assert!(stderr(&result).contains(why), "{}", stderr(&result));
        assert!(!ran.exists(), "the planted step-robot ran");
    }
    let result = t.run_sh(&["--down"], &[("STEP_E2E_STEP_ROBOT", "")]);
    passed(&result);
    assert!(!ran.exists(), "the planted step-robot ran");
    assert!(
        stderr(&result).contains("Not using the step-robot recorded in"),
        "{}",
        stderr(&result)
    );
    assert!(
        stderr(&result).contains("with flock(1)"),
        "{}",
        stderr(&result)
    );
    assert_eq!(t.downs(), 1);
    assert!(!cargo.exists(), "--down built step-robot");
    // The record of a step-robot outside this checkout's directories is not run either.
    t.keep();
    let _ = std::fs::remove_file(t.root.join("step-robot.log"));
    support::executable(&t.root.join("bin/step-robot"), OLD_STEP_ROBOT);
    let result = t.run_sh(&["--down"], &[("STEP_E2E_STEP_ROBOT", "")]);
    passed(&result);
    assert!(
        stderr(&result).contains("is not in this checkout's bin or cargo target directory"),
        "{}",
        stderr(&result)
    );
    let logged = t.step_robot_logged();
    assert!(!logged.contains("project-lock --check"), "{logged}");
    t.assert_no_python();
}

/// Review round 8: without flock(1) and a usable step-robot, --down ran `cargo build`. It
/// builds nothing: it says what is missing and how to remove the stack by hand.
#[test]
fn down_without_a_step_robot_or_flock_builds_nothing_and_says_how_to_remove_the_stack() {
    let Some(t) = Robot::new() else { return };
    let cargo = t.failing_cargo();
    t.keep();
    std::fs::remove_file(t.output().join(".robot-step-robot")).unwrap();
    support::executable(&t.root.join("bin/step-robot"), OLD_STEP_ROBOT);
    std::fs::remove_file(&t.log).unwrap();
    let path = support::path_without("flock", &t.root.join("fakebin"), &t.root.join("host"));
    let result = t.run_sh(
        &["--down"],
        &[
            ("STEP_E2E_STEP_ROBOT", ""),
            ("PATH", path.to_str().unwrap()),
        ],
    );
    assert_eq!(code(&result), 2, "{}", stderr(&result));
    let project = t.project("robot-run-test");
    for wanted in [
        "--down builds nothing",
        "no flock(1)",
        &format!("docker compose --project-name {project} down --volumes --remove-orphans"),
    ] {
        assert!(
            stderr(&result).contains(wanted),
            "{wanted}: {}",
            stderr(&result)
        );
    }
    assert!(!cargo.exists(), "--down built step-robot");
    assert!(t.calls().is_empty());
    t.assert_no_python();
}

/// Review round 8: the project-lock probe read the caller's input: a step-robot that reads its
/// standard input when probed took the line the operator typed next.
#[test]
fn the_project_lock_probe_reads_nothing_from_the_callers_input() {
    let Some(t) = Robot::new() else { return };
    let read = t.root.join("probe-read");
    let probe = t.root.join("reading-step-robot");
    support::executable(
        &probe,
        &format!(
            "#!/bin/sh\nif [ \"$#\" = 1 ] && [ \"$1\" = project-lock ]; then\n  if read -r line; then echo \"$line\" >> '{}'; fi\n  exit 2\nfi\nexit 3\n",
            read.display()
        ),
    );
    let input = t.root.join("typed");
    std::fs::write(&input, "the operator's next line\n").unwrap();
    let output = t
        .command(
            &["--down"],
            &[("STEP_E2E_STEP_ROBOT", probe.to_str().unwrap())],
        )
        .stdin(std::fs::File::open(&input).unwrap())
        .output()
        .unwrap();
    assert_ne!(code(&output), 0);
    assert!(
        !read.exists(),
        "the probe read {:?}",
        std::fs::read_to_string(&read)
    );
}
