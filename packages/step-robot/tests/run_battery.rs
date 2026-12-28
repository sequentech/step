// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! scripts/e2e/run-battery.sh over OVCS's run.sh and build.sh, with a fake
//! Docker, a fake step-robot and a `python3` that fails: the battery's path
//! runs no Python. Ported from BatteryRunSafety and MissingTools in
//! scripts/e2e/test_run_safety.py.
//!
//! The harness tools the fake step-robot does not stand in for (`project-lock`,
//! `select`, `product`, `background-seed`, `image-plan`, `retry`, `tree-tag`)
//! are this crate's step-robot. Every fake is a shell script; no Docker daemon
//! or stack is involved.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long one run of a script may take, as the Python tests' `timeout=30`.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Docker for the battery's scripts. Each call appends one record to
/// FAKE_DOCKER_LOG, ended by \x1e, its fields separated by \x1f:
/// AWS_S3_JWKS_CACHE_POLICY and STEP_E2E_IMAGE_TAG (`=value`, or empty when
/// unset), then the arguments. `compose config` prints a configuration of
/// FAKE_SERVICES; FAKE_DOCKER_MODE makes one kind of call fail or behave.
const BATTERY_DOCKER: &str = r#"#!/usr/bin/env bash
us=$'\037' rs=$'\036'
record="${AWS_S3_JWKS_CACHE_POLICY+=}${AWS_S3_JWKS_CACHE_POLICY-}$us${STEP_E2E_IMAGE_TAG+=}${STEP_E2E_IMAGE_TAG-}"
for arg in "$@"; do record+="$us$arg"; done
printf '%s%s' "$record" "$rs" >> "$FAKE_DOCKER_LOG"
mode=${FAKE_DOCKER_MODE:-success}
has() {
    local wanted=$1 arg
    shift
    for arg in "$@"; do [[ $arg == "$wanted" ]] && return 0; done
    return 1
}
# The argument after the first $1.
after() {
    local wanted=$1
    shift
    while (($#)); do
        if [[ $1 == "$wanted" ]]; then printf '%s' "${2-}"; return 0; fi
        shift
    done
    return 1
}
if [[ $mode == lock-check ]]; then
    # Every Docker call runs while the run holds its project lock; where the descriptor is
    # inherited (run.sh, build.sh) it is the lock file itself, and it holds the lock.
    if [[ -n ${STEP_E2E_PROJECT_LOCK_FD:-} ]]; then
        [[ /dev/fd/$STEP_E2E_PROJECT_LOCK_FD -ef $FAKE_PROJECT_LOCK ]] || exit 102
        "$FAKE_REAL_STEP_ROBOT" project-lock --check "$STEP_E2E_PROJECT" || exit 102
    fi
    # Nobody else can claim it meanwhile.
    if env -u STEP_E2E_PROJECT_LOCK_FD "$FAKE_REAL_STEP_ROBOT" project-lock "$STEP_E2E_PROJECT" true 2> /dev/null; then
        exit 103
    fi
fi
# Like the real base file, every Compose call needs .devcontainer/.env.
if [[ $1 == compose && ! -e $FAKE_DOCKER_ROOT/.devcontainer/.env ]]; then
    echo 'env file .devcontainer/.env not found' >&2
    exit 15
fi
if [[ $1 == compose && $mode == config-failure ]] && has config "$@"; then
    echo 'invalid compose project' >&2
    exit 15
fi
if [[ $1 == info ]]; then
    echo "$FAKE_DOCKER_ROOT"
elif [[ $1 == run ]]; then
    [[ $mode != build-failure ]] || exit 101
    out=
    previous=
    for arg in "$@"; do
        if [[ $previous == --volume && $arg == *:/out ]]; then
            [[ -z $out ]] || { echo 'two /out mounts' >&2; exit 99; }
            out=${arg%:/out}
        fi
        previous=$arg
    done
    [[ -n $out ]] || { echo 'no /out mount' >&2; exit 99; }
    for name in ${FAKE_BUILT-}; do
        printf '%s' "$name" > "$out/$name"
        chmod 755 "$out/$name"
    done
elif [[ $1 == image && $mode == no-images ]]; then
    exit 1
elif [[ $1 == kill && $mode == overrun ]]; then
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
elif [[ $1 == kill && $mode == ended ]]; then
    # The lane's container is already gone: the interrupt reaches nothing.
    exit 1
elif [[ $1 == inspect && $mode == ended ]]; then
    echo "Error: No such object: ${!#}" >&2
    exit 1
elif [[ $1 == ps || $1 == network || $1 == volume ]] && [[ $mode == collision ]]; then
    echo owned-by-another-run
elif [[ $1 == compose && $mode == sampled ]] && has ps "$@" && has --quiet "$@"; then
    # The stack's running containers: harvest has none.
    service=${!#}
    [[ $service == harvest ]] || echo "id-$service"
elif [[ $1 == compose && $mode == sampled ]] && has ps "$@" && has '{{.Service}} {{.ID}}' "$@"; then
    for service in windmill graphql-engine beat; do echo "$service id-$service"; done
elif [[ $1 == compose ]] && has config "$@"; then
    tag=${STEP_E2E_IMAGE_TAG-local}
    runtime='{"image": "runtime:local"}'
    json='{"services": {'
    separator=
    service() { json+="$separator\"$1\": $2"; separator=', '; }
    harvest=false hasura=false
    for name in $FAKE_SERVICES; do
        case $name in
            harvest) service harvest '{"image": "runtime:local", "build": {"context": "."}}'; harvest=true ;;
            graphql-engine) service graphql-engine '{"image": "hasura/graphql-engine"}'; hasura=true ;;
            driver) ;;
            *) service "$name" "$runtime" ;;
        esac
    done
    $harvest || service harvest '{"image": "runtime:local", "build": {"context": "."}}'
    $hasura || service graphql-engine '{"image": "hasura/graphql-engine"}'
    service driver "$runtime"
    for arg in "$@"; do
        if [[ $arg == *robot-portal* ]]; then
            for name in voting-portal admin-portal; do
                service "$name" "{\"image\": \"step-backend-e2e-$name:$tag\", \"build\": {\"context\": \".\"}}"
            done
            service portal-browser '{"image": "playwright", "depends_on": {"voting-portal": {}}}'
            break
        fi
    done
    printf '%s}}\n' "$json"
elif [[ $1 == compose ]] && has run "$@" && has bootstrap "$@" && [[ $mode == bootstrap-failure ]]; then
    exit 9
elif [[ $1 == compose ]] && has run "$@" && has bootstrap "$@" && [[ $mode == hasura-restart* ]]; then
    # The bootstrap's exit 3: Hasura still rejects the tenant's tokens. Once, or every time.
    if [[ $mode == hasura-restart-always || ! -e $FAKE_DOCKER_ROOT/bootstrapped-once ]]; then
        : > "$FAKE_DOCKER_ROOT/bootstrapped-once"
        exit 3
    fi
elif [[ $1 == compose ]] && has run "$@" && has --outputdir "$@" && [[ $mode == no-output ]]; then
    exit 0
elif [[ $1 == compose ]] && has run "$@" && has --outputdir "$@"; then
    lane=$(after --outputdir "$@")
    lane=${lane##*/}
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
    mkdir -p "$STEP_E2E_OUTPUT_DIR/robot/$lane"
    printf '<robot><statistics><total><stat pass="%s" fail="0" skip="0">All Tests</stat></total></statistics></robot>' \
        "${FAKE_LANE_SELECTED-1}" > "$STEP_E2E_OUTPUT_DIR/robot/$lane/output.xml"
    [[ $mode != lane-failure ]] || exit 1
fi
exit 0
"#;

/// The battery runs no Python: `python3` logs its arguments and fails.
const FAKE_PYTHON: &str = r#"#!/bin/sh
echo "$*" >> "$FAKE_PYTHON_LOG"
exit 127
"#;

/// The host's step-robot (STEP_E2E_STEP_ROBOT), each call logged: a dry run writes Robot's
/// output statistics with FAKE_SELECTED cases (default 1) passed, FAKE_EMPTY_LANE's none (its
/// --name); the checks and reports only log their arguments; the lock, selection, product,
/// seed, image plan, retry and tree tag are the real step-robot's.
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
            mkdir -p "$(dirname "$output")"
            printf '<robot><statistics><total><stat pass="%s" fail="0" skip="0">All Tests</stat></total></statistics></robot>' \
                "$selected" > "$output"
        fi
        exit 0 ;;
    check-harness|coverage|scan-artifacts|--version) exit 0 ;;
esac
exec "$FAKE_REAL_STEP_ROBOT" "$@"
"#;

/// One Docker call the fake logged.
struct Call {
    /// STEP_E2E_IMAGE_TAG as the call saw it.
    tag: Option<String>,
    args: Vec<String>,
}

/// A script started with its output captured; killed if dropped while it runs.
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
            .expect("starting the script");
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

    /// Waits for the script and its output, failing the test past `timeout`.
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
                panic!("the script ran past {timeout:?}");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let mut streams = [Vec::new(), Vec::new()];
        for _ in 0..2 {
            let left = deadline.saturating_duration_since(Instant::now());
            let (index, bytes) = self
                .outputs
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("the script's output stayed open past {timeout:?}"));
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

fn index(args: &[String], wanted: &str) -> usize {
    args.iter()
        .position(|arg| arg == wanted)
        .unwrap_or_else(|| panic!("no {wanted} in {args:?}"))
}

/// The argument after the first `flag`.
fn after<'a>(args: &'a [String], flag: &str) -> &'a str {
    &args[index(args, flag) + 1]
}

/// Every argument after a `flag`.
fn values(args: &[String], flag: &str) -> Vec<String> {
    args.windows(2)
        .filter(|pair| pair[0] == flag)
        .map(|pair| pair[1].clone())
        .collect()
}

/// Where `args` first appears among `calls`.
fn position(calls: &[Vec<String>], args: &[String]) -> usize {
    calls
        .iter()
        .position(|call| call == args)
        .unwrap_or_else(|| panic!("no call {args:?}"))
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_string()).collect()
}

