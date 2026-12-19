// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! scripts/e2e/sample-memory.sh with a fake Docker, /proc and cgroup tree.
//! Ported from SampleMemory in scripts/e2e/test_sample_memory.py.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use rustix::process::{kill_process, kill_process_group, Pid, Signal};

/// The host tools the sampler and the fake Docker run.
const TOOLS: &[&str] = &["bash", "tail", "sed", "awk", "grep", "mktemp", "sleep"];

/// docker inspect answers from STATE/<container>.pid and STATE/<container>.limit;
/// docker events prints STATE/events as it grows; docker stats a fixed usage
/// against the host's 62.5 GiB, as Docker shows a container without a limit.
const FAKE_DOCKER: &str = r#"#!/usr/bin/env bash
state=$FAKE_STATE
case $1 in
    inspect)
        format=$3 container=$4
        case $format in
            *State.Pid*) cat "$state/$container.pid" 2> /dev/null || echo 0 ;;
            *HostConfig.Memory*) cat "$state/$container.limit" 2> /dev/null || echo 0 ;;
        esac ;;
    events)
        exec tail -n +1 -F "$state/events" 2> /dev/null ;;
    stats)
        echo "300MiB / 62.5GiB" ;;
esac
"#;

/// One sample line's fields, split on tabs.
type Fields = Vec<String>;

/// A test's own temporary tree: the fake Docker's state, /proc and cgroup tree, and the output.
struct Fixture {
    _temporary: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
    docker: PathBuf,
    proc: PathBuf,
    cgroup: PathBuf,
    output: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temporary = tempfile::Builder::new()
            .prefix("sample-memory-test-")
            .tempdir()
            .unwrap();
        let root = temporary.path().to_path_buf();
        let state = root.join("state");
        std::fs::create_dir(&state).unwrap();
        std::fs::write(state.join("events"), "").unwrap();
        let docker = root.join("docker");
        support::executable(&docker, FAKE_DOCKER);
        Fixture {
            proc: root.join("proc"),
            cgroup: root.join("cgroup"),
            output: root.join("out/memory.tsv"),
            _temporary: temporary,
            root,
            state,
            docker,
        }
    }

    /// A container with this memory limit and, given a pid, a cgroup of its own.
    fn container(&self, name: &str, pid: Option<u32>, limit: u64) {
        std::fs::write(
            self.state.join(format!("{name}.limit")),
            format!("{limit}\n"),
        )
        .unwrap();
        let Some(pid) = pid else { return };
        std::fs::write(self.state.join(format!("{name}.pid")), format!("{pid}\n")).unwrap();
        let process = self.proc.join(pid.to_string());
        std::fs::create_dir_all(&process).unwrap();
        std::fs::write(process.join("cgroup"), format!("0::/{name}.scope\n")).unwrap();
        self.cgroup_files(name, 0, 0, 0, None);
    }

    fn cgroup_files(&self, name: &str, current: u64, inactive: u64, kills: u64, cpu: Option<u64>) {
        let directory = self.cgroup.join(format!("{name}.scope"));
        std::fs::create_dir_all(&directory).unwrap();
        if let Some(cpu) = cpu {
            std::fs::write(
                directory.join("cpu.stat"),
                format!("usage_usec {cpu}\nuser_usec 1\n"),
            )
            .unwrap();
        }
        std::fs::write(
            directory.join("memory.stat"),
            format!("anon 1\ninactive_file {inactive}\n"),
        )
        .unwrap();
        std::fs::write(
            directory.join("memory.events"),
            format!("low 0\noom 0\noom_kill {kills}\n"),
        )
        .unwrap();
        // memory.current last: the sampler reads the files once it is there.
        std::fs::write(directory.join("memory.current"), format!("{current}\n")).unwrap();
    }

    /// The sampler in the background, every 0.05 s, in a process group of its own.
    fn start(&self, pairs: &[&str]) -> Sampler {
        use std::os::unix::process::CommandExt;
        let child = Command::new("bash")
            .arg(support::root().join("scripts/e2e/sample-memory.sh"))
            .arg(&self.output)
            .arg("0.05")
            .args(pairs)
            .env("DOCKER", &self.docker)
            .env("FAKE_STATE", &self.state)
            .env("SAMPLE_MEMORY_PROC", &self.proc)
            .env("SAMPLE_MEMORY_CGROUP", &self.cgroup)
            .env("TMPDIR", &self.root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .expect("running sample-memory.sh");
        Sampler(child)
    }

    fn lines(&self) -> Vec<Fields> {
        read_lines(&self.output)
    }

    /// Waits for the sampler's output to satisfy `find`, with no fixed delay.
    fn until(&self, find: impl Fn(&[Fields]) -> Option<Fields>, what: &str) -> Fields {
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            if let Some(found) = find(&self.lines()) {
                return found;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("{what}; the samples were {:?}", self.lines());
    }
}

fn read_lines(output: &Path) -> Vec<Fields> {
    let Ok(text) = std::fs::read_to_string(output) else {
        return Vec::new();
    };
    text.lines()
        .map(|line| line.split('\t').map(str::to_string).collect())
        .collect()
}

/// The last sample of `service` that satisfies `condition`.
fn last<'a>(
    service: &'a str,
    condition: impl Fn(&[String]) -> bool + 'a,
) -> impl Fn(&[Fields]) -> Option<Fields> + 'a {
    move |lines| {
        lines
            .iter()
            .rev()
            .find(|fields| fields.len() == 6 && fields[1] == service && condition(fields))
            .cloned()
    }
}

