// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Runs helper programs as the Python libraries did with `subprocess.run`:
//! output captured as text, a timeout that kills the program, and the
//! remaining test time respected.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::exec::Ctx;
use crate::library::Failure;

/// The time a call may still take: a running keyword's, bounded by its test's
/// timeout, or none for a harness tool outside a Robot run.
pub trait Deadline {
    /// What is left, if anything bounds it.
    fn remaining(&self) -> Option<Duration>;
    /// Fails once the time is up.
    ///
    /// # Errors
    /// When the time is up.
    fn check_timeout(&self) -> Result<(), Failure>;
}

impl Deadline for Ctx<'_> {
    fn remaining(&self) -> Option<Duration> {
        Ctx::remaining(self)
    }

    fn check_timeout(&self) -> Result<(), Failure> {
        Ctx::check_timeout(self)
    }
}

/// No bound: `step-robot bootstrap` runs outside any test.
pub struct Unbounded;

impl Deadline for Unbounded {
    fn remaining(&self) -> Option<Duration> {
        None
    }

    fn check_timeout(&self) -> Result<(), Failure> {
        Ok(())
    }
}

/// How long the readers may still drain the pipes once the program was
/// killed; a grandchild that keeps a pipe open is then left behind.
const DRAIN_GRACE: Duration = Duration::from_secs(2);

/// What a finished program left.
pub struct Finished {
    /// The exit code, or `-signal` when a signal ended it, as Python reports it.
    pub code: i32,
    /// Standard output, decoded lossily, with universal newlines as `text=True` reads it.
    pub stdout: String,
    /// Standard error, decoded lossily, with universal newlines.
    pub stderr: String,
    /// Standard output as the program wrote it, for callers that keep the bytes.
    pub raw_stdout: Vec<u8>,
}

/// What a program that ran out of time had written before it was killed.
pub struct Partial {
    /// Standard output so far, with universal newlines.
    pub stdout: String,
    /// Standard error so far, with universal newlines.
    pub stderr: String,
    /// Standard output so far, as the program wrote it.
    pub raw_stdout: Vec<u8>,
}

/// Why a program did not finish.
pub enum NotFinished {
    /// It ran past the timeout and was killed; what it wrote until then.
    TimedOut(Box<Partial>),
    /// It could not be started.
    Spawn(std::io::Error),
}

/// Python's `str(subprocess.CalledProcessError(code, command))`.
pub fn called_process_error(command: &[String], code: i32) -> String {
    let command = super::py::repr_list(command);
    if code < 0 {
        format!("Command '{command}' died with {}.", signal_repr(-code))
    } else {
        format!("Command '{command}' returned non-zero exit status {code}.")
    }
}

/// Python's `str(subprocess.TimeoutExpired(command, seconds))`.
pub fn timeout_expired(command: &[String], seconds: u64) -> String {
    format!(
        "Command '{}' timed out after {seconds} seconds",
        super::py::repr_list(command)
    )
}

/// `program` followed by `args`, as the list Python passed to `subprocess.run`.
pub fn command_line(program: &Path, args: &[String]) -> Vec<String> {
    std::iter::once(program.to_string_lossy().into_owned())
        .chain(args.iter().cloned())
        .collect()
}

/// `repr(signal.Signals(number))`, or the bare number Python prints for an unknown one.
fn signal_repr(number: i32) -> String {
    const NAMES: [&str; 31] = [
        "SIGHUP",
        "SIGINT",
        "SIGQUIT",
        "SIGILL",
        "SIGTRAP",
        "SIGABRT",
        "SIGBUS",
        "SIGFPE",
        "SIGKILL",
        "SIGUSR1",
        "SIGSEGV",
        "SIGUSR2",
        "SIGPIPE",
        "SIGALRM",
        "SIGTERM",
        "SIGSTKFLT",
        "SIGCHLD",
        "SIGCONT",
        "SIGSTOP",
        "SIGTSTP",
        "SIGTTIN",
        "SIGTTOU",
        "SIGURG",
        "SIGXCPU",
        "SIGXFSZ",
        "SIGVTALRM",
        "SIGPROF",
        "SIGWINCH",
        "SIGIO",
        "SIGPWR",
        "SIGSYS",
    ];
    match usize::try_from(number)
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| NAMES.get(i))
    {
        Some(name) => format!("<Signals.{name}: {number}>"),
        None => format!("unknown signal {number}"),
    }
}

