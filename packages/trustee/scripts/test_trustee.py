#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""How trustee.sh, the trustee image's command, starts the runner."""

import json
import os
import shlex
import stat
import subprocess
import sys
import tempfile
import unittest
from dataclasses import dataclass
from pathlib import Path

SCRIPT = Path(__file__).with_name("trustee.sh")
IMAGE_HOME = "/opt/trustee"
SYSTEM_PATH = "/usr/bin:/bin"
# Not 077, so a trustee's umask 077 can only come from the script.
STARTING_UMASK = 0o022
# What bash itself exports to the programs it runs.
SHELL_VARIABLES = {"OLDPWD", "PWD", "SHLVL", "_"}
B4_URL = "http://board.fixture.invalid/b4"
KEYS = "fixture keys file"
NO_KEYS = "No trustee keys found."
NO_B4_URL = "B4_URL is required"
# Unset and empty mean SELF_HELD, as in trustee start.
SELF_HELD_CUSTODIES = (None, "", "SELF_HELD")
SEALED_RUNNER = {
    "TRUSTEE_NAME": "fixture-trustee",
    "B4_URL": B4_URL,
    "TRUSTEE_KEYS_CUSTODY": "HSM_SEALED",
    "TRUSTEE_HSM_URL": "https://hsm.fixture.invalid:8443",
    "SECRETS_BACKEND": "EnvVarMasterSecret",
}
SELF_HELD_RUNNER = {
    "TRUSTEE_NAME": "fixture-trustee",
    "B4_URL": B4_URL,
    "SECRETS_BACKEND": "EnvVarMasterSecret",
}
# A trustee that records how it was run. It reads its environment from /proc,
# as Python adds LC_CTYPE to os.environ under the C locale.
STUB = """#!{python}
import json
import os
import sys

with open("/proc/self/environ", "rb") as environ:
    variables = [item.decode() for item in environ.read().split(b"\\0") if item]
with open({record!r}, "w", encoding="utf-8") as record:
    json.dump(
        {{
            "args": sys.argv[1:],
            "cwd": os.getcwd(),
            "env": dict(item.split("=", 1) for item in variables),
            "umask": os.umask(0),
        }},
        record,
    )
"""


@dataclass
class Start:
    returncode: int
    stderr: str
    home: Path
    # The variables the script was given.
    environment: dict[str, str]
    # How the stub trustee was run, or None when it was not.
    trustee: dict | None


