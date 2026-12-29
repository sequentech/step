#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""One table per load test, and the comparison of two of them.

  report.py show my-event/ballots/run-2              results per voting step, with the server's numbers
  report.py show my-event/ballots/run-2 --timeline   the same, plus one line per 30 s
  report.py compare my-event/ballots/run-1 my-event/ballots/run-2

`show` reads the set's metrics/ and every recording in <event>/k8s-metrics/ (k8smon.py, rds.py) that
overlaps the run, prints Markdown and writes <set>/report.md and <set>/summary.json. `compare` takes
sets or summary.json files, so a run stays comparable after its raw data is gone. It lists the
settings that differ between the two runs before the numbers. Standard library only.
"""
import argparse
import json
import re
import sys
from datetime import datetime
from pathlib import Path

sys.dont_write_bytecode = True
import k8smon  # noqa: E402
import loadtest  # noqa: E402

SERVICES = ("keycloak", "harvest", "hasura")
PHASES = (("journey_ms", "journey"), ("keycloak_ms", "login"), ("GetVoterStatus", "status"), ("InsertCastVote", "cast"))
TIMELINE_S = 30
CLIENT_BUSY_PCT = 80
SCALING_GROWTH = 1.2
NEW_SHARE_TOLERANCE = 2


def epoch(text):
    return datetime.fromisoformat(text.replace("Z", "+00:00")).timestamp()


# ================================================================ reading a run

def ramp_of(run):
    if run.get("ramp") is not None:
        return run["ramp"]
    argv = run.get("argv") or []
    return float(argv[argv.index("--ramp") + 1]) if "--ramp" in argv else 0.0


def read_steps(set_dir):
    """[(run record, batch result, samples)] of every measured batch of the set, oldest first."""
    steps = []
    for path in sorted((set_dir / "metrics").glob("*.jsonl")):
        run, samples = {}, {}
        for r in k8smon.read_jsonl(path):
            if r["type"] == "run":
                run = r
            elif r["type"] == "sample":
                samples.setdefault(r["batch"], []).append(r)
            elif r["type"] == "batch":
                steps.append((run, r, samples.get(r["batch"], [])))
    return sorted(steps, key=lambda s: s[1]["started_at"])


def client_numbers(run, batch, samples):
    voters = batch["new_users"] + batch["existing_users"]
    step = {
        "mode": batch["mode"], "batch": batch["batch"], "concurrency": batch["concurrency"], "ramp": ramp_of(run),
        "fraction": batch.get("fraction"), "started_at": batch["started_at"],
        "elapsed_seconds": batch["elapsed_seconds"], "planned": batch["planned"], "cast": batch["cast"],
        "failed": batch["failed"], "already_voted": batch["already_voted"], "logged_in": batch["logged_in"],
        "errors": batch.get("errors") or {}, "interrupted": batch["interrupted"],
        "new_pct": round(100 * batch["new_users"] / voters, 1) if voters else None,
        "full_load_per_second": batch["full_load_per_second"], "full_load_seconds": batch["full_load_seconds"],
        "average_per_second": batch["per_second"],
        "client_host_cpu_pct": max((s["host"].get("cpu_busy_pct", 0) for s in samples), default=None),
        "client_cpus": run.get("host_cpus"), "client_version": run.get("client_version"),
    }
    for phase, name in PHASES:
        q = batch["latency_ms"].get(phase)
        step[name + "_ms"] = {k: q[k] for k in ("p50", "p95")} if q else None
    return step


def overlapping(folder, pattern, first, last):
    """Recordings (as record lists) that share time with the run."""
    for path in sorted(folder.glob(pattern)):
        records = k8smon.read_jsonl(path)
        times = [r["epoch"] for r in records if isinstance(r.get("epoch"), (int, float))]
        if records and records[0]["type"] == "prom_run":
            times = [records[0]["from_epoch"], records[0]["to_epoch"]]
        if times and min(times) < last and max(times) > first:
            yield path, records


def cluster_settings(run):
    """What was deployed: image, resources and HPA limits of each core workload."""
    settings = {}
    specs, hpas = run.get("workload_specs"), run.get("hpa_specs")
    for w in specs if isinstance(specs, list) else []:
        if k8smon.matches(w["name"], k8smon.CORE_WORKLOADS):
            for c in w["containers"][:1]:
                settings[f"{w['name']} image"] = (c.get("image") or "").rsplit("/", 1)[-1]
                for kind in ("requests", "limits"):
                    settings[f"{w['name']} {kind}"] = " ".join(f"{k}={v}" for k, v in sorted((c.get(kind) or {}).items()))
    for h in hpas if isinstance(hpas, list) else []:
        if k8smon.matches(h["target"] or "", k8smon.CORE_WORKLOADS):
            settings[f"{h['target']} HPA"] = f"{h['min']}-{h['max']} pods"
    return settings


def add_pods(step, samples, start, end):
    window = [s for s in samples if start <= s["epoch"] <= end]
    if not window:
        return
    step["pods"] = {}
    for name in sorted(window[0]["workloads"]):
        service = next((s for s in SERVICES if s in name), None)
        seen = [s["workloads"][name] for s in window if name in s["workloads"]]
        if service and seen[0].get("hpa"):
            step["pods"][service] = {"start": seen[0]["ready"], "end": seen[-1]["ready"], "max": seen[-1]["hpa"]["max"]}
    restarts = [sum(w["restarts"] for w in s["workloads"].values()) for s in (window[0], window[-1])]
    step["restarts"] = max(0, restarts[1] - restarts[0])


def series_max(records, query, start, end, **labels):
    values = [v for r in records if r["type"] == "prom" and r["query"] == query
              and all(re.search(pattern, r["labels"].get(k, "")) for k, pattern in labels.items())
              for t, v in r["values"] if start <= t <= end and v is not None]
    return max(values) if values else None


def add_database(step, rds, start, end):
    """Busiest minute of the step. A minute's CloudWatch value shows up to a minute late, so the window
    isn't extended past the end of the step: that could count the next step's load."""
    results = {r["Id"]: r for r in rds["MetricDataResults"]}

    def peak(key):
        r = results.get(key)
        values = [v for t, v in zip(r["Timestamps"], r["Values"])
                  if start <= epoch(t) <= end] if r else []
        return max(values) if values else None

    cpu = peak("cpu")
    if cpu is None:
        return
    connections = peak("conn")
    step["db_cpu_pct"] = round(cpu, 1)
    step["db_connections"] = int(connections) if connections is not None else None
    if step["full_load_per_second"]:
        step["db_cpu_per_vote"] = round(cpu / step["full_load_per_second"], 3)


def summarize(set_dir):
    set_dir, manifest = loadtest.load_set(set_dir)
    measured = read_steps(set_dir)
    if not measured:
        loadtest.fail(f"{set_dir} has no finished batch in metrics/", "run it first")
    folder = loadtest.event_dir(set_dir) / "k8s-metrics"
    steps = [client_numbers(*s) for s in measured]
    windows = [(epoch(s["started_at"]), epoch(s["started_at"]) + s["elapsed_seconds"]) for s in steps]
    summary = {"name": set_dir.name, "event": manifest["event"], "login": loadtest.set_kind(manifest),
               "areas": len(manifest.get("areas") or []) or None, "batch_size": manifest["batch_size"],
               "steps": steps, "cluster": {}, "database": None, "sources": []}
    first, last = windows[0][0], windows[-1][1]
    for path, records in overlapping(folder, "*-k8s.jsonl", first, last):
        summary["sources"].append(path.name)
        summary["cluster"].update(cluster_settings(records[0]))
        samples = [r for r in records if r["type"] == "sample"]
        for step, window in zip(steps, windows):
            add_pods(step, samples, *window)
    for path, records in overlapping(folder, "*-prom.jsonl", first, last):
        summary["sources"].append(path.name)
        for step, window in zip(steps, windows):
            queued = series_max(records, "rabbitmq_queue_ready", *window, queue="electoral_log")
            disk = series_max(records, "volume_used_gib", *window, persistentvolumeclaim="immudb")
            if queued is not None:
                step["log_queue_peak"] = int(queued)
            if disk is not None:
                step["immudb_disk_gib"] = round(disk, 1)
    for path in sorted(folder.glob("*rds*.json")):
        rds = json.loads(path.read_text())
        times = [epoch(t) for r in rds.get("MetricDataResults", []) for t in r["Timestamps"]]
        if times and min(times) < last and max(times) > first:
            summary["sources"].append(path.name)
            summary["database"] = (rds.get("instance") or {}).get("class") or summary["database"]
            for step, window in zip(steps, windows):
                add_database(step, rds, *window)
    return summary, measured


# ================================================================ Markdown

def cell(value, form="{}"):
    return "-" if value is None else form.format(value)


def quantiles(q):
    return f"{q['p50']:.0f} / {q['p95']:.0f}" if q else "-"


def pods_cell(step, service):
    p = (step.get("pods") or {}).get(service)
    return "-" if not p else f"{p['start']}→{p['end']} of {p['max']}"


def table(header, rows):
    lines = ["| " + " | ".join(header) + " |", "|" + " --- |" * len(header)]
    return lines + ["| " + " | ".join(str(c) for c in row) + " |" for row in rows]


def is_vote(step):
    return step["mode"].startswith("run-") and not step["mode"].startswith("run-login")


def step_notes(step):
    """Reasons not to take a step's rate at face value."""
    notes = []
    if step["interrupted"]:
        notes.append("interrupted")
    if step["full_load_per_second"] is None:
        notes.append("never at full load, use a bigger batch")
    elif step["full_load_seconds"] < loadtest.FULL_LOAD_MIN_S:
        notes.append(f"only {step['full_load_seconds']:.0f} s at full load")
    for service, p in (step.get("pods") or {}).items():
        if p["end"] > SCALING_GROWTH * p["start"]:
            notes.append(f"{service} was still scaling up")
    if (step["client_host_cpu_pct"] or 0) > CLIENT_BUSY_PCT:
        notes.append(f"the client machine was {step['client_host_cpu_pct']:.0f}% busy")
    if step.get("restarts"):
        notes.append(f"container restarts: {step['restarts']}")
    if step["already_voted"]:
        notes.append(f"{step['already_voted']} voters had already voted")
    return notes


