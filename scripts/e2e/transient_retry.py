# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Run an image build or pull, and repeat it only after a transient network failure.

transient_retry.py [--attempts N] [--delays S,S] -- COMMAND...

The command's output passes through. When it fails, its last lines decide: a
rate limit, a 5xx answer, a reset connection or a timeout is transient and the
command runs again after the next delay; anything else, such as a missing
artifact, a refused login or a compile error, fails at once. Exhausted attempts
fail with the command's own exit status.
"""

import argparse
import re
import subprocess
import sys
import time
from collections import deque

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
    r"|manifest unknown|invalid reference format",
    re.IGNORECASE,
)
ERROR_LINE = re.compile(r"error|fail|denied|refused|unauthori[sz]ed|timed out|timeout", re.IGNORECASE)
TAIL = 400


def classify(text):
    """("transient", signature) or ("permanent", reason) for a failed command's output.

    Only lines that report an error count, so progress output cannot decide.
    """
    text = "\n".join(line for line in text.splitlines() if ERROR_LINE.search(line))
    permanent = PERMANENT.search(text)
    if permanent:
        return "permanent", permanent.group(0)
    transient = TRANSIENT.search(text)
    if transient:
        return "transient", transient.group(0)
    return "permanent", "no transient network signature"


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
        if kind != "transient":
            print(f"Attempt {attempt} of {attempts} failed ({why}); not a transient error, not retried",
                  file=sys.stderr)  # fmt: skip
            return status
        if attempt == attempts:
            print(f"Attempt {attempt} of {attempts} failed ({why}); no attempts left", file=sys.stderr)
            return status
        delay = delays[min(attempt - 1, len(delays) - 1)]
        print(f"Attempt {attempt} of {attempts} failed with a transient error ({why}); "
              f"retrying in {delay} s", file=sys.stderr)  # fmt: skip
        sleep(delay)
    return 1


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0], allow_abbrev=False)
    parser.add_argument("--attempts", type=int, default=3)
    parser.add_argument("--delays", default="30,90", help="seconds before each retry")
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
    return run(command, options.attempts, delays)


if __name__ == "__main__":
    sys.exit(main())
