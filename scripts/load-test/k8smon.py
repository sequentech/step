#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Server-side metrics of a load test on Kubernetes, collected with kubectl alone.

  check       what this kubectl can see: pods, metrics-server, HPAs, events, nodes, Prometheus
  preflight   is the cluster ready for a run: pods, images, OOM kills, log queue, volumes, HPAs
  record      sample the namespace every --every s until Ctrl-C (or --duration), print a line every
              --report-every s, then export the recorded window from Prometheus
  prom        export a past window from Prometheus (another window, or extra --query)
  export-csv  turn the JSONL files into CSV
  combine     join loadtest.py metrics with a recording: per-pod rates, CPU cost per vote and login

Read-only: it runs `kubectl get`, `get --watch`, `logs -f` and `port-forward`, nothing else. Needs
kubectl on PATH, logged in to the cluster (--context picks one); standard library only.

Files (in --out, default ./k8s-metrics):
  <stamp>-k8s.jsonl   run (config, workload specs, HPAs), sample (pods, workloads, HPAs, nodes, every
                      --every s), pod (created / scheduled / ready / gone), event (namespace events:
                      scaling, scheduling, OOM, probes), log_sample (numbers parsed from the followed
                      logs per --every bucket: harvest cast time / phases / failures, hasura requests and
                      execution time per role, 4xx/5xx, warnings/errors), summary
  <stamp>-logs.log    raw log lines, `<time> <pod> | <line>`: warnings, errors and failed requests
                      (--save-logs all: every line, gzipped)
  <stamp>-prom.jsonl  prom_run, prom (one series of a query over the window), prom_metric_names

Every record has `ts` (UTC ISO) and `epoch`, as loadtest.py's metrics do, so the two join on time.
Keep the load-test client and this machine NTP-synced, or pass `combine --offset`.

Progress line: `<workload> <ready>r <cores>c <cpu % of requests>` (what the HPA scales on), then
`→N` when the HPA wants N pods, `max` when it is at its maximum. A `logs` line follows with the
server-side numbers since the last one (casts/s and p95 per harvest, requests/s and p95 per role).

Example, next to a load test:
  k8smon.py check -n my-apps
  k8smon.py preflight -n my-apps
  k8smon.py record -n my-apps --label "saml c=300"
  k8smon.py combine --k8s k8s-metrics/<stamp>-k8s.jsonl --prom k8s-metrics/<stamp>-prom.jsonl <loadtest metrics.jsonl>
