# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""The shared events of the browser suites pass the OVCS ballot-style checks before any stack.

Each `The <name> event` keyword is run offline on a fresh synthetic event and the document is
published with the sequent-core example `battery_rules publish`, which builds every election's
ballot style through `create_ballot_style`. That runs the same slate checks import runs
(`slates::check_config`: references, a name in the election's default language, membership;
sequent-core election_config/slates/election.rs:251-267, sequent-core ballot_style.rs:194-203).
"""

import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

PORTAL = Path(__file__).parent
ROOT = PORTAL.parents[4]
EVENTS = {
    "ballot-behaviour.robot": ("blank-policies", "invalid-policies", "rank-policies"),
    "ballot-layout.robot": ("contest-looks", "orders-and-languages", "slates"),
}
SAVER = '''
import json
from pathlib import Path
from robot.libraries.BuiltIn import BuiltIn

def save_the_event_document_to(path):
    Path(path).write_text(json.dumps(BuiltIn().get_library_instance("BatteryElection").document))
'''


def runner():
    try:
        from scripts.e2e.robot.battery.election.ElectionRules import runner as find
    except ModuleNotFoundError as error:
        if (error.name or "").split(".")[0] != "robot" or os.environ.get("STEP_E2E_REQUIRE_ROBOT"):
            raise
        raise unittest.SkipTest("needs Robot Framework on PYTHONPATH") from None

    try:
        return find()
    except AssertionError as missing:
        raise unittest.SkipTest(str(missing)) from None


def build_documents(directory):
    """Run every shared-event keyword offline; return {event name: document path}."""
    import robot

    (directory / "saver.py").write_text(SAVER)
    paths = {}
    for suite, events in EVENTS.items():
        text = (PORTAL / suite).read_text()
        stem = suite.split(".")[0]
        (directory / f"{stem}.resource").write_text(
            "*** Settings ***\n"
            f"Resource    {PORTAL}/voter-review.resource\n"
            f"Resource    {PORTAL}/shared-events.resource\n"
            f"Library    {PORTAL}/BallotLayout.py\n"
            f"Library    {PORTAL}/BallotBehaviour.py\n"
            f"Library    {directory}/saver.py\n\n" + text[text.index("*** Keywords ***"):]
        )
        cases = ""
        for event in events:
            paths[event] = directory / f"{event}.json"
            cases += (
                f"{event}\n    A synthetic election event with 1 eligible voters\n"
                f"    The event realm asks voters for a plain password\n"
                f"    The {event} event\n    Save the event document to    {paths[event]}\n"
            )
        (directory / f"{stem}.robot").write_text(
            f"*** Settings ***\nResource    {stem}.resource\n\n*** Test Cases ***\n{cases}"
        )
        status = robot.run(
            str(directory / f"{stem}.robot"), outputdir=str(directory), output="NONE",
            log="NONE", report="NONE", console="none", pythonpath=[str(ROOT)],
        )  # fmt: skip
        if status:
            raise AssertionError(f"{status} shared event(s) of {suite} could not be authored offline")
    return paths


def publish(path, directory):
    out = directory / f"{path.stem}.out"
    subprocess.run([runner(), "--out", str(out), "publish", str(path)],
                   capture_output=True, text=True, check=False, timeout=300)
    document = json.loads(out.read_text())
    if document.get("ok") is not True:
        raise AssertionError(f"battery_rules publish failed for {path.stem}: {str(document)[:500]}")
    return document["result"]


class SharedFixtures(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        runner()
        cls.temporary = tempfile.TemporaryDirectory()
        cls.directory = Path(cls.temporary.name)
        cls.paths = build_documents(cls.directory)

    @classmethod
    def tearDownClass(cls):
        cls.temporary.cleanup()

    def test_every_shared_event_publishes_a_ballot_style_per_election(self):
        for event, path in self.paths.items():
            with self.subTest(event=event):
                elections = len(json.loads(path.read_text())["elections"])
                result = publish(path, self.directory)
                self.assertNotIn("refused", result, f"{event}: {result.get('refused')}")
                self.assertEqual(len(result["styles"]), elections)

    def test_a_slate_without_a_name_in_the_default_language_is_refused(self):
        document = json.loads(self.paths["slates"].read_text())
        (election,) = [e for e in document["elections"]
                       if e["presentation"]["i18n"]["en"]["name"] == "Slate names"]
        election["presentation"]["language_conf"]["default_language_code"] = "en"
        refused = self.directory / "slates-default-en.json"
        refused.write_text(json.dumps(document))
        result = publish(refused, self.directory)
        self.assertIn("slate 'green' has no name in the election's default language 'en'",
                      result.get("refused", ""))


if __name__ == "__main__":
    unittest.main()
