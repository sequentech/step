# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""What a shard ran, for when the publication scan withholds its report.

    python3 -m scripts.e2e.withheld_summary --shard NAME --results DIR --scanned DIR --out DIR

Writes withheld.json and withheld.md under --out: each case's name and status with the
first line of its failure message redacted, and each scanner finding as the rule and the
file it fired in, never the matched text. The summary is scanned in turn; if it is still
refused, the reasons go, and then the case names, until only the counts are left.
"""

import argparse
import json
import re
import sys
import xml.etree.ElementTree as ElementTree
from collections import Counter
from pathlib import Path

from scripts.e2e.journeys import diagnostics
from scripts.e2e.robot.battery.coverage import scan_artifacts

MARKER = "withheld.json"
RUN_SH = Path(__file__).resolve().parent / "run-battery.sh"
REASON_LIMIT = 200
DETAIL = ("cases and first reasons", "cases without reasons", "counts only")


def lanes(script=RUN_SH):
    """The lanes run-battery.sh runs by default, each with its own output directory under robot/."""
    match = re.search(r"^lanes=([a-z,]+)$", script.read_text(), re.MULTILINE)
    if not match:
        raise RuntimeError(f"{script} declares no default lanes")
    return tuple(match.group(1).split(","))


def cases(results):
    """(lane, suite, case, status, first line of the message) from each lane's output.xml.

    Only lane directories count: robot/combined holds the same cases merged by rebot.
    """
    found, unreadable = [], []
    for lane in lanes():
        output = Path(results) / "robot" / lane / "output.xml"
        if not output.is_file():
            continue
        suites = []
        try:
            for event, element in ElementTree.iterparse(output, events=("start", "end")):
                if element.tag == "suite":
                    if event == "start":
                        suites.append(element.get("name", ""))
                    else:
                        suites.pop()
                elif element.tag == "test" and event == "end":
                    status = next((child for child in reversed(element) if child.tag == "status"), None)
                    message = (status.text or "").strip().splitlines() if status is not None else []
                    found.append(dict(
                        lane=lane, suite=suites[-1] if suites else "", case=element.get("name", ""),
                        status=status.get("status", "") if status is not None else "",
                        reason=diagnostics.redact(message[0] if message else "")[:REASON_LIMIT],
                    ))  # fmt: skip
                    element.clear()
        except ElementTree.ParseError:
            unreadable.append(lane)
    return found, unreadable


def summary(shard, results, scanned, level):
    secrets, services = scan_artifacts.configured_secrets(), scan_artifacts.service_names()
    scanned = Path(scanned)
    findings = sorted({
        (str(path.relative_to(scanned)), rule)
        for path, rule in scan_artifacts.findings(scanned, secrets, services)
    })  # fmt: skip
    ran, unreadable = cases(results)
    counts = Counter((case["lane"], case["status"]) for case in ran)
    report = {
        "shard": shard,
        "withheld": True,
        "detail": DETAIL[level],
        "findings": [{"file": file, "rule": rule} for file, rule in findings],
        "unreadable_lanes": unreadable,
        "counts": [{"lane": lane, "status": status, "cases": n} for (lane, status), n in sorted(counts.items())],
    }
    if level < 2:
        report["cases"] = [
            {key: value for key, value in case.items() if level == 0 or key != "reason"} for case in ran
        ]
    return report


def markdown(report):
    lines = [f"# Shard {report['shard']}: report withheld by the publication scan", "",
             f"Detail: {report['detail']}.", "", "## Scanner findings", ""]  # fmt: skip
    lines += [f"- `{item['file']}`: {item['rule']}" for item in report["findings"]] or ["- none recorded"]
    lines += ["", "## Cases", "", "| Lane | Status | Cases |", "| --- | --- | --- |"]
    lines += [f"| {item['lane']} | {item['status']} | {item['cases']} |" for item in report["counts"]]
    if report["unreadable_lanes"]:
        lines += ["", "Unreadable output.xml: " + ", ".join(report["unreadable_lanes"])]
    if "cases" in report:
        lines += ["", "| Lane | Suite | Case | Status | First reason |", "| --- | --- | --- | --- | --- |"]
        lines += [
            f"| {c['lane']} | {c['suite']} | {c['case']} | {c['status']} | {c.get('reason', '')} |".replace("\n", " ")
            for c in report["cases"]
        ]
    return "\n".join(lines) + "\n"


def write(shard, results, scanned, out):
    """Write the most detailed summary the scanner accepts; return its detail level."""
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    secrets, services = scan_artifacts.configured_secrets(), scan_artifacts.service_names()
    for level in range(len(DETAIL)):
        report = summary(shard, results, scanned, level)
        (out / MARKER).write_text(json.dumps(report, indent=2))
        (out / "withheld.md").write_text(markdown(report))
        if not list(scan_artifacts.findings(out, secrets, services)):
            return level
    for path in out.iterdir():
        path.unlink()
    return None


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--shard", required=True)
    parser.add_argument("--results", required=True, type=Path)
    parser.add_argument("--scanned", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    options = parser.parse_args(arguments)
    level = write(options.shard, options.results, options.scanned, options.out)
    if level is None:
        print("Even the counts were refused by the publication scan; no summary is written", file=sys.stderr)
        return 1
    print(f"Withheld-report summary for {options.shard}: {DETAIL[level]} ({options.out / MARKER})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