def show_lines(s):
    votes = [step for step in s["steps"] if is_vote(step)]
    lines = [f"## Load test {s['name']}", "",
             f"Event `{s['event']}`, {s['login']} login, {s['areas'] or 'no'} areas, batches of {s['batch_size']}, "
             f"database {s['database'] or 'not recorded'}.", ""]
    logins = [step for step in s["steps"] if step["mode"].startswith("run-login")]
    if logins:
        lines += [f"Before voting: {sum(x['logged_in'] for x in logins)} voters logged in without voting, at "
                  f"{', '.join(sorted({str(x['concurrency']) for x in logins}))} in flight.", ""]
    if not votes:
        return lines + ["No voting step yet."]
    lines += table(["In flight", "Votes", "Failed", "New voters", "**Votes/s at full load**", "Journey p50 / p95 ms",
                    "Login", "Status", "Cast"],
                   [[x["concurrency"], x["cast"], x["failed"], cell(x["new_pct"], "{:.0f}%"),
                     f"**{cell(x['full_load_per_second'], '{:.0f}')}**"]
                    + [quantiles(x[name + "_ms"]) for _, name in PHASES] for x in votes])
    if any("pods" in x or "db_cpu_pct" in x for x in votes):
        lines += [""] + table(
            ["In flight", "Keycloak pods", "harvest pods", "Hasura pods", "Database CPU, busiest minute",
             "CPU % per vote/s", "Connections", "Log queue peak", "immudb disk"],
            [[x["concurrency"], *(pods_cell(x, service) for service in SERVICES), cell(x.get("db_cpu_pct"), "{:.0f}%"),
              cell(x.get("db_cpu_per_vote"), "{:.2f}"), cell(x.get("db_connections")), cell(x.get("log_queue_peak")),
              cell(x.get("immudb_disk_gib"), "{} GiB")] for x in votes])
    notes = [f"- {x['concurrency']} in flight: {'; '.join(step_notes(x))}" for x in votes if step_notes(x)]
    if notes:
        lines += ["", "**Read with care**", ""] + notes
    errors = [f"- {x['concurrency']} in flight: {n}x {e}" for x in votes for e, n in x["errors"].items()]
    if errors:
        lines += ["", "**Errors**", ""] + errors
    lines += ["", f"Server data: {', '.join(s['sources']) or 'none (copy the recordings to <event>/k8s-metrics/)'}"]
    return lines


