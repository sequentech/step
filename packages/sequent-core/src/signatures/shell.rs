// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::{anyhow, Context, Result};
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use tracing::instrument;

/// How long a shell command may run, output included, before it is stopped.
pub const SHELL_COMMAND_TIMEOUT: Duration = Duration::from_secs(60);

/// How often a running command is checked for having exited.
const POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Runs `command` with `sh -c`. Callers pass passwords and key paths in the
/// command, so neither the command nor its output is recorded in the logs.
///
/// A command still running, or still holding its output open, after
/// [`SHELL_COMMAND_TIMEOUT`] is stopped and an error is returned. On Unix,
/// the isolated process group is stopped as a unit.
#[instrument(skip(command), err)]
pub fn run_shell_command(command: &str) -> Result<String> {
    run_with_timeout(command, SHELL_COMMAND_TIMEOUT)
}

fn run_with_timeout(command: &str, timeout: Duration) -> Result<String> {
    let deadline = Instant::now() + timeout;

    let mut shell = Command::new("sh");
    shell
        .arg("-c")
        .arg(command)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        // Never read: it may echo the command's secrets.
        .stderr(Stdio::null());
    // Its own process group, so that a timeout stops whatever it started too.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        shell.process_group(0);
    }
    let mut child = shell.spawn()?;

    // Keep the group leader unreaped until stdout is finished. If a child
    // holds the pipe open after the shell exits, the PID (and therefore the
    // process-group ID) is still reserved for safe timeout cleanup.
    let stdout = match read_stdout(&mut child, deadline, timeout) {
        Ok(stdout) => stdout,
        Err(err) => {
            stop(&mut child);
            return Err(err);
        }
    };

    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(err) => {
                stop(&mut child);
                return Err(err)
                    .context("Failed to wait for the shell command");
            }
        }
        let now = Instant::now();
        if now >= deadline {
            stop(&mut child);
            return Err(timed_out(timeout));
        }
        thread::sleep(POLL_INTERVAL.min(deadline - now));
    };

    // The exit status only: stdout and stderr may echo the command's secrets.
    if !status.success() {
        return Err(anyhow!("Shell command failed: {}", status));
    }
    Ok(String::from_utf8_lossy(&stdout).into_owned())
}

/// Unix nonblocking reads keep the pipe drain and its lifetime on this
/// thread, even if a child outside the process group holds the pipe open.
#[cfg(unix)]
fn read_stdout(
    child: &mut Child,
    deadline: Instant,
    timeout: Duration,
) -> Result<Vec<u8>> {
    use std::io::{self, ErrorKind};
    use std::os::fd::AsRawFd;

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("The shell command has no output pipe"))?;
    let fd = stdout.as_raw_fd();
    // SAFETY: stdout owns this valid fd for the entire call; fcntl only
    // reads and updates its flags.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags == -1
        || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) }
            == -1
    {
        return Err(io::Error::last_os_error())
            .context("Failed to configure shell command output");
    }

    let mut output = Vec::new();
    let mut buffer = [0; 8192];
    loop {
        let now = Instant::now();
        if now >= deadline {
            return Err(timed_out(timeout));
        }
        match stdout.read(&mut buffer) {
            Ok(0) => return Ok(output),
            Ok(n) => output.extend_from_slice(&buffer[..n]),
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) if err.kind() == ErrorKind::WouldBlock => {
                thread::sleep(POLL_INTERVAL.min(deadline - now));
            }
            Err(err) => {
                return Err(err)
                    .context("Failed to read the shell command output")
            }
        }
    }
}

/// Fallback for platforms without Unix pipe/process-group APIs: bound the
/// caller's wait and stop the direct child.
#[cfg(not(unix))]
fn read_stdout(
    child: &mut Child,
    deadline: Instant,
    timeout: Duration,
) -> Result<Vec<u8>> {
    use std::sync::mpsc::{self, RecvTimeoutError};
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("The shell command has no output pipe"))?;
    let (sender, receiver) = mpsc::channel();
    thread::Builder::new()
        .name("shell-command-output".into())
        .spawn(move || {
            let mut buffer = Vec::new();
            let read = stdout.read_to_end(&mut buffer).map(|_| buffer);
            let _ = sender.send(read);
        })
        .context("Failed to start reading shell command output")?;
    match receiver
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
    {
        Ok(read) => read.context("Failed to read the shell command output"),
        Err(RecvTimeoutError::Timeout) => Err(timed_out(timeout)),
        Err(RecvTimeoutError::Disconnected) => {
            Err(anyhow!("Failed to read the shell command output"))
        }
    }
}

