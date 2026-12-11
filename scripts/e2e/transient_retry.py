# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Run an image build or pull, and repeat it only after a transient network failure.

python3 -m scripts.e2e.transient_retry [--attempts N] [--delays S,S] [--jitter S --jitter-seed TEXT] -- COMMAND...

The command's output passes through. When it fails, its last lines decide: a
rate limit, a 5xx answer, a reset connection or a timeout is transient and the
command runs again after the next delay; anything else, such as a missing
artifact, a refused login or a compile error, fails at once, and so does output
that holds both. Exhausted attempts fail with the command's own exit status and
its last error line.

It also runs as a file from any directory: python3 scripts/e2e/transient_retry.py ...
"""

import argparse
import hashlib
import re
import subprocess
import sys
import time
import urllib.parse
from collections import deque
from pathlib import Path

if not __package__:
    # Run as a file: the repository root makes the shared redaction importable, as check_harness.py does.
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from scripts.e2e.journeys import diagnostics  # noqa: E402

TRANSIENT = re.compile(
    r"\b429\b|too many requests|toomanyrequests|rate limit"
    r"|\b50[0234]\b|bad gateway|service unavailable|gateway time-?out"
    r"|connection reset|econnreset|connection refused|connection timed out|etimedout|i/o timeout"
    r"|tls handshake timeout|read timed out|temporary failure in name resolution|eai_again"
    r"|unexpected eof|network is unreachable",
    re.IGNORECASE,
)
PERMANENT = re.compile(
    r"\b40[134]\b|not found|could not find artifact|unauthori[sz]ed|access denied|pull access denied"
    r"|compilation (error|failure)|error\[e\d+\]|could not compile|syntax error|no such file"
    r"|manifest unknown|invalid reference format|incorrect username or password"
    r"|requested access to the resource is denied|\bforbidden\b|no space left on device|\benospc\b",
    re.IGNORECASE,
)
# Go's HTTP client, as Docker reports a registry or token request that got no answer in time:
# `Get "https://auth.docker.io/token?...": context deadline exceeded (Client.Timeout exceeded
# while awaiting headers)`, or `net/http: request canceled while waiting for connection`. Only a
# line that names the request counts; a deadline without one is not known to be the network's.
REQUEST = re.compile(r"\b(?:get|head|post|put)\s+\"?https?://[^\s\"]+\"?:", re.IGNORECASE)
TIMED_OUT = re.compile(
    r"context deadline exceeded|client\.timeout exceeded while awaiting headers"
    r"|request canceled while waiting for connection",
    re.IGNORECASE,
)


def request_timed_out(line):
    """A request named before Go's timeout text on the same line; each pattern reads the line once."""
    timed_out = TIMED_OUT.search(line)
    return bool(timed_out and REQUEST.search(line, 0, timed_out.start()))
ERROR_LINE = re.compile(r"error|fail|denied|refused|unauthori[sz]ed|timed out|timeout", re.IGNORECASE)
TAIL = 400
# Docker's error lines are a few hundred characters; a longer line is cut before any pattern reads it.
LINE_LIMIT = 4000
ANSI = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
URL = re.compile(r"\b[a-z][a-z0-9+.-]*://[^\s\"'<>]+", re.IGNORECASE)


def classify(text):
    """("transient", signature) or ("permanent", reason) for a failed command's output.

    Only lines that report an error count, so progress output cannot decide.
    """
    lines = (line[:LINE_LIMIT] for line in text.splitlines())
    text = "\n".join(line for line in lines if ERROR_LINE.search(line))
    permanent = PERMANENT.search(text)
    if permanent:
        return "permanent", permanent.group(0)
    transient = TRANSIENT.search(text)
    if transient:
        return "transient", transient.group(0)
    if any(request_timed_out(line) for line in text.splitlines()):
        return "transient", "request timed out"
    return "permanent", "no transient network signature"


UNREADABLE_URL = "<unreadable URL>"
UNPRINTABLE = "<line not printable>"