def timeline_lines(measured):
    lines = []
    for run, batch, samples in measured:
        if not batch["mode"].startswith("run-"):
            continue
        outcome = loadtest.UNITS["login" if batch["mode"].startswith("run-login") else "vote"][0]
        lines += ["", f"### {batch['mode']}, batch {batch['batch']}, {batch['concurrency']} in flight", ""]
        group = max(1, round(TIMELINE_S / run["sample_every_s"]))
        rows = []
        for i in range(0, len(samples), group):
            part = samples[i:i + group]
            seconds = sum(x["interval_s"] for x in part)

            def mean(phase):
                q = [x["latency_ms"][phase] for x in part if x["latency_ms"].get(phase)]
                n = sum(x["n"] for x in q)
                return f"{sum(x['n'] * x['mean'] for x in q) / n:.0f}" if n else "-"

            pods = {k for x in part for k in x["latency_ms"] if k.startswith("keycloak_ms@")}
            rows.append([part[0]["ts"][11:19], part[-1]["in_flight"],
                         f"{sum(x['outcomes'].get(outcome, 0) for x in part) / seconds:.0f}",
                         sum(x["outcomes"].get("failed", 0) for x in part), len(pods),
                         *(mean(phase) for phase, _ in PHASES)])
        lines += table(["UTC", "In flight", "Per second", "Failed", "Keycloak pods used",
                        *(f"{name} mean ms" for _, name in PHASES)], rows)
    return lines