/// A line as a POSIX shell splits it into words (quotes and backslashes; no expansions).
fn shell_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(next) = chars.next() {
                    word.push(next);
                }
                in_word = true;
            }
            '\'' => {
                in_word = true;
                for next in chars.by_ref() {
                    if next == '\'' {
                        break;
                    }
                    word.push(next);
                }
            }
            '"' => {
                in_word = true;
                while let Some(next) = chars.next() {
                    match next {
                        '"' => break,
                        '\\' => {
                            if let Some(escaped) = chars.next() {
                                if !matches!(escaped, '"' | '\\' | '$' | '`') {
                                    word.push('\\');
                                }
                                word.push(escaped);
                            }
                        }
                        _ => word.push(next),
                    }
                }
            }
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            c => {
                word.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(word);
    }
    words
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

/// Every tool scripts/e2e/robot/battery/common/core-tools.txt names, as build.sh installs them.
fn battery_tools() -> Vec<String> {
    let path = support::root().join("scripts/e2e/robot/battery/common/core-tools.txt");
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .flat_map(|line| {
            line.split_whitespace()
                .nth(2)
                .unwrap()
                .split(',')
                .map(|name| name.strip_prefix("bin:").unwrap_or(name).to_string())
                .collect::<Vec<_>>()
        })
        .collect()
}