fn any(_: &[String]) -> bool {
    true
}

/// The running sampler: stopped with SIGTERM, as the benchmarks stop it, and its process
/// group killed if it does not exit within 30 s.
struct Sampler(Child);

impl Drop for Sampler {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(None)) {
            return;
        }
        let pid = Pid::from_child(&self.0);
        let _ = kill_process(pid, Signal::TERM);
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if !matches!(self.0.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = kill_process_group(pid, Signal::KILL);
        let _ = self.0.wait();
    }
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

#[test]
fn the_services_and_their_limits_come_first() {
    if support::missing_any(TOOLS) {
        return;
    }
    let fixture = Fixture::new();
    fixture.container("windmill", Some(4100), 2684354560);
    fixture.container("keycloak", None, 0);
    let _sampler = fixture.start(&["windmill=windmill", "keycloak=keycloak"]);
    fixture.until(last("windmill", any), "no sample of windmill");
    assert_eq!(
        fixture.lines()[..3],
        [
            strings(&["#", "interval", "0.05"]),
            strings(&["#", "service", "windmill", "2684354560"]),
            strings(&["#", "service", "keycloak", "0"]),
        ]
    );
}

#[test]
fn a_restarted_cgroup_keeps_the_kills_counted_before() {
    if support::missing_any(TOOLS) {
        return;
    }
    let fixture = Fixture::new();
    fixture.container("windmill", Some(4100), 2684354560);
    fixture.cgroup_files("windmill", 1000, 100, 2, None);
    let _sampler = fixture.start(&["windmill=windmill"]);
    let sample = fixture.until(
        last("windmill", |f| f[4] == "2"),
        "the two kills were not counted",
    );
    assert_eq!(sample[2..4], strings(&["900", "2684354560"]));
    // The container restarts: a new cgroup at the same path counts from 0.
    fixture.cgroup_files("windmill", 500, 0, 0, None);
    fixture.until(
        last("windmill", |f| f[2] == "500"),
        "the restarted cgroup was not read",
    );
    assert_eq!(
        fixture.until(last("windmill", |f| f[2] == "500"), "")[4],
        "2"
    );
    // It is killed again.
    fixture.cgroup_files("windmill", 600, 0, 1, None);
    fixture.until(
        last("windmill", |f| f[4] == "3"),
        "the third kill was not counted",
    );
}