# ================================================================ compare

def settings_of(s):
    votes = [x for x in s["steps"] if is_vote(x)]
    first = votes[0] if votes else {}
    return {"login": s["login"], "event": s["event"], "areas": s["areas"], "batch size": s["batch_size"],
            "ramp, s": first.get("ramp"), "client CPUs": first.get("client_cpus"),
            "client version": first.get("client_version"), "database": s["database"], **s["cluster"]}


def change(old, new):
    return "-" if not old or new is None else f"{100 * (new - old) / old:+.0f}%"


def compare_lines(a, b):
    lines = [f"## {b['name']} compared with {a['name']}", "", "**What differs**", ""]
    left, right = settings_of(a), settings_of(b)
    differ = [f"- {key}: {cell(left.get(key))} → {cell(right.get(key))}"
              for key in dict.fromkeys([*left, *right]) if left.get(key) != right.get(key)]
    unknown = [key for key in dict.fromkeys([*left, *right])
               if left.get(key) is None and right.get(key) is None and (key != "areas" or a["login"] == "saml")]
    votes = [{x["concurrency"]: x for x in s["steps"] if is_vote(x)} for s in (a, b)]
    shared = [c for c in votes[0] if c in votes[1]]
    mixes = [(c, *(v[c]["new_pct"] for v in votes)) for c in shared]
    mixes = [f"{old:.0f}% → {new:.0f}% at {c} in flight" for c, old, new in mixes
             if None not in (old, new) and abs(old - new) > NEW_SHARE_TOLERANCE]
    if mixes:
        differ.append(f"- new voters: {', '.join(mixes)}")
    lines += differ or ["Nothing in the recorded settings."]
    if unknown:
        lines += ["", f"Not recorded in either run, so check by hand: {', '.join(unknown)}."]
    if len(differ) > 1:
        lines += ["", f"{len(differ)} settings differ, so the change can't be credited to one of them."]
    if not shared:
        return lines + ["", "The two runs share no concurrency step, so there is no number to compare."]
    rows = []
    for c in shared:
        x, y = votes[0][c], votes[1][c]
        old, new = x["full_load_per_second"], y["full_load_per_second"]
        rows.append([c, cell(old, "{:.0f}"), cell(new, "{:.0f}"), change(old, new)]
                    + [f"{quantiles(x[k])} → {quantiles(y[k])}" for k in ("login_ms", "cast_ms")]
                    + [f"{cell(x.get('db_cpu_pct'), '{:.0f}%')} → {cell(y.get('db_cpu_pct'), '{:.0f}%')}",
                       f"{x['failed']} → {y['failed']}"])
    lines += [""] + table(["In flight", f"{a['name']}, votes/s", f"{b['name']}, votes/s", "Change",
                           "Login p50 / p95 ms", "Cast p50 / p95 ms", "Database CPU", "Failed"], rows)
    notes = [f"- {s['name']}, {c} in flight: {'; '.join(step_notes(v[c]))}"
             for s, v in zip((a, b), votes) for c in shared if step_notes(v[c])]
    if notes:
        lines += ["", "**Not directly comparable**", ""] + notes
    alone = [f"{s['name']}: {', '.join(str(c) for c in v if c not in shared)}"
             for s, v in zip((a, b), votes) if set(v) - set(shared)]
    if alone:
        lines += ["", f"Steps in one run only: {'; '.join(alone)}."]
    return lines


def load_summary(source):
    path = Path(source)
    if path.is_file():
        return json.loads(path.read_text())
    return summarize(source)[0]


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="command", required=True)
    sp = sub.add_parser("show", help="results of one ballot set's run")
    sp.add_argument("set", help="ballot set folder, absolute or relative to the data folder")
    sp.add_argument("--timeline", action="store_true", help=f"add one line per {TIMELINE_S} s of each step")
    sp = sub.add_parser("compare", help="two runs side by side, older one first")
    sp.add_argument("old", help="ballot set folder or summary.json")
    sp.add_argument("new", help="ballot set folder or summary.json")
    cfg = p.parse_args(argv)
    try:
        if cfg.command == "compare":
            print("\n".join(compare_lines(load_summary(cfg.old), load_summary(cfg.new))))
            return 0
        summary, measured = summarize(cfg.set)
        text = "\n".join(show_lines(summary) + (timeline_lines(measured) if cfg.timeline else []))
        set_dir, _ = loadtest.load_set(cfg.set)
        (set_dir / "report.md").write_text(text + "\n")
        (set_dir / "summary.json").write_text(json.dumps(summary, indent=1))
        print(text)
        print(f"\nwritten: {set_dir / 'report.md'}, {set_dir / 'summary.json'}", file=sys.stderr)
        return 0
    except loadtest.Fatal as e:
        print(f"error: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