/// What run.sh starts: its SERVICES list.
fn run_sh_services() -> String {
    let text = std::fs::read_to_string(support::root().join("scripts/e2e/run.sh")).unwrap();
    let opening = "\nSERVICES=(\n";
    let start = text.find(opening).expect("SERVICES in run.sh") + opening.len();
    let end = start + text[start..].find("\n)").expect("the end of SERVICES");
    text[start..end]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

type Environment = BTreeMap<OsString, OsString>;

/// A copy of the run scripts in a temporary checkout, with the fakes on its PATH.
struct Battery {
    _temporary: tempfile::TempDir,
    root: PathBuf,
    /// The fake host step-robot (STEP_E2E_STEP_ROBOT).
    step_robot: PathBuf,
    /// The fake Docker's calls.
    log: PathBuf,
    /// The fake step-robot's calls, one line each.
    step_robot_log: PathBuf,
    /// The calls of python3, which nothing may make.
    python_log: PathBuf,
    env: Environment,
    tools: Vec<String>,
}

impl Battery {
    /// The checkout, or `None` (and the test skips) when the host lacks a tool the scripts
    /// need, besides `extra`.
    fn needing(extra: &[&str]) -> Option<Self> {
        let mut tools = vec!["bash", "flock", "env"];
        tools.extend_from_slice(extra);
        if support::missing_any(&tools) {
            return None;
        }
        let temporary = tempfile::Builder::new()
            .prefix("step-e2e-battery-test-")
            .tempdir()
            .unwrap();
        let root = temporary.path().to_path_buf();
        for name in [
            "run.sh",
            "run-battery.sh",
            "build.sh",
            "free_space.sh",
            "flock-claim.sh",
        ] {
            support::copy_from_checkout(&format!("scripts/e2e/{name}"), &root);
        }
        let step_robot = root.join("fake-step-robot");
        support::executable(&step_robot, FAKE_STEP_ROBOT);
        let e2e = root.join("scripts/e2e");
        let battery = e2e.join("robot/battery");
        for directory in ["common", "coverage", "ballot", "tally", "portal"] {
            std::fs::create_dir_all(battery.join(directory)).unwrap();
        }
        std::fs::copy(
            support::root().join("scripts/e2e/robot/battery/common/core-tools.txt"),
            battery.join("common/core-tools.txt"),
        )
        .unwrap();
        std::fs::write(e2e.join("product"), "ovcs\n").unwrap();
        std::fs::write(
            battery.join("ballot/packed-codec.robot"),
            "*** Test Cases ***\n",
        )
        .unwrap();
        std::fs::write(e2e.join("robot/plurality.robot"), "*** Test Cases ***\n").unwrap();
        let devcontainer = root.join(".devcontainer");
        std::fs::create_dir(&devcontainer).unwrap();
        std::fs::write(
            devcontainer.join(".env.development"),
            "# synthetic test environment\n",
        )
        .unwrap();
        for overlay in ["portal", "credential-issuer", "benchmark"] {
            std::fs::write(
                devcontainer.join(format!("docker-compose-robot-{overlay}.yml")),
                "services: {}\n",
            )
            .unwrap();
        }
        let bin_dir = root.join("fakebin");
        support::executable(&bin_dir.join("python3"), FAKE_PYTHON);
        // The Docker build resolves the runner on the host before compiling offline.
        support::executable(&bin_dir.join("cargo"), "#!/bin/sh\n[ \"$*\" = \"fetch --locked --manifest-path packages/step-robot/Cargo.toml\" ]\n");
        let docker = bin_dir.join("docker");
        support::executable(&docker, BATTERY_DOCKER);
        let log = root.join("docker.log");
        let python_log = root.join("python.log");
        let step_robot_log = root.join("step-robot.log");
        // The host's Cargo settings stay out: with CARGO_TARGET_DIR exported (as a parallel
        // cargo build or a verification script has it) the script would run the host's real
        // step-robot from that directory instead of the fake cargo's.
        let mut env: Environment = std::env::vars_os()
            .filter(|(key, _)| {
                let key = key.to_string_lossy();
                !key.starts_with("STEP_E2E_")
                    && !key.starts_with("STEP_ROBOT_")
                    && !matches!(
                        key.as_ref(),
                        "AWS_S3_JWKS_CACHE_POLICY" | "CARGO_TARGET_DIR" | "CARGO_BUILD_TARGET_DIR"
                    )
            })
            .collect();
        let mut path = vec![bin_dir.clone()];
        if let Some(host) = std::env::var_os("PATH") {
            path.extend(std::env::split_paths(&host));
        }
        let tools = battery_tools();
        let settings: [(&str, OsString); 11] = [
            ("PATH", std::env::join_paths(path).unwrap()),
            ("DOCKER", docker.into()),
            ("FAKE_DOCKER_LOG", log.clone().into()),
            ("FAKE_PYTHON_LOG", python_log.clone().into()),
            ("FAKE_STEP_ROBOT_LOG", step_robot_log.clone().into()),
            ("FAKE_REAL_STEP_ROBOT", support::step_robot().into()),
            ("STEP_E2E_STEP_ROBOT", step_robot.clone().into()),
            ("FAKE_DOCKER_ROOT", root.clone().into()),
            ("FAKE_SERVICES", run_sh_services().into()),
            ("FAKE_BUILT", tools.join(" ").into()),
            ("STEP_E2E_MIN_FREE_GB", "0".into()),
        ];
        for (key, value) in settings {
            env.insert(key.into(), value);
        }
        // A previous build's step-robot, for the runs that pass --skip-build.
        support::executable(
            &root.join(".cache/backend-e2e/bin/step-robot"),
            "#!/bin/sh\n",
        );
        Some(Self {
            _temporary: temporary,
            root,
            step_robot,
            log,
            step_robot_log,
            python_log,
            env,
            tools,
        })
    }

    fn new() -> Option<Self> {
        Self::needing(&[])
    }

    /// A Compose project name of this test alone.
    ///
    /// The launchers lock each project under /tmp, whatever the checkout or TMPDIR, so a
    /// fixed name collides with the same test run at the same time from another checkout
    /// (the OVCS and 10.1 suites side by side): the second run then fails as "already
    /// claimed" before Docker is ever called. The temporary root's random name keeps every
    /// run apart.
    fn project(&self, name: &str) -> String {
        let unique = self
            .root
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_lowercase();
        format!("{name}-{unique}")
    }

    fn command(
        &self,
        env: &Environment,
        script: &str,
        args: &[&str],
        extra: &[(&str, &str)],
    ) -> Command {
        let mut command = Command::new(self.root.join("scripts/e2e").join(script));
        command.args(args).env_clear().envs(env);
        for (key, value) in extra {
            command.env(key, value);
        }
        command
    }

    fn run_in(
        &self,
        env: &Environment,
        script: &str,
        args: &[&str],
        extra: &[(&str, &str)],
    ) -> Output {
        Running::start(self.command(env, script, args, extra)).finish(TIMEOUT)
    }

    fn run_battery(&self, args: &[&str], extra: &[(&str, &str)]) -> Output {
        self.run_in(&self.env, "run-battery.sh", args, extra)
    }

    fn bin(&self) -> PathBuf {
        self.root.join(".cache/backend-e2e/bin")
    }

    /// Every battery tool in the binaries, as a previous build left them.
    fn install_tools(&self) {
        for tool in &self.tools {
            support::executable(&self.bin().join(tool), tool);
        }
    }

    fn calls(&self) -> Vec<Call> {
        let Ok(text) = std::fs::read_to_string(&self.log) else {
            return Vec::new();
        };
        text.split('\u{1e}')
            .filter(|record| !record.is_empty())
            .map(|record| {
                let mut fields = record.split('\u{1f}');
                let mut value = || fields.next().unwrap().strip_prefix('=').map(str::to_string);
                // AWS_S3_JWKS_CACHE_POLICY, which no test reads back.
                let _ = value();
                let tag = value();
                Call {
                    tag,
                    args: fields.map(str::to_string).collect(),
                }
            })
            .collect()
    }

    fn call_args(&self) -> Vec<Vec<String>> {
        self.calls().into_iter().map(|call| call.args).collect()
    }

    /// The Docker calls whose first argument is `verb`.
    fn docker(&self, verb: &str) -> Vec<Vec<String>> {
        self.call_args()
            .into_iter()
            .filter(|args| args[0] == verb)
            .collect()
    }

    fn compose(&self, verb: &str) -> Vec<Vec<String>> {
        self.call_args()
            .into_iter()
            .filter(|args| args[0] == "compose" && has(args, verb))
            .collect()
    }

    fn lane_runs(&self) -> Vec<Vec<String>> {
        self.compose("run")
            .into_iter()
            .filter(|args| has(args, "--outputdir"))
            .collect()
    }

    fn robot_lanes(&self) -> Vec<String> {
        self.lane_runs()
            .iter()
            .map(|args| {
                after(args, "--outputdir")
                    .rsplit('/')
                    .next()
                    .unwrap()
                    .to_string()
            })
            .collect()
    }

    fn lane_run(&self) -> Vec<String> {
        let mut lanes = self.lane_runs();
        assert_eq!(lanes.len(), 1, "{lanes:?}");
        lanes.remove(0)
    }

    fn step_robot_logged(&self) -> String {
        std::fs::read_to_string(&self.step_robot_log).unwrap()
    }

    fn dry_runs(&self) -> Vec<Vec<String>> {
        self.step_robot_logged()
            .lines()
            .filter(|line| line.starts_with("--dryrun "))
            .map(|line| line.split_whitespace().map(str::to_string).collect())
            .collect()
    }

    /// Nothing called python3.
    fn assert_no_python(&self) {
        let logged = std::fs::read_to_string(&self.python_log).unwrap_or_default();
        assert!(logged.is_empty(), "python3 ran: {logged}");
    }

    /// No step-robot call was a Python module's (pip, robot, rebot...).
    fn assert_no_python_module(&self) {
        let logged = self.step_robot_logged();
        assert!(
            !logged.lines().any(|line| line.starts_with("-m ")),
            "{logged}"
        );
    }
}

/// Ported from test_the_core_lane_claims_runs_and_releases_without_a_stack.
#[test]
fn the_core_lane_claims_runs_and_releases_without_a_stack() {
    let Some(t) = Battery::new() else { return };
    let result = t.run_battery(
        &["--lanes", "core", "--paths", "ballot"],
        &[("STEP_E2E_PROJECT", &t.project("battery-core"))],
    );
    passed(&result);
    assert!(t.compose("up").is_empty());
    assert_eq!(t.robot_lanes(), ["core"]);
    let lane = t.lane_run();
    assert!(has(&lane, "--no-deps"));
    // step-robot runs the lane: no Robot Framework or Python libraries are mounted.
    assert_eq!(after(&lane, "--entrypoint"), "/opt/step-e2e/bin/step-robot");
    assert_eq!(after(&lane, "--explorer"), "/out/robot/core/explorer");
    assert!(!lane.iter().any(|arg| arg.contains("/opt/robot-framework")));
    assert_eq!(lane.last().unwrap(), "scripts/e2e/robot/battery/ballot");
    assert_eq!(after(&lane, "--include"), "lane-core");
    let builds = t.docker("run");
    assert_eq!(builds.len(), 1);
    assert!(has(&builds[0], "STEP_E2E_BINARIES=battery"));
    // Only the runtime image the tools build in.
    let image_builds = t.compose("build");
    assert_eq!(image_builds.len(), 1);
    assert_eq!(image_builds[0].last().unwrap(), "harvest");
    assert_eq!(t.compose("down").len(), 1);
    let output = t
        .root
        .join(".cache/backend-e2e")
        .join(t.project("battery-core"));
    let owned: Vec<_> = std::fs::read_dir(&output)
        .unwrap()
        .filter_map(|entry| {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            name.starts_with(".owned-").then_some(name)
        })
        .collect();
    assert!(owned.is_empty(), "{owned:?}");
    assert!(!output.join(".battery-run").exists());
    t.assert_no_python();
}

/// Ported from test_stack_lanes_start_through_run_sh_and_tear_down_once. The bootstrap is
/// now the driver's step-robot (`--entrypoint /opt/step-e2e/bin/step-robot`), not Python's.
#[test]
fn stack_lanes_start_through_run_sh_and_tear_down_once() {
    let Some(t) = Battery::new() else { return };
    let result = t.run_battery(
        &[
            "--lanes",
            "core,stack",
            "--paths",
            "ballot,tally",
            "--skip-images",
        ],
        &[("STEP_E2E_PROJECT", &t.project("battery-stack"))],
    );
    passed(&result);
    let ups = t.compose("up");
    assert_eq!(ups.len(), 1);
    let up = &ups[0];
    assert!(!has(up, "voting-portal"));
    let bootstraps: Vec<_> = t
        .compose("run")
        .into_iter()
        .filter(|args| args.last().unwrap() == "bootstrap")
        .collect();
    assert_eq!(bootstraps.len(), 1);
    // The driver's step-robot bootstraps the stack: run.sh runs no Python driver for the battery.
    assert_eq!(
        after(&bootstraps[0], "--entrypoint"),
        "/opt/step-e2e/bin/step-robot"
    );
    assert_eq!(t.robot_lanes(), ["core", "stack"]);
    // A nested bootstrap must not put raw Compose output into Robot reports.
    assert!(t.compose("logs").is_empty());
    assert!(t
        .compose("ps")
        .iter()
        .any(|args| has(args, "--format") && args.join(" ").contains("{{.Service}}")));
    let calls = t.call_args();
    let runs = t.compose("run");
    assert!(position(&calls, &bootstraps[0]) < position(&calls, runs.last().unwrap()));
    assert_eq!(t.compose("down").len(), 1);
    assert!(t.compose("build").is_empty());
    // Reusing images still builds both groups of binaries before bootstrap.
    let builds = t.docker("run");
    let groups: Vec<_> = builds
        .iter()
        .map(|build| {
            let coverage = index(build, "STEP_E2E_COVERAGE=0");
            let env = coverage
                + build[coverage..]
                    .iter()
                    .position(|arg| arg == "--env")
                    .unwrap();
            build[env + 1].clone()
        })
        .collect();
    assert_eq!(
        groups,
        ["STEP_E2E_BINARIES=all", "STEP_E2E_BINARIES=battery"]
    );
    assert!(position(&calls, builds.last().unwrap()) < position(&calls, up));
    t.assert_no_python();
    // A full stack run builds the stack's images through run.sh as well.
    std::fs::remove_file(&t.log).unwrap();
    let result = t.run_battery(
        &["--lanes", "stack", "--paths", "tally"],
        &[("STEP_E2E_PROJECT", &t.project("battery-built"))],
    );
    passed(&result);
    let image_builds = t.compose("build");
    assert_eq!(image_builds.len(), 1);
    assert!(has(&image_builds[0], "harvest"));
    assert!(has(&image_builds[0], "keycloak"));
    t.assert_no_python();
}

/// Ported from test_a_clean_ci_runner_builds_the_runtime_before_either_cargo_container.
#[test]
fn a_clean_ci_runner_builds_the_runtime_before_either_cargo_container() {
    let Some(t) = Battery::new() else { return };
    let result = t.run_battery(
        &["--lanes", "core,stack,browser", "--build-only"],
        &[("STEP_E2E_PROJECT", &t.project("battery-fresh"))],
    );
    passed(&result);
    let calls = t.call_args();
    let runtimes: Vec<_> = t
        .compose("build")
        .into_iter()
        .filter(|args| has(args, "harvest"))
        .collect();
    assert_eq!(runtimes.len(), 1);
    let binaries = t.docker("run");
    assert_eq!(binaries.len(), 2);
    for group in ["all", "battery"] {
        let builds: Vec<_> = binaries
            .iter()
            .filter(|args| has(args, &format!("STEP_E2E_BINARIES={group}")))
            .collect();
        assert_eq!(builds.len(), 1, "{group}");
        assert!(
            position(&calls, &runtimes[0]) < position(&calls, builds[0]),
            "{group}"
        );
    }
    assert!(t.compose("up").is_empty());
    t.assert_no_python();
}

/// Ported from test_the_browser_lane_adds_the_portal_overlay_and_starts_the_portals.
#[test]
fn the_browser_lane_adds_the_portal_overlay_and_starts_the_portals() {
    let Some(t) = Battery::new() else { return };
    let result = t.run_battery(
        &[
            "--lanes",
            "browser",
            "--paths",
            "ballot",
            "--skip-images",
            "--skip-build",
        ],
        &[("STEP_E2E_PROJECT", &t.project("battery-browser"))],
    );
    passed(&result);
    let overlay = t
        .root
        .join(".devcontainer/docker-compose-robot-portal.yml")
        .display()
        .to_string();
    let ups = t.compose("up");
    assert_eq!(ups.len(), 2);
    assert!(has(&ups[0], &overlay));
    assert_eq!(
        ups[1][ups[1].len() - 3..],
        strings(&["voting-portal", "admin-portal", "portal-browser"])
    );
    let lane = t.lane_run();
    assert!(has(&lane, "lane-browserANDpr"));
    // step-robot runs the browser lane too, and writes its Explorer data as it runs.
    assert_eq!(after(&lane, "--entrypoint"), "/opt/step-e2e/bin/step-robot");
    assert!(has(&lane, "/out/robot/browser/explorer"));
    assert!(has(&lane, &overlay));
    assert_eq!(t.compose("down").len(), 1);
    // No Robot Framework, Playwright package or Python driver check: the browser lane is
    // step-robot's, and portal-browser runs its image's own Playwright server.
    t.assert_no_python_module();
    t.assert_no_python();
    assert!(!t.compose("run").iter().any(|args| has(args, "python3")));
    let script = std::fs::read_to_string(t.root.join("scripts/e2e/run-battery.sh")).unwrap();
    assert!(!script.contains("STEP_E2E_ROBOT_LIBRARIES"));
}

/// Ported from test_a_failing_bootstrap_still_removes_the_stack.
#[test]
fn a_failing_bootstrap_still_removes_the_stack() {
    let Some(t) = Battery::new() else { return };
    let result = t.run_battery(
        &["--lanes", "stack", "--skip-images", "--skip-build"],
        &[
            ("STEP_E2E_PROJECT", &t.project("battery-boot")),
            ("FAKE_DOCKER_MODE", "bootstrap-failure"),
        ],
    );
    assert_eq!(code(&result), 9, "{}", stderr(&result));
    assert!(t.robot_lanes().is_empty());
    assert_eq!(t.compose("down").len(), 1);
    t.assert_no_python();
}

/// The bootstrap's exit 3 (the tenant's keys are published but Hasura still rejects its
/// tokens) restarts graphql-engine once and bootstraps again with the driver's step-robot; a
/// second exit 3 fails the run before any lane, and the stack is still removed.
#[test]
fn a_hasura_that_rejects_tenant_tokens_is_restarted_once() {
    let Some(t) = Battery::new() else { return };
    let result = t.run_battery(
        &[
            "--lanes",
            "stack",
            "--paths",
            "tally",
            "--skip-images",
            "--skip-build",
        ],
        &[
            ("STEP_E2E_PROJECT", &t.project("battery-restart")),
            ("FAKE_DOCKER_MODE", "hasura-restart"),
        ],
    );
    assert_eq!(code(&result), 0, "{}", stderr(&result));
    let calls = t.call_args();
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
    let ups =
        at(&|call| call.iter().any(|arg| arg == "up") && call.last().unwrap() == "graphql-engine");
    assert_eq!(restarts.len(), 1, "{calls:?}");
    assert_eq!(ups.len(), 1, "{calls:?}");
    assert!(bootstraps[0] < restarts[0] && restarts[0] < ups[0] && ups[0] < bootstraps[1]);
    assert_eq!(t.robot_lanes(), ["stack"]);
    assert!(
        bootstraps[1]
            < calls
                .iter()
                .position(|call| call.contains(&"--outputdir".to_string()))
                .unwrap()
    );
    assert_eq!(t.compose("down").len(), 1);
    t.assert_no_python();

    let t = Battery::new().unwrap();
    let result = t.run_battery(
        &[
            "--lanes",
            "stack",
            "--paths",
            "tally",
            "--skip-images",
            "--skip-build",
        ],
        &[
            ("STEP_E2E_PROJECT", &t.project("battery-restart-fails")),
            ("FAKE_DOCKER_MODE", "hasura-restart-always"),
        ],
    );
    assert_eq!(code(&result), 3, "{}", stderr(&result));
    assert!(t.robot_lanes().is_empty());
    assert_eq!(t.compose("down").len(), 1);
    t.assert_no_python();
}

/// Ported from test_a_failing_lane_fails_the_run.
#[test]
fn a_failing_lane_fails_the_run() {
    let Some(t) = Battery::new() else { return };
    let project = t.project("battery-fail");
    let result = t.run_battery(
        &["--lanes", "core", "--skip-images", "--skip-build"],
        &[
            ("STEP_E2E_PROJECT", &project),
            ("FAKE_DOCKER_MODE", "lane-failure"),
            ("FAKE_BUILT", ""),
        ],
    );
    assert_ne!(code(&result), 0);
    assert!(
        stderr(&result).contains("Missing battery tool"),
        "{}",
        stderr(&result)
    );
    t.install_tools();
    let result = t.run_battery(
        &["--lanes", "core", "--skip-images", "--skip-build"],
        &[
            ("STEP_E2E_PROJECT", &project),
            ("FAKE_DOCKER_MODE", "lane-failure"),
        ],
    );
    assert_eq!(code(&result), 1, "{}", stderr(&result));
    assert!(stderr(&result).contains("Failed: core"));
    assert_eq!(t.compose("down").len(), 1);
    t.assert_no_python();
}

/// Ported from test_a_lane_the_watchdog_interrupts_fails_even_when_its_cases_passed.
/// Review round 5: past its budget a lane was interrupted, and its cases' outcome alone
/// decided the run: a lane stopped after a passing case passed.
#[test]
fn a_lane_the_watchdog_interrupts_fails_even_when_its_cases_passed() {
    let Some(t) = Battery::new() else { return };
    t.install_tools();
    let project = t.project("battery-overrun");
    let result = t.run_battery(
        &["--lanes", "core", "--skip-images", "--skip-build"],
        &[
            ("STEP_E2E_PROJECT", &project),
            ("FAKE_DOCKER_MODE", "overrun"),
            ("STEP_E2E_LANE_SECONDS", "1"),
        ],
    );
    let container = format!("{project}-robot-core");
    let interrupted = t.root.join("interrupted");
    assert_eq!(
        std::fs::read_to_string(&interrupted).unwrap(),
        format!("kill --signal INT {container}")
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
    let result = t.run_battery(
        &["--lanes", "core", "--skip-images", "--skip-build"],
        &[
            ("STEP_E2E_PROJECT", &project),
            ("FAKE_DOCKER_MODE", "overrun"),
            ("STEP_E2E_LANE_SECONDS", "60"),
        ],
    );
    passed(&result);
    assert!(!stderr(&result).contains("Failed"));
    // Review round 6: the mark was written before the interrupt, so a lane that ended as its
    // budget ran out failed though nothing interrupted it.
    let result = t.run_battery(
        &["--lanes", "core", "--skip-images", "--skip-build"],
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
    for (mode, killed) in [
        ("overrun-flaky", format!("kill --signal INT {container}")),
        ("overrun-stuck", format!("kill {container}")),
        // Review round 8: an inspect that failed too ended the watchdog with no mark and no
        // kill.
        ("overrun-blind", format!("kill {container}")),
    ] {
        let _ = std::fs::remove_file(&interrupted);
        let result = t.run_battery(
            &["--lanes", "core", "--skip-images", "--skip-build"],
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

    let Some(t) = Battery::new() else { return };
    t.install_tools();
    let project = t.project("battery-stopped");
    let run = Running::start(t.command(
        &t.env,
        "run-battery.sh",
        &["--lanes", "core", "--skip-images", "--skip-build"],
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
    assert!(t.docker("kill").is_empty());
    t.assert_no_python();
}

/// Ported from test_a_lane_that_writes_no_output_fails_the_run: another lane's cases must not
/// hide a selected lane that ran nothing.
#[test]
fn a_lane_that_writes_no_output_fails_the_run() {
    let Some(t) = Battery::new() else { return };
    let result = t.run_battery(
        &["--lanes", "core", "--skip-images"],
        &[
            ("STEP_E2E_PROJECT", &t.project("battery-silent")),
            ("FAKE_DOCKER_MODE", "no-output"),
        ],
    );
    assert_eq!(code(&result), 1, "{}", stderr(&result));
    assert!(stderr(&result).contains("Failed: core"));
    assert_eq!(t.compose("down").len(), 1);
    t.assert_no_python();
}

/// Ported from test_the_explorer_records_the_commit_it_is_given.
#[test]
fn the_explorer_records_the_commit_it_is_given() {
    let Some(t) = Battery::new() else { return };
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let result = t.run_battery(
        &["--lanes", "core", "--skip-images"],
        &[
            ("STEP_E2E_PROJECT", &t.project("battery-commit")),
            ("STEP_E2E_COMMIT", commit),
        ],
    );
    passed(&result);
    assert!(has(&t.lane_run(), &format!("STEP_E2E_COMMIT={commit}")));
    t.assert_no_python();
}

/// Ported from test_a_collision_leaves_the_other_project_alone.
#[test]
fn a_collision_leaves_the_other_project_alone() {
    let Some(t) = Battery::new() else { return };
    let result = t.run_battery(
        &["--lanes", "core", "--skip-images"],
        &[
            ("STEP_E2E_PROJECT", &t.project("battery-taken")),
            ("FAKE_DOCKER_MODE", "collision"),
        ],
    );
    assert_ne!(code(&result), 0);
    assert!(
        stderr(&result).contains("already has"),
        "{}",
        stderr(&result)
    );
    assert!(t.robot_lanes().is_empty());
    assert!(t.compose("down").is_empty());
    t.assert_no_python();
}

/// Ported from test_keep_records_the_run_and_down_removes_only_it.
#[test]
fn keep_records_the_run_and_down_removes_only_it() {
    let Some(t) = Battery::new() else { return };
    let project = t.project("battery-kept");
    let named = [("STEP_E2E_PROJECT", project.as_str())];
    let result = t.run_battery(
        &[
            "--lanes",
            "stack",
            "--keep",
            "--skip-images",
            "--skip-build",
        ],
        &named,
    );
    passed(&result);
    assert!(t.compose("down").is_empty());
    let printed = stdout(&result);
    assert!(
        printed.contains(&format!("STEP_E2E_PROJECT={project} STEP_E2E_OUTPUT_DIR=")),
        "{printed}"
    );
    assert!(
        printed.contains("scripts/e2e/run-battery.sh --down"),
        "{printed}"
    );
    let again = t.run_battery(
        &["--lanes", "stack", "--skip-images", "--skip-build"],
        &named,
    );
    assert_ne!(code(&again), 0);
    assert!(
        stderr(&again).contains("retained battery run"),
        "{}",
        stderr(&again)
    );
    assert_eq!(code(&t.run_battery(&["--down"], &[])), 2);
    let result = t.run_battery(&["--down"], &named);
    passed(&result);
    assert_eq!(t.compose("down").len(), 1);
    assert_ne!(code(&t.run_battery(&["--down"], &named)), 0);
    t.assert_no_python();
}

/// Ported from test_run_sh_forwards_the_battery_suite_and_keeps_the_others.
#[test]
fn run_sh_forwards_the_battery_suite_and_keeps_the_others() {
    let Some(t) = Battery::new() else { return };
    let result = t.run_in(
        &t.env,
        "run.sh",
        &["--lanes", "core", "--suite", "battery", "--skip-images"],
        &[("STEP_E2E_PROJECT", &t.project("battery-forward"))],
    );
    passed(&result);
    assert_eq!(t.robot_lanes(), ["core"]);
    let result = t.run_in(&t.env, "run.sh", &["--suite", "robot", "-k", "x"], &[]);
    assert_eq!(code(&result), 2);
    assert!(stderr(&result).contains("-k selects Python journeys"));
    t.assert_no_python();
}

/// Ported from test_the_env_file_is_created_before_compose_and_never_replaced.
#[test]
fn the_env_file_is_created_before_compose_and_never_replaced() {
    let Some(t) = Battery::new() else { return };
    let env = t.root.join(".devcontainer/.env");
    let result = t.run_battery(
        &["--lanes", "core,browser", "--skip-images", "--skip-build"],
        &[
            ("STEP_E2E_PROJECT", &t.project("battery-env")),
            ("FAKE_BUILT", ""),
        ],
    );
    assert!(
        !stderr(&result).contains(".env not found"),
        "{}",
        stderr(&result)
    );
    assert_eq!(
        std::fs::read_to_string(&env).unwrap(),
        "# synthetic test environment\n"
    );
    std::fs::write(&env, "# the developer's own\n").unwrap();
    t.run_battery(
        &["--lanes", "core", "--skip-images"],
        &[("STEP_E2E_PROJECT", &t.project("battery-env2"))],
    );
    assert_eq!(
        std::fs::read_to_string(&env).unwrap(),
        "# the developer's own\n"
    );
    t.assert_no_python();
}

/// Ported from test_a_failing_image_plan_stops_the_run_with_its_error.
#[test]
fn a_failing_image_plan_stops_the_run_with_its_error() {
    let Some(t) = Battery::new() else { return };
    let images = t.root.join("images").display().to_string();
    let cases: [&[&str]; 3] = [
        &["--lanes", "stack", "--skip-build"],
        &["--lanes", "stack,browser", "--skip-build"],
        &[
            "--lanes",
            "stack",
            "--build-only",
            "--skip-build",
            "--save-images",
            &images,
        ],
    ];
    for args in cases {
        let _ = std::fs::remove_file(&t.log);
        let result = t.run_battery(
            args,
            &[
                ("STEP_E2E_PROJECT", &t.project("battery-plan")),
                ("FAKE_DOCKER_MODE", "config-failure"),
            ],
        );
        assert_ne!(code(&result), 0, "{args:?}");
        assert!(
            stderr(&result).contains("invalid compose project"),
            "{args:?}: {}",
            stderr(&result)
        );
        assert!(t.compose("up").is_empty(), "{args:?}");
        assert!(t.robot_lanes().is_empty(), "{args:?}");
        assert!(t.docker("save").is_empty(), "{args:?}");
    }
    t.assert_no_python();
}

/// Ported from test_nested_run_sh_and_build_sh_inherit_the_project_lock. The lock is
/// step-robot project-lock's, checked by the real step-robot from the fake Docker.
#[test]
fn nested_run_sh_and_build_sh_inherit_the_project_lock() {
    let Some(t) = Battery::new() else { return };
    for (lanes, project) in [
        ("core", t.project("battery-lock-core")),
        ("core,stack,browser", t.project("battery-lock-stack")),
    ] {
        let _ = std::fs::remove_file(&t.log);
        let lock = support::project_lock_path(&project);
        let result = t.run_battery(
            &["--lanes", lanes],
            &[
                ("STEP_E2E_PROJECT", &project),
                ("FAKE_DOCKER_MODE", "lock-check"),
                ("FAKE_PROJECT_LOCK", lock.to_str().unwrap()),
            ],
        );
        assert_eq!(code(&result), 0, "{lanes}: {}", stderr(&result));
        assert!(!t.docker("run").is_empty(), "{lanes}");
        assert_eq!(t.compose("down").len(), 1, "{lanes}");
        t.assert_no_python();
    }
    let _ = std::fs::remove_file(&t.log);
    // Another holder of the same project keeps it: no Docker call at all.
    let held = t.project("battery-lock-held");
    let holder = support::hold_project_lock(&held);
    let result = t.run_battery(&["--lanes", "core"], &[("STEP_E2E_PROJECT", &held)]);
    drop(holder);
    assert_eq!(code(&result), 1, "{}", stderr(&result));
    assert!(stderr(&result).contains("already claimed"));
    assert!(t.calls().is_empty());
    t.assert_no_python();
}

/// Ported from test_bad_options_lanes_and_paths_are_refused_before_docker.
#[test]
fn bad_options_lanes_and_paths_are_refused_before_docker() {
    let Some(t) = Battery::new() else { return };
    // Review round 6: read stopped at a newline, so "core<newline>stack" ran core alone.
    let cases: [&[&str]; 8] = [
        &["--lanes", "core,nightly"],
        &["--lanes", "core\nstack"],
        &["--lanes", "core, stack"],
        &["--lanes", "Core"],
        &["--paths", "missing"],
        &["--paths", "../ballot"],
        &["--bogus"],
        &["--suite", "robot"],
    ];
    for args in cases {
        assert_eq!(code(&t.run_battery(args, &[])), 2, "{args:?}");
    }
    for setting in [
        ("STEP_E2E_COVERAGE", "1"),
        ("STEP_E2E_BATTERY_COVERAGE", "lax"),
        ("STEP_E2E_IMAGE_TAG", "no/slash"),
    ] {
        assert_eq!(
            code(&t.run_battery(&["--lanes", "core"], &[setting])),
            2,
            "{setting:?}"
        );
    }
    assert!(t.calls().is_empty());
    t.assert_no_python();
}

/// Ported from test_the_dry_run_needs_no_docker_and_no_python.
#[test]
fn the_dry_run_needs_no_docker_and_no_python() {
    let Some(t) = Battery::new() else { return };
    let result = t.run_battery(&["--dry-run-only"], &[]);
    passed(&result);
    assert!(t.calls().is_empty());
    let logged = t.step_robot_logged();
    let lines: Vec<_> = logged.lines().collect();
    assert!(lines.iter().any(|line| line.starts_with("--dryrun ")));
    assert!(lines.contains(&"check-harness"));
    assert!(lines
        .iter()
        .any(|line| line.starts_with("coverage --report-only")));
    assert!(lines.iter().any(|line| line.starts_with("scan-artifacts ")));
    assert!(lines
        .iter()
        .any(|line| line.starts_with("select --require")));
    // Neither Robot Framework nor any Python tool: every line is a step-robot call.
    t.assert_no_python_module();
    t.assert_no_python();
}

/// Ported from test_the_dry_run_selects_like_the_lanes_it_was_given.
#[test]
fn the_dry_run_selects_like_the_lanes_it_was_given() {
    let Some(t) = Battery::new() else { return };
    let result = t.run_battery(
        &[
            "--dry-run-only",
            "--lanes",
            "core,browser",
            "--paths",
            "ballot",
            "--include",
            "pr",
            "--exclude",
            "slow",
            "--test",
            "A case",
        ],
        &[],
    );
    passed(&result);
    let runs = t.dry_runs();
    assert_eq!(runs.len(), 2);
    assert!(has(&runs[0], "lane-coreANDpr"));
    assert!(has(&runs[1], "lane-browserANDprANDpr"));
    for run in &runs {
        assert_eq!(run.last().unwrap(), "scripts/e2e/robot/battery/ballot");
        assert!(has(run, "--runemptysuite"));
        assert_eq!(after(run, "--exclude"), "slow");
        assert!(has(run, "--test"));
    }
    assert!(!runs
        .concat()
        .iter()
        .any(|arg| arg == "scripts/e2e/robot/plurality.robot"));
    t.assert_no_python();
}

/// Ported from test_a_dry_run_that_selects_nothing_fails_and_says_why.
#[test]
fn a_dry_run_that_selects_nothing_fails_and_says_why() {
    let Some(t) = Battery::new() else { return };
    let result = t.run_battery(
        &[
            "--dry-run-only",
            "--paths",
            "ballot",
            "--test",
            "no such case",
        ],
        &[("FAKE_SELECTED", "0")],
    );
    assert_eq!(code(&result), 1, "{}", stderr(&result));
    assert!(stderr(&result).contains("selected no case"));
    assert!(stderr(&result).contains("--test 'no such case'"));
    let result = t.run_battery(
        &["--dry-run-only", "--lanes", "stack", "--paths", "ballot"],
        &[("FAKE_SELECTED", "0")],
    );
    assert_eq!(code(&result), 1, "{}", stderr(&result));
    assert!(stderr(&result).contains("--lanes stack --paths ballot"));
    t.assert_no_python();
}

/// Ported from test_each_lane_named_must_select_a_case. Review round 4: a lane that selected
/// nothing passed when another lane selected a case.
#[test]
fn each_lane_named_must_select_a_case() {
    let Some(t) = Battery::new() else { return };
    let result = t.run_battery(
        &[
            "--dry-run-only",
            "--lanes",
            "core,stack",
            "--paths",
            "ballot",
        ],
        &[("FAKE_EMPTY_LANE", "Stack lane")],
    );
    assert_eq!(code(&result), 1, "{}", stderr(&result));
    assert!(stderr(&result).contains("selected no case in the stack lane"));
    // Without --lanes, a filter may select its cases in any of the lanes.
    let result = t.run_battery(
        &["--dry-run-only", "--paths", "ballot"],
        &[("FAKE_EMPTY_LANE", "Stack lane")],
    );
    passed(&result);
    t.assert_no_python();
}

/// Ported from test_a_lane_list_of_only_commas_runs_nothing_and_fails.
#[test]
fn a_lane_list_of_only_commas_runs_nothing_and_fails() {
    let Some(t) = Battery::new() else { return };
    for lanes in [",", ",,"] {
        let result = t.run_battery(&["--dry-run-only", "--lanes", lanes], &[]);
        assert_eq!(code(&result), 2, "{lanes}");
        assert!(stderr(&result).contains("names no lane"), "{lanes}");
    }
    assert!(t.calls().is_empty());
    t.assert_no_python();
}

/// Ported from test_a_lane_list_with_spaces_is_refused_rather_than_dropping_a_lane. Review
/// round 5: "core, stack" ran core alone, since " stack" matched no lane.
#[test]
fn a_lane_list_with_spaces_is_refused_rather_than_dropping_a_lane() {
    let Some(t) = Battery::new() else { return };
    for lanes in ["core, stack", " core", "core ,stack", " , ", "core,stack "] {
        let result = t.run_battery(&["--dry-run-only", "--lanes", lanes], &[]);
        assert_eq!(code(&result), 2, "{lanes:?}: {}", stderr(&result));
        assert!(stderr(&result).contains("without spaces"), "{lanes:?}");
    }
    assert!(t.calls().is_empty());
    t.assert_no_python();
}

/// Ported from test_a_shard_that_selects_nothing_fails_even_unfiltered.
#[test]
fn a_shard_that_selects_nothing_fails_even_unfiltered() {
    let Some(t) = Battery::new() else { return };
    let project = t.project("battery-empty");
    // Caught by the lanes' dry runs, before any build or Docker call.
    let result = t.run_battery(
        &["--lanes", "stack", "--paths", "ballot"],
        &[("STEP_E2E_PROJECT", &project), ("FAKE_SELECTED", "0")],
    );
    assert_ne!(code(&result), 0);
    assert!(stderr(&result).contains("--lanes stack --paths ballot selected no case"));
    assert!(t.calls().is_empty());
    // And by the lanes' own outputs, should a real run still select nothing.
    let result = t.run_battery(
        &["--lanes", "core", "--paths", "ballot", "--skip-images"],
        &[("STEP_E2E_PROJECT", &project), ("FAKE_LANE_SELECTED", "0")],
    );
    assert_eq!(code(&result), 1, "{}", stderr(&result));
    assert!(stderr(&result).contains("Failed: empty-selection"));
    assert_eq!(t.compose("down").len(), 1);
    t.assert_no_python();
}

/// Ported from test_the_plurality_lane_records_its_electorate.
#[test]
fn the_plurality_lane_records_its_electorate() {
    let Some(t) = Battery::new() else { return };
    let result = t.run_battery(
        &["--lanes", "plurality", "--skip-images", "--skip-build"],
        &[
            ("STEP_E2E_PROJECT", &t.project("battery-plurality")),
            ("STEP_ROBOT_ELECTORATE", "1000"),
        ],
    );
    passed(&result);
    let lane = t.lane_run();
    assert!(has(&lane, "ELECTORATE:1000"));
    assert!(has(&lane, "Electorate:1000"));
    assert_eq!(lane.last().unwrap(), "scripts/e2e/robot/plurality.robot");
    t.assert_no_python();
}

/// Review round 6: the sampler covers every container of the stack, names a required service
/// that has none, and an OOM kill it counted fails the run even after the last case.
#[test]
fn the_plurality_lane_samples_the_whole_stack_and_fails_on_its_oom_kills() {
    let Some(t) = Battery::new() else { return };
    support::executable(
        &t.root.join("scripts/e2e/sample-memory.sh"),
        "#!/bin/sh\necho \"$@\" > \"$FAKE_DOCKER_ROOT/sampler-args\"\n\
         mkdir -p \"$(dirname \"$1\")\"\nprintf \"%b\" \"$FAKE_SAMPLES\" > \"$1\"\n",
    );
    let samples =
        "#\\tinterval\\t1\\n1000\\twindmill\\t100\\t200\\t0\\t5\\n1000\\tbeat\\tcpu\\t7\\n";
    for (kills, expected) in [("0", 0), ("1", 1)] {
        let output = t.root.join(format!("out-{kills}"));
        let project = t.project(&format!("battery-sampled-{kills}"));
        let all = format!("{samples}2000\\twindmill\\t100\\t200\\t{kills}\\t9\\n");
        let result = t.run_battery(
            &["--lanes", "plurality", "--skip-images", "--skip-build"],
            &[
                ("STEP_E2E_PROJECT", &project),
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
        assert!(has(&arguments, "windmill=id-windmill"), "{arguments:?}");
        let others = &arguments[index(&arguments, "--") + 1..];
        assert_eq!(
            others,
            strings(&["graphql-engine=id-graphql-engine", "beat=id-beat"])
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

/// Ported from test_strict_coverage_and_filters_reach_the_report.
#[test]
fn strict_coverage_and_filters_reach_the_report() {
    let Some(t) = Battery::new() else { return };
    let result = t.run_battery(
        &[
            "--lanes",
            "core",
            "--skip-images",
            "--include",
            "family:ballot",
        ],
        &[
            ("STEP_E2E_PROJECT", &t.project("battery-strict")),
            ("STEP_E2E_BATTERY_COVERAGE", "strict"),
        ],
    );
    passed(&result);
    assert!(has(&t.lane_run(), "lane-coreANDfamily:ballot"));
    assert!(t
        .step_robot_logged()
        .contains("coverage --strict --require-lanes core"));
    // Neither pip nor Robot Framework's rebot: step-robot writes every report.
    t.assert_no_python_module();
    t.assert_no_python();
}

/// Ported from test_the_credential_issuer_is_an_explicit_switch_that_defaults_to_none.
#[test]
fn the_credential_issuer_is_an_explicit_switch_that_defaults_to_none() {
    let Some(t) = Battery::new() else { return };
    let devcontainer = t.root.join(".devcontainer");
    let issuer = devcontainer
        .join("docker-compose-robot-credential-issuer.yml")
        .display()
        .to_string();
    let portal = devcontainer
        .join("docker-compose-robot-portal.yml")
        .display()
        .to_string();
    // Default: no issuer, and the cases that need one are left out.
    let result = t.run_battery(
        &[
            "--lanes",
            "stack",
            "--paths",
            "tally",
            "--skip-images",
            "--skip-build",
        ],
        &[("STEP_E2E_PROJECT", &t.project("battery-no-issuer"))],
    );
    passed(&result);
    let ups = t.compose("up");
    assert_eq!(ups.len(), 1);
    assert!(!has(&ups[0], &issuer));
    let lane = t.lane_run();
    assert_eq!(after(&lane, "--exclude"), "needs-credential-issuer");
    assert!(has(&lane, "STEP_E2E_CREDENTIAL_ISSUER=none"));
    // test: the overlay after the portal's, for start, lanes and teardown, and the other cases
    // left out.
    std::fs::remove_file(&t.log).unwrap();
    let result = t.run_battery(
        &[
            "--lanes",
            "stack,browser",
            "--paths",
            "tally",
            "--skip-images",
            "--skip-build",
        ],
        &[
            ("STEP_E2E_PROJECT", &t.project("battery-issuer")),
            ("STEP_E2E_CREDENTIAL_ISSUER", "test"),
        ],
    );
    passed(&result);
    for call in [t.compose("up"), t.compose("down"), t.lane_runs()].concat() {
        let files = values(&call, "-f");
        assert_eq!(
            files[files.len() - 2..],
            [portal.clone(), issuer.clone()],
            "{call:?}"
        );
    }
    for lane in t.lane_runs() {
        assert_eq!(after(&lane, "--exclude"), "needs-no-credential-issuer");
        assert!(has(&lane, "STEP_E2E_CREDENTIAL_ISSUER=test"));
    }
    assert!(stdout(&result).contains("Voter credential issuer: test"));
    // The dry run leaves out the same cases.
    std::fs::remove_file(&t.step_robot_log).unwrap();
    let result = t.run_battery(
        &["--dry-run-only", "--lanes", "stack"],
        &[("STEP_E2E_CREDENTIAL_ISSUER", "test")],
    );
    passed(&result);
    let runs = t.dry_runs();
    assert_eq!(runs.len(), 1);
    assert_eq!(after(&runs[0], "--exclude"), "needs-no-credential-issuer");
    // Anything else is refused before Docker.
    std::fs::remove_file(&t.log).unwrap();
    let result = t.run_battery(
        &["--lanes", "stack"],
        &[("STEP_E2E_CREDENTIAL_ISSUER", "yes")],
    );
    assert_eq!(code(&result), 2);
    assert!(stderr(&result).contains("STEP_E2E_CREDENTIAL_ISSUER must be none or test"));
    assert!(t.calls().is_empty());
    t.assert_no_python();
}

/// Ported from test_every_lane_leaves_out_the_other_products_cases: scripts/e2e/product names
/// the product; every lane, dry or real, excludes the other's cases and the driver reads the
/// same product.
#[test]
fn every_lane_leaves_out_the_other_products_cases() {
    let Some(t) = Battery::new() else { return };
    let result = t.run_battery(
        &["--lanes", "stack,browser", "--skip-images", "--skip-build"],
        &[("STEP_E2E_PROJECT", &t.project("battery-product"))],
    );
    passed(&result);
    let lanes = t.lane_runs();
    assert_eq!(lanes.len(), 2);
    for lane in &lanes {
        let excluded = values(lane, "--exclude");
        assert!(
            excluded.contains(&"product:release-10.1".to_string()),
            "{excluded:?}"
        );
        assert!(
            !excluded.contains(&"product:ovcs".to_string()),
            "{excluded:?}"
        );
        assert!(has(lane, "STEP_E2E_PRODUCT=ovcs"));
    }
    // STEP_E2E_PRODUCT overrides the file, for the dry run too.
    std::fs::remove_file(&t.step_robot_log).unwrap();
    let result = t.run_battery(
        &["--dry-run-only", "--lanes", "core,plurality"],
        &[("STEP_E2E_PRODUCT", "release-10.1")],
    );
    passed(&result);
    let runs = t.dry_runs();
    assert_eq!(runs.len(), 2);
    for run in &runs {
        let excluded = values(run, "--exclude");
        assert!(
            excluded.contains(&"product:ovcs".to_string()),
            "{excluded:?}"
        );
        assert!(
            !excluded.contains(&"product:release-10.1".to_string()),
            "{excluded:?}"
        );
    }
    // An unknown product is refused before Docker.
    std::fs::remove_file(&t.log).unwrap();
    let result = t.run_battery(&["--lanes", "stack"], &[("STEP_E2E_PRODUCT", "10.1")]);
    assert_eq!(code(&result), 2);
    assert!(stderr(&result).contains("must name ovcs or release-10.1"));
    assert!(t.calls().is_empty());
    t.assert_no_python();
}

/// Ported from test_a_kept_run_with_the_issuer_is_removed_with_its_overlays.
#[test]
fn a_kept_run_with_the_issuer_is_removed_with_its_overlays() {
    let Some(t) = Battery::new() else { return };
    let issuer = t
        .root
        .join(".devcontainer/docker-compose-robot-credential-issuer.yml")
        .display()
        .to_string();
    let output = t.root.join("kept output").display().to_string();
    let project = t.project("battery-kept-issuer");
    let result = t.run_battery(
        &[
            "--lanes",
            "stack",
            "--keep",
            "--skip-images",
            "--skip-build",
        ],
        &[
            ("STEP_E2E_PROJECT", &project),
            ("STEP_E2E_CREDENTIAL_ISSUER", "test"),
            ("STEP_E2E_OUTPUT_DIR", &output),
        ],
    );
    passed(&result);
    let printed = stdout(&result);
    let hints: Vec<_> = printed
        .lines()
        .filter(|line| line.starts_with("Retained "))
        .collect();
    assert_eq!(hints.len(), 1, "{printed}");
    let (_, command) = hints[0].split_once("with: ").unwrap();
    assert_eq!(
        shell_words(command),
        [
            format!("STEP_E2E_PROJECT={project}"),
            format!("STEP_E2E_OUTPUT_DIR={output}"),
            format!("STEP_E2E_STEP_ROBOT={}", t.step_robot.display()),
            "scripts/e2e/run-battery.sh".to_string(),
            "--down".to_string(),
        ]
    );
    let result = t.run_battery(
        &["--down"],
        &[
            ("STEP_E2E_PROJECT", &project),
            ("STEP_E2E_OUTPUT_DIR", &output),
        ],
    );
    passed(&result);
    let downs = t.compose("down");
    assert_eq!(downs.len(), 1);
    assert!(has(&downs[0], "--volumes"));
    assert_eq!(downs[0][index(&downs[0], &issuer) - 1], "-f");
    t.assert_no_python();
}

/// Ported from test_the_portal_image_tag_isolates_developer_runs.
#[test]
fn the_portal_image_tag_isolates_developer_runs() {
    let Some(t) = Battery::new() else { return };
    let result = t.run_battery(
        &["--lanes", "browser", "--skip-build"],
        &[
            ("STEP_E2E_PROJECT", &t.project("battery-tag")),
            ("STEP_E2E_IMAGE_TAG", "mine"),
        ],
    );
    passed(&result);
    let builds: Vec<_> = t
        .compose("build")
        .into_iter()
        .filter(|args| has(args, "voting-portal"))
        .collect();
    assert_eq!(builds.len(), 1);
    assert_eq!(
        builds[0][builds[0].len() - 2..],
        strings(&["voting-portal", "admin-portal"])
    );
    let tags: BTreeSet<_> = t.calls().into_iter().map(|call| call.tag).collect();
    assert_eq!(tags, BTreeSet::from([Some("mine".to_string())]));
    let portal = std::fs::read_to_string(
        support::root().join(".devcontainer/docker-compose-robot-portal.yml"),
    )
    .unwrap();
    for name in ["voting-portal", "admin-portal"] {
        assert!(portal.contains(&format!(
            "image: step-backend-e2e-{name}:${{STEP_E2E_IMAGE_TAG:-local}}"
        )));
    }
    std::fs::remove_file(&t.log).unwrap();
    let result = t.run_battery(
        &["--lanes", "browser", "--skip-build"],
        &[
            ("STEP_E2E_PROJECT", &t.project("battery-tree")),
            ("STEP_E2E_IMAGE_TAG", "tree"),
            ("FAKE_DOCKER_MODE", "success"),
        ],
    );
    // The copied tree is no checkout: tree needs git, and fails before Docker.
    assert_ne!(code(&result), 0);
    assert!(t.compose("up").is_empty());
    t.assert_no_python();
}

/// Ported from test_saved_images_split_the_stack_from_the_portals.
#[test]
fn saved_images_split_the_stack_from_the_portals() {
    let Some(t) = Battery::needing(&["zstd"]) else {
        return;
    };
    let archives = t.root.join("images").display().to_string();
    let result = t.run_battery(
        &[
            "--lanes",
            "stack,browser",
            "--build-only",
            "--skip-build",
            "--save-images",
            &archives,
        ],
        &[("STEP_E2E_PROJECT", &t.project("battery-save"))],
    );
    passed(&result);
    let saves = t.docker("save");
    assert_eq!(saves[0][1..], strings(&["runtime:local"]));
    assert_eq!(
        saves[1][1..],
        strings(&[
            "step-backend-e2e-admin-portal:local",
            "step-backend-e2e-voting-portal:local"
        ])
    );
    assert!(t.compose("up").is_empty());
    t.assert_no_python();
}

/// Ported from
/// test_the_harness_tools_run_the_named_step_robot_else_the_reused_one_else_a_cargo_build.
#[test]
fn the_harness_tools_run_the_named_step_robot_else_the_reused_one_else_a_cargo_build() {
    let Some(t) = Battery::new() else { return };
    let reused = t.bin().join("step-robot");
    support::executable(
        &reused,
        &format!(
            "#!/bin/sh\necho \"reused $*\" >> \"$FAKE_STEP_ROBOT_LOG\"\nexec \"{}\" \"$@\"\n",
            t.step_robot.display()
        ),
    );
    // Like cargo, it builds into CARGO_TARGET_DIR (relative to packages/), else target.
    support::executable(
        &t.root.join("fakebin/cargo"),
        "#!/bin/sh\necho \"cargo $* in $(pwd) into ${CARGO_TARGET_DIR:-target}\" >> \"$FAKE_STEP_ROBOT_LOG\"\n\
         target=${CARGO_TARGET_DIR:-target}\n\
         mkdir -p \"$target/debug\" && cp \"$FAKE_STEP_ROBOT_SOURCE\" \"$target/debug/step-robot\"\n",
    );
    std::fs::create_dir(t.root.join("packages")).unwrap();
    let mut unnamed = t.env.clone();
    unnamed.insert("FAKE_STEP_ROBOT_SOURCE".into(), t.step_robot.clone().into());
    unnamed.remove(&OsString::from("STEP_E2E_STEP_ROBOT"));
    let run = |args: &[&str], extra: &[(&str, &str)]| {
        let _ = std::fs::remove_file(&t.step_robot_log);
        let result = t.run_in(&unnamed, "run-battery.sh", args, extra);
        passed(&result);
        t.step_robot_logged()
    };
    // --skip-build reuses STEP_E2E_BIN_DIR's step-robot when it runs here.
    let logged = run(&["--dry-run-only", "--skip-build", "--lanes", "core"], &[]);
    assert!(logged.contains("reused product"), "{logged}");
    assert!(!logged.contains("cargo "), "{logged}");
    // Otherwise build the private adapter from the checkout root.
    let logged = run(&["--dry-run-only", "--lanes", "core"], &[]);
    let packages = t.root.join("packages");
    assert!(
        logged.contains(&format!(
            "cargo build --locked --quiet --manifest-path packages/step-robot/Cargo.toml in {} into {}/packages/rust-local-target",
            t.root.display(), t.root.display()
        )),
        "{logged}"
    );
    assert!(!logged.contains("reused "), "{logged}");
    assert!(logged.contains("check-harness"));
    // Review round 5: the build honours CARGO_TARGET_DIR, absolute or relative to packages/,
    // and runs the step-robot it built there.
    let elsewhere = t.root.join("elsewhere");
    for (target, built) in [
        (elsewhere.display().to_string(), elsewhere.clone()),
        ("relative".to_string(), packages.join("relative")),
    ] {
        let logged = run(
            &["--dry-run-only", "--lanes", "core"],
            &[("CARGO_TARGET_DIR", &target)],
        );
        assert!(
            logged.contains(&format!("into {}", built.display())),
            "{logged}"
        );
        assert!(
            built.join("debug/step-robot").is_file(),
            "{}",
            built.display()
        );
        assert!(logged.contains("check-harness"), "{logged}");
    }
    // A reused step-robot that cannot run here (another platform) is built instead.
    support::executable(&reused, "#!/bin/sh\nexit 126\n");
    let logged = run(&["--dry-run-only", "--skip-build", "--lanes", "core"], &[]);
    assert!(logged.contains("cargo build"), "{logged}");
    t.assert_no_python();
}

/// Ported from test_the_test_credential_issuer_needs_step_robot_in_the_binaries.
#[test]
fn the_test_credential_issuer_needs_step_robot_in_the_binaries() {
    let Some(t) = Battery::new() else { return };
    let project = t.project("battery-issuer-tool");
    let args = ["--lanes", "browser", "--skip-images", "--skip-build"];
    let result = t.run_battery(
        &args,
        &[
            ("STEP_E2E_PROJECT", &project),
            ("STEP_E2E_CREDENTIAL_ISSUER", "test"),
        ],
    );
    passed(&result);
    let missing = t.bin().join("step-robot");
    std::fs::remove_file(&missing).unwrap();
    std::fs::remove_file(&t.log).unwrap();
    let result = t.run_battery(
        &args,
        &[
            ("STEP_E2E_PROJECT", &project),
            ("STEP_E2E_CREDENTIAL_ISSUER", "test"),
        ],
    );
    assert_ne!(code(&result), 0);
    let expected = format!("Missing battery tool(s): {}", missing.display());
    assert!(stderr(&result).contains(&expected), "{}", stderr(&result));
    assert!(t.compose("up").is_empty());
    // Without the issuer the browser lane still needs it: step-robot runs the lane.
    let result = t.run_battery(&args, &[("STEP_E2E_PROJECT", &project)]);
    assert_ne!(code(&result), 0);
    assert!(stderr(&result).contains(&expected), "{}", stderr(&result));
    t.assert_no_python();
}

/// Ported from MissingTools.test_a_missing_tool_skips_locally_and_fails_under_ci (review
/// round 5: without a built step-robot the battery tests skipped, under CI too). The
/// step-robot is now always this crate's; the rule is support's, for any missing tool.
#[test]
fn a_missing_tool_skips_locally_and_fails_under_ci() {
    let failure = std::panic::catch_unwind(|| support::lacking_under(Some("1"), "zstd"))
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
    assert!(support::lacking_under(None, "zstd"));
    assert!(support::lacking_under(Some(""), "zstd"));
}

/// A step-robot built before `project-lock`: it runs, answers `--version`, and takes any other
/// word for a suite path that does not exist.
const OLD_STEP_ROBOT: &str = "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\nexit 252\n";

impl Battery {
    /// A `cargo` that fails, each call logged: `--down` must not need a build.
    fn failing_cargo(&self) -> PathBuf {
        let log = self.root.join("cargo.log");
        support::executable(
            &self.root.join("fakebin/cargo"),
            &format!("#!/bin/sh\necho \"$*\" >> '{}'\nexit 1\n", log.display()),
        );
        log
    }

    /// The environment without STEP_E2E_STEP_ROBOT, as the "To remove:" line's reader has it
    /// when they leave the variable out.
    fn unnamed(&self) -> Environment {
        let mut env = self.env.clone();
        env.remove(&OsString::from("STEP_E2E_STEP_ROBOT"));
        env
    }

    /// Keeps a stack lane's stack of `project` and returns the printed "Remove it with:" line.
    fn keep(&self, project: &str) -> String {
        let result = self.run_battery(
            &[
                "--lanes",
                "stack",
                "--keep",
                "--skip-images",
                "--skip-build",
            ],
            &[("STEP_E2E_PROJECT", project)],
        );
        passed(&result);
        stdout(&result)
            .lines()
            .find(|line| line.starts_with("Retained "))
            .unwrap_or_else(|| panic!("no Retained line: {}", stdout(&result)))
            .to_string()
    }
}

/// Review round 7: a kept run names its step-robot in the "Remove it with:" line and records
/// it beside .battery-run, so --down finds a step-robot with project-lock without
/// STEP_E2E_BIN_DIR, the image tag or a cargo build; one that predates project-lock is not
/// taken for one. Review round 8: the record is run only from this checkout's cargo target
/// or bin directory.
#[test]
fn a_kept_run_records_the_step_robot_its_down_uses() {
    let Some(t) = Battery::new() else { return };
    let cargo = t.failing_cargo();
    let project = t.project("battery-kept-tool");
    let built = t.root.join("packages/target/debug/step-robot");
    support::executable(&built, FAKE_STEP_ROBOT);
    let result = t.run_battery(
        &[
            "--lanes",
            "stack",
            "--keep",
            "--skip-images",
            "--skip-build",
        ],
        &[
            ("STEP_E2E_PROJECT", &project),
            ("STEP_E2E_STEP_ROBOT", built.to_str().unwrap()),
        ],
    );
    passed(&result);
    let named = format!("STEP_E2E_STEP_ROBOT={}", built.display());
    assert!(stdout(&result).contains(&named), "{}", stdout(&result));
    let output = t.root.join(".cache/backend-e2e").join(&project);
    assert_eq!(
        std::fs::read_to_string(output.join(".battery-step-robot")).unwrap(),
        format!("{}\n", built.display())
    );
    // The reused binaries hold a step-robot from before project-lock.
    support::executable(&t.bin().join("step-robot"), OLD_STEP_ROBOT);
    let _ = std::fs::remove_file(&t.step_robot_log);
    let result = t.run_in(
        &t.unnamed(),
        "run-battery.sh",
        &["--down"],
        &[("STEP_E2E_PROJECT", &project)],
    );
    passed(&result);
    assert_eq!(t.compose("down").len(), 1);
    let logged = t.step_robot_logged();
    assert!(
        logged.contains(&format!("project-lock --check {project}")),
        "the recorded step-robot holds the lock: {logged}"
    );
    assert!(!cargo.exists(), "--down built step-robot");
    assert!(!output.join(".battery-step-robot").exists());
    assert!(!output.join(".battery-run").exists());
    t.assert_no_python();
}

/// Review round 9: a step-robot recorded in the run's own output directory is never run, even
/// when that directory is also a bin directory (a project named `bin`).
#[test]
fn down_runs_no_step_robot_from_the_output_directory() {
    let Some(t) = Battery::new() else { return };
    let cargo = t.failing_cargo();
    let project = t.project("battery-kept-output");
    t.keep(&project);
    let output = t.root.join(".cache/backend-e2e").join(&project);
    let ran = t.root.join("planted-ran");
    let planted = output.join("tool");
    support::executable(
        &planted,
        &format!("#!/bin/sh\ntouch '{}'\nexit 2\n", ran.display()),
    );
    std::fs::write(
        output.join(".battery-step-robot"),
        format!("{}\n", planted.display()),
    )
    .unwrap();
    let result = t.run_in(
        &t.unnamed(),
        "run-battery.sh",
        &["--down"],
        &[
            ("STEP_E2E_PROJECT", &project),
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
    let Some(t) = Battery::new() else { return };
    let cargo = t.failing_cargo();
    let project = t.project("battery-kept-named");
    t.keep(&project);
    let output = t.root.join(".cache/backend-e2e").join(&project);
    let ran = t.root.join("planted-ran");
    let planted = output.join("planted");
    support::executable(
        &planted,
        &format!("#!/bin/sh\ntouch '{}'\nexit 2\n", ran.display()),
    );
    std::fs::write(
        output.join(".battery-step-robot"),
        format!("{}\n", planted.display()),
    )
    .unwrap();
    let built = t.root.join("packages/target/debug/step-robot");
    support::executable(&built, FAKE_STEP_ROBOT);
    let _ = std::fs::remove_file(&t.step_robot_log);
    let result = t.run_in(
        &t.unnamed(),
        "run-battery.sh",
        &["--down"],
        &[
            ("STEP_E2E_PROJECT", &project),
            ("STEP_E2E_STEP_ROBOT", built.to_str().unwrap()),
        ],
    );
    passed(&result);
    assert!(!ran.exists(), "the planted step-robot ran");
    assert!(
        !stderr(&result).contains("recorded in"),
        "{}",
        stderr(&result)
    );
    assert!(t
        .step_robot_logged()
        .contains(&format!("project-lock --check {project}")));
    assert_eq!(t.compose("down").len(), 1);
    assert!(!cargo.exists(), "--down built step-robot");
}

/// Review round 7: with no step-robot that has project-lock (the recorded one gone, the
/// reused one too old) and no cargo, --down still removes the stack, under the same claim
/// taken with flock(1): run.sh and build.sh inherit it, and no other run can take it meanwhile.
#[test]
fn down_without_a_step_robot_claims_the_project_with_flock_and_removes_the_stack() {
    let Some(t) = Battery::new() else { return };
    let cargo = t.failing_cargo();
    let project = t.project("battery-kept-flock");
    t.keep(&project);
    let output = t.root.join(".cache/backend-e2e").join(&project);
    std::fs::remove_file(output.join(".battery-step-robot")).unwrap();
    support::executable(&t.bin().join("step-robot"), OLD_STEP_ROBOT);
    let lock = support::project_lock_path(&project);
    let result = t.run_in(
        &t.unnamed(),
        "run-battery.sh",
        &["--down"],
        &[
            ("STEP_E2E_PROJECT", &project),
            ("FAKE_DOCKER_MODE", "lock-check"),
            ("FAKE_PROJECT_LOCK", lock.to_str().unwrap()),
        ],
    );
    passed(&result);
    assert!(
        stderr(&result).contains("with flock(1)"),
        "{}",
        stderr(&result)
    );
    assert_eq!(t.compose("down").len(), 1);
    assert!(!cargo.exists(), "--down built step-robot");
    assert!(!output.join(".battery-run").exists());
    t.assert_no_python();
}

/// Review round 7: the flock(1) claim excludes a run that holds the project, as step-robot's.
#[test]
fn down_without_a_step_robot_refuses_a_project_another_run_holds() {
    let Some(t) = Battery::new() else { return };
    let cargo = t.failing_cargo();
    let project = t.project("battery-kept-held");
    t.keep(&project);
    std::fs::remove_file(
        t.root
            .join(".cache/backend-e2e")
            .join(&project)
            .join(".battery-step-robot"),
    )
    .unwrap();
    std::fs::remove_file(&t.log).unwrap();
    let holder = support::hold_project_lock(&project);
    let result = t.run_in(
        &t.unnamed(),
        "run-battery.sh",
        &["--down"],
        &[("STEP_E2E_PROJECT", &project)],
    );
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
    let Some(t) = Battery::new() else { return };
    let old = t.root.join("old-step-robot");
    support::executable(&old, OLD_STEP_ROBOT);
    let result = t.run_battery(
        &["--lanes", "core", "--skip-build"],
        &[
            ("STEP_E2E_STEP_ROBOT", old.to_str().unwrap()),
            ("STEP_E2E_PROJECT", &t.project("battery-old-tool")),
        ],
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

/// Review round 8: --down ran the path recorded in the output directory, which another process
/// may write, before it even checked the project's name. Now the name is checked first, and a
/// record is run only when it and the file it names are the user's own and the file lies in
/// this checkout's bin or cargo target directory.
#[test]
fn down_checks_the_project_first_and_runs_no_planted_step_robot() {
    let Some(t) = Battery::new() else { return };
    let cargo = t.failing_cargo();
    let project = t.project("battery-kept-planted");
    t.keep(&project);
    let output = t.root.join(".cache/backend-e2e").join(&project);
    let ran = t.root.join("planted-ran");
    let planted = output.join("planted");
    support::executable(
        &planted,
        &format!("#!/bin/sh\ntouch '{}'\nexit 2\n", ran.display()),
    );
    std::fs::write(
        output.join(".battery-step-robot"),
        format!("{}\n", planted.display()),
    )
    .unwrap();
    support::executable(&t.bin().join("step-robot"), OLD_STEP_ROBOT);
    for (name, why) in [
        ("", "requires an explicit STEP_E2E_PROJECT"),
        ("Not A Project", "Invalid Compose project"),
    ] {
        let mut env = t.unnamed();
        env.insert("STEP_E2E_OUTPUT_DIR".into(), output.clone().into());
        if !name.is_empty() {
            env.insert("STEP_E2E_PROJECT".into(), name.into());
        }
        let _ = std::fs::remove_file(&t.step_robot_log);
        let result = t.run_in(&env, "run-battery.sh", &["--down"], &[]);
        assert_eq!(code(&result), 2, "{}", stderr(&result));
        assert!(stderr(&result).contains(why), "{}", stderr(&result));
        assert!(
            !t.step_robot_log.exists(),
            "a step-robot ran before the check"
        );
        assert!(!ran.exists(), "the planted step-robot ran");
    }
    let result = t.run_in(
        &t.unnamed(),
        "run-battery.sh",
        &["--down"],
        &[("STEP_E2E_PROJECT", &project)],
    );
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
    assert_eq!(t.compose("down").len(), 1);
    assert!(!cargo.exists(), "--down built step-robot");
    // The record of a step-robot outside this checkout's directories is not run either.
    t.keep(&project);
    let _ = std::fs::remove_file(&t.step_robot_log);
    support::executable(&t.bin().join("step-robot"), OLD_STEP_ROBOT);
    let result = t.run_in(
        &t.unnamed(),
        "run-battery.sh",
        &["--down"],
        &[("STEP_E2E_PROJECT", &project)],
    );
    passed(&result);
    assert!(
        stderr(&result).contains("is not in this checkout's bin or cargo target directory"),
        "{}",
        stderr(&result)
    );
    let logged = std::fs::read_to_string(&t.step_robot_log).unwrap_or_default();
    assert!(!logged.contains("project-lock --check"), "{logged}");
    t.assert_no_python();
}

/// Review round 8: without flock(1) and a usable step-robot, --down ran `cargo build`. It
/// builds nothing: it says what is missing and how to remove the stack by hand.
#[test]
fn down_without_a_step_robot_or_flock_builds_nothing_and_says_how_to_remove_the_stack() {
    let Some(t) = Battery::new() else { return };
    let cargo = t.failing_cargo();
    let project = t.project("battery-kept-bare");
    t.keep(&project);
    std::fs::remove_file(
        t.root
            .join(".cache/backend-e2e")
            .join(&project)
            .join(".battery-step-robot"),
    )
    .unwrap();
    support::executable(&t.bin().join("step-robot"), OLD_STEP_ROBOT);
    std::fs::remove_file(&t.log).unwrap();
    let mut env = t.unnamed();
    let path = support::path_without("flock", &t.root.join("fakebin"), &t.root.join("host"));
    env.insert("PATH".into(), path);
    let result = t.run_in(
        &env,
        "run-battery.sh",
        &["--down"],
        &[("STEP_E2E_PROJECT", &project)],
    );
    assert_eq!(code(&result), 2, "{}", stderr(&result));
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
    let Some(t) = Battery::new() else { return };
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
            &t.env,
            "run-battery.sh",
            &["--down"],
            &[
                ("STEP_E2E_PROJECT", &t.project("battery-probe")),
                ("STEP_E2E_STEP_ROBOT", probe.to_str().unwrap()),
            ],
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