#[test]
fn a_kill_and_a_restart_between_two_samples_count_through_dockers_events() {
    if support::missing_any(TOOLS) {
        return;
    }
    let fixture = Fixture::new();
    fixture.container("trustee1", Some(4200), 805306368);
    fixture.cgroup_files("trustee1", 1000, 0, 0, None);
    let _sampler = fixture.start(&["trustee1=trustee1"]);
    fixture.until(last("trustee1", any), "no sample of trustee1");
    // The cgroup never showed the kill: only Docker's event did.
    {
        use std::io::Write;
        let mut events = std::fs::OpenOptions::new()
            .append(true)
            .open(fixture.state.join("events"))
            .unwrap();
        events.write_all(b"trustee1\n").unwrap();
    }
    fixture.until(
        last("trustee1", |f| f[4] == "1"),
        "the evented kill was not counted",
    );
}

/// Review round 5: the driver waits for the stack to go idle before it calibrates.
#[test]
fn each_sample_carries_the_cgroups_cpu_time() {
    if support::missing_any(TOOLS) {
        return;
    }
    let fixture = Fixture::new();
    fixture.container("windmill", Some(4100), 2684354560);
    fixture.cgroup_files("windmill", 1000, 0, 0, Some(123456));
    let _sampler = fixture.start(&["windmill=windmill"]);
    fixture.until(
        last("windmill", |f| f[5] == "123456"),
        "no CPU time of windmill",
    );
    fixture.cgroup_files("windmill", 1000, 0, 0, Some(223456));
    fixture.until(
        last("windmill", |f| f[5] == "223456"),
        "the CPU time did not grow",
    );
    // Without cpu.stat the CPU time is unknown.
    std::fs::remove_file(fixture.cgroup.join("windmill.scope/cpu.stat")).unwrap();
    fixture.until(
        last("windmill", |f| f[5] == "-"),
        "a missing cpu.stat was not -",
    );
}

/// Review round 6: the idle check read only the limited services, and a required service
/// down when the sampler started was neither sampled nor named.
#[test]
fn every_other_container_is_sampled_for_its_cpu_and_a_missing_one_is_named() {
    if support::missing_any(TOOLS) {
        return;
    }
    let fixture = Fixture::new();
    fixture.container("windmill", Some(4100), 2684354560);
    fixture.container("graphql-engine", Some(4300), 0);
    fixture.cgroup_files("graphql-engine", 1, 0, 0, Some(5000));
    fixture.container("minio", None, 0);
    let _sampler = fixture.start(&[
        "windmill=windmill",
        "keycloak=",
        "--",
        "graphql-engine=graphql-engine",
        "minio=minio",
    ]);
    let cpu = |service: &'static str, value: &'static str| {
        move |lines: &[Fields]| {
            lines
                .iter()
                .find(|fields| fields.len() == 4 && fields[1..] == [service, "cpu", value])
                .cloned()
        }
    };
    fixture.until(
        cpu("graphql-engine", "5000"),
        "no CPU sample of graphql-engine",
    );
    // Without a cgroup a CPU-only service's CPU is unknown: no docker stats fallback.
    fixture.until(cpu("minio", "-"), "minio's unknown CPU was not -");
    let headers: Vec<Fields> = fixture
        .lines()
        .into_iter()
        .filter(|fields| fields[0] == "#")
        .collect();
    assert_eq!(
        headers,
        [
            strings(&["#", "interval", "0.05"]),
            strings(&["#", "service", "windmill", "2684354560"]),
            strings(&["#", "unsampled", "keycloak"]),
            strings(&["#", "idle", "graphql-engine"]),
            strings(&["#", "idle", "minio"]),
        ]
    );
    // A CPU-only service writes no memory line, and keycloak none at all.
    fixture.until(last("windmill", any), "no sample of windmill");
    let services: std::collections::BTreeSet<String> = fixture
        .lines()
        .into_iter()
        .filter(|fields| fields.len() == 6)
        .map(|fields| fields[1].clone())
        .collect();
    assert_eq!(services, ["windmill".to_string()].into());
}