/// The error for a command that outlived its deadline. It names neither the
/// command nor its output, which may carry secrets.
fn timed_out(timeout: Duration) -> anyhow::Error {
    anyhow!("Shell command timed out after {}s", timeout.as_secs_f64())
}

/// Stops the still-owned child (and its Unix process group), then reaps it.
fn stop(child: &mut Child) {
    #[cfg(unix)]
    if let Ok(pid) = libc::pid_t::try_from(child.id()) {
        // Never 0 or 1: a negated one would address our own group, or every
        // process we may signal.
        if pid > 1 {
            // SAFETY: `kill` only sends a signal. The group is the one
            // `process_group(0)` created for this child, whose id is the
            // child's pid.
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(all(test, unix))]
mod timeout_tests {
    use super::*;

    const SHORT: Duration = Duration::from_millis(200);
    /// Well under the `sleep` in each command, well over `SHORT`.
    const BOUND: Duration = Duration::from_secs(3);

    #[test]
    fn output_and_failures_are_unchanged_within_the_deadline() {
        assert_eq!(
            run_with_timeout("printf 'synthetic\\n'", BOUND).unwrap(),
            "synthetic\n"
        );
        assert!(run_with_timeout("exit 7", BOUND)
            .unwrap_err()
            .to_string()
            .contains("Shell command failed"));
    }

    #[test]
    fn output_larger_than_the_pipe_buffer_is_captured() {
        let output = run_with_timeout("yes a | head -c 131072", BOUND).unwrap();
        assert_eq!(output.len(), 131072);
        assert!(output.starts_with("a\na\n"));
    }

    #[test]
    fn a_command_that_runs_past_the_deadline_is_stopped() {
        let started = Instant::now();
        let err = run_with_timeout("sleep 5", SHORT).unwrap_err().to_string();
        assert!(err.contains("timed out"), "{err}");
        assert!(!err.contains("sleep"), "{err}");
        assert!(started.elapsed() < BOUND);
    }

    #[test]
    fn a_child_holding_the_output_open_does_not_stall_the_caller() {
        // The shell exits at once; the process it left keeps stdout open.
        let started = Instant::now();
        let err = run_with_timeout("sleep 5 & printf 'synthetic'", SHORT)
            .unwrap_err()
            .to_string();
        assert!(err.contains("timed out"), "{err}");
        assert!(started.elapsed() < BOUND);
    }

    #[test]
    fn a_child_started_by_the_command_is_stopped_with_it() {
        // `wait` keeps the shell running on its child until the deadline.
        let started = Instant::now();
        let err = run_with_timeout("sleep 5 & wait", SHORT)
            .unwrap_err()
            .to_string();
        assert!(err.contains("timed out"), "{err}");
        assert!(started.elapsed() < BOUND);
    }
}

#[cfg(all(test, any(feature = "tracing", feature = "reports")))]
mod tests {
    use super::run_shell_command;
    use crate::util::log_capture::LogCapture;

    const PASSWORD: &str = "ShellPasswordValue3a7c";
    const OUTPUT: &str = "ShellOutputValue8e1d";

    #[test]
    fn commands_and_their_output_stay_out_of_the_logs() {
        let (capture, _guard) = LogCapture::install();

        let output = run_shell_command(&format!(
            "printf {OUTPUT} # -passin pass:{PASSWORD}"
        ))
        .expect("the command runs");
        let failure = run_shell_command(&format!(
            "printf {OUTPUT}; printf {PASSWORD} >&2; exit 1 # -passin pass:{PASSWORD}"
        ))
        .expect_err("the command fails");

        assert_eq!(output, OUTPUT);
        let failure = format!("{failure:?}");
        let logs = capture.contents();
        assert!(logs.contains("run_shell_command"), "{logs}");
        for value in [PASSWORD, OUTPUT] {
            assert!(!logs.contains(value), "{value} in logs: {logs}");
            assert!(!failure.contains(value), "{value} in error: {failure}");
        }
    }
}
