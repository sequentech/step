# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Gate rules of coverage.py on small synthetic fixtures.

Each fixture is a temporary repository: a field index, one battery family with
its evidence and suite, and Robot outputs produced by running that suite.

    PYTHONPATH=<robotframework> python3 -m unittest scripts.e2e.robot.battery.coverage.test_coverage
"""

import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import robot

from scripts.e2e.robot.battery.coverage import coverage

OVCS = "https://github.com/sequentech/step/blob/ea40ef4f5d69ca3ba95b1da3f68fdcc968eaf5a7"
RELEASE = "https://github.com/sequentech/step/blob/ece06bc1e75c3057c32e5302fb76494a82c90e5c"
HEADER = ("| Field | Declared values or test partition | Primary battery | Source  | Runtime reader | "
          "Change class | Write path |\n| --- | --- | --- | ---  | --- | --- | --- |")  # fmt: skip
SUITE = "scripts/e2e/robot/battery/fam/fam.robot"


def link(branch, path, line=1):
    return f"[{branch}]({OVCS if branch == 'OVCS' else RELEASE}/{path}#L{line})"


def row(field, values, branches=("10.1", "OVCS"), reader="—", writer="Writer unconfirmed here"):
    source = " · ".join(link(b, "packages/core/types.rs") for b in branches)
    return f"| `{field}` | {values} | Fam | {source}  | {reader} | Policy | {writer} |"


# One shared row with a finite domain, one shared free-text row, one OVCS-only row whose
# OVCS cell adds a level, one 10.1-only row, and one shared row whose portal reader moved.
INDEX_ROWS = [
    row("policy", "`on`, `off`"),
    row("label", "Text / legacy value"),
    row("signing", "10.1 `none`, `signed` / OVCS `none`, `signed`, `credential`", branches=("OVCS",)),
    row("legacy", "`a`, `b`", branches=("10.1",)),
    row("order", "`asc`, `desc`",
        reader=link("10.1", "packages/voting-portal/src/Old.tsx") + " · " + link("OVCS", "packages/ui-essentials/src/New.tsx")),  # fmt: skip
]
LIBRARY = "def observe(*args):\n    pass\n\ndef fail_now():\n    raise AssertionError('no')\n"


class Fixture:
    """A temporary repository with an index, a family and Robot outputs."""

    def __init__(self, directory, index_rows=INDEX_ROWS):
        self.root = Path(directory)
        self.index = self.root / "docs/fields.md"
        self.index.parent.mkdir(parents=True)
        self.index.write_text("## Fam\n\nScope `fam`.\n\n" + HEADER + "\n" + "\n".join(index_rows) + "\n")
        for path in ("packages/core/types.rs", "packages/voting-portal/src/Old.tsx",
                     "packages/ui-essentials/src/New.tsx"):  # fmt: skip
            (self.root / path).parent.mkdir(parents=True, exist_ok=True)
            (self.root / path).write_text("line\n" * 5)
        self.battery = self.root / "scripts/e2e/robot/battery"
        (self.battery / "fam").mkdir(parents=True)
        (self.battery / "fam/Fam.py").write_text(LIBRARY)
        self.outputs = self.root / "out"

    def suite(self, cases):
        """cases: {name: (lane, passes)}; every case calls one library keyword."""
        body = "*** Settings ***\nLibrary    Fam.py\n\n*** Test Cases ***\n"
        for name, (lane, passes) in cases.items():
            body += f"{name}\n    [Tags]    lane-{lane}\n    {'Observe' if passes else 'Fail Now'}\n"
        (self.root / SUITE).write_text(body)

    def evidence(self, entries):
        full = [dict({"scope": "fam", "value": "", "layer": "portal-behaviour", "state": "observed",
                      "kind": "configurable", "rationale": "", "suite": SUITE}, **e) for e in entries]  # fmt: skip
        (self.battery / "fam/evidence.json").write_text(json.dumps(full))

    def run(self, lane, include=None, name="output.xml"):
        target = self.outputs / lane
        options = dict(outputdir=str(target), output=name, log="NONE", report="NONE",
                       stdout=io.StringIO(), stderr=io.StringIO(), include=[f"lane-{lane}"],
                       runemptysuite=True)  # fmt: skip
        if include:
            options["test"] = include
        robot.run(str(self.root / SUITE), **options)
        return target / name


class GateCase(unittest.TestCase):
    """Patches coverage.py onto a fixture repository."""

    expected = (4, 1, 3, 7)

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.fx = Fixture(directory.name)
        for name, value in (("ROOT", self.fx.root), ("INDEX", self.fx.index), ("BATTERY", self.fx.battery),
                            ("_SUITES", {}), ("EXPECTED", self.expected), ("PRODUCT", "ovcs"),
                            ("BRANCH", "OVCS")):  # fmt: skip
            patcher = mock.patch.object(coverage, name, value)
            patcher.start()
            self.addCleanup(patcher.stop)

    def main(self, arguments):
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            return coverage.main(arguments)

    def report(self, outputs, lanes=("stack", "browser"), **options):
        return coverage.build_report(list(outputs), coverage.RunScope(tuple(lanes)), base=self.fx.battery, **options)

    def full_evidence(self, overrides=None):
        """Every OVCS row and level covered by passing browser behaviour, unless overridden."""
        entries = {
            ("policy", "on"): {"case": "On"}, ("policy", "off"): {"case": "Off"},
            ("label", ""): {"case": "Label"},
            ("signing", "none"): {"case": "None"}, ("signing", "signed"): {"case": "Signed"},
            ("signing", "credential"): {"case": "Credential"},
            ("order", "asc"): {"case": "Asc", "binding": "packages/ui-essentials/src/New.tsx"},
            ("order", "desc"): {"case": "Desc"},
        }  # fmt: skip
        entries.update(overrides or {})
        # A third key element only tells two entries of one row and value apart.
        return [dict({"field": key[0], "value": key[1]}, **e) for key, e in entries.items() if e is not None]

    def passing_suite(self, extra=None, drop=()):
        cases = {name: ("browser", True) for name in
                 ("On", "Off", "Label", "None", "Signed", "Credential", "Asc", "Desc") if name not in drop}  # fmt: skip
        cases.update(extra or {})
        self.fx.suite(cases)

    def state(self, report, field):
        return next(r for r in report["row_states"] if r["field"] == field)


class DenominatorTests(GateCase):
    def test_the_denominator_is_the_ovcs_rows_with_their_ovcs_levels(self):
        rows = coverage.index_rows(self.fx.index)
        self.assertEqual([r["field"] for r in rows], ["policy", "label", "signing", "order"])
        levels = {r["field"]: r["discrete"] for r in rows}
        self.assertEqual(levels["signing"], ["none", "signed", "credential"])
        self.assertEqual(levels["label"], [])

    def test_the_release_rows_remain_readable_for_comparison(self):
        rows = coverage.index_rows(self.fx.index, branch="10.1")
        self.assertEqual([r["field"] for r in rows], ["policy", "label", "legacy", "order"])
        self.assertEqual(coverage.release_levels("10.1 `a`, `b` / OVCS `a`, `b`, `c`"), (["a", "b"], ""))

    def test_a_moved_binding_marks_the_row_and_names_the_ovcs_file(self):
        rows = {r["field"]: r for r in coverage.index_rows(self.fx.index)}
        self.assertEqual(rows["order"]["bindings"], ["packages/ui-essentials/src/New.tsx"])
        self.assertTrue(rows["order"]["binding_changed"])
        self.assertFalse(rows["policy"]["binding_changed"])
        self.assertFalse(rows["signing"]["binding_changed"])

    def test_the_real_index_holds_the_checkouts_denominator(self):
        # The index is each product branch's own document; it lists this branch's rows.
        checkout = coverage.products.FILE.read_text().strip()
        branch = coverage.BRANCHES[checkout]
        rows = coverage.index_rows(coverage.ROOT_INDEX, branch=branch)
        domains = [r for r in rows if r["discrete"]]
        self.assertEqual((len(rows), len({r["scope"] for r in rows}), len(domains),
                          sum(len(r["discrete"]) for r in domains)), coverage.EXPECTED_BY_PRODUCT[checkout])  # fmt: skip

    def test_the_real_index_holds_the_ovcs_denominator(self):
        if coverage.products.FILE.read_text().strip() != "ovcs":
            self.skipTest("the OVCS rows of this checkout's index are another branch's")
        with mock.patch.object(coverage, "INDEX", coverage.ROOT_INDEX):
            rows = coverage.index_rows(coverage.ROOT_INDEX)
        domains = [r for r in rows if r["discrete"]]
        self.assertEqual((len(rows), len({r["scope"] for r in rows}), len(domains),
                          sum(len(r["discrete"]) for r in domains)), (246, 38, 113, 260))  # fmt: skip
        self.assertEqual(coverage.EXPECTED_BY_PRODUCT["ovcs"], (246, 38, 113, 260))
        signing = next(r for r in rows if r["field"] == "voter_signing_policy")
        self.assertEqual(signing["discrete"], ["no-signature", "with-signature", "with-credential"])
        names = {(r["scope"], r["field"]): r for r in rows}
        self.assertNotIn(("event", "permission_label"), names)
        column = names[("election", "initialization_report_generated")]
        nested = names[("election.presentation", "initialization_report_generated")]
        self.assertEqual(column["discrete"], ["false", "true"])
        self.assertEqual(nested["discrete"], ["required", "not-required"])
        self.assertEqual(column["readers"], ["packages/windmill/src/services/election_event_status.rs"])

    def test_drift_from_the_pinned_counts_is_a_problem(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence())
        with mock.patch.object(coverage, "EXPECTED", (5, 1, 3, 7)):
            report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertTrue(any("now has 4 rows" in p for p in report["problems"]))


class RowStateTests(GateCase):
    def test_a_fully_evidenced_run_covers_every_row_with_cases_lanes_and_observations(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence())
        report = self.report([self.fx.run("browser")], lanes=("browser",), require_integration=True)
        self.assertEqual(report["problems"], [])
        self.assertEqual(report["failures"], [])
        self.assertEqual({r["state"] for r in report["row_states"]}, {"covered"})
        policy = self.state(report, "policy")
        self.assertEqual(policy["values"], {"on": "covered", "off": "covered"})
        self.assertIn({"case": "On", "suite": SUITE, "lane": "browser", "value": "on",
                       "observation": "observed portal-behaviour", "credit": "behaviour", "verdict": "PASS"}, policy["cases"])  # fmt: skip

    def test_every_row_has_exactly_one_state(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence())
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        names = [f"{r['scope']}.{r['field']}" for r in report["row_states"]]
        self.assertEqual(sorted(names), ["fam.label", "fam.order", "fam.policy", "fam.signing"])
        self.assertTrue(all(r["state"] in coverage.ROW_STATES for r in report["row_states"]))

    def test_a_row_without_evidence_has_no_state_and_fails(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence({("label", ""): None}))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertEqual(self.state(report, "label")["state"], "no evidence")
        self.assertTrue(any("fam.label: no observed" in p for p in report["problems"]))

    def test_a_finite_level_without_evidence_fails(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence({("signing", "credential"): None}))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        signing = self.state(report, "signing")
        self.assertEqual(signing["state"], "value gap")
        self.assertEqual(signing["values"]["credential"], "no evidence")
        self.assertTrue(any("value credential has no case" in p for p in report["problems"]))

    def test_a_stored_configurable_value_is_not_coverage(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence({("label", ""): {"case": "Label", "state": "read-back",
                                                               "layer": "import-persistence-publication-contract"}}))  # fmt: skip
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertEqual(self.state(report, "label")["state"], "stored only")
        self.assertTrue(any("fam.label: stored only" in f for f in report["failures"]))

    def test_a_read_back_of_a_copied_output_value_is_storage_not_behaviour(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence({("label", ""): {"case": "Label", "state": "read-back", "kind": "output",
                                                               "layer": "service-behaviour"}}))  # fmt: skip
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertEqual(self.state(report, "label")["state"], "stored only")

    def test_every_level_needs_its_own_behaviour_even_when_a_sibling_is_observed(self):
        self.passing_suite()
        copied = {"case": "Off", "state": "read-back", "kind": "output", "layer": "service-behaviour"}
        self.fx.evidence(self.full_evidence({("policy", "off"): copied}))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        policy = self.state(report, "policy")
        self.assertEqual(policy["values"]["off"], "stored only")
        self.assertEqual(policy["state"], "value gap")
        self.assertTrue(any("fam.policy: value gap (off: stored only)" in f for f in report["failures"]))

    def test_a_container_is_credited_by_its_storage_contract(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence({("label", ""): {"case": "Label", "state": "read-back", "kind": "container",
                                                               "layer": "import-persistence-publication-contract"}}))  # fmt: skip
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        label = self.state(report, "label")
        self.assertEqual((label["state"], label["storage"], label["behaviour"]),
                         ("storage contract, container", "contract", "container"))  # fmt: skip
        self.assertEqual(report["failures"], [])

    def test_a_refusal_alone_does_not_cover_a_level(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence({("policy", "off"): {"case": "Off", "layer": "expected-refusal"},
                                             ("policy", "on"): {"case": "On", "layer": "expected-refusal"}}))  # fmt: skip
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertEqual(self.state(report, "policy")["values"]["off"], "refusal only")
        self.assertEqual(self.state(report, "policy")["state"], "refusal only")

    def test_a_refusal_in_some_combination_does_not_credit_its_level(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence({("policy", "off"): {"case": "Off", "layer": "expected-refusal"}}))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertEqual(self.state(report, "policy")["values"]["off"], "refusal only")
        self.assertEqual(self.state(report, "policy")["state"], "value gap")

    def test_refused_level_credit_needs_a_refusal_of_a_finite_level(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence({("label", ""): {"case": "Label", "credit": "refused-level"}}))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertTrue(any("refused-level" in p and "expected-refusal" in p for p in report["problems"]))

    def test_a_refused_level_is_credited_beside_an_accepted_counterpart(self):
        self.passing_suite()
        refused = {"case": "Off", "layer": "expected-refusal", "credit": "refused-level",
                   "rationale": "Always refused for this kind of area"}  # fmt: skip
        self.fx.evidence(self.full_evidence({("policy", "off"): refused}))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        policy = self.state(report, "policy")
        self.assertEqual(policy["values"]["off"], "refused, accepted counterpart covered")
        self.assertEqual(policy["value_credits"]["off"]["behaviour"], "refused")
        self.assertEqual(policy["state"], "covered")
        self.assertEqual(report["failures"], [])

    def test_an_unsupported_row_needs_a_reason_and_a_source_line(self):
        self.passing_suite(drop=("Label",))
        unsupported = {"state": "unreachable", "reason": "no-release-reader", "suite": "", "case": "",
                       "rationale": "Only declared: packages/core/types.rs:2"}  # fmt: skip
        self.fx.evidence(self.full_evidence({("label", "*"): unsupported, ("label", ""): None}))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        label = self.state(report, "label")
        self.assertEqual(label["state"], "unsupported, no storage case")
        self.assertEqual(label["behaviour"], "unsupported")
        self.assertEqual(label["storage"], "open")
        self.assertEqual(label["reason"], "no-release-reader: Only declared: packages/core/types.rs:2")
        self.assertEqual(report["problems"], [])
        self.assertTrue(any("fam.label: unsupported, no storage case" in f for f in report["failures"]))
        bad = dict(unsupported, rationale="Only declared, says nobody")
        self.fx.evidence(self.full_evidence({("label", "*"): bad, ("label", ""): None}))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertTrue(any("file:line rationale" in p for p in report["problems"]))

    def test_a_core_pass_alone_is_not_integration_coverage(self):
        self.passing_suite({"Label": ("core", True)})
        self.fx.evidence(self.full_evidence({("label", ""): {"case": "Label", "layer": "core-library"}}))
        report = self.report([self.fx.run("browser"), self.fx.run("core")], lanes=("core", "browser"),
                             require_integration=True)  # fmt: skip
        self.assertEqual(self.state(report, "label")["state"], "core only")
        self.assertTrue(any("fam.label: has no stack or browser case" in f for f in report["failures"]))


INERT = {"state": "unreachable", "reason": "no-behaviour-reader", "suite": "", "case": "",
         "rationale": "Declared at packages/core/types.rs:2 and read nowhere else",
         "reader_search": "label in packages/*/src"}  # fmt: skip
STORED = {"case": "Label", "state": "read-back", "layer": "import-persistence-publication-contract"}


class TwoCreditTests(GateCase):
    def test_a_stored_value_with_a_proven_inert_record_passes_with_both_columns(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence({("label", ""): STORED, ("label", "*"): INERT}))
        report = self.report([self.fx.run("browser")], lanes=("browser",), require_integration=True)
        label = self.state(report, "label")
        self.assertEqual((label["state"], label["storage"], label["behaviour"]),
                         ("storage contract, behaviour unsupported", "contract", "unsupported"))  # fmt: skip
        self.assertEqual(report["problems"], [])
        self.assertEqual(report["failures"], [])
        self.assertEqual(report["credit_totals"], {"behaviour covered": 3, "storage contract, behaviour unsupported": 1,
                                                   "storage contract, container": 0, "open": 0})  # fmt: skip

    def test_an_ignored_path_case_is_a_storage_contract_never_behaviour(self):
        self.passing_suite()
        ignored = {"case": "Label", "credit": "ignored-path", "layer": "portal-behaviour",
                   "rationale": "The ballot looks the same with and without the label"}  # fmt: skip
        self.fx.evidence(self.full_evidence({("label", ""): ignored}))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertEqual(self.state(report, "label")["state"], "stored only")
        self.fx.evidence(self.full_evidence({("label", ""): ignored, ("label", "*"): INERT}))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertEqual(self.state(report, "label")["state"], "storage contract, behaviour unsupported")

    def test_behaviour_claimed_from_a_storage_only_case_is_a_problem(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence({("label", ""): dict(STORED, credit="behaviour")}))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertTrue(any("claims behaviour from a storage-only case" in p for p in report["problems"]))

    def test_an_unsupported_behaviour_record_needs_its_reader_search(self):
        self.passing_suite()
        bare = {k: v for k, v in INERT.items() if k != "reader_search"}
        self.fx.evidence(self.full_evidence({("label", ""): STORED, ("label", "*"): bare}))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertTrue(any("needs a reader_search" in p for p in report["problems"]))

    def test_a_row_with_an_indexed_reader_cannot_be_declared_inert(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence({("order", "*"): dict(INERT, rationale="See packages/core/types.rs:1")}))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertTrue(any("fam.order" in p and "has an OVCS runtime reader" in p for p in report["problems"]))

    def test_each_finite_level_needs_its_own_storage_case(self):
        self.passing_suite()
        inert = dict(INERT, rationale="Declared at packages/core/types.rs:2")
        self.fx.evidence(self.full_evidence({("policy", "on"): dict(STORED, case="On"), ("policy", "off"): None,
                                             ("policy", "*"): inert}))  # fmt: skip
        self.passing_suite(drop=("Off",))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        policy = self.state(report, "policy")
        self.assertEqual(policy["values"]["on"], "storage contract, behaviour unsupported")
        self.assertEqual(policy["values"]["off"], "unsupported, no storage case")
        self.assertEqual(policy["state"], "value gap")
        self.assertEqual(policy["value_credits"]["off"], {"storage": "open", "behaviour": "unsupported"})

    def test_a_level_with_no_named_case_at_all_fails_even_when_inert(self):
        self.passing_suite(drop=("Label",))
        self.fx.evidence(self.full_evidence({("label", ""): None, ("label", "*"): INERT}))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertEqual(self.state(report, "label")["state"], "unsupported, no storage case")
        self.assertEqual(report["credit_totals"]["open"], 1)


class EvidenceRuleTests(GateCase):
    def test_evidence_for_a_path_outside_the_denominator_is_a_problem(self):
        self.passing_suite({"Legacy": ("browser", True)})
        self.fx.evidence(self.full_evidence({("legacy", "a"): {"case": "Legacy"}}))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertTrue(any("fam.legacy is not an OVCS index row" in p for p in report["problems"]))

    def test_evidence_of_the_other_product_is_left_out(self):
        # A case tagged for the other product, and an entry whose product is the other one, may name
        # that product's rows: this product's run neither checks nor counts them.
        self.passing_suite({"Legacy": ("browser    product:release-10.1", True)})
        self.fx.evidence(self.full_evidence({("legacy", "a"): {"case": "Legacy"},
                                             ("legacy", "b"): {"case": "On", "product": "release-10.1"}}))  # fmt: skip
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertFalse([p for p in report["problems"] if "legacy" in p or "Legacy" in p], report["problems"])
        self.assertFalse(coverage.RunScope(("browser",)).includes(["lane-browser", "product:release-10.1"]))
        self.assertTrue(coverage.RunScope(("browser",)).includes(["lane-browser", "product:ovcs"]))

    def test_a_duplicate_evidence_entry_is_a_problem(self):
        self.passing_suite()
        entries = self.full_evidence()
        self.fx.evidence(entries + [entries[0]])
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertTrue(any("repeats" in p and "'On'" in p for p in report["problems"]))

    def test_evidence_naming_a_missing_case_is_a_problem(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence({("policy", "on"): {"case": "No Such Case"}}))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertTrue(any("'No Such Case' is not in" in p for p in report["problems"]))
        self.assertEqual(self.state(report, "policy")["state"], "missing case")

    def test_evidence_naming_a_case_that_did_not_run_fails(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence())
        report = self.report([self.fx.run("browser", include=["On", "Label"])], lanes=("browser",))
        self.assertTrue(any("'Off' is NOT RUN" in f for f in report["failures"]))
        self.assertEqual(self.state(report, "policy")["state"], "not run in scope")

    def test_evidence_naming_a_failing_case_fails(self):
        self.passing_suite({"Off": ("browser", False)})
        self.fx.evidence(self.full_evidence())
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertEqual(self.state(report, "policy")["state"], "failed")
        self.assertTrue(any("'Off' is FAIL" in f for f in report["failures"]))

    def test_a_moved_binding_needs_a_passing_browser_case_of_the_ovcs_binding(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence({("order", "asc"): {"case": "Asc"}}))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertEqual(self.state(report, "order")["state"], "binding not verified")
        self.assertTrue(any("fam.order: no passing" in f and "New.tsx" in f for f in report["failures"]))

    def test_a_binding_must_be_one_of_the_rows_ovcs_bindings(self):
        self.passing_suite()
        moved = {"case": "Asc", "binding": "packages/voting-portal/src/Old.tsx"}
        self.fx.evidence(self.full_evidence({("order", "asc"): moved}))
        report = self.report([self.fx.run("browser")], lanes=("browser",))
        self.assertTrue(any("Old.tsx is not an OVCS binding of fam.order" in p for p in report["problems"]))

    def test_a_portal_binding_needs_a_browser_case(self):
        self.passing_suite({"Asc": ("stack", True)})
        self.fx.evidence(self.full_evidence())
        report = self.report([self.fx.run("browser"), self.fx.run("stack")], lanes=("stack", "browser"))
        self.assertEqual(self.state(report, "order")["state"], "binding not verified")


class OutputRuleTests(GateCase):
    def test_a_required_lane_without_output_fails(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence())
        report = self.report([self.fx.run("browser")], lanes=("stack", "browser"))
        self.assertIn("Lane stack was required in this run but has no output.xml", report["failures"])

    def test_an_output_with_no_executed_test_fails(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence())
        empty = self.fx.run("stack")
        report = self.report([self.fx.run("browser"), empty], lanes=("stack", "browser"))
        self.assertTrue(any("holds no executed test" in f for f in report["failures"]))

    def test_a_case_executed_in_two_outputs_fails(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence())
        first = self.fx.run("browser")
        second = self.fx.run("browser", include=["On"], name="again.xml")
        report = self.report([first, second], lanes=("browser",))
        self.assertTrue(any("'On' ran in 2 outputs" in f for f in report["failures"]))

    def test_shards_merge_and_a_missing_or_unknown_shard_fails(self):
        self.passing_suite({"Label": ("stack", True)})
        self.fx.evidence(self.full_evidence())
        shards = self.fx.root / "shards"
        for shard, lane in (("one", "browser"), ("two", "stack")):
            output = self.fx.run(lane)
            target = shards / f"p-{shard}/robot/{lane}/output.xml"
            target.parent.mkdir(parents=True)
            output.rename(target)
        report_dir = self.fx.root / "report"
        common = ["--report-dir", str(report_dir), "--require-lanes", "stack,browser", "--shards-dir", str(shards),
                  "--shard-prefix", "p-", "--expect-shard", "one=browser", "--expect-shard", "two=stack"]  # fmt: skip
        self.assertEqual(self.main(["--strict", *common]), 0)
        states = json.loads((report_dir / "row-states.json").read_text())
        self.assertEqual({r["state"] for r in states["rows"]}, {"covered"})
        self.assertEqual(self.main(["--strict", *common, "--expect-shard", "three=core"]), 1)
        (shards / "p-four/robot/core").mkdir(parents=True)
        self.assertEqual(self.main(["--strict", *common]), 1)
        report = json.loads((report_dir / "coverage.json").read_text())
        self.assertTrue(any("p-four is not an expected shard" in p for p in report["problems"]))

    def test_report_only_exits_zero_on_gaps_but_strict_fails(self):
        self.passing_suite()
        self.fx.evidence(self.full_evidence({("label", ""): None}))
        output = self.fx.run("browser")
        common = ["--report-dir", str(self.fx.root / "r"), "--require-lanes", "browser", "--robot-output", str(output)]
        self.assertEqual(self.main(["--report-only", *common]), 0)
        self.assertEqual(self.main(["--strict", *common]), 1)


if __name__ == "__main__":
    unittest.main()