/// Text as Python's `text=True` reads it: lossy UTF-8, `\r\n` and `\r` read as `\n`.
pub fn universal_newlines(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.into_owned()
    }
}

/// Runs `program` with `args`, killing it after `timeout` (or sooner if the
/// test's own timeout comes first).
///
/// # Errors
/// When the program cannot start or runs out of time.
pub fn run(
    ctx: &Ctx<'_>,
    program: &Path,
    args: &[String],
    timeout: Duration,
    directory: Option<&Path>,
    env: &[(&str, &str)],
) -> Result<Finished, NotFinished> {
    spawn_and_wait(
        ctx.remaining(),
        program,
        args,
        timeout,
        directory,
        env,
        false,
    )
}

/// Like [`run`], with standard error sent to standard output as
/// `stderr=subprocess.STDOUT` does: `stdout` holds both, interleaved.
///
/// # Errors
/// When the program cannot start or runs out of time.
pub fn run_merged<D: Deadline + ?Sized>(
    ctx: &D,
    program: &Path,
    args: &[String],
    timeout: Duration,
    env: &[(&str, &str)],
) -> Result<Finished, NotFinished> {
    spawn_and_wait(ctx.remaining(), program, args, timeout, None, env, true)
}

/// A pipe being read on its own thread: what it gave so far, and whether it ended.
struct Reader {
    bytes: Arc<Mutex<Vec<u8>>>,
    done: Arc<AtomicBool>,
}