#[test]
fn docker_stats_never_gives_the_hosts_memory_as_the_limit() {
    if support::missing_any(TOOLS) {
        return;
    }
    let fixture = Fixture::new();
    fixture.container("keycloak", None, 0);
    fixture.container("harvest", None, 536870912);
    let _sampler = fixture.start(&["keycloak=keycloak", "harvest=harvest"]);
    let keycloak = fixture.until(last("keycloak", any), "no sample of keycloak");
    assert_eq!(
        keycloak[2..],
        [
            (300 * 1024 * 1024).to_string(),
            "0".into(),
            "0".into(),
            "-".into()
        ]
    );
    let harvest = fixture.until(last("harvest", any), "no sample of harvest");
    assert_eq!(harvest[3], "536870912");
}

/// Review round 7: the sampler looped until killed, so when the run script died of SIGKILL
/// it ran on as an orphan and held the project lock it inherited for ever. It exits when
/// the process that started it is gone, and the lock is free again. Review round 8: without
/// /proc it read no parent and exited on its first round; it checks the parent with kill -0.
#[test]
fn an_orphaned_sampler_exits_and_frees_the_lock_it_inherited() {
    if support::missing_any(TOOLS) || support::missing_any(&["flock"]) {
        return;
    }
    for self_proc in [None, Some("no-proc-here")] {
        orphaned_sampler(self_proc);
    }
}

/// [`an_orphaned_sampler_exits_and_frees_the_lock_it_inherited`] with the sampler reading
/// its own parent under `self_proc` (`None`: the real /proc).
fn orphaned_sampler(self_proc: Option<&str>) {
    use std::os::unix::process::CommandExt;
    let fixture = Fixture::new();
    fixture.container("windmill", Some(4100), 2684354560);
    fixture.cgroup_files("windmill", 1000, 0, 0, Some(1));
    let lock = fixture.root.join("project.lock");
    let pid_file = fixture.root.join("sampler.pid");
    // A run script: it holds the lock on fd 9, starts the sampler, and waits.
    let mut command = Command::new("bash");
    command
        .arg("-c")
        .arg(
            r#"exec 9> "$1"; flock -n 9 || exit 3
            bash "$2" "$3" 0.05 windmill=windmill & echo $! > "$4"
            exec sleep 600"#,
        )
        .arg("run")
        .arg(&lock)
        .arg(support::root().join("scripts/e2e/sample-memory.sh"))
        .arg(&fixture.output)
        .arg(&pid_file)
        .env("DOCKER", &fixture.docker)
        .env("FAKE_STATE", &fixture.state)
        .env("SAMPLE_MEMORY_PROC", &fixture.proc)
        .env("SAMPLE_MEMORY_CGROUP", &fixture.cgroup)
        .env("TMPDIR", &fixture.root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    if let Some(self_proc) = self_proc {
        command.env("SAMPLE_MEMORY_SELF_PROC", fixture.root.join(self_proc));
    }
    let mut run = command.spawn().expect("running the run script");
    let group = Pid::from_child(&run);
    // It samples round after round while the run script lives.
    fixture.until(
        |lines| {
            let rounds = lines.iter().filter(|f| f[1] == "windmill").count();
            (rounds >= 5).then(|| lines[0].clone())
        },
        &format!("fewer than five rounds of windmill ({self_proc:?})"),
    );
    let free = || {
        Command::new("flock")
            .args(["-n", lock.to_str().unwrap(), "true"])
            .status()
            .is_ok_and(|status| status.success())
    };
    assert!(!free(), "the run script and its sampler hold the lock");
    // The run script dies of SIGKILL and never stops its sampler.
    kill_process(group, Signal::KILL).unwrap();
    run.wait().unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !free() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let freed = free();
    let _ = kill_process_group(group, Signal::KILL);
    assert!(
        freed,
        "the orphaned sampler still holds the lock ({self_proc:?})"
    );
    let sampler: i32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let stat = std::fs::read_to_string(format!("/proc/{sampler}/stat")).unwrap_or_default();
    assert!(
        stat.is_empty() || stat.contains(") Z "),
        "the orphaned sampler still runs: {stat}"
    );
}