def bare_url(match):
    try:
        parts = urllib.parse.urlsplit(match.group(0))
    except ValueError:
        return match.group(0).partition("://")[0] + "://" + UNREADABLE_URL
    host = parts.netloc.rpartition("@")[2]
    return urllib.parse.urlunsplit((parts.scheme, host, parts.path, "", ""))


def printable(text, limit=300):
    """A line this module prints: no colour codes, URLs without user information or query, redacted.

    It never raises: the command's own status must reach the caller whatever the line holds.
    """
    try:
        text = URL.sub(bare_url, ANSI.sub("", str(text)[:LINE_LIMIT]))
        return diagnostics.redact(text)[:limit]
    except Exception:
        return UNPRINTABLE


def last_error(text, limit=300):
    lines = [line[:LINE_LIMIT].strip() for line in text.splitlines() if ERROR_LINE.search(line[:LINE_LIMIT])]
    return printable(lines[-1], limit) if lines else "no error line"


def run_once(command):
    tail = deque(maxlen=TAIL)
    with subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                          errors="replace") as process:  # fmt: skip
        for line in process.stdout:
            sys.stdout.write(line)
            sys.stdout.flush()
            tail.append(line)
    return process.returncode, "".join(tail)


def run(command, attempts, delays, sleep=time.sleep, once=run_once):
    for attempt in range(1, attempts + 1):
        status, output = once(command)
        if status == 0:
            return 0
        kind, why = classify(output)
        why = printable(why)
        if kind != "transient":
            print(f"Attempt {attempt} of {attempts} failed ({why}); not a transient error, not retried",
                  file=sys.stderr)  # fmt: skip
            return status
        if attempt == attempts:
            print(f"Attempt {attempt} of {attempts} failed ({why}); no attempts left. "
                  f"Last error: {last_error(output)}", file=sys.stderr)  # fmt: skip
            return status
        delay = delays[min(attempt - 1, len(delays) - 1)]
        print(f"Attempt {attempt} of {attempts} failed with a transient error ({why}); "
              f"retrying in {delay} s", file=sys.stderr)  # fmt: skip
        sleep(delay)
    return 1


def jittered(delays, jitter, seed):
    """The delays, each lengthened by the same 0..jitter seconds chosen from the seed.

    Shards that start together and fail together would otherwise retry together; a seed such
    as the shard name spreads them, and the same seed always waits the same.
    """
    if not jitter:
        return list(delays)
    extra = int(hashlib.sha256(seed.encode()).hexdigest(), 16) % (jitter + 1)
    return [delay + extra for delay in delays]


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0], allow_abbrev=False)
    parser.add_argument("--attempts", type=int, default=3)
    parser.add_argument("--delays", default="30,90", help="seconds before each retry")
    parser.add_argument("--jitter", type=int, default=0, help="at most this many seconds added to each delay")
    parser.add_argument("--jitter-seed", default="", help="text that chooses the jitter, such as the shard")
    parser.add_argument("command", nargs=argparse.REMAINDER)
    options = parser.parse_args(arguments)
    command = options.command[1:] if options.command[:1] == ["--"] else options.command
    if not command:
        parser.error("give the command after --")
    if not 1 <= options.attempts <= 5:
        parser.error("--attempts must be between 1 and 5")
    delays = [int(value) for value in options.delays.split(",") if value]
    if not delays or any(not 0 <= delay <= 600 for delay in delays):
        parser.error("--delays must be seconds between 0 and 600")
    if not 0 <= options.jitter <= 120:
        parser.error("--jitter must be seconds between 0 and 120")
    if options.jitter and not options.jitter_seed:
        parser.error("--jitter needs --jitter-seed")
    delays = jittered(delays, options.jitter, options.jitter_seed)
    if any(delay > 600 for delay in delays):
        parser.error("a delay with its jitter must stay within 600 seconds")
    return run(command, options.attempts, delays)


if __name__ == "__main__":
    sys.exit(main())
