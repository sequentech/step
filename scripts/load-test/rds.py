#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Database metrics of a load test: the RDS instance's CloudWatch numbers, one value per minute.

  rds.py --instance my-db --from 2026-01-31T17:00Z --to 2026-01-31T17:40Z --label run-1

Read-only. Needs the `aws` CLI, logged in; standard library only. CloudWatch publishes with a few
minutes of delay: export about 15 minutes after the run. Writes <out>/<from>-<label>-rds.json with
the instance class and storage at export time, which report.py reads.
"""
import argparse
import json
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

METRICS = (  # id, CloudWatch metric, statistic
    ("cpu", "CPUUtilization", "Average"), ("cpumax", "CPUUtilization", "Maximum"),
    ("conn", "DatabaseConnections", "Maximum"),
    ("riops", "ReadIOPS", "Average"), ("wiops", "WriteIOPS", "Average"),
    ("rtput", "ReadThroughput", "Average"), ("wtput", "WriteThroughput", "Average"),
    ("rlat", "ReadLatency", "Average"), ("wlat", "WriteLatency", "Average"),
    ("queue", "DiskQueueDepth", "Average"), ("mem", "FreeableMemory", "Minimum"),
    ("disk", "FreeStorageSpace", "Minimum"),
)
INSTANCE_QUERY = ("DBInstances[0].{class:DBInstanceClass,engine:EngineVersion,storage:StorageType,iops:Iops,"
                  "throughput:StorageThroughput,multi_az:MultiAZ,status:DBInstanceStatus,"
                  "pending:PendingModifiedValues}")
SETTLE_S = 15 * 60


def parse_time(text):
    try:
        moment = datetime.fromisoformat(text.strip().replace("Z", "+00:00"))
    except ValueError:
        raise argparse.ArgumentTypeError(f"not a time: {text!r} (e.g. 2026-01-31T17:00Z)")
    return moment if moment.tzinfo else moment.replace(tzinfo=timezone.utc)


def stamp(moment):
    return moment.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def metric_queries(instance):
    dimensions = [{"Name": "DBInstanceIdentifier", "Value": instance}]
    return [{"Id": key, "MetricStat": {"Metric": {"Namespace": "AWS/RDS", "MetricName": metric,
                                                  "Dimensions": dimensions}, "Period": 60, "Stat": stat}}
            for key, metric, stat in METRICS]


def aws(cfg, *args):
    command = ["aws", *args, "--output", "json", "--no-cli-pager"]
    command += ["--region", cfg.region] if cfg.region else []
    command += ["--profile", cfg.profile] if cfg.profile else []
    try:
        done = subprocess.run(command, capture_output=True, text=True, timeout=120)
    except FileNotFoundError:
        sys.exit("error: the aws CLI is not on PATH")
    except subprocess.TimeoutExpired:
        sys.exit(f"error: aws {args[0]} {args[1]} timed out")
    if done.returncode:
        sys.exit(f"error: aws {args[0]} {args[1]}: {done.stderr.strip()[-500:]}")
    return json.loads(done.stdout)


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--instance", required=True, help="RDS instance identifier")
    p.add_argument("--from", dest="start", type=parse_time, required=True, help="UTC, a few minutes before the run")
    p.add_argument("--to", dest="end", type=parse_time, required=True, help="UTC, a few minutes after the run")
    p.add_argument("--label", default="run", help="goes into the file name (default run)")
    p.add_argument("--region")
    p.add_argument("--profile")
    p.add_argument("--out", type=Path, default=Path("k8s-metrics"), help="output folder (default ./k8s-metrics)")
    cfg = p.parse_args(argv)
    if cfg.end <= cfg.start:
        p.error("--to is not after --from")
    if time.time() < cfg.end.timestamp() + SETTLE_S:
        print("note: less than 15 minutes since the end of the window; the last minutes may be missing")
    instance = aws(cfg, "rds", "describe-db-instances", "--db-instance-identifier", cfg.instance,
                   "--query", INSTANCE_QUERY)
    data = aws(cfg, "cloudwatch", "get-metric-data", "--start-time", stamp(cfg.start), "--end-time", stamp(cfg.end),
               "--scan-by", "TimestampAscending", "--metric-data-queries", json.dumps(metric_queries(cfg.instance)))
    cfg.out.mkdir(parents=True, exist_ok=True)
    path = cfg.out / f"{cfg.start.astimezone(timezone.utc):%Y%m%d-%H%M%S}-{cfg.label}-rds.json"
    path.write_text(json.dumps({"instance": instance, "from": stamp(cfg.start), "to": stamp(cfg.end),
                                "MetricDataResults": data["MetricDataResults"]}, indent=1))
    print(f"{cfg.instance}: {instance.get('class')}, {instance.get('status')}, pending {instance.get('pending') or 'none'}")
    empty = []
    for r in data["MetricDataResults"]:
        if r["Values"]:
            print(f"  {r['Id']:7s} {len(r['Values']):4d} minutes  min {min(r['Values']):.4g}  max {max(r['Values']):.4g}")
        else:
            empty.append(r["Id"])
    print(f"-> {path}")
    if empty:
        print(f"no data for {', '.join(empty)}: check the instance name, the region and the times (UTC)")
    return 1 if empty else 0


if __name__ == "__main__":
    sys.exit(main())