"""
import argparse
import bisect
import codecs
import csv
import gzip
import json
import math
import os
import re
import select
import signal
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
from pathlib import Path

PROM_SVC_SKIP = ("alertmanager", "node-exporter", "operator", "kube-state", "pushgateway", "blackbox", "adapter")
MAX_PROM_POINTS = 11000

# name, PromQL ($NS = namespace), how per-pod series add up to a workload in `combine`
PROM_QUERIES = [
    ("pod_cpu_cores", 'sum by (pod) (rate(container_cpu_usage_seconds_total{namespace="$NS",container!="",container!="POD"}[1m]))', "sum"),
    ("pod_mem_working_set_mib", 'sum by (pod) (container_memory_working_set_bytes{namespace="$NS",container!="",container!="POD"}) / 1048576', "sum"),
    ("pod_cpu_throttled_ratio", 'sum by (pod) (rate(container_cpu_cfs_throttled_periods_total{namespace="$NS",container!=""}[1m])) / sum by (pod) (rate(container_cpu_cfs_periods_total{namespace="$NS",container!=""}[1m]))', "max"),
    ("pod_net_rx_mbps", 'sum by (pod) (rate(container_network_receive_bytes_total{namespace="$NS"}[1m])) * 8 / 1e6', "sum"),
    ("pod_net_tx_mbps", 'sum by (pod) (rate(container_network_transmit_bytes_total{namespace="$NS"}[1m])) * 8 / 1e6', "sum"),
    ("pod_restarts", 'sum by (pod) (increase(kube_pod_container_status_restarts_total{namespace="$NS"}[2m]))', "sum"),
    ("pods_pending", 'sum(kube_pod_status_phase{namespace="$NS",phase="Pending"})', None),
    ("deployment_replicas_available", 'kube_deployment_status_replicas_available{namespace="$NS"}', None),
    ("statefulset_replicas_ready", 'kube_statefulset_status_replicas_ready{namespace="$NS"}', None),
    ("hpa_desired_replicas", 'kube_horizontalpodautoscaler_status_desired_replicas{namespace="$NS"}', None),
    ("node_count", "count(kube_node_info)", None),
    ("gateway_rps", 'sum by (envoy_cluster_name) (rate(envoy_cluster_upstream_rq_total{envoy_cluster_name=~"httproute/$NS/.*"}[1m]))', None),
    ("gateway_5xx_rps", 'sum by (envoy_cluster_name) (rate(envoy_cluster_upstream_rq_xx{envoy_response_code_class="5",envoy_cluster_name=~"httproute/$NS/.*"}[1m]))', None),
    ("gateway_p50_ms", 'histogram_quantile(0.5, sum by (le, envoy_cluster_name) (rate(envoy_cluster_upstream_rq_time_bucket{envoy_cluster_name=~"httproute/$NS/.*"}[1m])))', None),
    ("gateway_p95_ms", 'histogram_quantile(0.95, sum by (le, envoy_cluster_name) (rate(envoy_cluster_upstream_rq_time_bucket{envoy_cluster_name=~"httproute/$NS/.*"}[1m])))', None),
    ("gateway_active_requests", 'sum by (envoy_cluster_name) (envoy_cluster_upstream_rq_active{envoy_cluster_name=~"httproute/$NS/.*"})', None),
    ("http_server_rps", 'sum by (pod) (rate(http_server_requests_seconds_count{namespace="$NS"}[1m]))', "sum"),
    ("http_server_mean_ms", '1000 * sum by (pod) (rate(http_server_requests_seconds_sum{namespace="$NS"}[1m])) / sum by (pod) (rate(http_server_requests_seconds_count{namespace="$NS"}[1m]))', "max"),
    ("db_pool_active", 'sum by (pod) (agroal_active_count{namespace="$NS"})', "sum"),
    ("db_pool_awaiting", 'sum by (pod) (agroal_awaiting_count{namespace="$NS"})', "sum"),
    ("jvm_heap_used_mib", 'sum by (pod) (jvm_memory_used_bytes{namespace="$NS",area="heap"}) / 1048576', "sum"),
    ("jvm_gc_pause_ratio", 'sum by (pod) (rate(jvm_gc_pause_seconds_sum{namespace="$NS"}[1m]))', "max"),
    ("http_server_active_requests", 'sum by (pod) (http_server_active_requests{namespace="$NS"})', "sum"),
    ("worker_pool_queue", 'sum by (pod) (worker_pool_queue_size{namespace="$NS"})', "sum"),
    ("keycloak_cache_entries", 'max by (cache) (vendor_statistics_approximate_entries_unique{namespace="$NS",cache=~"sessions|clientSessions|authenticationSessions|offlineSessions|loginFailures|users|realms"})', None),
    ("rabbitmq_queue_ready", 'sum by (queue, vhost) (rabbitmq_queue_messages_ready)', None),
    ("rabbitmq_queue_unacked", 'sum by (queue, vhost) (rabbitmq_queue_messages_unacked)', None),
    ("rabbitmq_dead_lettered", "sum(rabbitmq_global_messages_dead_lettered_delivery_limit_total)", None),
    ("volume_used_gib", 'max by (persistentvolumeclaim) (kubelet_volume_stats_used_bytes{namespace="$NS"}) / 1073741824', None),
    ("volume_capacity_gib", 'max by (persistentvolumeclaim) (kubelet_volume_stats_capacity_bytes{namespace="$NS"}) / 1073741824', None),
    ("gateway_proxy_cpu_cores", 'sum by (pod) (rate(container_cpu_usage_seconds_total{namespace="envoy-gateway-system",container!="",container!="POD"}[1m]))', None),
    ("pod_fs_usage_mib", 'sum by (pod) (container_fs_usage_bytes{namespace="$NS",container!=""}) / 1048576', "max"),
    ("node_cpu_cores", 'sum by (node) (rate(container_cpu_usage_seconds_total{id="/"}[1m]))', None),
    ("node_mem_working_set_mib", 'sum by (node) (container_memory_working_set_bytes{id="/"}) / 1048576', None),
    ("node_allocatable_cpu", 'sum by (node) (kube_node_status_allocatable{resource="cpu"})', None),
]

# Read live by `record` when metrics-server or the node list is forbidden. cAdvisor is scraped every 30s,
# so a rate needs a 1m window: the CPU of a sample is the average of the minute before it.
LIVE_QUERIES = {
    "pod_cpu": 'sum by (pod) (rate(container_cpu_usage_seconds_total{namespace="$NS",container!="",container!="POD"}[1m]))',
    "pod_mem": 'sum by (pod) (container_memory_working_set_bytes{namespace="$NS",container!="",container!="POD"})',
    "pod_fs": 'sum by (pod) (container_fs_usage_bytes{namespace="$NS",container!=""})',
    "node_cpu": 'sum by (node) (rate(container_cpu_usage_seconds_total{id="/"}[1m]))',
    "node_mem": 'sum by (node) (container_memory_working_set_bytes{id="/"})',
}
LIVE_NODE_QUERIES = {
    "node_alloc": 'kube_node_status_allocatable{resource=~"cpu|memory"}',
    "node_created": "kube_node_created",
    "node_labels": "kube_node_labels",
}
PROM_RATE_WINDOW_S = 60


class Fail(Exception):
    def __init__(self, message, hint=None):
        super().__init__(message)
        self.hint = hint


class KubeError(Exception):
    pass


def fail(message, hint=None):
    raise Fail(message, hint)


def log(*parts):
    print(time.strftime("%H:%M:%S"), *parts, flush=True)


def iso(t=None):
    t = time.time() if t is None else t
    return datetime.fromtimestamp(t, timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")


def parse_time(value):
    if value in (None, ""):
        return None
    if isinstance(value, (int, float)):
        return float(value)
    try:
        return float(value)
    except ValueError:
        pass
    text = value.strip().replace("Z", "+00:00")
    match = re.match(r"(.*T\d\d:\d\d:\d\d)(\.\d+)?(.*)$", text)
    if match:
        frac = (match.group(2) or "")[:7].ljust(7, "0") if match.group(2) else ""
        text = match.group(1) + frac + match.group(3)
    try:
        moment = datetime.fromisoformat(text)
    except ValueError:
        return None
    if moment.tzinfo is None:
        moment = moment.replace(tzinfo=timezone.utc)
    return moment.timestamp()


def parse_duration(text):
    match = re.fullmatch(r"(\d+(?:\.\d+)?)([smhd]?)", text.strip())
    if not match:
        raise argparse.ArgumentTypeError(f"not a duration: {text} (e.g. 90s, 45m, 2h)")
    return float(match.group(1)) * {"": 1, "s": 1, "m": 60, "h": 3600, "d": 86400}[match.group(2)]


def cpu_m(quantity):
    if not quantity:
        return 0.0
    for suffix, factor in (("n", 1e-6), ("u", 1e-3), ("m", 1.0)):
        if quantity.endswith(suffix):
            return float(quantity[:-1]) * factor
    return float(quantity) * 1000


MEM_SUFFIXES = (("Ki", 1 / 1024), ("Mi", 1.0), ("Gi", 1024.0), ("Ti", 1024.0 ** 2),
                ("k", 1e3 / 2 ** 20), ("K", 1e3 / 2 ** 20), ("M", 1e6 / 2 ** 20), ("G", 1e9 / 2 ** 20),
                ("T", 1e12 / 2 ** 20))


def mem_mib(quantity):
    if not quantity:
        return 0.0
    for suffix, factor in MEM_SUFFIXES:
        if quantity.endswith(suffix):
            return float(quantity[:-len(suffix)]) * factor
    return float(quantity) / 2 ** 20


def quantity(value):
    if value in (None, ""):
        return None
    try:
        return round(cpu_m(value) / 1000, 4) if value.endswith(("n", "u", "m")) else round(mem_mib(value) * 2 ** 20, 4)
    except (ValueError, AttributeError):
        return None


def first_line(data):
    text = data.decode("utf-8", "replace").strip() if isinstance(data, bytes) else str(data).strip()
    return text.splitlines()[0][:300] if text else "no output"


def read_jsonl(path):
    records = []
    with open(path) as f:
        for line in f:
            line = line.strip()
            if line:
                try:
                    records.append(json.loads(line))
                except ValueError:
                    pass
    return records


def clean_float(value):
    try:
        number = float(value)
    except (TypeError, ValueError):
        return None
    return None if math.isnan(number) or math.isinf(number) else round(number, 6)


# ================================================================ kubectl

class Kube:
    def __init__(self, context, namespace):
        self.base = ["kubectl"] + (["--context", context] if context else [])
        self.ns = namespace

    def run(self, args, timeout=30):
        try:
            done = subprocess.run(self.base + args, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout)
        except FileNotFoundError:
            fail("kubectl not found on PATH", "install kubectl and log in to the cluster first")
        except subprocess.TimeoutExpired:
            raise KubeError(f"kubectl {' '.join(args[:3])} timed out after {timeout:.0f}s")
        if done.returncode:
            raise KubeError(first_line(done.stderr))
        return done.stdout

    def get_json(self, args, timeout=30):
        return json.loads(self.run(args + ["-o", "json"], timeout))

    def raw(self, path, timeout=30):
        return json.loads(self.run(["get", "--raw", path], timeout))

    def can_i(self, verb, resource, namespace=None):
        args = ["auth", "can-i", verb, resource] + (["-n", namespace] if namespace else [])
        try:
            return self.run(args, 15).strip() == b"yes"
        except KubeError:
            return False


def current_context(kube):
    try:
        return kube.run(["config", "current-context"], 10).decode().strip()
    except KubeError:
        return None


def context_namespace(context):
    args = ["kubectl"] + (["--context", context] if context else []) + \
        ["config", "view", "--minify", "-o", "jsonpath={..namespace}"]
    try:
        return subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=10).stdout.decode().strip()
    except (OSError, subprocess.TimeoutExpired):
        return ""


def server_version(kube):
    try:
        return kube.get_json(["version"], 15).get("serverVersion", {}).get("gitVersion")
    except (KubeError, ValueError):
        return None


def workload_of(pod):
    meta = pod["metadata"]
    for owner in meta.get("ownerReferences") or []:
        name = owner.get("name", "")
        if owner.get("kind") == "ReplicaSet":
            pod_hash = (meta.get("labels") or {}).get("pod-template-hash")
            if pod_hash and name.endswith("-" + pod_hash):
                return name[:-len(pod_hash) - 1]
            return re.sub(r"-[a-z0-9]{8,10}$", "", name)
        if owner.get("kind") == "Job":
            return re.sub(r"-\d{7,}$", "", name)
        return name
    return meta["name"]


def workload_of_name(name, known):
    if name in known:
        return known[name]
    stripped = re.sub(r"-[a-z0-9]{8,10}-[a-z0-9]{5}$", "", name)
    return re.sub(r"-\d+$", "", stripped) if stripped == name else stripped


def condition_time(pod, kind):
    for c in (pod.get("status") or {}).get("conditions") or []:
        if c.get("type") == kind and c.get("status") == "True":
            return c.get("lastTransitionTime")
    return None


def pod_requests(pod):
    cpu = mem = 0.0
    for c in pod["spec"].get("containers") or []:
        req = (c.get("resources") or {}).get("requests") or {}
        cpu += cpu_m(req.get("cpu"))
        mem += mem_mib(req.get("memory"))
    return cpu, mem


HPA_BODY = {"Resource": "resource", "Pods": "pods", "Object": "object", "External": "external",
            "ContainerResource": "containerResource"}


def hpa_metrics(spec_metrics, current_metrics):
    def name_of(m):
        body = m.get(HPA_BODY.get(m.get("type"), ""), {}) or {}
        return body.get("name") or (body.get("metric") or {}).get("name") or m.get("type", "?").lower()

    def value_of(m, part):
        body = m.get(HPA_BODY.get(m.get("type"), ""), {}) or {}
        v = body.get(part) or {}
        if v.get("averageUtilization") is not None:
            return v["averageUtilization"], "%"
        raw = v.get("averageValue") or v.get("value")
        return quantity(raw), ""

    current = {name_of(m): value_of(m, "current")[0] for m in current_metrics or []}
    out = []
    for m in spec_metrics or []:
        target, unit = value_of(m, "target")
        out.append({"metric": name_of(m), "current": current.get(name_of(m)), "target": target, "unit": unit})
    return out


def hpa_entry(h):
    spec, status = h.get("spec", {}), h.get("status", {}) or {}
    return {"name": h["metadata"]["name"], "target": spec.get("scaleTargetRef", {}).get("name"),
            "target_kind": spec.get("scaleTargetRef", {}).get("kind"), "min": spec.get("minReplicas", 1),
            "max": spec.get("maxReplicas"), "current": status.get("currentReplicas"),
            "desired": status.get("desiredReplicas"), "last_scale": status.get("lastScaleTime"),
            "metrics": hpa_metrics(spec.get("metrics"), status.get("currentMetrics"))}


def workload_specs(kube):
    items = kube.get_json(["get", "deployments,statefulsets", "-n", kube.ns])["items"]
    out = []
    for w in items:
        spec = w.get("spec", {})
        containers = spec.get("template", {}).get("spec", {}).get("containers") or []
        out.append({"kind": w.get("kind"), "name": w["metadata"]["name"], "replicas": spec.get("replicas"),
                    "containers": [{"name": c.get("name"), "image": c.get("image"),
                                    "requests": (c.get("resources") or {}).get("requests"),
                                    "limits": (c.get("resources") or {}).get("limits")} for c in containers]})
    return out


def node_entry(node, usage):
    labels = node["metadata"].get("labels") or {}
    alloc = node.get("status", {}).get("allocatable") or {}
    entry = {"node": node["metadata"]["name"], "instance_type": labels.get("node.kubernetes.io/instance-type"),
             "capacity_type": labels.get("karpenter.sh/capacity-type") or labels.get("eks.amazonaws.com/capacityType"),
             "pool": labels.get("karpenter.sh/nodepool") or labels.get("eks.amazonaws.com/nodegroup"),
             "zone": labels.get("topology.kubernetes.io/zone"), "created": node["metadata"].get("creationTimestamp"),
             "alloc_cpu_m": round(cpu_m(alloc.get("cpu")), 1), "alloc_mem_mib": round(mem_mib(alloc.get("memory")), 1)}
    if node["metadata"]["name"] in usage:
        entry["cpu_m"], entry["mem_mib"] = usage[node["metadata"]["name"]]
    return entry


def prom_values(result, label, scale=1.0):
    out = {}
    for r in result or []:
        key, value = (r.get("metric") or {}).get(label), clean_float((r.get("value") or [None, None])[1])
        if key and value is not None:
            out[key] = out.get(key, 0.0) + value * scale
    return out


def prom_nodes(prom, usage):
    """Node entries from kube-state-metrics, for when the node list is forbidden."""
    nodes = {}

    def entry(name):
        return nodes.setdefault(name, {"node": name, "instance_type": None, "capacity_type": None, "pool": None,
                                       "zone": None, "created": None, "alloc_cpu_m": None, "alloc_mem_mib": None})

    for r in prom.get("node_alloc") or []:
        m, v = r.get("metric") or {}, clean_float((r.get("value") or [None, None])[1])
        if m.get("node") and v is not None:
            if m.get("resource") == "cpu":
                entry(m["node"])["alloc_cpu_m"] = round(v * 1000, 1)
            elif m.get("resource") == "memory":
                entry(m["node"])["alloc_mem_mib"] = round(v / 2 ** 20, 1)
    for r in prom.get("node_created") or []:
        m, v = r.get("metric") or {}, clean_float((r.get("value") or [None, None])[1])
        if m.get("node") and v:
            entry(m["node"])["created"] = iso(v)
    for r in prom.get("node_labels") or []:
        m = r.get("metric") or {}
        if m.get("node"):
            e = entry(m["node"])
            e["instance_type"] = m.get("label_node_kubernetes_io_instance_type") or e["instance_type"]
            e["capacity_type"] = m.get("label_karpenter_sh_capacity_type") or e["capacity_type"]
            e["pool"] = m.get("label_karpenter_sh_nodepool") or e["pool"]
            e["zone"] = m.get("label_topology_kubernetes_io_zone") or e["zone"]
    for name, e in nodes.items():
        if name in usage:
            e["cpu_m"], e["mem_mib"] = usage[name]
    return sorted(nodes.values(), key=lambda e: e["node"])


# ================================================================ events

class EventWatch(threading.Thread):
    """`kubectl get events --watch-only` for the namespace; each event goes to `sink`."""

    def __init__(self, kube, sink):
        super().__init__(daemon=True)
        self.kube, self.sink = kube, sink
        self.halt = threading.Event()
        self.proc = None
        self.error = None

    def run(self):
        while not self.halt.is_set():
            try:
                self.proc = subprocess.Popen(self.kube.base + ["get", "events", "-n", self.kube.ns, "--watch-only",
                                                               "-o", "json"],
                                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
            except OSError as e:
                self.error = str(e)
                return
            if self.halt.is_set():
                self.proc.terminate()
                return
            self.read(self.proc)
            err = self.proc.stderr.read() if self.proc.stderr else b""
            self.proc.wait()
            if self.proc.returncode and not self.halt.is_set():
                self.error = first_line(err)
                if b"forbidden" in err.lower():
                    return
            self.halt.wait(2)

    def read(self, proc):
        decoder, text = json.JSONDecoder(), codecs.getincrementaldecoder("utf-8")("replace")
        buf = ""
        fd = proc.stdout.fileno()
        while True:
            chunk = os.read(fd, 65536)
            if not chunk:
                return
            buf += text.decode(chunk)
            while True:
                buf = buf.lstrip()
                if not buf:
                    break
                try:
                    obj, end = decoder.raw_decode(buf)
                except ValueError:
                    break
                buf = buf[end:]
                if isinstance(obj, dict) and obj.get("kind") == "Event":
                    self.sink(event_record(obj))

    def stop(self):
        self.halt.set()
        for _ in range(2):
            if self.proc and self.proc.poll() is None:
                self.proc.terminate()
            self.join(2)


def event_record(ev):
    obj = ev.get("involvedObject") or ev.get("regarding") or {}
    now = time.time()
    return {"type": "event", "ts": iso(now), "epoch": round(now, 3),
            "at": ev.get("lastTimestamp") or ev.get("eventTime") or ev.get("metadata", {}).get("creationTimestamp"),
            "level": ev.get("type"), "reason": ev.get("reason"), "object": f"{obj.get('kind')}/{obj.get('name')}",
            "count": ev.get("count"), "message": (ev.get("message") or ev.get("note") or "")[:500]}


# ================================================================ logs

LOG_STEP = math.log(1.04)
LEVEL_RE = re.compile(r"\b(TRACE|DEBUG|INFO|WARN|WARNING|ERROR|FATAL|SEVERE|PANIC)\b")
UUID_RE = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}", re.I)
NUMBER_RE = re.compile(r"\d{3,}")
HARVEST_TOOK = re.compile(r"insert-cast-vote took (\d+) ms to complete (?:and succeeded|but failed with error=(\w+))")
PHASE_RE = re.compile(r'phase="?(\w+)"?')
DURATION_US_RE = re.compile(r"duration_us=(\d+)")
KC_ERROR_RE = re.compile(r'\berror="?([a-z_]+)"?')
RAW_CAP_PER_MINUTE = 120


def hist_add(hist, ms):
    hist[int(math.floor(math.log(max(ms, 0.001)) / LOG_STEP))] += 1


def hist_quantiles(hist):
    items = sorted((int(i), n) for i, n in hist.items())
    total = sum(n for _, n in items)
    if not total:
        return None
    out = {"n": total}
    for name, frac in (("p50", .5), ("p95", .95), ("p99", .99)):
        seen = 0
        for i, n in items:
            seen += n
            if seen >= frac * total:
                out[name] = round(math.exp((i + 0.5) * LOG_STEP), 1)
                break
    out["max"] = round(math.exp((items[-1][0] + 1) * LOG_STEP), 1)
    return out


def line_level(line):
    match = LEVEL_RE.search(line, 0, 200)
    if not match:
        return None
    return "WARN" if match.group(1) == "WARNING" else match.group(1)


def error_key(line):
    match = LEVEL_RE.search(line, 0, 200)
    text = line[match.start():] if match else line
    return NUMBER_RE.sub("<n>", UUID_RE.sub("<id>", text)).strip()[:160]


def parse_generic(line):
    level = line_level(line)
    return level, level in ("WARN", "ERROR", "FATAL", "SEVERE", "PANIC") or "panicked" in line, []


def parse_hasura(line):
    start = line.find("{")
    try:
        doc = json.loads(line[start:]) if start >= 0 else None
    except ValueError:
        doc = None
    if not isinstance(doc, dict):
        return parse_generic(line)
    level = str(doc.get("level") or "info").upper()
    keep, ops = level not in ("INFO", "DEBUG"), []
    if doc.get("type") == "http-log":
        detail = doc.get("detail") or {}
        http, op = detail.get("http_info") or {}, detail.get("operation") or {}
        status = http.get("status") or 0
        if op.get("request_mode") == "non-graphql" and http.get("url") != "/v1/graphql":
            ops.append(("count", "hasura_other_requests"))
        else:
            role = (op.get("user_vars") or {}).get("x-hasura-role") or "anonymous"
            ops.append(("count", f"hasura_requests:{role}"))
            if op.get("query_execution_time") is not None:
                ops.append(("observe", f"hasura_exec_ms:{role}", float(op["query_execution_time"]) * 1000))
            if op.get("error"):
                code = op["error"].get("code") if isinstance(op["error"], dict) else None
                ops.append(("count", f"hasura_errors:{code or 'error'}"))
                keep = True
        if status >= 500:
            ops.append(("count", "hasura_5xx"))
            keep = True
        elif status >= 400:
            ops.append(("count", "hasura_4xx"))
            keep = True
    return level, keep, ops


def parse_harvest(line):
    level, keep, ops = parse_generic(line)
    if "insert-cast-vote took" in line:
        match = HARVEST_TOOK.search(line)
        if match:
            ops.append(("observe", "cast_took_ms", float(match.group(1))))
            if match.group(2):
                ops += [("count", "casts_failed"), ("count", f"casts_failed:{match.group(2)}")]
                keep = True
            else:
                ops.append(("count", "casts_ok"))
    elif "cast-vote route" in line:
        phase, duration = PHASE_RE.search(line), DURATION_US_RE.search(line)
        if phase and duration:
            ops.append(("observe", f"cast_{phase.group(1)}_ms", int(duration.group(1)) / 1000))
    return level, keep, ops


def parse_keycloak(line):
    level, keep, ops = parse_generic(line)
    if keep:
        match = KC_ERROR_RE.search(line)
        if match:
            ops.append(("count", f"keycloak_errors:{match.group(1)}"))
    return level, keep, ops


def parser_for(workload):
    name = workload.lower()
    for key, parser in (("hasura", parse_hasura), ("harvest", parse_harvest), ("keycloak", parse_keycloak)):
        if key in name:
            return parser
    return parse_generic


def new_stats():
    return {"lines": 0, "bytes": 0, "pods": set(), "levels": Counter(), "counts": Counter(), "hists": {},
            "errors": Counter()}


class LogFollower(threading.Thread):
    """`kubectl logs -f --timestamps` for one pod's container."""

    def __init__(self, kube, pod, container, workload, since, skip_until, sink):
        super().__init__(daemon=True)
        self.kube, self.pod, self.container, self.workload = kube, pod, container, workload
        self.since, self.skip_until, self.sink = since, skip_until, sink
        self.proc = None
        self.error = None
        self.last_t = skip_until

    def run(self):
        args = ["logs", "-f", "--timestamps", f"--since-time={iso(self.since)}", "-n", self.kube.ns,
                f"pod/{self.pod}"] + (["-c", self.container] if self.container else [])
        try:
            self.proc = subprocess.Popen(self.kube.base + args, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                         start_new_session=True)
        except OSError as e:
            self.error = str(e)
            return
        for raw in self.proc.stdout:
            text = raw.decode("utf-8", "replace").rstrip("\r\n")
            stamp, _, line = text.partition(" ")
            t = parse_time(stamp) if stamp[:2] == "20" else None
            if t is None:
                t, line = time.time(), text
            if self.skip_until and t <= self.skip_until:
                continue
            self.last_t = t
            self.sink(self.workload, self.pod, t, line)
        self.proc.wait()
        if self.proc.returncode:
            self.error = first_line(self.proc.stderr.read())

    def stop(self):
        if self.proc and self.proc.poll() is None:
            self.proc.terminate()