class TrusteeScriptTest(unittest.TestCase):
    def directory(self) -> Path:
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        return Path(temporary.name).resolve()

    def keys_file(self) -> Path:
        """A keys file mounted read-only, outside the image's directory."""
        keys = self.directory() / "trustee.toml"
        keys.write_text(f"{KEYS}\n", encoding="utf-8")
        keys.chmod(0o400)
        return keys

    def run_script(self, source: str, variables: dict[str, str | None]) -> Start:
        """Runs this script with only these variables, None meaning unset.

        The script hard-codes the image's /opt/trustee, so it runs as a copy
        with that directory moved to a new one. It starts under umask 022,
        whatever the caller's.
        """
        directory = self.directory()
        home = directory / "home"
        home.mkdir()
        script = directory / SCRIPT.name
        script.write_text(
            source.replace(IMAGE_HOME, shlex.quote(str(home))), encoding="utf-8"
        )
        script.chmod(0o700)
        stubs = directory / "bin"
        stubs.mkdir()
        record = directory / "trustee.json"
        stub = stubs / "trustee"
        stub.write_text(
            STUB.format(python=sys.executable, record=str(record)), encoding="utf-8"
        )
        stub.chmod(0o700)
        environment = {"PATH": f"{stubs}:{SYSTEM_PATH}"}
        environment.update(
            (name, value) for name, value in variables.items() if value is not None
        )
        result = subprocess.run(
            [script],
            env=environment,
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
            umask=STARTING_UMASK,
        )
        trustee = None
        if record.exists():
            trustee = json.loads(record.read_text(encoding="utf-8"))
        return Start(result.returncode, result.stderr, home, environment, trustee)

    def start(self, variables: dict[str, str | None]) -> Start:
        """Runs trustee.sh with only these variables, None meaning unset.

        A trustee it starts runs from the moved image directory, with umask
        077 and exactly the variables given.
        """
        start = self.run_script(SCRIPT.read_text(encoding="utf-8"), variables)
        if start.trustee is not None:
            self.assertEqual(start.trustee["cwd"], str(start.home))
            self.assertEqual(start.trustee["umask"], 0o077)
            passed = {
                name: value
                for name, value in start.trustee["env"].items()
                if name not in SHELL_VARIABLES
            }
            self.assertEqual(passed, start.environment)
        return start

    def assertStarted(self, start: Start, *keys_file: str) -> None:
        self.assertEqual(start.returncode, 0, start.stderr)
        self.assertIsNotNone(start.trustee, start.stderr)
        self.assertEqual(
            start.trustee["args"], ["start", "--b4-url", B4_URL, *keys_file]
        )

    def assertRefused(self, start: Start, message: str) -> None:
        self.assertNotEqual(start.returncode, 0)
        self.assertIn(message, start.stderr)
        self.assertIsNone(start.trustee)

    def test_sealed_runner_starts_without_a_keys_file(self):
        start = self.start(SEALED_RUNNER)
        self.assertStarted(start)
        self.assertNotIn("TRUSTEE_CONFIG_PATH", start.trustee["env"])
        self.assertEqual(list(start.home.iterdir()), [])

    def test_sealed_runner_keeps_an_empty_keys_file_path_empty(self):
        start = self.start({**SEALED_RUNNER, "TRUSTEE_CONFIG_PATH": ""})
        self.assertStarted(start)
        self.assertEqual(start.trustee["env"]["TRUSTEE_CONFIG_PATH"], "")

    def test_unknown_custody_is_left_to_trustee_start(self):
        for custody in ("hsm_sealed", "self_held"):
            with self.subTest(custody=custody):
                start = self.start({**SEALED_RUNNER, "TRUSTEE_KEYS_CUSTODY": custody})
                self.assertStarted(start)
                self.assertNotIn("TRUSTEE_CONFIG_PATH", start.trustee["env"])
                self.assertNotIn(NO_KEYS, start.stderr)

    def test_self_held_runner_starts_with_its_keys_file(self):
        for custody in SELF_HELD_CUSTODIES:
            with self.subTest(custody=custody):
                keys = self.keys_file()
                start = self.start(
                    {
                        **SELF_HELD_RUNNER,
                        "TRUSTEE_KEYS_CUSTODY": custody,
                        "TRUSTEE_CONFIG_PATH": str(keys),
                    }
                )
                self.assertStarted(start, "--trustee-config", str(keys))
                self.assertEqual(keys.read_text(encoding="utf-8"), f"{KEYS}\n")

    def test_self_held_runner_writes_its_keys_from_the_environment(self):
        for custody in SELF_HELD_CUSTODIES:
            with self.subTest(custody=custody):
                start = self.start(
                    {
                        **SELF_HELD_RUNNER,
                        "TRUSTEE_KEYS_CUSTODY": custody,
                        "TRUSTEE_CONFIG": KEYS,
                    }
                )
                keys = start.home / "trustee.toml"
                self.assertStarted(start, "--trustee-config", str(keys))
                self.assertEqual(keys.read_text(encoding="utf-8"), f"{KEYS}\n")
                self.assertEqual(stat.S_IMODE(keys.stat().st_mode), 0o600)

    def test_self_held_runner_without_keys_stops(self):
        for custody in SELF_HELD_CUSTODIES:
            with self.subTest(custody=custody):
                start = self.start(
                    {**SELF_HELD_RUNNER, "TRUSTEE_KEYS_CUSTODY": custody}
                )
                self.assertRefused(start, NO_KEYS)
                self.assertEqual(list(start.home.iterdir()), [])

    def test_b4_url_is_required(self):
        runners = {
            "sealed": SEALED_RUNNER,
            "self-held": {
                **SELF_HELD_RUNNER,
                "TRUSTEE_CONFIG_PATH": str(self.keys_file()),
            },
        }
        for runner, variables in runners.items():
            for b4_url in (None, ""):
                with self.subTest(runner=runner, b4_url=b4_url):
                    start = self.start({**variables, "B4_URL": b4_url})
                    self.assertRefused(start, NO_B4_URL)

    def test_umask_checks_need_the_scripts_umask(self):
        """A script without umask 077 fails the umask checks, even under umask 077."""
        source = SCRIPT.read_text(encoding="utf-8")
        without_umask = source.replace("umask 077\n", "")
        self.assertNotEqual(without_umask, source)
        caller_umask = os.umask(0o077)
        self.addCleanup(os.umask, caller_umask)
        start = self.run_script(
            without_umask, {**SELF_HELD_RUNNER, "TRUSTEE_CONFIG": KEYS}
        )
        self.assertIsNotNone(start.trustee, start.stderr)
        self.assertNotEqual(start.trustee["umask"], 0o077)
        keys = start.home / "trustee.toml"
        self.assertNotEqual(stat.S_IMODE(keys.stat().st_mode), 0o600)


if __name__ == "__main__":
    unittest.main()