impl Reader {
    fn start(mut stream: impl Read + Send + 'static) -> Self {
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let done = Arc::new(AtomicBool::new(false));
        let (sink, flag) = (Arc::clone(&bytes), Arc::clone(&done));
        std::thread::spawn(move || {
            let mut buffer = [0u8; 8192];
            loop {
                match stream.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => sink
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .extend_from_slice(&buffer[..n]),
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            flag.store(true, Ordering::SeqCst);
        });
        Self { bytes, done }
    }

    fn finished() -> Self {
        Self {
            bytes: Arc::new(Mutex::new(Vec::new())),
            done: Arc::new(AtomicBool::new(true)),
        }
    }

    fn done(&self) -> bool {
        self.done.load(Ordering::SeqCst)
    }

    /// What was read so far; a reader still blocked on the pipe is left behind.
    fn take(&self) -> Vec<u8> {
        std::mem::take(
            &mut *self
                .bytes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }
}

fn spawn_and_wait(
    remaining: Option<Duration>,
    program: &Path,
    args: &[String],
    timeout: Duration,
    directory: Option<&Path>,
    env: &[(&str, &str)],
    merged: bool,
) -> Result<Finished, NotFinished> {
    let limit = match remaining {
        Some(remaining) => timeout.min(remaining),
        None => timeout,
    };
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null());
    let mut merged_reader = None;
    if merged {
        let (reader, writer) = std::io::pipe().map_err(NotFinished::Spawn)?;
        let copy = writer.try_clone().map_err(NotFinished::Spawn)?;
        command.stdout(copy).stderr(writer);
        merged_reader = Some(reader);
    } else {
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
    }
    if let Some(directory) = directory {
        command.current_dir(directory);
    }
    command.envs(env.iter().copied());
    let mut child = command.spawn().map_err(NotFinished::Spawn)?;
    // The parent's copies of the pipe's write end must close, or the reader never ends.
    drop(command);
    let out = match (merged_reader, child.stdout.take()) {
        (Some(reader), _) => Reader::start(reader),
        (None, Some(stdout)) => Reader::start(stdout),
        (None, None) => Reader::finished(),
    };
    let err = child
        .stderr
        .take()
        .map_or_else(Reader::finished, Reader::start);
    // As `communicate(timeout=…)`: the program must exit and close its pipes in time.
    let deadline = Instant::now() + limit;
    let mut status = None;
    let timed_out = loop {
        if status.is_none() {
            match child.try_wait() {
                Ok(found) => status = found,
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(NotFinished::Spawn(error));
                }
            }
        }
        if status.is_some() && out.done() && err.done() {
            break false;
        }
        if Instant::now() >= deadline {
            break true;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    if timed_out {
        if status.is_none() {
            let _ = child.kill();
            let _ = child.wait();
        }
        // What the program wrote before it died may still sit in the pipes.
        let grace = Instant::now() + DRAIN_GRACE;
        while !(out.done() && err.done()) && Instant::now() < grace {
            std::thread::sleep(Duration::from_millis(10));
        }
        let (raw_stdout, stderr) = (out.take(), err.take());
        return Err(NotFinished::TimedOut(Box::new(Partial {
            stdout: universal_newlines(&raw_stdout),
            stderr: universal_newlines(&stderr),
            raw_stdout,
        })));
    }
    let status = status.expect("the loop ends on a status");
    let code = status.code().unwrap_or_else(|| {
        use std::os::unix::process::ExitStatusExt;
        -status.signal().unwrap_or(0)
    });
    let (raw_stdout, stderr) = (out.take(), err.take());
    Ok(Finished {
        code,
        stdout: universal_newlines(&raw_stdout),
        stderr: universal_newlines(&stderr),
        raw_stdout,
    })
}

/// The first executable among `candidates`.
pub fn executable(candidates: &[Option<PathBuf>]) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    candidates
        .iter()
        .flatten()
        .find(|path| {
            std::fs::metadata(path).is_ok_and(|metadata| {
                metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
            })
        })
        .cloned()
}

/// `$name` as a path, when set and not empty.
pub fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// `$STEP_E2E_BIN_DIR/<name>`, when the directory is set.
pub fn in_bin_dir(name: &str) -> Option<PathBuf> {
    env_path("STEP_E2E_BIN_DIR").map(|directory| directory.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str, timeout: Duration, merged: bool) -> Result<Finished, NotFinished> {
        spawn_and_wait(
            None,
            Path::new("/bin/sh"),
            &["-c".to_string(), script.to_string()],
            timeout,
            None,
            &[],
            merged,
        )
    }

    #[test]
    fn a_timed_out_program_keeps_what_it_printed() {
        let started = Instant::now();
        let Err(NotFinished::TimedOut(partial)) = sh(
            "printf 'ballot locator\\r\\nmore\\n'; exec sleep 30",
            Duration::from_millis(500),
            true,
        ) else {
            panic!("the program should time out");
        };
        assert_eq!(partial.stdout, "ballot locator\nmore\n");
        assert_eq!(partial.raw_stdout, b"ballot locator\r\nmore\n");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_grandchild_holding_the_pipe_does_not_hang_the_run() {
        let started = Instant::now();
        let outcome = sh(
            "echo started; sleep 30 & echo done",
            Duration::from_millis(500),
            false,
        );
        let Err(NotFinished::TimedOut(partial)) = outcome else {
            panic!("an open pipe at the deadline is a timeout, as communicate() has it");
        };
        assert_eq!(partial.stdout, "started\ndone\n");
        assert!(started.elapsed() < DRAIN_GRACE + Duration::from_secs(5));
    }

    #[test]
    fn output_reads_with_universal_newlines() {
        let Ok(finished) = sh(
            "printf 'a\\r\\nb\\rc\\n'; printf 'e\\r' >&2; exit 3",
            Duration::from_secs(10),
            false,
        ) else {
            panic!("the program should finish");
        };
        assert_eq!(finished.code, 3);
        assert_eq!(finished.stdout, "a\nb\nc\n");
        assert_eq!(finished.stderr, "e\n");
    }

    #[test]
    fn exceptions_read_like_python() {
        let command = vec!["a".to_string(), "b".to_string()];
        assert_eq!(
            called_process_error(&command, 1),
            "Command '['a', 'b']' returned non-zero exit status 1."
        );
        assert_eq!(
            called_process_error(&command, -9),
            "Command '['a', 'b']' died with <Signals.SIGKILL: 9>."
        );
        assert_eq!(
            timeout_expired(&command, 300),
            "Command '['a', 'b']' timed out after 300 seconds"
        );
    }
}