class LogBook:
    """Follows the pods of the chosen workloads, parses their lines into numbers per --every bucket, and
    writes the raw lines (warnings and errors, or all) to a file of their own."""

    def __init__(self, cfg, kube, start, raw_path):
        self.cfg, self.kube, self.start, self.every = cfg, kube, start, cfg.every
        self.lock = threading.Lock()
        self.buckets, self.report, self.followers = {}, {}, {}
        self.kept = Counter()
        self.totals = Counter()
        self.disabled = None
        self.raw_path = raw_path
        self.raw = gzip.open(raw_path, "wt") if str(raw_path).endswith(".gz") else open(raw_path, "w", buffering=1)

    def wanted(self, workload):
        return matches(workload, self.cfg.log_workloads)

    def sync(self, pods):
        if self.disabled:
            return
        for p in pods:
            workload = workload_of(p)
            if not self.wanted(workload):
                continue
            name = p["metadata"]["name"]
            statuses = (p.get("status") or {}).get("containerStatuses") or []
            containers = p["spec"].get("containers") or []
            container = containers[0]["name"] if containers else None
            running = any("running" in (s.get("state") or {}) for s in statuses if s.get("name") in (container, None))
            old = self.followers.get(name)
            if not running or (old and old.is_alive()):
                continue
            if old and old.error and "forbidden" in old.error.lower():
                self.disabled = old.error
                log(f"note: logs: {old.error}; log numbers off (needs `get pods/log`)")
                return
            since = max(self.start, old.last_t or self.start) if old else self.start
            follower = LogFollower(self.kube, name, container, workload, since, old.last_t if old else None, self.add)
            self.followers[name] = follower
            follower.start()

    def add(self, workload, pod, t, line):
        level, keep, ops = parser_for(workload)(line)
        mode = self.cfg.save_logs
        k = int((t - self.start) // self.every)
        with self.lock:
            targets = (self.buckets.setdefault((workload, k), new_stats()), self.report.setdefault(workload, new_stats()))
            for s in targets:
                s["lines"] += 1
                s["bytes"] += len(line) + 1
                s["pods"].add(pod)
                if level:
                    s["levels"][level] += 1
                for op in ops:
                    if op[0] == "count":
                        s["counts"][op[1]] += 1
                    else:
                        hist_add(s["hists"].setdefault(op[1], Counter()), op[2])
                if keep:
                    s["errors"][error_key(line)] += 1
            self.totals["lines"] += 1
            if mode == "all" or (mode == "errors" and keep):
                minute = (workload, int(t // 60))
                if mode == "all" or self.kept[minute] < RAW_CAP_PER_MINUTE:
                    self.kept[minute] += 1
                    self.raw.write(f"{iso(t)} {pod} | {line}\n")
                    self.totals["saved"] += 1
                else:
                    targets[0]["counts"]["log_lines_not_saved"] += 1
                    self.totals["not_saved"] += 1

    def flush(self, now, final=False):
        grace = self.every * 2
        out = []
        with self.lock:
            ready = [key for key in self.buckets if final or self.start + (key[1] + 1) * self.every <= now - grace]
            for key in sorted(ready, key=lambda kv: (kv[1], kv[0])):
                s = self.buckets.pop(key)
                begin = self.start + key[1] * self.every
                out.append({"type": "log_sample", "ts": iso(begin), "epoch": round(begin, 3),
                            "end": round(begin + self.every, 3), "workload": key[0], "pods": len(s["pods"]),
                            "lines": s["lines"], "bytes": s["bytes"], "levels": dict(s["levels"]),
                            "counts": dict(s["counts"]),
                            "hists": {h: {str(i): n for i, n in c.items()} for h, c in s["hists"].items()},
                            "errors": dict(s["errors"].most_common(10))})
        return out

    def report_line(self, span):
        with self.lock:
            report, self.report = self.report, {}
        parts = []
        for workload in sorted(report):
            s = report[workload]
            c, h = s["counts"], s["hists"]
            text = []
            took = hist_quantiles(h.get("cast_took_ms", {}))
            if took or c["casts_failed"]:
                text.append(f"casts {c['casts_ok'] / span:.1f}/s" + (f" p95 {took['p95']:.0f}ms" if took else "") +
                            (f" failed {c['casts_failed']}" if c["casts_failed"] else ""))
            for key in sorted(h):
                if key.startswith("hasura_exec_ms:"):
                    q, role = hist_quantiles(h[key]), key.split(":", 1)[1]
                    if q:
                        text.append(f"{role} {q['n'] / span:.1f}/s p95 {q['p95']:.0f}ms")
            if c["hasura_5xx"] or c["hasura_4xx"]:
                text.append(f"4xx {c['hasura_4xx']} 5xx {c['hasura_5xx']}")
            problems = s["levels"]["ERROR"] + s["levels"]["WARN"]
            if problems:
                text.append(f"{problems} warn/err")
            if text:
                parts.append(f"{workload}: " + ", ".join(text))
        return " | ".join(parts)

    def stop(self):
        for f in self.followers.values():
            f.stop()
        for f in self.followers.values():
            f.join(3)
        with self.lock:
            self.raw.close()


# ================================================================ Prometheus

class Prom:
    def __init__(self, kube, where, namespace):
        self.kube, self.where, self.namespace = kube, where, namespace
        self.url = self.proc = None

    def __enter__(self):
        if self.where.startswith(("http://", "https://")):
            self.url = self.where.rstrip("/")
            return self
        svc, port = self.service()
        self.proc = subprocess.Popen(self.kube.base + ["port-forward", "-n", self.namespace, f"svc/{svc}", f":{port}"],
                                     stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        deadline, seen = time.time() + 20, b""
        while time.time() < deadline:
            ready, _, _ = select.select([self.proc.stdout], [], [], 1)
            if self.proc.poll() is not None:
                break
            if ready:
                seen += os.read(self.proc.stdout.fileno(), 4096)
                match = re.search(rb"127\.0\.0\.1:(\d+)", seen)
                if match:
                    self.url = f"http://127.0.0.1:{int(match.group(1))}"
                    return self
        err = self.proc.stderr.read1(4096) if self.proc.poll() is not None else b"no answer in 20s"
        self.__exit__()
        fail(f"port-forward to {self.namespace}/svc/{svc} failed: {first_line(err)}",
             "check `kubectl auth can-i create pods/portforward -n " + self.namespace +
             "`, or pass --prometheus http://<reachable prometheus>")

    def __exit__(self, *exc):
        if self.proc and self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(5)
            except subprocess.TimeoutExpired:
                self.proc.kill()

    def reconnect(self):
        self.__exit__()
        self.url = self.proc = None
        self.__enter__()

    def instant(self, query):
        """One instant query; a dropped port-forward is reopened once."""
        try:
            return self.get("/api/v1/query", {"query": query})["result"]
        except KubeError:
            if self.where.startswith(("http://", "https://")):
                raise
            self.reconnect()
            return self.get("/api/v1/query", {"query": query})["result"]

    def service(self):
        try:
            items = self.kube.get_json(["get", "svc", "-n", self.namespace])["items"]
        except KubeError as e:
            fail(f"can't list services in {self.namespace}: {e}",
                 "pass --prometheus-namespace, or --prometheus http://<url>, or --prometheus off")
        ranked = []
        for s in items:
            name = s["metadata"]["name"]
            ports = s.get("spec", {}).get("ports") or []
            port = next((p["port"] for p in ports if p.get("port") == 9090 or p.get("name") in ("web", "http-web")), None)
            if port and "prometheus" in name and not any(x in name for x in PROM_SVC_SKIP):
                ranked.append((name != "prometheus-operated", name, port))
        if not ranked:
            fail(f"no Prometheus service in namespace {self.namespace}",
                 "pass --prometheus-namespace, or --prometheus http://<url>, or --prometheus off")
        _, name, port = min(ranked)
        return name, port

    def get(self, path, params):
        url = f"{self.url}{path}?{urllib.parse.urlencode(params, doseq=True)}"
        try:
            with urllib.request.urlopen(url, timeout=120) as r:
                body = json.loads(r.read())
        except urllib.error.HTTPError as e:
            try:
                body = json.loads(e.read())
            except ValueError:
                raise KubeError(f"HTTP {e.code}")
        except (urllib.error.URLError, OSError, ValueError) as e:
            raise KubeError(str(e))
        if body.get("status") != "success":
            raise KubeError(body.get("error") or "query failed")
        return body["data"]


def prom_queries(cfg):
    out = [(name, q.replace("$NS", cfg.namespace), agg) for name, q, agg in PROM_QUERIES]
    for item in cfg.query or []:
        name, sep, q = item.partition("=")
        if not sep or not name.strip() or not q.strip():
            fail(f"--query {item!r} is not NAME=PROMQL")
        out.append((name.strip(), q.strip().replace("$NS", cfg.namespace), None))
    return out


def prom_export(cfg, kube, start, end, path, label=None):
    step = cfg.prom_step
    if (end - start) / step > MAX_PROM_POINTS:
        step = math.ceil((end - start) / MAX_PROM_POINTS)
    queries = prom_queries(cfg)
    counts, errors = {}, {}
    with Prom(kube, cfg.prometheus, cfg.prometheus_namespace) as prom, open(path, "w") as f:
        source = prom.url if prom.proc is None else f"{cfg.prometheus_namespace} (port-forward)"
        f.write(json.dumps({"type": "prom_run", "ts": iso(), "epoch": round(time.time(), 3), "from": iso(start),
                            "to": iso(end), "from_epoch": start, "to_epoch": end, "step_s": step,
                            "namespace": cfg.namespace, "label": label, "prometheus": source,
                            "queries": {n: q for n, q, _ in queries},
                            "workload_sum": {n: a for n, _, a in queries if a}}) + "\n")
        for name, q, _ in queries:
            try:
                data = prom.get("/api/v1/query_range", {"query": q, "start": start, "end": end, "step": step})
            except KubeError as e:
                errors[name] = str(e)
                continue
            counts[name] = len(data.get("result") or [])
            for series in data.get("result") or []:
                values = [[float(t), clean_float(v)] for t, v in series.get("values") or []]
                f.write(json.dumps({"type": "prom", "query": name, "labels": series.get("metric") or {},
                                    "values": values}, separators=(",", ":")) + "\n")
        try:
            names = prom.get("/api/v1/label/__name__/values",
                             {"match[]": [f'{{namespace="{cfg.namespace}"}}',
                                          f'{{envoy_cluster_name=~"httproute/{cfg.namespace}/.*"}}'],
                              "start": start, "end": end})
            f.write(json.dumps({"type": "prom_metric_names", "names": names}) + "\n")
        except KubeError as e:
            errors["__name__"] = str(e)
    empty = sorted(n for n, c in counts.items() if not c)
    log(f"Prometheus: {sum(counts.values())} series from {len(counts)} queries -> {path}")
    if empty:
        log(f"  no data: {', '.join(empty)}")
    if errors:
        log(f"  failed: {'; '.join(f'{n}: {e}' for n, e in errors.items())}")
    return counts, errors


# ================================================================ record

class Recorder:
    def __init__(self, cfg, kube, path):
        self.cfg, self.kube = cfg, kube
        self.f = open(path, "a", buffering=1)
        self.lock = threading.Lock()
        self.pods = {}
        self.first = True
        self.errors_seen = set()
        self.events = Counter()
        self.warnings = 0
        self.prev_report = None
        self.prev_report_t = None
        self.peak = {}
        self.samples = 0
        self.node_range = [None, None]
        self.last = None
        self.logbook = None
        self.eph = {}
        self.eph_off = None
        self.eph_nodes = set()
        self.usage_source = "metrics-server"
        self.nodes_off = False
        self.prom = None
        self.prom_lock = threading.Lock()

    def write(self, record):
        line = json.dumps(record, separators=(",", ":")) + "\n"
        with self.lock:
            self.f.write(line)

    def on_event(self, record):
        self.write(record)
        with self.lock:
            self.events[record.get("reason") or "?"] += 1
            if record.get("level") == "Warning":
                self.warnings += 1

    def fetch(self):
        k = self.kube
        jobs = {"pods": lambda: k.get_json(["get", "pods", "-n", k.ns], self.timeout)["items"],
                "hpas": lambda: k.get_json(["get", "hpa", "-n", k.ns], self.timeout)["items"]}
        if self.usage_source == "metrics-server":
            jobs["pod_usage"] = lambda: k.raw(f"/apis/metrics.k8s.io/v1beta1/namespaces/{k.ns}/pods", self.timeout)["items"]
            jobs["node_usage"] = lambda: k.raw("/apis/metrics.k8s.io/v1beta1/nodes", self.timeout)["items"]
        if self.prom:
            jobs["prom"] = self.prom_fetch
        if not self.nodes_off:
            jobs["nodes"] = lambda: k.get_json(["get", "nodes"], self.timeout)["items"]
        if self.eph_nodes and not self.eph_off and (self.samples - 1) % max(1, round(60 / self.cfg.every)) == 0:
            jobs["ephemeral"] = self.fetch_ephemeral
        results, errors = {}, {}
        with ThreadPoolExecutor(len(jobs)) as pool:
            futures = {name: pool.submit(job) for name, job in jobs.items()}
            for name, fut in futures.items():
                try:
                    results[name] = fut.result()
                except (KubeError, ValueError, KeyError) as e:
                    errors[name] = str(e)
                    results[name] = None
        return results, errors

    def prom_fetch(self):
        queries = dict(LIVE_QUERIES, **(LIVE_NODE_QUERIES if self.nodes_off else {}))
        with self.prom_lock:
            return {name: self.prom.instant(q.replace("$NS", self.kube.ns)) for name, q in queries.items()}

    def fetch_ephemeral(self):
        """Pod disk use (logs, /tmp, writable layer) from the kubelets: what eviction is decided on."""
        def one(node):
            return self.kube.raw(f"/api/v1/nodes/{node}/proxy/stats/summary", self.timeout)

        with ThreadPoolExecutor(min(8, len(self.eph_nodes))) as pool:
            summaries = list(pool.map(one, sorted(self.eph_nodes)))
        found = {}
        for summary in summaries:
            for p in summary.get("pods") or []:
                ref = p.get("podRef") or {}
                used = (p.get("ephemeral-storage") or {}).get("usedBytes")
                if ref.get("namespace") == self.kube.ns and used is not None:
                    found[ref.get("name")] = round(used / 2 ** 20, 1)
        return found

    @property
    def timeout(self):
        return max(10.0, self.cfg.every * 0.9)

    def sample(self):
        now = time.time()
        got, errors = self.fetch()
        for name, err in errors.items():
            if (name, err) not in self.errors_seen:
                self.errors_seen.add((name, err))
                log(f"note: {name}: {err}" + ("; pod disk use off (needs `get nodes/proxy`)"
                                             if name == "ephemeral" else ""))
        if "ephemeral" in errors and "forbidden" in errors["ephemeral"].lower():
            self.eph_off = errors["ephemeral"]
        if got.get("ephemeral"):
            self.eph = got["ephemeral"]
        if got["pods"] is not None and self.logbook:
            self.logbook.sync(got["pods"])
        if "nodes" in errors and "forbidden" in errors["nodes"].lower():
            self.nodes_off = True
        prom = got.get("prom") or {}
        if prom.get("pod_fs"):
            self.eph.update(prom_values(prom["pod_fs"], "pod", 1 / 2 ** 20))
        usage, usage_at, windows = {}, [], []
        if self.usage_source == "prometheus" and got.get("prom") is not None:
            cpu, mem = prom_values(prom.get("pod_cpu"), "pod", 1000), prom_values(prom.get("pod_mem"), "pod", 1 / 2 ** 20)
            usage = {pod: (round(cpu.get(pod, 0.0), 1), round(mem.get(pod, 0.0), 1)) for pod in set(cpu) | set(mem)}
            usage_at, windows = [now], [PROM_RATE_WINDOW_S]
        for u in got.get("pod_usage") or []:
            cpu = sum(cpu_m(c.get("usage", {}).get("cpu")) for c in u.get("containers") or [])
            mem = sum(mem_mib(c.get("usage", {}).get("memory")) for c in u.get("containers") or [])
            usage[u["metadata"]["name"]] = (round(cpu, 1), round(mem, 1))
            ts = parse_time(u.get("timestamp"))
            if ts:
                usage_at.append(ts)
            try:
                windows.append(parse_duration(str(u.get("window", "")).rstrip("s") + "s"))
            except argparse.ArgumentTypeError:
                pass
        hpas = [hpa_entry(h) for h in got["hpas"] or []]
        by_target = {h["target"]: h for h in hpas}
        pods, workloads, node_pods = [], {}, Counter()
        if got["pods"] is not None:
            for p in got["pods"]:
                pods.append(self.pod_entry(p, usage, now))
            self.track_lifecycle(got["pods"], now)
        for p in pods:
            w = workloads.setdefault(p["workload"], {"pods": 0, "ready": 0, "pending": 0, "terminating": 0,
                                                     "restarts": 0, "cpu_m": 0.0, "mem_mib": 0.0,
                                                     "req_cpu_m": 0.0, "req_mem_mib": 0.0, "measured": 0})
            w["pods"] += 1
            w["ready"] += p["ready"]
            w["pending"] += p["phase"] == "Pending"
            w["terminating"] += p["terminating"]
            w["restarts"] += p["restarts"]
            if p["node"]:
                node_pods[p["node"]] += 1
            if p["pod"] in self.eph:
                p["eph_mib"] = self.eph[p["pod"]]
                w["eph_mib_max"] = max(w.get("eph_mib_max", 0), p["eph_mib"])
            if "cpu_m" in p:
                w["measured"] += 1
                w["cpu_m"] += p["cpu_m"]
                w["mem_mib"] += p["mem_mib"]
                w["req_cpu_m"] += p["req_cpu_m"]
                w["req_mem_mib"] += p["req_mem_mib"]
        for name, w in workloads.items():
            w["cpu_m"], w["mem_mib"] = round(w["cpu_m"], 1), round(w["mem_mib"], 1)
            w["cpu_pct_req"] = round(100 * w["cpu_m"] / w["req_cpu_m"], 1) if w["req_cpu_m"] else None
            w["mem_pct_req"] = round(100 * w["mem_mib"] / w["req_mem_mib"], 1) if w["req_mem_mib"] else None
            if name in by_target:
                h = by_target[name]
                w["hpa"] = {k: h[k] for k in ("min", "max", "current", "desired")}
        node_usage = {}
        for u in got.get("node_usage") or []:
            node_usage[u["metadata"]["name"]] = (round(cpu_m(u.get("usage", {}).get("cpu")), 1),
                                                 round(mem_mib(u.get("usage", {}).get("memory")), 1))
        if prom.get("node_cpu") or prom.get("node_mem"):
            cpu, mem = prom_values(prom.get("node_cpu"), "node", 1000), prom_values(prom.get("node_mem"), "node", 1 / 2 ** 20)
            node_usage.update({n: (round(cpu.get(n, 0.0), 1), round(mem.get(n, 0.0), 1)) for n in set(cpu) | set(mem)})
        if got.get("nodes") is not None:
            nodes = [node_entry(n, node_usage) for n in got["nodes"]]
        elif prom.get("node_alloc") or prom.get("node_created"):
            nodes = prom_nodes(prom, node_usage)
        else:
            nodes = None
        for entry in nodes or []:
            entry["ns_pods"] = node_pods.get(entry["node"], 0)
        record = {"type": "sample", "ts": iso(now), "epoch": round(now, 3), "fetch_s": round(time.time() - now, 2),
                  "usage_at": round(sorted(usage_at)[len(usage_at) // 2], 3) if usage_at else None,
                  "usage_window_s": round(sorted(windows)[len(windows) // 2], 1) if windows else None,
                  "workloads": workloads, "hpas": hpas, "nodes": nodes or [], "pods": pods,
                  "node_count": len(nodes) if nodes is not None else None, "usage_source": self.usage_source,
                  "pending": sum(w["pending"] for w in workloads.values())}
        if errors:
            record["errors"] = errors
        self.eph_nodes = set(node_pods)
        self.write(record)
        self.note(record)
        if self.logbook:
            for r in self.logbook.flush(now):
                self.write(r)
        return record

    def pod_entry(self, p, usage, now):
        name = p["metadata"]["name"]
        statuses = (p.get("status") or {}).get("containerStatuses") or []
        req_cpu, req_mem = pod_requests(p)
        entry = {"pod": name, "workload": workload_of(p), "node": p["spec"].get("nodeName"),
                 "phase": (p.get("status") or {}).get("phase"),
                 "ready": bool(condition_time(p, "Ready")), "terminating": bool(p["metadata"].get("deletionTimestamp")),
                 "restarts": sum(s.get("restartCount", 0) for s in statuses),
                 "req_cpu_m": round(req_cpu, 1), "req_mem_mib": round(req_mem, 1)}
        reasons = [s["state"]["waiting"]["reason"] for s in statuses if (s.get("state") or {}).get("waiting")]
        reasons += [s["lastState"]["terminated"]["reason"] for s in statuses
                    if ((s.get("lastState") or {}).get("terminated") or {}).get("reason") == "OOMKilled"]
        if reasons:
            entry["reasons"] = sorted(set(reasons))
        if name in usage:
            entry["cpu_m"], entry["mem_mib"] = usage[name]
        return entry

    def track_lifecycle(self, pods, now):
        seen = set()
        for p in pods:
            uid = p["metadata"].get("uid") or p["metadata"]["name"]
            seen.add(uid)
            info = {"pod": p["metadata"]["name"], "workload": workload_of(p), "node": p["spec"].get("nodeName"),
                    "created": p["metadata"].get("creationTimestamp"), "scheduled": condition_time(p, "PodScheduled"),
                    "ready_at": condition_time(p, "Ready")}
            old = self.pods.get(uid)
            if old is None:
                info["existing"] = self.first
                self.pods[uid] = info
                self.write_pod("present" if self.first else "new", info, now)
                continue
            for key, change in (("scheduled", "scheduled"), ("ready_at", "ready")):
                if info[key] and info[key] != old.get(key):
                    old[key] = info[key]
                    old["node"] = info["node"]
                    self.write_pod(change, old, now)
            if not info["ready_at"] and old.get("ready_at"):
                old["ready_at"] = None
                self.write_pod("unready", old, now)
        for uid in list(self.pods):
            if uid not in seen:
                info = self.pods.pop(uid)
                info["gone_at"] = iso(now)
                self.write_pod("gone", info, now)
        self.first = False

    def write_pod(self, change, info, now):
        self.write({"type": "pod", "ts": iso(now), "epoch": round(now, 3), "change": change, **info})

    def note(self, record):
        self.samples += 1
        self.last = record
        for name, w in record["workloads"].items():
            peak = self.peak.setdefault(name, {"ready": 0, "cores": 0.0, "pct": 0.0, "at_max": False, "restarts0": None})
            peak["ready"] = max(peak["ready"], w["ready"])
            peak["cores"] = max(peak["cores"], w["cpu_m"] / 1000)
            peak["pct"] = max(peak["pct"], w["cpu_pct_req"] or 0)
            if peak["restarts0"] is None:
                peak["restarts0"] = w["restarts"]
            peak["restarts"] = w["restarts"] - peak["restarts0"]
            if w.get("eph_mib_max") is not None:
                peak["eph_mib"] = max(peak.get("eph_mib", 0), w["eph_mib_max"])
            hpa = w.get("hpa")
            if hpa and hpa.get("max") and (hpa.get("desired") or 0) >= hpa["max"]:
                peak["at_max"] = True
        if record["node_count"] is not None:
            lo, hi = self.node_range
            self.node_range = [record["node_count"] if lo is None else min(lo, record["node_count"]),
                               record["node_count"] if hi is None else max(hi, record["node_count"])]

    def watched(self, record):
        workloads = record["workloads"]
        if self.cfg.watch:
            names = []
            for want in self.cfg.watch:
                names += [n for n in workloads if want.lower() in n.lower() and n not in names]
            return names
        scaled = [n for n, w in workloads.items() if "hpa" in w]
        scaled.sort(key=lambda n: -workloads[n]["cpu_m"])
        return scaled[:8]

    def report(self, record):
        parts = []
        for name in self.watched(record):
            w = record["workloads"][name]
            text = f"{name} {w['ready']}r {w['cpu_m'] / 1000:.2f}c"
            if w["cpu_pct_req"] is not None:
                text += f" {w['cpu_pct_req']:.0f}%"
            hpa = w.get("hpa")
            if hpa and hpa.get("desired") is not None:
                if hpa["desired"] != hpa.get("current"):
                    text += f"→{hpa['desired']}"
                if hpa.get("max") and hpa["desired"] >= hpa["max"]:
                    text += " max"
            parts.append(text)
        prev = self.prev_report
        if record["node_count"] is not None:
            delta = record["node_count"] - prev["node_count"] if prev and prev.get("node_count") is not None else 0
            parts.append(f"nodes {record['node_count']}" + (f" ({delta:+d})" if delta else ""))
        parts.append(f"pending {record['pending']}")
        restarts = sum(w["restarts"] for w in record["workloads"].values())
        if prev:
            grown = restarts - sum(w["restarts"] for w in prev["workloads"].values())
            if grown > 0:
                parts.append(f"restarts +{grown}")
        with self.lock:
            events, self.events = self.events, Counter()
            warnings, self.warnings = self.warnings, 0
        if events:
            parts.append("events " + ", ".join(f"{n} {r}" for r, n in events.most_common(3)) +
                         (f" ({warnings} warn)" if warnings else ""))
        log("  " + " | ".join(parts))
        if self.logbook:
            now = time.time()
            line = self.logbook.report_line(max(1.0, now - (self.prev_report_t or now - self.cfg.report_every)))
            self.prev_report_t = now
            if line:
                log("    logs " + line)
        self.prev_report = record

    def summary(self, started, ended, stop_reason):
        summary = {"type": "summary", "ts": iso(ended), "epoch": round(ended, 3), "started": iso(started),
                   "duration_s": round(ended - started, 1), "samples": self.samples, "stopped": stop_reason,
                   "nodes_min": self.node_range[0], "nodes_max": self.node_range[1],
                   "workloads": {n: {"peak_ready": p["ready"], "peak_cores": round(p["cores"], 2),
                                     "peak_cpu_pct_req": p["pct"], "hpa_hit_max": p["at_max"],
                                     "restarts": p.get("restarts", 0), "peak_disk_mib": p.get("eph_mib")}
                                 for n, p in sorted(self.peak.items())}}
        if self.logbook:
            summary["logs"] = {"lines": self.logbook.totals["lines"], "saved": self.logbook.totals["saved"],
                               "not_saved": self.logbook.totals["not_saved"], "file": str(self.logbook.raw_path),
                               "pods_followed": len(self.logbook.followers), "off": self.logbook.disabled}
        self.write(summary)
        return summary

    def close(self):
        self.f.close()


def resolve_namespace(cfg):
    cfg.namespace = cfg.namespace or context_namespace(cfg.context)
    if not cfg.namespace:
        fail("no namespace", "pass -n <namespace> (the tenant's apps namespace, e.g. <tenant>-apps)")


def cmd_record(cfg):
    resolve_namespace(cfg)
    kube = Kube(cfg.context, cfg.namespace)
    try:
        kube.run(["get", "pods", "-n", cfg.namespace, "--request-timeout=15s", "-o", "name"], 20)
    except KubeError as e:
        fail(f"can't list pods in {cfg.namespace}: {e}", "check the context (--context) and namespace (-n)")
    out = Path(cfg.out)
    out.mkdir(parents=True, exist_ok=True)
    stamp = time.strftime("%Y%m%d-%H%M%S")
    path = out / f"{stamp}-k8s.jsonl"
    rec = Recorder(cfg, kube, path)
    try:
        specs = workload_specs(kube)
    except KubeError as e:
        specs = {"error": str(e)}
    try:
        hpa_specs = [hpa_entry(h) for h in kube.get_json(["get", "hpa", "-n", cfg.namespace])["items"]]
    except KubeError as e:
        hpa_specs = {"error": str(e)}
    choose_sources(cfg, kube, rec)
    started = time.time()
    rec.write({"type": "run", "ts": iso(started), "epoch": round(started, 3), "context": cfg.context or
               current_context(kube), "server_version": server_version(kube), "namespace": cfg.namespace,
               "label": cfg.label, "every_s": cfg.every, "report_every_s": cfg.report_every, "argv": sys.argv[1:],
               "usage_source": rec.usage_source, "nodes_source": "prometheus" if rec.nodes_off else "kubectl",
               "workload_specs": specs, "hpa_specs": hpa_specs})
    log(f"recording {cfg.namespace} every {cfg.every:g}s -> {path}  (Ctrl-C to stop)")
    if cfg.log_workloads:
        raw_path = out / (f"{stamp}-logs.log.gz" if cfg.save_logs == "all" else f"{stamp}-logs.log")
        rec.logbook = LogBook(cfg, kube, started, raw_path)
        log(f"following logs of {', '.join(cfg.log_workloads)}; " +
            (f"{'all' if cfg.save_logs == 'all' else 'warning/error'} lines -> {raw_path}"
             if cfg.save_logs != "off" else "lines not saved"))
    watch = EventWatch(kube, rec.on_event)
    watch.start()
    stop = {"reason": None}

    def on_signal(signum, _frame):
        if stop["reason"]:
            raise KeyboardInterrupt
        stop["reason"] = signal.Signals(signum).name

    old = {s: signal.signal(s, on_signal) for s in (signal.SIGINT, signal.SIGTERM)}
    end_at = started + cfg.duration if cfg.duration else None
    next_report = started
    k = 0
    try:
        while not stop["reason"]:
            record = rec.sample()
            if time.time() >= next_report:
                rec.report(record)
                while next_report <= time.time():
                    next_report += cfg.report_every
            if watch.error and ("events", watch.error) not in rec.errors_seen:
                rec.errors_seen.add(("events", watch.error))
                log(f"note: events: {watch.error}")
            if end_at and time.time() >= end_at:
                stop["reason"] = "duration"
                break
            k += 1
            while not stop["reason"] and time.time() < started + k * cfg.every:
                time.sleep(min(0.5, max(0.0, started + k * cfg.every - time.time())))
        if rec.last is not None and stop["reason"] != "duration":
            rec.report(rec.last)
    finally:
        watch.stop()
        ended = time.time()
        if rec.prom:
            rec.prom.__exit__()
        if rec.logbook:
            rec.logbook.stop()
            for r in rec.logbook.flush(ended, final=True):
                rec.write(r)
        summary = rec.summary(started, ended, stop["reason"])
        rec.close()
        for s, handler in old.items():
            signal.signal(s, handler)
    print_summary(summary)
    log(f"k8s metrics: {path}")
    if cfg.prometheus != "off":
        try:
            prom_export(cfg, kube, started - 60, ended + 15, out / f"{stamp}-prom.jsonl", cfg.label)
        except Fail as e:
            log(f"Prometheus export skipped: {e}" + (f"\n  hint: {e.hint}" if e.hint else ""))
            log(f"  retry later: k8smon.py prom -n {cfg.namespace} --window-of {path}")
        except KeyboardInterrupt:
            log(f"Prometheus export interrupted; retry: k8smon.py prom -n {cfg.namespace} --window-of {path}")
    return 0


def choose_sources(cfg, kube, rec):
    """metrics-server and the node list when allowed, else Prometheus (live, through one port-forward)."""
    reasons = []
    if cfg.usage in ("auto", "metrics-server"):
        try:
            kube.raw(f"/apis/metrics.k8s.io/v1beta1/namespaces/{cfg.namespace}/pods", 20)
        except KubeError as e:
            if cfg.usage == "metrics-server":
                fail(f"metrics-server: {e}", "use --usage prometheus (or auto)")
            reasons.append(f"metrics-server: {e}")
            rec.usage_source = "prometheus"
    else:
        rec.usage_source = cfg.usage
    try:
        kube.run(["get", "nodes", "-o", "name"], 20)
    except KubeError as e:
        reasons.append(f"nodes: {e}")
        rec.nodes_off = True
    if (rec.usage_source == "prometheus" or rec.nodes_off) and cfg.prometheus != "off":
        try:
            rec.prom = Prom(kube, cfg.prometheus, cfg.prometheus_namespace).__enter__()
        except Fail as e:
            reasons.append(f"Prometheus: {e}")
    for reason in reasons:
        log(f"note: {reason}")
    if rec.usage_source == "prometheus":
        log("CPU/memory: Prometheus (cAdvisor, 1m average)" if rec.prom else "CPU/memory: not available")
        if not rec.prom:
            rec.usage_source = "none"
    if rec.nodes_off:
        log("nodes: Prometheus (kube-state-metrics)" if rec.prom else "nodes: not available")


def print_summary(summary):
    log(f"recorded {summary['duration_s']:.0f}s, {summary['samples']} samples, nodes "
        f"{summary['nodes_min']}–{summary['nodes_max']}")
    rows = sorted(summary["workloads"].items(), key=lambda kv: -kv[1]["peak_cores"])
    for name, w in rows[:12]:
        if w["peak_cores"] < 0.01 and not w["restarts"]:
            continue
        log(f"  {name:32s} peak {w['peak_ready']:>3} ready, {w['peak_cores']:>6.2f} cores, "
            f"{w['peak_cpu_pct_req']:>5.0f}% of requests" + ("  HPA at max" if w["hpa_hit_max"] else "") +
            (f"  restarts {w['restarts']}" if w["restarts"] else "") +
            (f"  disk {w['peak_disk_mib']:.0f} MiB" if w.get("peak_disk_mib") else ""))
    logs = summary.get("logs")
    if logs:
        log(f"logs: {logs['lines']} lines from {logs['pods_followed']} pods, {logs['saved']} saved to {logs['file']}" +
            (f", {logs['not_saved']} over the per-minute cap" if logs["not_saved"] else "") +
            (f" (off: {logs['off']})" if logs["off"] else ""))


# ================================================================ check / prom

def cmd_check(cfg):
    resolve_namespace(cfg)
    kube = Kube(cfg.context, cfg.namespace)
    ok = True

    def line(status, what, detail=""):
        print(f"{status:5s} {what:32s} {detail}")

    line("", "context", f"{cfg.context or current_context(kube)} (server {server_version(kube) or '?'})")
    try:
        pods = kube.get_json(["get", "pods", "-n", cfg.namespace])["items"]
        ready = sum(bool(condition_time(p, "Ready")) for p in pods)
        line("ok", f"pods in {cfg.namespace}", f"{len(pods)} ({ready} ready) in {len({workload_of(p) for p in pods})} workloads")
    except KubeError as e:
        line("FAIL", f"pods in {cfg.namespace}", str(e))
        fail("can't list pods", "check the context (--context) and namespace (-n)")
    try:
        usage = kube.raw(f"/apis/metrics.k8s.io/v1beta1/namespaces/{cfg.namespace}/pods")["items"]
        line("ok", "metrics-server (pod usage)", f"{len(usage)} pods")
    except KubeError as e:
        ok = False
        line("WARN", "metrics-server (pod usage)", f"forbidden or missing; record reads CPU/memory from Prometheus ({first_line(str(e))[:80]})")
    try:
        hpas = [hpa_entry(h) for h in kube.get_json(["get", "hpa", "-n", cfg.namespace])["items"]]
        line("ok", "HPAs", ", ".join(f"{h['target']} {h['current']}/{h['min']}-{h['max']}" for h in hpas) or "none")
    except KubeError as e:
        line("WARN", "HPAs", str(e))
    line("ok" if kube.can_i("watch", "events", cfg.namespace) else "WARN", "watch events")
    line("ok" if kube.can_i("get", "pods/log", cfg.namespace) else "WARN", "pod logs",
         "" if kube.can_i("get", "pods/log", cfg.namespace) else "no log numbers (harvest/hasura timings)")
    line("ok" if kube.can_i("get", "nodes/proxy") else "WARN", "kubelet stats (pod disk use)",
         "" if kube.can_i("get", "nodes/proxy") else "no; pod disk use only if Prometheus has pod_fs_usage_mib")
    try:
        nodes = kube.get_json(["get", "nodes"])["items"]
        pools = Counter(node_entry(n, {})["pool"] or "-" for n in nodes)
        line("ok", "nodes", f"{len(nodes)} ({', '.join(f'{p} {c}' for p, c in pools.items())})")
    except KubeError as e:
        line("WARN", "nodes", f"forbidden; record reads nodes from Prometheus ({first_line(str(e))[:80]})")
    if cfg.prometheus == "off":
        return 0 if ok else 1
    try:
        with Prom(kube, cfg.prometheus, cfg.prometheus_namespace) as prom:
            line("ok", "Prometheus", prom.url)
            for name, q, _ in prom_queries(cfg):
                try:
                    result = prom.get("/api/v1/query", {"query": q})["result"]
                    line("ok" if result else "-", f"  {name}", f"{len(result)} series" if result else "no data")
                except KubeError as e:
                    line("WARN", f"  {name}", str(e))
    except Fail as e:
        ok = False
        line("WARN", "Prometheus", f"{e}" + (f" ({e.hint})" if e.hint else ""))
    return 0 if ok else 1


CORE_WORKLOADS = ("keycloak", "harvest", "hasura", "windmill", "immudb")


def image_tags(pod):
    return ",".join(sorted({(c.get("image") or "?").rsplit("/", 1)[-1] for c in pod["spec"].get("containers") or []}))


def preflight_pods(pods, line):
    groups = {}
    for p in pods:
        if (p.get("status") or {}).get("phase") != "Succeeded":
            groups.setdefault(workload_of(p), []).append(p)
    for name, members in sorted(groups.items()):
        ready = sum(bool(condition_time(p, "Ready")) for p in members)
        images = Counter(image_tags(p) for p in members)
        oom = []
        for p in members:
            for s in (p.get("status") or {}).get("containerStatuses") or []:
                last = (s.get("lastState") or {}).get("terminated") or {}
                if last.get("reason") == "OOMKilled":
                    oom.append(f"{p['metadata']['name']} at {last.get('finishedAt')}")
        problems = [f"{len(members) - ready} not ready"] if ready < len(members) else []
        if len(images) > 1:
            problems.append("pods run different images")
        if oom:
            problems.append("OOMKilled: " + ", ".join(oom))
        if problems or matches(name, CORE_WORKLOADS):
            line("WARN" if problems else "ok", f"pods {name}",
                 "; ".join([f"{ready}/{len(members)} ready, {', '.join(images)}"] + problems))


def preflight_prometheus(prom, cfg, line):
    def value(query, label):
        return prom_values(prom.get("/api/v1/query", {"query": query.replace("$NS", cfg.namespace)})["result"], label)

    queues = value('sum by (queue) (rabbitmq_queue_messages{queue=~"%s"})' % cfg.queues, "queue")
    if not queues:
        line("WARN", "electoral log queue", f"no queue matches {cfg.queues}")
    for queue, waiting in sorted(queues.items()):
        line("WARN" if waiting > cfg.max_queue else "ok", f"queue {queue}", f"{waiting:.0f} messages")
    used = value('max by (persistentvolumeclaim) (kubelet_volume_stats_used_bytes{namespace="$NS"})',
                 "persistentvolumeclaim")
    size = value('max by (persistentvolumeclaim) (kubelet_volume_stats_capacity_bytes{namespace="$NS"})',
                 "persistentvolumeclaim")
    if not used:
        line("WARN", "volumes", "no kubelet_volume_stats metrics")
    for claim in sorted(set(used) & set(size)):
        pct = 100 * used[claim] / size[claim]
        line("WARN" if pct > cfg.max_disk else "ok", f"volume {claim}",
             f"{used[claim] / 2 ** 30:.1f} of {size[claim] / 2 ** 30:.1f} GiB ({pct:.0f}%)")


def cmd_preflight(cfg):
    resolve_namespace(cfg)
    kube = Kube(cfg.context, cfg.namespace)
    warnings = []

    def line(status, what, detail=""):
        if status == "WARN":
            warnings.append(what)
        print(f"{status:5s} {what:44s} {detail}")

    line("", "context", f"{cfg.context or current_context(kube)}, {iso()}")
    try:
        preflight_pods(kube.get_json(["get", "pods", "-n", cfg.namespace])["items"], line)
    except KubeError as e:
        fail(f"can't list pods in {cfg.namespace}: {e}", "check the context (--context) and namespace (-n)")
    try:
        for h in (hpa_entry(h) for h in kube.get_json(["get", "hpa", "-n", cfg.namespace])["items"]):
            line("ok", f"HPA {h['target']}", f"{h['current']} pods, {h['min']}-{h['max']}")
    except KubeError as e:
        line("WARN", "HPAs", str(e))
    try:
        for job in kube.get_json(["get", "cronjobs", "-n", cfg.namespace])["items"]:
            line("", f"cron job {job['metadata']['name']}", f"{job['spec'].get('schedule')} (keep the run clear of it)")
    except KubeError as e:
        line("", "cron jobs", str(e))
    if cfg.prometheus != "off":
        try:
            with Prom(kube, cfg.prometheus, cfg.prometheus_namespace) as prom:
                preflight_prometheus(prom, cfg, line)
        except (Fail, KubeError) as e:
            line("WARN", "Prometheus", str(e))
    print(f"{len(warnings)} warning(s): {', '.join(warnings)}" if warnings else "ready")
    return 1 if warnings else 0


def window_of(path):
    first = last = None
    for r in read_jsonl(path):
        t = r.get("epoch")
        if isinstance(t, (int, float)):
            first = t if first is None else min(first, t)
            last = t if last is None else max(last, t)
    if first is None:
        fail(f"{path}: no timestamped records")
    return first, last


def cmd_prom(cfg):
    resolve_namespace(cfg)
    if cfg.prometheus == "off":
        fail("--prometheus off: nothing to export")
    if cfg.window_of:
        start, end = window_of(cfg.window_of)
        start, end = start - 60, end + 15
    else:
        start, end = parse_time(cfg.start), parse_time(cfg.end) if cfg.end else time.time()
        if start is None or end is None:
            fail("pass --window-of <k8s or loadtest jsonl>, or --from/--to (ISO time or epoch)")
    if end <= start:
        fail("the window ends before it starts")
    out = Path(cfg.out)
    out.mkdir(parents=True, exist_ok=True)
    path = Path(cfg.output) if cfg.output else out / f"{time.strftime('%Y%m%d-%H%M%S', time.localtime(start))}-prom.jsonl"
    prom_export(cfg, Kube(cfg.context, cfg.namespace), start, end, path, cfg.label)
    return 0


# ================================================================ export-csv

def write_csv(path, columns, rows):
    with open(path, "w", newline="") as f:
        w = csv.DictWriter(f, columns, restval="", extrasaction="ignore")
        w.writeheader()
        for row in rows:
            w.writerow(row)
    return len(rows)


def hpa_text(metrics):
    return "; ".join(f"{m['metric']} {m['current']}/{m['target']}{m['unit']}" for m in metrics or [])


def secs(a, b):
    ta, tb = parse_time(a), parse_time(b)
    return round(tb - ta, 1) if ta is not None and tb is not None else ""


def export_k8s(records, base):
    samples = [r for r in records if r.get("type") == "sample"]
    written = []
    rows = []
    for s in samples:
        hpas = {h["target"]: h for h in s.get("hpas") or []}
        for name, w in sorted(s["workloads"].items()):
            h = hpas.get(name, {})
            rows.append({"ts": s["ts"], "epoch": s["epoch"], "workload": name, **{k: w.get(k) for k in WL_COLUMNS},
                         "hpa_min": h.get("min"), "hpa_max": h.get("max"), "hpa_current": h.get("current"),
                         "hpa_desired": h.get("desired"), "hpa_metrics": hpa_text(h.get("metrics"))})
    cols = ["ts", "epoch", "workload"] + list(WL_COLUMNS) + ["hpa_min", "hpa_max", "hpa_current", "hpa_desired",
                                                              "hpa_metrics"]
    written.append((write_csv(f"{base}.workloads.csv", cols, rows), f"{base}.workloads.csv"))
    rows = [{"ts": s["ts"], "epoch": s["epoch"], **n} for s in samples for n in s.get("nodes") or []]
    cols = ["ts", "epoch", "node", "instance_type", "capacity_type", "pool", "zone", "created", "alloc_cpu_m",
            "alloc_mem_mib", "cpu_m", "mem_mib", "ns_pods"]
    written.append((write_csv(f"{base}.nodes.csv", cols, rows), f"{base}.nodes.csv"))
    pods = {}
    for r in records:
        if r.get("type") == "pod":
            p = pods.setdefault((r["pod"], r.get("created")), {})
            p.update({k: v for k, v in r.items() if k not in ("type", "ts", "epoch", "change") and v is not None})
            if r["change"] in ("present", "new"):
                p["first_seen"] = r["ts"]
    rows = []
    for p in pods.values():
        rows.append({**p, "existing": p.get("existing", False), "schedule_s": secs(p.get("created"), p.get("scheduled")),
                     "start_s": secs(p.get("scheduled"), p.get("ready_at")),
                     "ready_s": secs(p.get("created"), p.get("ready_at"))})
    cols = ["pod", "workload", "node", "existing", "created", "scheduled", "ready_at", "gone_at", "first_seen",
            "schedule_s", "start_s", "ready_s"]
    written.append((write_csv(f"{base}.pods.csv", cols, sorted(rows, key=lambda r: r.get("created") or "")),
                    f"{base}.pods.csv"))
    rows = [r for r in records if r.get("type") == "event"]
    cols = ["ts", "epoch", "at", "level", "reason", "object", "count", "message"]
    written.append((write_csv(f"{base}.events.csv", cols, rows), f"{base}.events.csv"))
    merged = merge_log_samples(records)
    if merged:
        rows, cols = [], ["ts", "epoch", "workload", "pods", "lines", "bytes", "warn", "error"]
        for (workload, epoch), s in sorted(merged.items(), key=lambda kv: (kv[0][1], kv[0][0])):
            row = {"ts": iso(epoch), "epoch": epoch, "workload": workload, "pods": s["pods"], "lines": s["lines"],
                   "bytes": s["bytes"], "warn": s["levels"].get("WARN", 0), "error": s["levels"].get("ERROR", 0),
                   "top_error": max(s["errors"], key=s["errors"].get) if s["errors"] else ""}
            row.update(s["counts"])
            for name, hist in s["hists"].items():
                for k, v in (hist_quantiles(hist) or {}).items():
                    row[f"{name}.{k}"] = v
            rows.append(row)
        extra = sorted({k for r in rows for k in r if k not in cols and k != "top_error"})
        written.append((write_csv(f"{base}.logs.csv", cols + extra + ["top_error"], rows), f"{base}.logs.csv"))
    return written


def merge_log_samples(records):
    """log_sample records per (workload, bucket); a bucket can come twice when lines arrived late."""
    merged = {}
    for r in records:
        if r.get("type") != "log_sample":
            continue
        s = merged.setdefault((r["workload"], r["epoch"]), {"pods": 0, "lines": 0, "bytes": 0, "levels": Counter(),
                                                            "counts": Counter(), "hists": {}, "errors": Counter()})
        s["pods"] = max(s["pods"], r.get("pods", 0))
        s["lines"] += r.get("lines", 0)
        s["bytes"] += r.get("bytes", 0)
        s["levels"].update(r.get("levels") or {})
        s["counts"].update(r.get("counts") or {})
        s["errors"].update(r.get("errors") or {})
        for name, hist in (r.get("hists") or {}).items():
            s["hists"].setdefault(name, Counter()).update({int(i): n for i, n in hist.items()})
    return merged


WL_COLUMNS = ("pods", "ready", "pending", "terminating", "restarts", "cpu_m", "mem_mib", "req_cpu_m", "req_mem_mib",
              "cpu_pct_req", "mem_pct_req")


def series_name(labels):
    return ",".join(f"{k}={v}" for k, v in sorted(labels.items()) if k != "__name__")


def export_prom(records, base):
    rows = []
    for r in records:
        if r.get("type") == "prom":
            name = series_name(r["labels"])
            for t, v in r["values"]:
                rows.append({"ts": iso(t), "epoch": t, "query": r["query"], "series": name, "value": v})
    rows.sort(key=lambda r: (r["query"], r["series"], r["epoch"]))
    return [(write_csv(f"{base}.csv", ["ts", "epoch", "query", "series", "value"], rows), f"{base}.csv")]


def cmd_export_csv(cfg):
    for file in cfg.files:
        records = read_jsonl(file)
        base = str(file)[:-len(".jsonl")] if str(file).endswith(".jsonl") else str(file)
        kinds = {r.get("type") for r in records}
        if "sample" in kinds:
            written = export_k8s(records, base)
        elif "prom" in kinds or "prom_run" in kinds:
            written = export_prom(records, base)
        else:
            fail(f"{file}: neither a k8smon recording nor a Prometheus export")
        for n, path in written:
            log(f"{path}: {n} rows")
    return 0


# ================================================================ combine

class ClientSamples:
    def __init__(self, files, offset):
        self.samples = []
        for file in files:
            for r in read_jsonl(file):
                if r.get("type") == "sample" and isinstance(r.get("epoch"), (int, float)):
                    r["_t"] = r["epoch"] + offset
                    self.samples.append(r)
        if not self.samples:
            fail("no loadtest.py sample records in " + ", ".join(map(str, files)),
                 "pass the metrics JSONL of a loadtest.py run (…/metrics/<stamp>-run-saml.jsonl)")
        self.samples.sort(key=lambda r: r["_t"])
        self.times = [r["_t"] for r in self.samples]

    def window(self, a, b):
        lo, hi = bisect.bisect_right(self.times, a), bisect.bisect_right(self.times, b)
        chosen = self.samples[lo:hi]
        if not chosen:
            return None
        span = b - a
        outcomes, kinds, errors = Counter(), Counter(), Counter()
        for s in chosen:
            outcomes.update(s.get("outcomes") or {})
            kinds.update(s.get("kinds") or {})
            errors.update(s.get("errors") or {})
        logins = kinds["new"] + kinds["existing"] or outcomes["cast"] + outcomes["already_voted"] + outcomes["logged_in"]
        row = {"client_mode": "/".join(sorted({s.get("mode", "") for s in chosen})),
               "client_batch": "/".join(str(b) for b in sorted({s.get("batch") for s in chosen if s.get("batch") is not None})),
               "client_in_flight": chosen[-1].get("in_flight"),
               "client_cast_per_s": round(outcomes["cast"] / span, 2),
               "client_logins_per_s": round(logins / span, 2),
               "client_already_voted_per_s": round(outcomes["already_voted"] / span, 2),
               "client_failed_per_s": round(outcomes["failed"] / span, 2),
               "client_new_pct": round(100 * kinds["new"] / (kinds["new"] + kinds["existing"]), 1)
               if kinds["new"] + kinds["existing"] else "",
               "client_top_error": errors.most_common(1)[0][0] if errors else "",
               "client_cores": round(sum((s.get("client") or {}).get("cpu_s", 0) for s in chosen) / span, 2)}
        for phase in ("journey_ms", "keycloak_ms", "keycloak_ms:new", "keycloak_ms:existing", "InsertCastVote"):
            for q in ("p50", "p95"):
                pairs = [((s.get("latency_ms") or {}).get(phase) or {}) for s in chosen]
                pairs = [(p.get(q), p.get("n", 0)) for p in pairs if p.get(q) is not None]
                weight = sum(n for _, n in pairs)
                if weight:
                    row[f"client_{phase}.{q}"] = round(sum(v * n for v, n in pairs) / weight, 1)
        row["_cast"], row["_logins"] = outcomes["cast"] / span, logins / span
        return row


class PromSeries:
    def __init__(self, path, pod_workloads):
        self.by_query = {}
        self.sum_mode = {}
        for r in read_jsonl(path):
            if r.get("type") == "prom_run":
                self.sum_mode = r.get("workload_sum") or {}
            elif r.get("type") == "prom":
                self.by_query.setdefault(r["query"], []).append(r)
        self.pod_workloads = pod_workloads

    @staticmethod
    def at(values, t, tolerance):
        times = [v[0] for v in values]
        i = bisect.bisect_right(times, t) - 1
        if i < 0 or t - times[i] > tolerance or values[i][1] is None:
            return None
        return values[i][1]

    def columns(self, t, tolerance):
        row = {}
        for query, series in self.by_query.items():
            mode = self.sum_mode.get(query)
            groups = {}
            for s in series:
                v = self.at(s["values"], t, tolerance)
                if v is None:
                    continue
                labels = s["labels"]
                if mode and "pod" in labels:
                    key = workload_of_name(labels["pod"], self.pod_workloads) + "." + query
                else:
                    key = "prom." + query + (f"[{series_name(labels)}]" if series_name(labels) else "")
                groups.setdefault(key, []).append(v)
            for key, values in groups.items():
                row[key] = round(max(values) if mode == "max" else sum(values), 4)
        return row


def matches(name, wanted):
    return any(w and w.lower() in name.lower() for w in wanted)


def cmd_combine(cfg):
    records = read_jsonl(cfg.k8s)
    samples = [r for r in records if r.get("type") == "sample"]
    if not samples:
        fail(f"{cfg.k8s}: no k8smon samples", "pass the <stamp>-k8s.jsonl that `k8smon.py record` wrote")
    client = ClientSamples(cfg.client, cfg.offset)
    pod_workloads = {}
    for r in records:
        if r.get("type") == "pod":
            pod_workloads[r["pod"]] = r["workload"]
        elif r.get("type") == "sample":
            for p in r.get("pods") or []:
                pod_workloads[p["pod"]] = p["workload"]
    prom = PromSeries(cfg.prom, pod_workloads) if cfg.prom else None
    run = next((r for r in records if r.get("type") == "run"), {})
    every = run.get("every_s") or 15
    logs_by_index = {}
    for (workload, epoch), st in merge_log_samples(records).items():
        logs_by_index.setdefault(round((epoch - run.get("epoch", epoch)) / every), {})[workload] = st
    cast_w = [w.strip() for w in cfg.cast_workloads.split(",")]
    login_w = [w.strip() for w in cfg.login_workloads.split(",")]
    workloads = sorted({n for s in samples for n in s["workloads"]})
    rows, prev = [], None
    for s in samples:
        b = s["epoch"]
        if s.get("usage_at") and s.get("usage_window_s"):
            a, b_use = s["usage_at"] - s["usage_window_s"], s["usage_at"]
        else:
            a, b_use = (prev["epoch"] if prev else b - cfg_every(records)), b
        prev = s
        row = {"ts": s["ts"], "epoch": s["epoch"], "window_s": round(b_use - a, 1), "nodes": s.get("node_count"),
               "pending": s.get("pending")}
        c = client.window(a, b_use)
        if c:
            row.update({k: v for k, v in c.items() if not k.startswith("_")})
        for name in workloads:
            w = s["workloads"].get(name)
            if not w:
                continue
            row[f"{name}.ready"] = w["ready"]
            row[f"{name}.cores"] = round(w["cpu_m"] / 1000, 3)
            row[f"{name}.cpu_pct_req"] = w.get("cpu_pct_req")
            if w.get("hpa"):
                row[f"{name}.hpa_desired"] = w["hpa"].get("desired")
            if c:
                derive(row, name, w["ready"], w["cpu_m"], c, cast_w, login_w, "")
        for workload, st in logs_by_index.get(round((s["epoch"] - run.get("epoch", s["epoch"])) / every) - 1,
                                              {}).items():
            add_log_columns(row, workload, st, every)
        if prom:
            pc = prom.columns(b, tolerance=max(cfg.prom_tolerance, 1))
            row.update(pc)
            c60 = client.window(b - 60, b)
            if c60:
                for name in workloads:
                    cores = pc.get(f"{name}.pod_cpu_cores")
                    w = s["workloads"].get(name)
                    if cores is not None and w:
                        derive(row, name, w["ready"], cores * 1000, c60, cast_w, login_w, "_prom")
        rows.append(row)
    columns = []
    for row in rows:
        for k in row:
            if k not in columns:
                columns.append(k)
    head = [k for k in columns if k in BASE_COLUMNS or k.startswith("client_")]
    tail = sorted((k for k in columns if k not in head),
                  key=lambda k: (k.startswith("prom."), not k.startswith("server."), k))
    out = Path(cfg.output) if cfg.output else Path(str(cfg.k8s).replace("-k8s.jsonl", "") + "-combined.csv")
    write_csv(out, head + tail, rows)
    active = [r for r in rows if r.get("client_cast_per_s") or r.get("client_logins_per_s")]
    log(f"{out}: {len(rows)} rows ({len(active)} with load-test traffic), {len(head + tail)} columns")
    if not active:
        log("note: no row overlaps the load-test samples; check that both cover the same time "
            "(clocks: --offset)")
    return 0


BASE_COLUMNS = ("ts", "epoch", "window_s", "nodes", "pending")


def add_log_columns(row, workload, st, span):
    prefix = f"server.{workload}"
    row[f"{prefix}.warn_err_per_s"] = round((st["levels"].get("WARN", 0) + st["levels"].get("ERROR", 0)) / span, 3)
    for key, n in st["counts"].items():
        row[f"{prefix}.{key.replace(':', '.')}_per_s"] = round(n / span, 3)
    for name, hist in st["hists"].items():
        q = hist_quantiles(hist)
        if q:
            for k in ("p50", "p95", "p99"):
                row[f"{prefix}.{name.replace(':', '.')}.{k}"] = q[k]


def cfg_every(records):
    run = next((r for r in records if r.get("type") == "run"), {})
    return run.get("every_s") or 15


def derive(row, name, ready, cpu_millicores, c, cast_w, login_w, suffix):
    if matches(name, cast_w) and c["_cast"] > 0:
        if ready:
            row[f"{name}.casts_per_pod_s{suffix}"] = round(c["_cast"] / ready, 3)
        row[f"{name}.cpu_ms_per_cast{suffix}"] = round(cpu_millicores / c["_cast"], 2)
    if matches(name, login_w) and c["_logins"] > 0:
        if ready:
            row[f"{name}.logins_per_pod_s{suffix}"] = round(c["_logins"] / ready, 3)
        row[f"{name}.cpu_ms_per_login{suffix}"] = round(cpu_millicores / c["_logins"], 2)


# ================================================================ CLI

def build_parser():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="command", required=True)

    def cluster(sp):
        g = sp.add_argument_group("cluster")
        g.add_argument("-n", "--namespace", help="apps namespace (default: the context's)")
        g.add_argument("--context", help="kubectl context (default: current)")
        g.add_argument("--prometheus", default="auto",
                       help="auto (default): port-forward to the Prometheus service; off; or a URL")
        g.add_argument("--prometheus-namespace", default="monitoring", help="default monitoring")
        g.add_argument("--query", action="append", metavar="NAME=PROMQL",
                       help="extra Prometheus query ($NS = namespace); repeatable")

    sp = sub.add_parser("check", help="what this kubectl can see")
    cluster(sp)

    sp = sub.add_parser("preflight", help="is the cluster ready for a run (exit 1: something needs a look)")
    cluster(sp)
    sp.add_argument("--queues", default=".*electoral_log.*", help="queues that must be empty, regex "
                                                                  "(default .*electoral_log.*)")
    sp.add_argument("--max-queue", type=int, default=1000, help="messages a queue may hold (default 1000)")
    sp.add_argument("--max-disk", type=float, default=70, help="volume use in %% that needs a look (default 70)")

    sp = sub.add_parser("record", help="sample the namespace until Ctrl-C, then export Prometheus")
    cluster(sp)
    sp.add_argument("--every", type=parse_duration, default=15.0, help="seconds between samples (default 15)")
    sp.add_argument("--report-every", type=parse_duration, default=60.0,
                    help="seconds between progress lines (default 60)")
    sp.add_argument("--duration", type=parse_duration, help="stop after this long (e.g. 45m; default: Ctrl-C)")
    sp.add_argument("--watch", type=lambda s: [w for w in s.split(",") if w],
                    help="workloads on the progress line, comma-separated substrings (default: the HPA-scaled ones)")
    sp.add_argument("--label", help="free text stored in the files (e.g. 'saml c=300')")
    sp.add_argument("--out", default="k8s-metrics", help="output folder (default ./k8s-metrics)")
    sp.add_argument("--prom-step", type=float, default=15.0, help="Prometheus resolution, s (default 15)")
    sp.add_argument("--usage", choices=("auto", "metrics-server", "prometheus", "none"), default="auto",
                    help="where live CPU/memory comes from (default auto: metrics-server, else Prometheus)")
    sp.add_argument("--logs", dest="log_workloads", default="harvest,hasura,keycloak,windmill",
                    type=lambda s: [w for w in s.split(",") if w and w != "off"],
                    help="workloads whose logs are followed and turned into numbers, comma-separated substrings "
                         "(default harvest,hasura,keycloak,windmill; off: none)")
    sp.add_argument("--save-logs", choices=("errors", "all", "off"), default="errors",
                    help="raw lines to <stamp>-logs.log: errors (default: warnings, errors, failed requests, "
                         f"at most {RAW_CAP_PER_MINUTE}/min per workload), all (gzipped), off")

    sp = sub.add_parser("prom", help="export a past window from Prometheus")
    cluster(sp)
    sp.add_argument("--window-of", help="take the window from a k8s or loadtest.py metrics JSONL")
    sp.add_argument("--from", dest="start", help="window start: ISO time or epoch")
    sp.add_argument("--to", dest="end", help="window end (default now)")
    sp.add_argument("--label")
    sp.add_argument("--out", default="k8s-metrics")
    sp.add_argument("--output", help="file name (default <out>/<start stamp>-prom.jsonl)")
    sp.add_argument("--prom-step", type=float, default=15.0)

    sp = sub.add_parser("export-csv", help="k8s / prom JSONL -> CSV")
    sp.add_argument("files", nargs="+", type=Path)

    sp = sub.add_parser("combine", help="join loadtest.py metrics with a recording")
    sp.add_argument("client", nargs="+", type=Path, help="loadtest.py metrics JSONL file(s)")
    sp.add_argument("--k8s", required=True, type=Path, help="<stamp>-k8s.jsonl from record")
    sp.add_argument("--prom", type=Path, help="<stamp>-prom.jsonl: adds Prometheus columns")
    sp.add_argument("--offset", type=float, default=0.0,
                    help="seconds to add to the load-test clock (if the two machines' clocks differ)")
    sp.add_argument("--cast-workloads", default="harvest,hasura",
                    help="workloads that serve the cast, for per-pod casts/s and CPU-ms per cast "
                         "(substrings; default harvest,hasura)")
    sp.add_argument("--login-workloads", default="keycloak", help="workloads that serve logins (default keycloak)")
    sp.add_argument("--prom-tolerance", type=float, default=30.0,
                    help="max age of a Prometheus point for a row, s (default 30)")
    sp.add_argument("--output", help="CSV file (default <recording>-combined.csv)")
    return p


def main(argv=None):
    cfg = build_parser().parse_args(argv)
    handlers = {"check": cmd_check, "preflight": cmd_preflight, "record": cmd_record, "prom": cmd_prom, "export-csv": cmd_export_csv,
                "combine": cmd_combine}
    try:
        return handlers[cfg.command](cfg)
    except Fail as e:
        print(f"error: {e}", file=sys.stderr)
        if e.hint:
            print(f"hint: {e.hint}", file=sys.stderr)
        return 2
    except KeyboardInterrupt:
        print("interrupted", file=sys.stderr)
        return 130


if __name__ == "__main__":
    sys.exit(main())
