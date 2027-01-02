#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Load-test toolkit for the voting stack (local devcontainer stack or a deployed environment).

Commands:
  generate-voters                 voter import CSV (and shards) with one pre-hashed shared password
  prepare-ballots --password      read the publication through one voter login, encrypt ballot batches
  prepare-ballots --saml          read the SAML IdP, lookup mapper and areas, encrypt per-area ballots
  run password | saml             full voting journey: login, status, publications, cast
  run-login password | saml       Keycloak only: the login part of the journey, no vote
  warm password | saml            a few voters repeat the status query, so the API scales up; no vote
  show-ledger                     what each batch of a ballot set has been used for (local ledger)
  sync-ledger                     re-derive each batch's users and votes from the databases (local stack)
  export-csv                      flatten a metrics JSONL file into CSV (samples and batch results)

README.md has the standard procedure (run.sh) and how to read the results.

Event folders, ballot sets and results live in the git-ignored folder scripts/load-test/data
(override: LOAD_TEST_EVENTS).
A ballot set (<event>/ballots/<name>/manifest.json, written by prepare-ballots) defines the
event, its endpoints, the realm and the batch layout: batch file N row i belongs to voter
<prefix>(N*batch_size + i) (password) or to the SAML voter g = N*batch_size + i. Every run
appends one ledger.jsonl entry per batch to the set.

Load shape: --concurrency (voters in flight) is the only required knob. It is spread over
worker processes (no GIL contention; auto: one per 64 voters, at most one per CPU), each
running one thread per voter in flight. Everything CPU-heavy (SAML signing, request
bodies) happens before a batch's clock starts. The hot path is a raw keep-alive HTTP/1.1
client (no urllib/http.client): one sendall and buffered recv_into per request, URLs split
once per origin, cached DNS, TLS session reuse on reconnects, and on the local stack a
direct connection to the publishing container (no docker-proxy / port forwarding).

While a batch runs, a sample is written every --sample-every seconds (default 5) to
<set>/metrics/<stamp>-<mode>.jsonl: outcomes, rates, per-phase latency quantiles, errors,
voters in flight, client CPU and traffic, host load/CPU/PSI/memory/sockets and, on the
Docker host, per-container CPU and memory. A progress line is printed every
--report-every seconds (default 15). `export-csv` turns the file into CSV.

Load runs need only the Python 3.8+ standard library; the `cryptography` package is used
for SAML signing when installed (about 10x faster than the pure-Python fallback).
"""
import argparse
import base64
import csv
import hashlib
import html
import json
import math
import multiprocessing as mp
import os
import queue
import re
import resource
import secrets
import shutil
import signal
import socket
import ssl
import subprocess
import sys
import threading
import time
import urllib.parse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor, as_completed
from decimal import Decimal
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
EVENTS = Path(os.environ.get("LOAD_TEST_EVENTS", Path(__file__).resolve().parent / "data"))
STEP_CLI = Path(os.environ.get("STEP_CLI", ROOT / "packages/step-cli/rust-local-target/release/step-cli"))
IDP_KEY = ROOT / ".devcontainer/simplesamlphp/cert/server.pem"
IDP_CERT = ROOT / ".devcontainer/simplesamlphp/cert/server.crt"
SHARED_PASSWORD_FILE = EVENTS / "voter-password.txt"
DEFAULT_KEYCLOAK = "http://localhost:8090"
DEFAULT_GRAPHQL = "http://localhost:8080/v1/graphql"
DEFAULT_PORTAL = "http://localhost:3000"
LOCAL_STORAGE = "http://127.0.0.1:9000"
DEFAULT_PREFIX = "load-"
DEFAULT_BATCH_SIZE = 10_000
DEFAULT_ITERATIONS = 27_500
DEFAULT_DEVCONTAINER = "devcontainer"
CLIENT_ID = "voting-portal"
LOOKUP_MAPPER = "sequent-attribute-lookup-idp-mapper"
LOOKUP_TABLE_ATTRIBUTE_PREFIX = "idp-lookup-table."
FULL_LOAD_SHARE = 0.97  # share of the voters that must be in flight for a sample to count as full load
FULL_LOAD_MIN_S = 60  # a full-load rate over less time than this is reported as rough
LOCAL_HOSTS = ("localhost", "127.0.0.1")
VOTERS_PER_PROCESS = 64
DNS_TTL = 60
BUILD_STEP_CLI = ("cd /workspaces/step && devenv shell bash -- -c 'cd packages && CARGO_TARGET_DIR="
                  "/workspaces/step/packages/step-cli/rust-local-target cargo build --release -p step-cli'")

GET_VOTER_STATUS = """query GetVoterStatus($electionEventId: String!) {
    get_ballot_files_urls(election_event_id: $electionEventId)
    sequent_backend_cast_vote { id tenant_id election_id election_event_id status }
}"""
INSERT_CAST_VOTE = """mutation InsertCastVote($electionId: uuid!, $ballotId: String!, $content: String!) {
    insert_cast_vote(election_id: $electionId, ballot_id: $ballotId, content: $content) {
        id ballot_id election_id election_event_id tenant_id area_id created_at
        last_updated_at labels annotations content cast_ballot_signature voter_id_string
    }
}"""
CAST_PREFIX = (b'{"operationName":"InsertCastVote","query":' + json.dumps(INSERT_CAST_VOTE).encode()
               + b',"variables":')
BALLOT_ID = re.compile(rb'"ballotId"\s*:\s*"([^"]+)"')
UUID_RE = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
FORM_HEADERS = {"Content-Type": "application/x-www-form-urlencoded"}

OUTCOMES = ("cast", "already_voted", "logged_in", "warmed", "failed")
ACTIONS = {"run": "vote", "run-login": "login", "warm": "warm"}
UNITS = {"vote": ("cast", "casts"), "login": ("logged_in", "logins"), "warm": ("warmed", "voters")}
WARM_MAX_ERRORS = 5
PHASE_ORDER = ("journey_ms", "keycloak_ms", "keycloak_ms:new", "keycloak_ms:existing", "broker", "sso_redirect",
               "auth", "login", "token", "GetVoterStatus", "event_url", "election_url", "summary_url", "style_url",
               "InsertCastVote")
REPORT_PHASES = ("journey_ms", "keycloak_ms", "GetVoterStatus", "InsertCastVote")

HASH_POLICY_NOTE = """\
Keycloak hash policy (realm-import crypto mismatch):
  The import stores every voter's credential as pbkdf2-sha256 with the CSV's
  num_of_iterations ({iterations}); windmill's import always writes pbkdf2-sha256.
  Keycloak verifies a login against the stored credential, then compares it with the
  realm's password policy. Unless the policy pins exactly
      hashAlgorithm(pbkdf2-sha256) and hashIterations({iterations})
  the first successful login re-hashes the password with the policy's algorithm
  (pbkdf2-sha512 when only the iterations are set, argon2 on Keycloak 26 when nothing
  is set) and writes the credential back. That first login then costs up to ~4x the
  CPU (argon2 measured ~115 ms vs ~25-30 ms) plus a credential UPDATE, so first-login
  numbers are inflated, and the re-hashed voters no longer measure the imported hash:
  don't reuse them for login timing.
  Set the event realm's password policy before the first login (Realm settings ->
  Authentication -> Policies -> Password policy: Hashing Algorithm pbkdf2-sha256,
  Hashing Iterations {iterations}). `prepare-ballots --password` checks it when it has
  Keycloak admin access."""


class Fatal(Exception):
    """Stops the command with a message (and how to fix it)."""


def fail(message, hint=None):
    raise Fatal(message + (f"\n  hint: {hint}" if hint else ""))


def log(*parts):
    print(time.strftime("%H:%M:%S"), *parts, flush=True)


def iso(t=None):
    t = time.time() if t is None else t
    return time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime(t)) + f".{int(t % 1 * 1000):03d}Z"


def parse_count(text):
    """10000 | 10k | 2.5m | 1_000_000."""
    m = re.fullmatch(r"\s*([0-9][0-9_]*(?:\.[0-9]+)?)\s*([kKmM]?)\s*", str(text))
    if not m:
        raise argparse.ArgumentTypeError(f"not a count: {text!r} (e.g. 25000, 100k, 2m)")
    value = Decimal(m.group(1).replace("_", "")) * {"": 1, "k": 1_000, "m": 1_000_000}[m.group(2).lower()]
    if value != value.to_integral_value() or value < 1:
        raise argparse.ArgumentTypeError(f"not a whole positive count: {text!r}")
    return int(value)


def compact(numbers):
    ranges, start = [], None
    numbers = sorted(numbers)
    for i, n in enumerate(numbers):
        if start is None:
            start = n
        if i + 1 == len(numbers) or numbers[i + 1] != n + 1:
            ranges.append(f"{start}" if start == n else f"{start}-{n}")
            start = None
    return ",".join(ranges)


def write_private(path, text):
    partial = Path(str(path) + ".partial")
    with open(os.open(partial, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), "w") as f:
        f.write(text)
    partial.replace(path)


def b64url(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def jwt_claims(token):
    return json.loads(base64.urlsafe_b64decode(token.split(".")[1] + "=="))


def sql_literal(value):
    return "'" + str(value).replace("'", "''") + "'"


def sql_array(values):
    return "array[" + ",".join(sql_literal(v) for v in values) + "]::text[]" if values else "array[]::text[]"


def is_local(url):
    return urllib.parse.urlsplit(url).hostname in LOCAL_HOSTS


def check_target(cfg, what):
    """Remote targets: no credentials over plain HTTP, and the user names the host the load goes to."""
    remote = [url for url in (cfg.keycloak_url, cfg.graphql_url) if not is_local(url)]
    if not remote:
        return
    plain = [url for url in remote if urllib.parse.urlsplit(url).scheme != "https"]
    if plain and not cfg.allow_http:
        fail(f"{plain[0]} is not HTTPS: tokens and passwords would travel in clear text",
             "use the https:// URL, or --allow-http inside an isolated network")
    host = urllib.parse.urlsplit(remote[0]).hostname
    log(f"target: {host}, event {cfg.event_id}: {what}")
    if cfg.confirm_host is None:
        if not sys.stdin.isatty():
            fail(f"remote target {host} not confirmed", f"pass --confirm-host {host}")
        cfg.confirm_host = input(f"Type {host} to continue: ").strip()
    if cfg.confirm_host != host:
        fail(f"the confirmed host {cfg.confirm_host!r} is not the target {host}; nothing was sent")


def client_version():
    """Identifies this file's content, so that a comparison can tell two versions of the client apart."""
    return hashlib.sha256(Path(__file__).read_bytes()).hexdigest()[:12]


def fork_context():
    return mp.get_context("fork" if "fork" in mp.get_all_start_methods() else "spawn")


# ================================================================ HTTP client
# http.client parses every response header through the email package and urllib adds
# its own layers; at ~14 requests per voter that was most of the client's CPU. This
# keep-alive HTTP/1.1 client does one sendall and buffered recv_into()s per request into
# a reused per-thread buffer, keeps one socket per thread and origin, splits each origin
# once, resolves DNS once a minute (rotating over the addresses), resumes TLS sessions
# on reconnects, and connects to the route target while keeping the original Host
# header (Keycloak URLs and MinIO signatures stay valid).

SSL_CONTEXT = None
RECV = threading.local()
ORIGINS = {}
DNS = {}


class StaleConnection(Exception):
    """A reused keep-alive connection was closed before any response byte."""


class Origin:
    __slots__ = ("key", "tls", "host", "target", "host_line")

    def __init__(self, scheme, netloc, routes):
        host, _, port = netloc.rpartition(":") if netloc.rfind(":") > netloc.rfind("]") else (netloc, "", "")
        port = int(port) if port else (443 if scheme == "https" else 80)
        self.tls = scheme == "https"
        self.host = host
        self.target = routes.get((host, port))  # None: resolve host via the DNS cache
        if self.target is None and is_ip(host):
            self.target = (host.strip("[]"), port)
        self.key = (scheme, netloc)
        self.host_line = f"Host: {netloc}"
        if self.target is None:
            self.target = (host, port, "dns")


def is_ip(host):
    try:
        socket.inet_pton(socket.AF_INET6 if ":" in host else socket.AF_INET, host.strip("[]"))
        return True
    except OSError:
        return False


def origin_of(url, routes):
    """(Origin, path with query) without urllib; origins are cached per process."""
    scheme, sep, rest = url.partition("://")
    if not sep:
        raise ValueError(f"not an absolute URL: {url[:80]}")
    slash = rest.find("/")
    netloc, path = (rest, "/") if slash < 0 else (rest[:slash], rest[slash:])
    if "?" in netloc:
        netloc, _, query = netloc.partition("?")
        path = "/?" + query
    hash_at = path.find("#")
    if hash_at >= 0:
        path = path[:hash_at]
    origin = ORIGINS.get((scheme, netloc))
    if origin is None:
        origin = ORIGINS[(scheme, netloc)] = Origin(scheme, netloc, routes)
    return origin, path


def resolve(host, port):
    """One address of host (IPv4 first), from a per-process cache refreshed every DNS_TTL s."""
    now = time.monotonic()
    entry = DNS.get((host, port))
    if entry is None or entry[0] < now:
        infos = socket.getaddrinfo(host, port, type=socket.SOCK_STREAM)
        v4 = [i[4][:2] for i in infos if i[0] == socket.AF_INET]
        entry = DNS[(host, port)] = [now + DNS_TTL, v4 or [i[4][:2] for i in infos], 0]
    entry[2] += 1
    return entry[1][entry[2] % len(entry[1])]


def header(headers, name):
    for key, value in headers:
        if key.lower() == name:
            return value
    return None


def read_response(sock, method):
    """(status, [(name, value)], body, keep_alive) of one HTTP/1.1 response."""
    buf = bytearray()
    scratch = getattr(RECV, "view", None)
    if scratch is None:
        scratch = RECV.view = memoryview(bytearray(262144))

    def more():
        n = sock.recv_into(scratch)
        if not n:
            if not buf:
                raise StaleConnection()
            raise ConnectionError("connection closed mid-response")
        buf.extend(scratch[:n])

    end = -1
    while end < 0:
        more()
        end = buf.find(b"\r\n\r\n")
    lines = buf[:end].decode("latin-1").split("\r\n")
    del buf[:end + 4]
    status = int(lines[0].split(" ", 2)[1])
    headers, length, chunked, close = [], None, False, lines[0].startswith("HTTP/1.0")
    for line in lines[1:]:
        name, _, value = line.partition(":")
        value = value.strip()
        headers.append((name, value))
        lower = name.lower()
        if lower == "content-length":
            length = int(value)
        elif lower == "transfer-encoding":
            chunked = "chunked" in value.lower()
        elif lower == "connection":
            close = "close" in value.lower()
    if method == "HEAD" or status in (204, 304) or status < 200:
        return status, headers, b"", not close
    if chunked:
        body, pos = bytearray(), 0
        while True:
            eol = buf.find(b"\r\n", pos)
            while eol < 0:
                more()
                eol = buf.find(b"\r\n", pos)
            size = int(bytes(buf[pos:eol]).split(b";")[0], 16)
            if size == 0:
                while buf.find(b"\r\n\r\n", pos) < 0:
                    more()
                return status, headers, bytes(body), not close
            start = eol + 2
            while len(buf) < start + size + 2:
                more()
            body += buf[start:start + size]
            pos = start + size + 2
    if length is not None:
        while len(buf) < length:
            more()
        return status, headers, bytes(buf[:length]), not close
    try:
        while True:
            more()
    except (ConnectionError, StaleConnection):
        pass
    return status, headers, bytes(buf), False


class Http:
    """One voter's client: own cookie jar, shared per-thread keep-alive sockets, byte counters."""

    local = threading.local()

    def __init__(self, cfg):
        self.timeout = cfg.timeout
        self.routes = cfg.routes
        self.cookies = {}
        self.tx = self.rx = self.connects = 0

    def _connect(self, origin):
        global SSL_CONTEXT
        target = origin.target
        address = resolve(target[0], target[1]) if len(target) == 3 else target
        try:
            sock = socket.create_connection(address, self.timeout)
        except OSError:
            DNS.pop((target[0], target[1]), None)
            raise
        sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        if origin.tls:
            if SSL_CONTEXT is None:
                SSL_CONTEXT = ssl.create_default_context()
            sessions = self.local.__dict__.setdefault("sessions", {})
            sock = SSL_CONTEXT.wrap_socket(sock, server_hostname=origin.host, session=sessions.get(origin.key))
        self.connects += 1
        return sock

    def _drop(self, pool, key):
        sock = pool.pop(key, None)
        if sock is not None:
            sock.close()

    def request(self, method, url, body=None, headers=None, cookies=False):
        origin, path = origin_of(url, self.routes)
        if isinstance(body, str):
            body = body.encode()
        lines = [f"{method} {path} HTTP/1.1", origin.host_line]
        if headers:
            lines.extend(f"{k}: {v}" for k, v in headers.items())
        if cookies and self.cookies:
            lines.append("Cookie: " + "; ".join(f"{k}={v}" for k, v in self.cookies.items()))
        if body is not None:
            lines.append(f"Content-Length: {len(body)}")
        message = ("\r\n".join(lines) + "\r\n\r\n").encode("latin-1") + (body or b"")
        pool = self.local.__dict__.setdefault("pool", {})
        key = origin.key
        for attempt in (0, 1):
            sock = pool.get(key)
            reused = sock is not None
            if sock is None:
                sock = pool[key] = self._connect(origin)
            try:
                sock.sendall(message)
                status, response_headers, data, keep = read_response(sock, method)
                break
            except (StaleConnection, BrokenPipeError, ConnectionResetError):
                # The server closed an idle keep-alive connection: the request never reached it.
                self._drop(pool, key)
                if attempt or not reused:
                    raise ConnectionError("connection closed by the server")
            except OSError:
                self._drop(pool, key)
                raise
        if origin.tls and not reused:
            session = sock.session
            if session is not None:
                self.local.sessions[key] = session
        self.tx += len(message)
        self.rx += len(data)
        if not keep:
            self._drop(pool, key)
        if cookies:
            for name, value in response_headers:
                if name.lower() == "set-cookie":
                    pair = value.split(";", 1)[0]
                    if "=" in pair:
                        k, v = pair.split("=", 1)
                        if v in ("", '""'):
                            self.cookies.pop(k.strip(), None)
                        else:
                            self.cookies[k.strip()] = v
        return status, response_headers, data


def timed(h, t, name, method, url, body=None, headers=None, cookies=False):
    at = time.perf_counter()
    result = h.request(method, url, body, headers, cookies)
    t[name] = t.get(name, 0.0) + (time.perf_counter() - at) * 1000
    return result


def get_json(cfg, url, headers=None, body=None, method=None):
    """One-off JSON call outside the measured path (setup, admin)."""
    status, _, data = Http(cfg).request(method or ("POST" if body is not None else "GET"), url, body, headers)
    try:
        return status, json.loads(data) if data else None
    except ValueError:
        return status, None


# ================================================================ routes

def docker(*args, timeout=10):
    try:
        result = subprocess.run(["docker", *args], capture_output=True, text=True, timeout=timeout,
                                stdin=subprocess.DEVNULL)
    except (OSError, subprocess.TimeoutExpired):
        return None
    return result.stdout if result.returncode == 0 else None


def published_ports():
    """{host port: (container name, container ip, container port)} of the running containers."""
    listing = docker("ps", "--format", "{{.Names}}\t{{.Ports}}")
    if listing is None:
        return None
    names = [line.split("\t", 1) for line in listing.splitlines() if "\t" in line]
    wanted = [name for name, ports in names if "->" in ports]
    if not wanted:
        return {}
    ips = {}
    inspect = docker("inspect", "-f", "{{.Name}}\t{{range .NetworkSettings.Networks}}{{.IPAddress}} {{end}}", *wanted)
    for line in (inspect or "").splitlines():
        name, _, addresses = line.partition("\t")
        first = next((a for a in addresses.split() if a), None)
        if first:
            ips[name.lstrip("/")] = first
    ports = {}
    for name, spec in names:
        if name not in ips:
            continue
        for part in spec.split(","):
            m = re.search(r"(?:0\.0\.0\.0|127\.0\.0\.1|\[::\]|::):(\d+)(?:-(\d+))?->(\d+)(?:-(\d+))?/tcp", part)
            if not m:
                continue
            h0, h1 = int(m.group(1)), int(m.group(2) or m.group(1))
            c0 = int(m.group(3))
            for offset in range(h1 - h0 + 1):
                ports.setdefault(h0 + offset, (name, ips[name], c0 + offset))
    return ports


def build_routes(cfg, urls):
    """Where each local origin is reached. auto: straight to the publishing container's IP
    (no docker-proxy, no port forwarding; works on the Docker host and in the devcontainer);
    --backend-host: every local origin to that host. Remote origins use the DNS cache."""
    routes, notes = {}, []
    remote = sorted({p.hostname for p in map(urllib.parse.urlsplit, urls) if p.hostname not in LOCAL_HOSTS})
    if remote:
        notes.append(f"{', '.join(remote)}: remote (cached DNS, keep-alive, TLS session reuse)")
    local = sorted({(p.hostname, p.port or (443 if p.scheme == "https" else 80))
                    for p in map(urllib.parse.urlsplit, urls) if p.hostname in LOCAL_HOSTS})
    if not local:
        return routes, notes
    if cfg.backend_host:
        for host, port in local:
            for h in LOCAL_HOSTS:
                routes[(h, port)] = (cfg.backend_host, port)
            notes.append(f"{host}:{port} -> {cfg.backend_host}:{port} (--backend-host)")
        return routes, notes
    if cfg.route == "off":
        return routes, notes + ["--route off: local origins as given"]
    ports = published_ports()
    if ports is None:
        return routes, notes + ["no docker CLI: local origins as given (use --backend-host if they don't answer)"]
    # Every published port, so presigned URLs on any local port (MinIO) go direct too.
    for port, (name, ip, cport) in ports.items():
        for h in LOCAL_HOSTS:
            routes[(h, port)] = (ip, cport)
    for host, port in local:
        if port in ports:
            name, ip, cport = ports[port]
            notes.append(f"{host}:{port} -> {ip}:{cport} ({name}, direct)")
        else:
            notes.append(f"{host}:{port}: no container publishes it, used as given")
    return routes, notes


def route_urls(cfg):
    urls = [cfg.keycloak_url, cfg.graphql_url]
    return urls + [LOCAL_STORAGE] if is_local(cfg.keycloak_url) else urls


# ================================================================ latency histograms

BUCKETS_PER_E = 1 / math.log(1.02)  # 2% wide buckets


def bucket(ms):
    return int(math.log(ms if ms > 0.01 else 0.01) * BUCKETS_PER_E)


def new_phase():
    return [0, 0.0, 0.0, Counter()]  # n, sum, max, buckets


def merge_phases(into, other):
    for name, (n, total, peak, hist) in other.items():
        p = into.get(name)
        if p is None:
            p = into[name] = new_phase()
        p[0] += n
        p[1] += total
        p[2] = max(p[2], peak)
        p[3].update(hist)


def summarize(phase):
    n, total, peak, hist = phase
    if not n:
        return None
    marks = {"p50": .5, "p90": .9, "p95": .95, "p99": .99}
    out, seen, pending = {"n": n, "mean": round(total / n, 1)}, 0, sorted(marks.items(), key=lambda kv: kv[1])
    for b in sorted(hist):
        seen += hist[b]
        while pending and seen >= pending[0][1] * n:
            out[pending.pop(0)[0]] = round(min(peak, math.exp((b + 0.5) / BUCKETS_PER_E)), 1)
        if not pending:
            break
    out["max"] = round(peak, 1)
    return out


class Stats:
    """Per worker process; threads record into it, the reporter thread takes deltas."""

    def __init__(self):
        self.lock = threading.Lock()
        self.in_flight = 0
        self.reset()

    def reset(self):
        self.outcomes, self.kinds, self.errors, self.phases = Counter(), Counter(), Counter(), {}
        self.tx = self.rx = self.connects = 0

    def begin(self):
        with self.lock:
            self.in_flight += 1

    def record(self, outcome, kind, t, error, h):
        buckets = [(name, ms, bucket(ms)) for name, ms in t.items()]
        with self.lock:
            self.in_flight -= 1
            self.outcomes[outcome] += 1
            if kind:
                self.kinds[kind] += 1
            if error:
                self.errors[error] += 1
            if h is not None:
                self.tx += h.tx
                self.rx += h.rx
                self.connects += h.connects
            phases = self.phases
            for name, ms, b in buckets:
                p = phases.get(name)
                if p is None:
                    p = phases[name] = new_phase()
                p[0] += 1
                p[1] += ms
                if ms > p[2]:
                    p[2] = ms
                p[3][b] += 1

    def take(self):
        with self.lock:
            delta = {"outcomes": self.outcomes, "kinds": self.kinds, "errors": self.errors,
                     "phases": self.phases, "tx": self.tx, "rx": self.rx, "connects": self.connects,
                     "in_flight": self.in_flight}
            self.reset()
        return delta


class Agg:
    def __init__(self):
        self.outcomes, self.kinds, self.errors, self.phases = Counter(), Counter(), Counter(), {}
        self.tx = self.rx = self.connects = 0
        self.cpu = 0.0
        self.started = time.time()

    def merge(self, delta, cpu):
        self.outcomes.update(delta["outcomes"])
        self.kinds.update(delta["kinds"])
        self.errors.update(delta["errors"])
        merge_phases(self.phases, delta["phases"])
        self.tx += delta["tx"]
        self.rx += delta["rx"]
        self.connects += delta["connects"]
        self.cpu += cpu

    def done(self):
        return sum(self.outcomes.values())

    def latency(self, names=None):
        return {name: summarize(p) for name, p in sorted(self.phases.items()) if names is None or name in names}


# ================================================================ host and container probes

class HostProbe:
    def __init__(self):
        self.prev = self._cpu()

    @staticmethod
    def _cpu():
        try:
            with open("/proc/stat") as f:
                return [int(x) for x in f.readline().split()[1:9]]
        except OSError:
            return None

    def sample(self):
        out = {}
        try:
            with open("/proc/loadavg") as f:
                load = f.read().split()
            out.update(load1=float(load[0]), load5=float(load[1]), load15=float(load[2]),
                       runnable=int(load[3].split("/")[0]))
        except (OSError, ValueError, IndexError):
            pass
        cur = self._cpu()
        if cur and self.prev:
            d = [a - b for a, b in zip(cur, self.prev)]
            total = sum(d) or 1
            out.update(cpu_busy_pct=round(100 * (total - d[3] - d[4]) / total, 1),
                       cpu_iowait_pct=round(100 * d[4] / total, 1), cpu_steal_pct=round(100 * d[7] / total, 1))
        self.prev = cur
        try:
            with open("/proc/pressure/cpu") as f:
                out["psi_cpu_some_avg10"] = float(f.readline().split()[1].split("=")[1])
        except (OSError, ValueError, IndexError):
            pass
        try:
            with open("/proc/meminfo") as f:
                mem = dict(line.split(":", 1) for line in f)
            out["mem_available_mb"] = int(mem["MemAvailable"].split()[0]) // 1024
        except (OSError, KeyError, ValueError):
            pass
        try:
            with open("/proc/net/sockstat") as f:
                for line in f:
                    if line.startswith("TCP:"):
                        v = line.split()
                        stats = dict(zip(v[1::2], v[2::2]))
                        out.update(tcp_inuse=int(stats.get("inuse", 0)), tcp_timewait=int(stats.get("tw", 0)))
        except (OSError, ValueError):
            pass
        return out


class ContainerProbe:
    """Per-container CPU and memory from cgroup v2 files; only visible on the Docker host."""

    def __init__(self):
        self.paths, self.prev, self.reason = {}, {}, None
        listing = docker("ps", "--no-trunc", "--format", "{{.ID}}\t{{.Names}}")
        if listing is None:
            self.reason = "no docker CLI"
            return
        for line in listing.splitlines():
            cid, _, name = line.partition("\t")
            for base in (f"/sys/fs/cgroup/system.slice/docker-{cid}.scope", f"/sys/fs/cgroup/docker/{cid}"):
                if os.path.exists(base + "/cpu.stat"):
                    self.paths[name] = base
                    break
        if not self.paths:
            self.reason = "container cgroups not visible (run on the Docker host for per-container numbers)"
        self.at = time.time()
        self.prev = {name: self._usage(path) for name, path in self.paths.items()}

    @staticmethod
    def _usage(path):
        try:
            with open(path + "/cpu.stat") as f:
                return int(f.readline().split()[1])
        except (OSError, ValueError, IndexError):
            return None

    def sample(self):
        if not self.paths:
            return None
        now, out = time.time(), {}
        span = max(now - self.at, 1e-6)
        for name, path in self.paths.items():
            usage = self._usage(path)
            entry = {}
            if usage is not None and self.prev.get(name) is not None:
                entry["cores"] = round((usage - self.prev[name]) / 1e6 / span, 2)
            self.prev[name] = usage
            try:
                with open(path + "/memory.current") as f:
                    entry["mem_mb"] = int(f.read()) // 1048576
            except (OSError, ValueError):
                pass
            if entry:
                out[name] = entry
        self.at = now
        return out


def cpu_seconds():
    r = resource.getrusage(resource.RUSAGE_SELF)
    return r.ru_utime + r.ru_stime


# ================================================================ sampler (parent)

def full_load(samples, concurrency, ramp, outcome):
    """(rate per second, seconds) over the samples taken at full load: after the ramp, with nearly all
    voters in flight. The ramp and the end of a batch, when voters run out, are left out. Rate None: no such sample."""
    at_full = [s for s in samples if s["elapsed_s"] - s["interval_s"] >= max(ramp, 1)
               and s["in_flight"] >= FULL_LOAD_SHARE * concurrency]
    seconds = sum(s["interval_s"] for s in at_full)
    done = sum(s["outcomes"].get(outcome, 0) for s in at_full)
    return (round(done / seconds, 2) if seconds else None), round(seconds, 1)


class Sampler:
    def __init__(self, cfg, path):
        self.cfg, self.path = cfg, path
        self.f = open(path, "a", buffering=1)
        self.host = HostProbe()
        self.containers = ContainerProbe() if cfg.containers == "auto" else None
        self.run = Agg()
        self.batch = self.interval = self.report = None
        self.in_flight = {}
        self.last_host = {}
        self.warm_mark = 0
        self.cpu_mark = cpu_seconds()
        self.write({"type": "run", "ts": iso(), "epoch": round(time.time(), 3), "mode": cfg.mode,
                    "set": str(cfg.set_dir), "batches": cfg.batch_list, "concurrency": cfg.concurrency,
                    "processes": cfg.processes, "voters_per_process": cfg.thread_counts,
                    "sample_every_s": cfg.sample_every, "report_every_s": cfg.report_every,
                    "routes": cfg.route_notes, "limit": cfg.limit, "fraction": cfg.fraction,
                    "keycloak_url": cfg.keycloak_url, "graphql_url": cfg.graphql_url,
                    "event_id": cfg.event_id, "batch_size": cfg.batch_size, "ramp": cfg.ramp,
                    "areas": len(cfg.manifest.get("areas") or []) or None, "client_version": client_version(),
                    "host_cpus": os.cpu_count(), "argv": sys.argv[1:],
                    "containers": (self.containers.reason or sorted(self.containers.paths))
                    if self.containers else "off"})

    def write(self, record):
        self.f.write(json.dumps(record, separators=(",", ":")) + "\n")

    def begin_batch(self, batch, planned):
        self.batch_no, self.planned = batch, planned
        self.batch = Agg()
        self.interval, self.report = Agg(), Agg()
        self.in_flight = {}
        self.load_samples = []
        now = time.time()
        # Workers report at t0 + k*S; sampling a bit later catches every worker's k-th report.
        self.cfg.batch_t0 = now
        self.next_sample = now + 1.3 * self.cfg.sample_every
        self.next_report = now + self.cfg.report_every + 0.3 * self.cfg.sample_every

    def add(self, wid, delta, cpu):
        for agg in (self.run, self.batch, self.interval, self.report):
            agg.merge(delta, cpu)
        self.in_flight[wid] = delta["in_flight"]

    def tick(self, final=False):
        now = time.time()
        if final or now >= self.next_sample:
            self.sample(now)
            while self.next_sample <= now:
                self.next_sample += self.cfg.sample_every
        if not final and now >= self.next_report:
            self.print_progress(now)
            while self.next_report <= now:
                self.next_report += self.cfg.report_every

    def sample(self, now):
        own = cpu_seconds()
        a, b = self.interval, self.batch
        a.cpu += own - self.cpu_mark
        self.cpu_mark = own
        span = max(now - a.started, 1e-6)
        record = {
            "type": "sample", "ts": iso(now), "epoch": round(now, 3), "mode": self.cfg.mode,
            "batch": self.batch_no, "elapsed_s": round(now - b.started, 1), "interval_s": round(span, 2),
            "planned": self.planned, "done": b.done(), "in_flight": sum(self.in_flight.values()),
            "outcomes": dict(a.outcomes), "rate_per_s": {o: round(n / span, 2) for o, n in a.outcomes.items()},
            "batch_rate_per_s": round(b.outcomes[self.cfg.unit_outcome] / max(now - b.started, 1e-6), 2),
            "kinds": dict(a.kinds), "errors": dict(a.errors.most_common(20)), "latency_ms": a.latency(),
            "client": {"cpu_s": round(a.cpu, 3), "cores": round(a.cpu / span, 2),
                       "tx_mbps": round(a.tx * 8 / span / 1e6, 2), "rx_mbps": round(a.rx * 8 / span / 1e6, 2),
                       "new_connections": a.connects},
            "host": self.host.sample(),
        }
        if self.containers is not None:
            record["containers"] = self.containers.sample()
        self.write(record)
        self.load_samples.append({k: record[k] for k in ("elapsed_s", "interval_s", "in_flight", "outcomes")})
        self.last_host = record["host"]
        self.interval = Agg()

    def print_progress(self, now):
        a, b = self.report, self.batch
        span = max(now - a.started, 1e-6)
        unit = self.cfg.unit_outcome
        host = self.last_host
        parts = [f"b{self.batch_no} {b.done()}/{self.planned}",
                 f"{a.outcomes[unit] / span:.1f} {self.cfg.unit}/s (batch {b.outcomes[unit] / max(now - b.started, 1e-6):.1f})",
                 f"in-flight {sum(self.in_flight.values())}"]
        if self.cfg.action == "warm":
            sent = self.cfg.warm_sent.value
            parts.append(f"{(sent - self.warm_mark) / span:.0f} status queries/s, {self.cfg.warm_failed.value} failed")
            self.warm_mark = sent
        if b.outcomes["already_voted"]:
            parts.append(f"skipped {b.outcomes['already_voted']}")
        parts.append(f"failed {b.outcomes['failed']}" + (f" (+{a.outcomes['failed']})" if a.outcomes["failed"] else ""))
        for name in ("journey_ms", "keycloak_ms"):
            q = summarize(a.phases[name]) if name in a.phases else None
            if q:
                parts.append(f"{name[:-3]} p50 {q['p50']:.0f} p95 {q['p95']:.0f} ms")
        parts.append(f"client {a.cpu / span:.1f} cores")
        if "cpu_busy_pct" in host:
            parts.append(f"host {host['cpu_busy_pct']:.0f}% load {host.get('load1', 0):.1f}")
        log("  " + " | ".join(parts))
        if a.errors:
            log("    errors: " + "; ".join(f"{n}x {e}" for e, n in a.errors.most_common(3)))
        self.report = Agg()

    def end_batch(self, extra):
        self.tick(final=True)
        b = self.batch
        elapsed = time.time() - b.started
        full_rate, full_seconds = full_load(self.load_samples, self.cfg.concurrency, self.cfg.ramp,
                                            self.cfg.unit_outcome)
        result = {
            "batch": self.batch_no, "mode": self.cfg.mode, "planned": self.planned,
            **{o: b.outcomes[o] for o in OUTCOMES}, "new_users": b.kinds["new"], "existing_users": b.kinds["existing"],
            "errors": dict(b.errors.most_common(20)), "concurrency": self.cfg.concurrency,
            "processes": self.cfg.processes, "elapsed_seconds": round(elapsed, 1),
            "per_second": round(b.outcomes[self.cfg.unit_outcome] / elapsed, 2) if elapsed else 0,
            "full_load_per_second": full_rate, "full_load_seconds": full_seconds,
            "unit": self.cfg.unit, "client_cpu_ms_per_voter": round(b.cpu * 1000 / max(1, b.done()), 2),
            "client_cores_busy": round(b.cpu / elapsed, 2) if elapsed else 0,
            "client_mb_sent": round(b.tx / 1e6, 1), "client_mb_received": round(b.rx / 1e6, 1),
            "new_connections": b.connects, "latency_ms": b.latency(), "started_at": iso(b.started), **extra,
        }
        self.write({"type": "batch", "ts": iso(), **result})
        return result

    def close(self, summary):
        self.write({"type": "summary", "ts": iso(), **summary})
        self.f.close()


# ================================================================ SAML IdP (signing, responses, voters)

SAML_NS = "urn:oasis:names:tc:SAML:2.0:assertion"
SAMLP_NS = "urn:oasis:names:tc:SAML:2.0:protocol"
DS_NS = "http://www.w3.org/2000/09/xmldsig#"
EXC_C14N = "http://www.w3.org/2001/10/xml-exc-c14n#"
SHA256_DIGEST_INFO = bytes.fromhex("3031300d060960864801650304020105000420")


def der_element(der, i):
    tag, length, i = der[i], der[i + 1], i + 2
    if length & 0x80:
        size = length & 0x7F
        length, i = int.from_bytes(der[i:i + size], "big"), i + size
    return tag, i, i + length


def der_children(der, start, end):
    children = []
    while start < end:
        tag, body, start = der_element(der, start)
        children.append((tag, body, start))
    return children


def rsa_numbers(der):
    """RSA private key numbers from PKCS#8 or PKCS#1 DER."""
    tag, body, end = der_element(der, 0)
    parts = der_children(der, body, end)
    if len(parts) == 3 and parts[1][0] == 0x30 and parts[2][0] == 0x04:  # PKCS#8 wrapper
        der = der[parts[2][1]:parts[2][2]]
        tag, body, end = der_element(der, 0)
        parts = der_children(der, body, end)
    numbers = [int.from_bytes(der[s:e], "big") for t, s, e in parts if t == 0x02]
    if len(numbers) < 9:
        fail("not an RSA private key")
    return dict(zip(("version", "n", "e", "d", "p", "q", "dp", "dq", "qinv"), numbers))


def pem_body(path):
    return pem_text_body(Path(path).read_text())


def pem_text_body(text):
    """Base64 body of a PEM or bare-base64 text, whitespace removed."""
    return "".join("".join(line.split()) for line in text.splitlines() if not line.strip().startswith("-----"))


def cert_fingerprint(body):
    return hashlib.sha256(base64.b64decode(body)).hexdigest()


def idp_certificates(config):
    """Bodies of the IdP's signing certificates: comma-separated, each PEM (with or without
    BEGIN/END lines) or bare base64, as Keycloak accepts them."""
    return {pem_text_body(part) for part in (config.get("signingCertificate") or "").split(",") if part.strip()}


class RsaSigner:
    """RSASSA-PKCS1-v1_5 SHA-256: the `cryptography` package when installed, else CRT in pure Python."""

    def __init__(self, key):
        self.key, self.native = key, None
        try:
            from cryptography.hazmat.primitives import hashes
            from cryptography.hazmat.primitives.asymmetric import padding, rsa
            native = rsa.RSAPrivateNumbers(key["p"], key["q"], key["d"], key["dp"], key["dq"], key["qinv"],
                                           rsa.RSAPublicNumbers(key["e"], key["n"])).private_key()
            pad, sha = padding.PKCS1v15(), hashes.SHA256()
            self.native = lambda data: native.sign(data, pad, sha)
        except ImportError:
            pass

    def sign(self, data):
        if self.native:
            return self.native(data)
        k = self.key
        size = (k["n"].bit_length() + 7) // 8
        encoded = (b"\x00\x01" + b"\xff" * (size - 3 - len(SHA256_DIGEST_INFO) - 32) + b"\x00"
                   + SHA256_DIGEST_INFO + hashlib.sha256(data).digest())
        m = int.from_bytes(encoded, "big")
        s1, s2 = pow(m % k["p"], k["dp"], k["p"]), pow(m % k["q"], k["dq"], k["q"])
        return (s2 + ((k["qinv"] * (s1 - s2)) % k["p"]) * k["q"]).to_bytes(size, "big")


def has_cryptography():
    try:
        import cryptography  # noqa: F401
        return True
    except ImportError:
        return False


# The XML is written directly in its exclusive-C14N form (sorted attributes, no
# self-closing tags, namespaces declared where first used), so the digest and the
# signature cover exactly the bytes Keycloak canonicalizes.

def xml_text(value):
    return str(value).replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace("\r", "&#xD;")


def xml_attr(value):
    return (str(value).replace("&", "&amp;").replace("<", "&lt;").replace('"', "&quot;")
            .replace("\t", "&#x9;").replace("\n", "&#xA;").replace("\r", "&#xD;"))


def instant(t):
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(t))


def saml_id():
    return "_" + secrets.token_hex(20)


def saml_response(idp, signer, cert, name_id, attributes, validity):
    """Base64 unsolicited (IdP-initiated) Response with a signed Assertion."""
    now = time.time()
    aid = saml_id()
    values = "".join(
        f'<saml:Attribute Name="{xml_attr(name)}" NameFormat="urn:oasis:names:tc:SAML:2.0:attrname-format:basic">'
        f'<saml:AttributeValue>{xml_text(value)}</saml:AttributeValue></saml:Attribute>'
        for name, value in attributes)
    issuer = f'<saml:Issuer>{xml_text(idp["idp_entity_id"])}</saml:Issuer>'
    rest = (
        f'<saml:Subject><saml:NameID Format="urn:oasis:names:tc:SAML:2.0:nameid-format:persistent" '
        f'SPNameQualifier="{xml_attr(idp["sp_entity_id"])}">{xml_text(name_id)}</saml:NameID>'
        f'<saml:SubjectConfirmation Method="urn:oasis:names:tc:SAML:2.0:cm:bearer">'
        f'<saml:SubjectConfirmationData NotOnOrAfter="{instant(now + validity)}" Recipient="{xml_attr(idp["acs_url"])}">'
        f'</saml:SubjectConfirmationData></saml:SubjectConfirmation></saml:Subject>'
        f'<saml:Conditions NotBefore="{instant(now - 30)}" NotOnOrAfter="{instant(now + validity)}">'
        f'<saml:AudienceRestriction><saml:Audience>{xml_text(idp["sp_entity_id"])}</saml:Audience>'
        f'</saml:AudienceRestriction></saml:Conditions>'
        f'<saml:AuthnStatement AuthnInstant="{instant(now)}" SessionIndex="{saml_id()}"><saml:AuthnContext>'
        f'<saml:AuthnContextClassRef>urn:oasis:names:tc:SAML:2.0:ac:classes:Password</saml:AuthnContextClassRef>'
        f'</saml:AuthnContext></saml:AuthnStatement>'
        f'<saml:AttributeStatement>{values}</saml:AttributeStatement></saml:Assertion>')
    head = f'<saml:Assertion xmlns:saml="{SAML_NS}" ID="{aid}" IssueInstant="{instant(now)}" Version="2.0">'
    digest = base64.b64encode(hashlib.sha256((head + issuer + rest).encode()).digest()).decode()
    signed_info = (
        f'<ds:SignedInfo xmlns:ds="{DS_NS}"><ds:CanonicalizationMethod Algorithm="{EXC_C14N}">'
        f'</ds:CanonicalizationMethod><ds:SignatureMethod Algorithm="http://www.w3.org/2001/04/xmldsig-more#rsa-sha256">'
        f'</ds:SignatureMethod><ds:Reference URI="#{aid}"><ds:Transforms>'
        f'<ds:Transform Algorithm="http://www.w3.org/2000/09/xmldsig#enveloped-signature"></ds:Transform>'
        f'<ds:Transform Algorithm="{EXC_C14N}"></ds:Transform></ds:Transforms>'
        f'<ds:DigestMethod Algorithm="http://www.w3.org/2001/04/xmlenc#sha256"></ds:DigestMethod>'
        f'<ds:DigestValue>{digest}</ds:DigestValue></ds:Reference></ds:SignedInfo>')
    signature_value = base64.b64encode(signer.sign(signed_info.encode())).decode()
    in_place = signed_info.replace(f' xmlns:ds="{DS_NS}"', "", 1)
    signature = (
        f'<ds:Signature xmlns:ds="{DS_NS}">{in_place}'
        f'<ds:SignatureValue>{signature_value}</ds:SignatureValue><ds:KeyInfo><ds:X509Data>'
        f'<ds:X509Certificate>{cert}</ds:X509Certificate></ds:X509Data></ds:KeyInfo></ds:Signature>')
    response = (
        f'<samlp:Response xmlns:samlp="{SAMLP_NS}" xmlns:saml="{SAML_NS}" Destination="{xml_attr(idp["acs_url"])}" '
        f'ID="{saml_id()}" IssueInstant="{instant(now)}" Version="2.0">{issuer}'
        f'<samlp:Status><samlp:StatusCode Value="urn:oasis:names:tc:SAML:2.0:status:Success"></samlp:StatusCode>'
        f'</samlp:Status>{head + issuer + signature + rest}</samlp:Response>')
    return base64.b64encode(response.encode()).decode()


def voter_uuid(namespace, number):
    raw = bytearray(hashlib.sha256(f"{namespace}:{number}".encode()).digest()[:16])
    raw[6] = (raw[6] & 0x0F) | 0x80  # version 8
    raw[8] = (raw[8] & 0x3F) | 0x80  # RFC 4122 variant
    h = raw.hex()
    return f"{h[:8]}-{h[8:12]}-{h[12:16]}-{h[16:20]}-{h[20:]}"


def saml_voter(m, batch, row):
    """(uuid, area, region, precinct) of SAML voter g = batch*batch_size + row (area = row mod K)."""
    areas = m["areas"]
    k = len(areas)
    area = areas[row % k]
    keys = area["keys"]
    key = keys[(batch * m["rows_per_area"] + row // k) % len(keys)]
    region, _, precinct = key.partition(m["separator"])
    return voter_uuid(m["namespace"], batch * m["batch_size"] + row), area, region, precinct


SIGN_STATE = None


def init_saml_signer(idp, key_path, cert_path, validity):
    global SIGN_STATE
    SIGN_STATE = (idp, RsaSigner(rsa_numbers(base64.b64decode(pem_body(key_path)))), pem_body(cert_path), validity)


def sign_saml_form(spec):
    """spec = (name_id, [(attribute, value)]) -> urlencoded IdP auto-POST form body."""
    idp, signer, cert, validity = SIGN_STATE
    name_id, attributes = spec
    return urllib.parse.urlencode({"SAMLResponse": saml_response(idp, signer, cert, name_id, attributes,
                                                                 validity)}).encode()


# ================================================================ journeys

class JourneyError(Exception):
    pass


def error_detail(status, body):
    if status != 200:
        return f"HTTP {status}"
    errors = (body or {}).get("errors") or []
    if not errors:
        return "unexpected response"
    message = UUID_RE.sub("<id>", str(errors[0].get("message", "")))
    code = (errors[0].get("extensions") or {}).get("code", "")
    return f"{code} {message}".strip()[:120]


LOGIN_FORM = re.compile(r'<form[^>]*id="kc-form-login"[^>]*>(.*?)</form>', re.S)
LOGIN_ACTION = re.compile(r'<form[^>]*id="kc-form-login"[^>]*action="([^"]+)"')
INPUT_TAG = re.compile(r"<input\b[^>]*>")
NAME_ATTR = re.compile(r'\bname="([^"]*)"')
VALUE_ATTR = re.compile(r'\bvalue="([^"]*)"')
ANY_FORM = re.compile(r"<form\b[^>]*>.*?</form>", re.S | re.I)
ACTION_ATTR = re.compile(r'\baction="([^"]*)"')


def form_fields(markup):
    fields = {}
    for tag in INPUT_TAG.findall(markup):
        name = NAME_ATTR.search(tag)
        if name:
            value = VALUE_ATTR.search(tag)
            fields[name.group(1)] = html.unescape(value.group(1)) if value else ""
    return fields


def page_message(page):
    """Short, low-cardinality reason from a Keycloak error page."""
    body = re.sub(r"<(script|style)\b.*?</\1>", " ", page, flags=re.S | re.I)
    for pattern in (r'class="[^"]*kc-error-alert-text[^"]*"[^>]*>(.*?)</span>',
                    r'id="kc-error-message"[^>]*>(.*?)</div>', r'class="[^"]*alert[^"]*"[^>]*>(.*?)</div>',
                    r'<h1[^>]*>(.*?)</h1>'):
        m = re.search(pattern, body, re.S | re.I)
        if m:
            message = re.sub(r"\s+", " ", re.sub(r"<[^>]+>", " ", m.group(1))).strip()
            if message:
                return html.unescape(message)[:100]
    return "unexpected page"


def pkce():
    state, nonce, verifier = (b64url(secrets.token_bytes(n)) for n in (24, 24, 32))
    return state, nonce, verifier, b64url(hashlib.sha256(verifier.encode()).digest())


def kc_node(h):
    session = h.cookies.get("AUTH_SESSION_ID", "")
    return session.rpartition(".")[2] if "." in session else None


def exchange_code(cfg, h, t, location, state, nonce, verifier):
    callback = dict(urllib.parse.parse_qsl(location.partition("#")[2]))
    if callback.get("state") != state or not callback.get("code"):
        raise JourneyError("oauth callback mismatch")
    status, _, data = timed(h, t, "token", "POST", cfg.oidc + "token", urllib.parse.urlencode({
        "grant_type": "authorization_code", "code": callback["code"], "client_id": CLIENT_ID,
        "redirect_uri": cfg.login_url, "code_verifier": verifier}), FORM_HEADERS, cookies=True)
    tokens = json.loads(data) if status == 200 else {}
    if not tokens.get("access_token") or not tokens.get("id_token"):
        raise JourneyError(f"token HTTP {status}")
    if jwt_claims(tokens["id_token"]).get("nonce") != nonce:
        raise JourneyError("oidc nonce mismatch")
    return tokens["access_token"]


def password_login(cfg, h, t, username):
    """Voting-portal login: authorization request (PKCE), login form POST, code exchange."""
    state, nonce, verifier, challenge = pkce()
    params = {"client_id": CLIENT_ID, "redirect_uri": cfg.login_url, "response_type": "code",
              "response_mode": "fragment", "scope": "openid", "ui_locales": "en", "state": state,
              "nonce": nonce, "code_challenge": challenge, "code_challenge_method": "S256"}
    status, _, page = timed(h, t, "auth", "GET", cfg.oidc + "auth?" + urllib.parse.urlencode(params), cookies=True)
    if status != 200:
        raise JourneyError(f"auth HTTP {status}")
    page = page.decode("utf-8", "replace")
    form, action = LOGIN_FORM.search(page), LOGIN_ACTION.search(page)
    if not form or not action:
        raise JourneyError("unsupported login form")
    fields = form_fields(form.group(1))
    fields.update(username=username, password=cfg.password)
    status, headers, _ = timed(h, t, "login", "POST", html.unescape(action.group(1)),
                               urllib.parse.urlencode(fields), FORM_HEADERS, cookies=True)
    location = header(headers, "location") or ""
    if status != 302 or not location.startswith(cfg.login_url):
        raise JourneyError("login rejected" if status == 200 else f"login HTTP {status}")
    node = kc_node(h)
    token = exchange_code(cfg, h, t, location, state, nonce, verifier)
    t["keycloak_ms"] = t["auth"] + t["login"] + t["token"]
    if node:
        t["keycloak_ms@" + node] = t["keycloak_ms"]
    return token


def saml_login(cfg, h, t, form_body):
    """IdP-initiated SAML login up to the portal, then the portal's OIDC login.
    Returns (access token, "new" | "existing")."""
    kind, phase, method, url, body = "existing", "broker", "POST", cfg.acs_url, form_body
    for _ in range(12):
        status, headers, data = timed(h, t, phase, method, url, body,
                                      FORM_HEADERS if method == "POST" else None, cookies=True)
        if status in (301, 302, 303, 307):
            location = urllib.parse.urljoin(url, header(headers, "location") or "")
            if location.startswith(cfg.login_url):
                break
            if "first-broker-login" in location:
                kind = "new"
            method, url, body = "GET", location, None
            continue
        page = data.decode("utf-8", "replace")
        form = ANY_FORM.search(page) if status == 200 else None
        fields = form_fields(form.group(0)) if form else {}
        if "SAMLResponse" not in fields:
            raise JourneyError(f"{phase} HTTP {status}: {page_message(page)}" if status != 200
                               else f"{phase} rejected: {page_message(page)}")
        action = ACTION_ATTR.search(form.group(0))
        phase, method = "sso_redirect", "POST"
        url = urllib.parse.urljoin(url, html.unescape(action.group(1)) if action else "")
        body = urllib.parse.urlencode(fields)
    else:
        raise JourneyError("too many redirects")
    node = kc_node(h)
    state, nonce, verifier, challenge = pkce()
    params = {"client_id": CLIENT_ID, "redirect_uri": cfg.login_url, "response_type": "code",
              "response_mode": "fragment", "scope": "openid", "state": state, "nonce": nonce,
              "code_challenge": challenge, "code_challenge_method": "S256"}
    status, headers, data = timed(h, t, "auth", "GET", cfg.oidc + "auth?" + urllib.parse.urlencode(params),
                                  cookies=True)
    location = header(headers, "location") or ""
    if status != 302 or not location.startswith(cfg.login_url):
        raise JourneyError(f"auth HTTP {status}: {page_message(data.decode('utf-8', 'replace'))}")
    token = exchange_code(cfg, h, t, location, state, nonce, verifier)
    t["keycloak_ms"] = sum(t.get(p, 0.0) for p in ("broker", "sso_redirect", "auth", "token"))
    t[f"keycloak_ms:{kind}"] = t["keycloak_ms"]
    if node:
        t["keycloak_ms@" + node] = t["keycloak_ms"]
    return token, kind


def election_of(cfg, item):
    return (item.area or {}).get("election_id") or cfg.election_id


def fetch_status(cfg, h, t, auth, election_id):
    status, _, data = timed(h, t, "GetVoterStatus", "POST", cfg.graphql_url, cfg.status_body, auth)
    body = json.loads(data) if status == 200 else {}
    files = (body.get("data") or {}).get("get_ballot_files_urls") or {}
    if body.get("errors") or files.get("event_id") != cfg.event_id:
        raise JourneyError(f"status rejected: {error_detail(status, body)}")
    voted = any(v.get("election_id") == election_id for v in body["data"].get("sequent_backend_cast_vote") or [])
    file = next((f for f in files.get("files") or [] if f.get("election_id") == election_id), None)
    return voted, file


def fetch_publications(cfg, h, t, file, election_id):
    """The portal's four publication downloads; ids are checked without parsing the documents."""
    urls = file.get("urls") or {}
    for binding, expected in (("event_url", cfg.event_id), ("election_url", election_id),
                              ("summary_url", file["id"]), ("style_url", file["id"])):
        url = urls.get(binding)
        if not url:
            raise JourneyError(f"publication binding missing: {binding}")
        status, _, data = timed(h, t, binding, "GET", url)
        if status == 200 and (f'"id":"{expected}"'.encode() in data or f'"id": "{expected}"'.encode() in data):
            continue
        try:
            ok = status == 200 and json.loads(data).get("id") == expected
        except ValueError:
            ok = False
        if not ok:
            raise JourneyError(f"publication {binding} HTTP {status}")


def vote(cfg, h, t, access_token, item):
    auth = {"Authorization": "Bearer " + access_token, "Content-Type": "application/json"}
    election_id = election_of(cfg, item)
    voted, file = fetch_status(cfg, h, t, auth, election_id)
    if voted:
        return "already_voted"
    style_id, version = (item.area["style_id"], item.area["publication_version"]) if item.area \
        else (cfg.style_id, cfg.publication_version)
    if not file or file.get("id") != style_id or file.get("version") != version:
        raise JourneyError("publication changed since the ballots were encrypted")
    fetch_publications(cfg, h, t, file, election_id)
    status, _, data = timed(h, t, "InsertCastVote", "POST", cfg.graphql_url, item.cast_body, auth)
    body = json.loads(data) if status == 200 else {}
    receipt = (body.get("data") or {}).get("insert_cast_vote") or {}
    if body.get("errors") or receipt.get("ballot_id") != item.ballot_id \
            or receipt.get("election_id") != election_id or receipt.get("election_event_id") != cfg.event_id \
            or (item.area and receipt.get("area_id") != item.area["id"]):
        raise JourneyError(f"cast rejected: {error_detail(status, body)}")
    return "cast"


def warm(cfg, h, access_token):
    """Repeat the status query (Hasura and harvest) for --seconds or until the token runs out. Never casts."""
    auth = {"Authorization": "Bearer " + access_token, "Content-Type": "application/json"}
    until = min(time.time() + cfg.seconds, jwt_claims(access_token)["exp"] - 15)
    clients = [Http(cfg) for _ in range(cfg.threads)]

    def loop(client):
        errors = 0
        while time.time() < until and errors < WARM_MAX_ERRORS:
            try:
                fetch_status(cfg, client, {}, auth, None)
                counter = cfg.warm_sent
            except (JourneyError, OSError, ValueError):
                errors += 1
                counter = cfg.warm_failed
            with counter.get_lock():
                counter.value += 1

    pool = [threading.Thread(target=loop, args=(client,), daemon=True) for client in clients]
    for thread in pool:
        thread.start()
    for thread in pool:
        thread.join()
    for client in clients:
        h.tx, h.rx, h.connects = h.tx + client.tx, h.rx + client.rx, h.connects + client.connects
    return "warmed"


def one_voter(cfg, item, h, t):
    """Returns (outcome, kind); raises on failure. Phases land in t as they finish."""
    started = time.perf_counter()
    kind = None
    if cfg.login == "password":
        token = password_login(cfg, h, t, item.username)
    else:
        token, kind = saml_login(cfg, h, t, item.form)
        if jwt_claims(token).get("preferred_username") != item.username:
            raise JourneyError("token for another user")
    if cfg.action == "vote":
        outcome = vote(cfg, h, t, token, item)
    else:
        outcome = warm(cfg, h, token) if cfg.action == "warm" else "logged_in"
    t["journey_ms"] = (time.perf_counter() - started) * 1000
    return outcome, kind


class Item:
    __slots__ = ("row", "username", "area", "form", "ballot_id", "cast_body")

    def __init__(self, row, username, area=None, form=None, ballot_id=None, cast_body=None):
        self.row, self.username, self.area, self.form = row, username, area, form
        self.ballot_id, self.cast_body = ballot_id, cast_body


# ================================================================ worker processes

LONG_NUMBER = re.compile(r"\d{4,}|(?<=[A-Za-z]-)\d+")


def error_key(text):
    """Low-cardinality error key: ids and long numbers (voter numbers, ports) collapsed."""
    return LONG_NUMBER.sub("<n>", UUID_RE.sub("<id>", text))[:120]


def worker_main(cfg, wid, items, threads, first_thread, out, stop):
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    threading.stack_size(512 * 1024)
    stats = Stats()
    source = iter(items)
    take = threading.Lock()

    def voter_thread(k):
        if cfg.ramp:
            time.sleep(cfg.ramp * (first_thread + k) / cfg.concurrency)
        while not stop.is_set():
            with take:
                item = next(source, None)
            if item is None:
                return
            stats.begin()
            t, h, kind, error = {}, None, None, None
            try:
                h = Http(cfg)
                outcome, kind = one_voter(cfg, item, h, t)
            except Exception as e:  # every failure is counted, never retried
                outcome = "failed"
                error = error_key(str(e) if isinstance(e, JourneyError) else f"{type(e).__name__}: {e}")
            stats.record(outcome, kind, t, error, h)

    pool = [threading.Thread(target=voter_thread, args=(k,), daemon=True) for k in range(threads)]
    for thread in pool:
        thread.start()
    cpu_mark = cpu_seconds()
    deadline = cfg.batch_t0
    while True:
        deadline += cfg.sample_every  # same fixed schedule as the parent's samples
        for thread in pool:
            thread.join(max(0.0, deadline - time.time()))
        cpu = cpu_seconds()
        out.put(("delta", wid, stats.take(), cpu - cpu_mark))
        cpu_mark = cpu
        if not any(thread.is_alive() for thread in pool):
            break
    out.put(("done", wid, None, 0.0))


def plan_processes(cfg):
    cpus = os.cpu_count() or 1
    if cfg.processes is None:
        cfg.processes = max(1, min(cpus, -(-cfg.concurrency // VOTERS_PER_PROCESS)))
        how = f"auto: 1 per {VOTERS_PER_PROCESS} voters, at most {cpus}"
    else:
        how = "--processes"
    if not 1 <= cfg.processes <= cfg.concurrency:
        fail("--processes must be between 1 and --concurrency")
    base, extra = divmod(cfg.concurrency, cfg.processes)
    cfg.thread_counts = [base + (1 if k < extra else 0) for k in range(cfg.processes)]
    return how


def raise_fd_limit(needed):
    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    if soft >= needed:
        return
    target = needed if hard == resource.RLIM_INFINITY else min(needed, hard)
    resource.setrlimit(resource.RLIMIT_NOFILE, (target, hard))
    if target < needed:
        fail(f"open-file limit {hard} is below the ~{needed} sockets this concurrency needs",
             "raise it (ulimit -n / limits.conf) or lower --concurrency")


def run_batch(cfg, sampler, batch, items, ctx):
    """Run one batch on cfg.processes processes; returns (batch result, interrupted)."""
    out, stop = ctx.Queue(), ctx.Event()
    sampler.begin_batch(batch, len(items))
    counts = cfg.thread_counts
    procs = [ctx.Process(target=worker_main, daemon=True,
                         args=(cfg, k, items[k::cfg.processes], counts[k], sum(counts[:k]), out, stop))
             for k in range(cfg.processes)]
    for proc in procs:
        proc.start()
    finished, interrupted = set(), False
    while len(finished) < len(procs):
        try:
            try:
                kind, wid, delta, cpu = out.get(timeout=0.5)
                if kind == "done":
                    finished.add(wid)
                else:
                    sampler.add(wid, delta, cpu)
            except queue.Empty:
                dead = [k for k, p in enumerate(procs) if p.exitcode not in (None, 0) and k not in finished]
                if dead:
                    stop.set()
                    for p in procs:
                        p.terminate()
                    fail(f"batch {batch}: worker process {dead[0]} died (exit {procs[dead[0]].exitcode}); "
                         "see its traceback above")
            sampler.tick()
        except KeyboardInterrupt:
            if interrupted:
                for p in procs:
                    p.terminate()
                log("aborted; in-flight voters are not counted")
                break
            interrupted = True
            stop.set()
            log("stopping: waiting for in-flight voters to finish (Ctrl-C again to abort)")
    for proc in procs:
        proc.join(timeout=5)
    result = sampler.end_batch({"limit": cfg.limit, "fraction": cfg.fraction, "interrupted": interrupted})
    return result, interrupted


# ================================================================ ballot sets and preparation checks

def discover_sets():
    return sorted(p.parent for p in EVENTS.glob("*/ballots/*/manifest.json"))


def set_kind(manifest):
    return "saml" if "idp_alias" in manifest else "password"


def load_set(path, kind=None):
    if path is None:
        sets = "\n".join(f"    {p.relative_to(EVENTS)}  ({set_kind(json.loads((p / 'manifest.json').read_text()))})"
                         for p in discover_sets())
        fail("--ballots is required: which ballot set (event/ballots/<name>) to use?\n"
             f"  ballot sets under {EVENTS}:\n{sets or '    none'}",
             "prepare one with `loadtest.py prepare-ballots --password|--saml ...`")
    path = Path(path)
    if not path.is_absolute() and not path.exists() and (EVENTS / path).exists():
        path = EVENTS / path
    if not (path / "manifest.json").exists():
        fail(f"{path} is not a prepared ballot set (no manifest.json)",
             f"`loadtest.py prepare-ballots --{kind or 'password|--saml'} ...` writes one")
    m = json.loads((path / "manifest.json").read_text())
    if kind and set_kind(m) != kind:
        fail(f"{path} is a {set_kind(m)} ballot set, this command needs a {kind} one",
             f"use `prepare-ballots --{kind}` for a {kind} set, or the `{set_kind(m)}` subcommand")
    m.setdefault("username_prefix", DEFAULT_PREFIX)
    return path.resolve(), m


def event_dir(set_dir):
    return set_dir.parent.parent


def voter_password(cfg, set_dir, manifest):
    if os.environ.get("LOAD_PASSWORD"):
        return os.environ["LOAD_PASSWORD"]
    candidates = [cfg.password_file] if cfg.password_file else \
        [EVENTS / manifest.get("event", "") / "voter-password.txt", event_dir(set_dir) / "voter-password.txt",
         SHARED_PASSWORD_FILE]
    for path in candidates:
        if path and Path(path).is_file():
            return Path(path).read_text().strip()
    fail("no voter password: set LOAD_PASSWORD or pass --password-file",
         "`loadtest.py generate-voters` writes voter-password.txt next to the CSV; looked in "
         + ", ".join(map(str, candidates)))


def parse_batches(spec, total, ledger_used=None):
    """4 | 4-9 | 4,6,10-12 | all | unused | unused:N (by the set's ledger)."""
    spec = spec.strip()
    if spec == "all":
        return list(range(total))
    if spec.startswith("unused"):
        _, _, n = spec.partition(":")
        free = [b for b in range(total) if b not in (ledger_used or set())]
        chosen = free[:int(n)] if n else free
        if not chosen:
            fail("no unused batches left in this set's ledger", "`loadtest.py show-ledger --ballots <set>` lists them")
        return chosen
    batches = []
    for part in spec.split(","):
        a, _, b = part.partition("-")
        try:
            batches.extend(range(int(a), int(b or a) + 1))
        except ValueError:
            fail(f"bad --batches {spec!r}: use e.g. 4 | 4-9 | 4,6,10-12 | all | unused:3")
    for b in batches:
        if not 0 <= b < total:
            fail(f"batch {b} is outside this set's 0..{total - 1}")
    return batches


def selected_rows(cfg, count):
    rows = range(min(count, cfg.limit) if cfg.limit else count)
    if cfg.fraction == 1:
        return list(rows)
    return [r for r in rows if int((r + 1) * cfg.fraction) > int(r * cfg.fraction)]


def read_lines(path, hint):
    if not path.exists():
        fail(f"missing {path}", hint)
    with open(path, "rb") as f:
        return [line.rstrip(b"\r\n") for line in f]


def cast_item_fields(line):
    m = BALLOT_ID.search(line)
    if not m:
        fail("a ballot row has no ballotId; the set looks corrupt")
    return m.group(1).decode(), CAST_PREFIX + line + b"}"


def build_items(cfg, batch, ctx):
    """All per-voter inputs of a batch, built before its clock starts."""
    m = cfg.manifest
    first = batch * cfg.batch_size
    items = []
    if cfg.login == "saml":
        rows = selected_rows(cfg, cfg.batch_size)
        k = len(m["areas"])
        ballots = {}
        if cfg.action == "vote":
            for area in m["areas"]:
                ballots[area["id"]] = read_lines(cfg.set_dir / area["dir"] / f"{batch:06d}.jsonl",
                                                 "the set has fewer batches; prepare a bigger one with "
                                                 "`loadtest.py prepare-ballots --saml --batches N`")
        voters = [saml_voter(m, batch, r) for r in rows]
        at = time.time()
        idp = {key: m[key] for key in ("idp_entity_id", "sp_entity_id", "acs_url")}
        specs = [(f"{u}@{m['domain']}", [(m["sources"][0], region), (m["sources"][1], precinct)])
                 for u, _, region, precinct in voters]
        with ctx.Pool(cfg.sign_jobs, initializer=init_saml_signer,
                      initargs=(idp, cfg.key_path, cfg.cert_path, cfg.saml_validity)) as pool:
            forms = pool.map(sign_saml_form, specs, chunksize=max(1, len(specs) // (cfg.sign_jobs * 4)))
        for r, (u, area, _, _), form in zip(rows, voters, forms):
            ballot_id = cast_body = None
            if cfg.action == "vote":
                ballot_id, cast_body = cast_item_fields(ballots[area["id"]][r // k])
            items.append(Item(r, u, area=area, form=form, ballot_id=ballot_id, cast_body=cast_body))
        log(f"batch {batch}: {len(items)} SAML responses signed in {time.time() - at:.1f}s "
            f"(valid {cfg.saml_validity:.0f}s)")
        return items
    rows = selected_rows(cfg, min(cfg.batch_size, m.get("count", cfg.batch_size * m["batches"]) - first))
    lines = read_lines(cfg.set_dir / f"{batch:06d}.jsonl", "re-run `loadtest.py prepare-ballots --password`") \
        if cfg.action == "vote" else None
    for r in rows:
        ballot_id = cast_body = None
        if cfg.action == "vote":
            ballot_id, cast_body = cast_item_fields(lines[r])
        items.append(Item(r, f"{cfg.prefix}{first + r}", ballot_id=ballot_id, cast_body=cast_body))
    return items


# ================================================================ ledger

def ledger_entries(set_dir):
    path = set_dir / "ledger.jsonl"
    if not path.exists():
        return []
    entries = []
    for line in path.read_text().splitlines():
        if line.strip():
            entries.append(json.loads(line))
    return entries


def ledger_append(set_dir, entry):
    with open(set_dir / "ledger.jsonl", "a") as f:
        f.write(json.dumps(entry, separators=(",", ":")) + "\n")


def used_batches(set_dir):
    return {e["batch"] for e in ledger_entries(set_dir)
            if e.get("mode") != "sync" or e.get("users") or e.get("voted")}


def batch_state(entries):
    """Per batch: latest sync (if any) plus every run since."""
    state = {}
    for e in entries:
        s = state.setdefault(e["batch"], {"sync": None, "runs": []})
        if e["mode"] == "sync":
            s["sync"], s["runs"] = e, []
        else:
            s["runs"].append(e)
    return state


def describe_batch(s, batch_size):
    parts, cast = [], 0
    if s["sync"]:
        y = s["sync"]
        parts.append(f"synced {y['synced_at'][:16]}: users {y['users']}/{y['planned']}, voted {y['voted']}")
        cast = y["voted"]
    modes = Counter(r["mode"] for r in s["runs"])
    for r in s["runs"]:
        cast += r.get("cast", 0)
    if s["runs"]:
        new = sum(r.get("new_users", 0) for r in s["runs"])
        existing = sum(r.get("existing_users", 0) for r in s["runs"])
        failed = sum(r.get("failed", 0) for r in s["runs"])
        logins = sum(r.get("logged_in", 0) + r.get("warmed", 0) for r in s["runs"])
        text = ", ".join(f"{m} x{n}" if n > 1 else m for m, n in sorted(modes.items()))
        detail = [f"cast {sum(r.get('cast', 0) for r in s['runs'])}"]
        if logins:
            detail.append(f"login-only {logins}")
        if new or existing:
            detail.append(f"new {new}/existing {existing}")
        if failed:
            detail.append(f"failed {failed}")
        parts.append(f"{text} ({', '.join(detail)})")
    if cast >= batch_size:
        status = "fully cast"
    elif cast:
        status = "partly cast"
    elif s["runs"] or (s["sync"] and s["sync"]["users"]):
        status = "logged in, no votes"
    else:
        status = "unused"
    return status, "; ".join(parts)


def cmd_show_ledger(cfg):
    if cfg.ballots is None:
        for path in discover_sets():
            m = json.loads((path / "manifest.json").read_text())
            entries = ledger_entries(path)
            state = batch_state(entries)
            touched = [b for b, s in state.items() if describe_batch(s, m["batch_size"])[0] != "unused"]
            print(f"{str(path.relative_to(EVENTS)):32s} {set_kind(m):8s} {m['batches']:>4} batches x "
                  f"{m['batch_size']:>6}  used: {compact(touched) or '-':20s} "
                  f"{'(no ledger)' if not entries else ''}")
        print("details: loadtest.py show-ledger --ballots <set>")
        return 0
    set_dir, m = load_set(cfg.ballots)
    entries = ledger_entries(set_dir)
    if not entries:
        print(f"{set_dir}: no ledger yet, so no run used this set")
        return 0
    state = batch_state(entries)
    unused = [b for b in range(m["batches"]) if b not in state]
    for batch in sorted(state):
        status, detail = describe_batch(state[batch], m["batch_size"])
        print(f"batch {batch:>4}: {status:20s} {detail}")
    print(f"never touched: {compact(unused) or 'none'}")
    return 0


def psql(container, sql, attempts=5):
    """Rows of a query run inside a postgres container (`docker exec` sometimes relays nothing,
    so every query ends with a sentinel row and is retried until it arrives)."""
    sentinel = "-- complete --"
    script = f"{sql};\nselect '{sentinel}';\n"
    for attempt in range(1, attempts + 1):
        try:
            result = subprocess.run(["docker", "exec", "-i", container, "psql", "-U", "postgres", "-d", "postgres",
                                     "-At", "-X", "-v", "ON_ERROR_STOP=1", "-f", "-"],
                                    input=script, capture_output=True, text=True, timeout=600)
        except OSError:
            fail("no docker CLI: this step reads the databases of the local stack")
        if result.returncode:
            fail(f"psql in {container} failed: {result.stderr.strip()[:300]}")
        lines = [line for line in result.stdout.splitlines() if line]
        if lines and lines[-1] == sentinel:
            return lines[:-1]
        time.sleep(attempt)
    fail(f"psql output from {container} stayed incomplete; is the container healthy?")


def cmd_sync_ledger(cfg):
    set_dir, m = load_set(cfg.ballots)
    keycloak_url = (cfg.keycloak_url or m.get("keycloak_url") or DEFAULT_KEYCLOAK).rstrip("/")
    if not is_local(keycloak_url):
        fail(f"sync-ledger reads the databases, and {keycloak_url} is a deployed environment without DB access "
             "from here; its local ledger (`show-ledger`) is all there is")
    running = docker("ps", "--format", "{{.Names}}")
    if running is None:
        fail("sync-ledger needs the docker CLI (it reads the local stack's databases)")
    missing = [c for c in ("postgres", "postgres-keycloak") if c not in running.split()]
    if missing:
        fail(f"sync-ledger: container(s) {', '.join(missing)} not running")
    tenant = m.get("tenant_id") or re.match(r"tenant-([0-9a-f-]{36})-event-", m["realm"]).group(1)
    batches = parse_batches(cfg.batches or "all", m["batches"])
    log(f"read-only: per batch one Keycloak user lookup and one indexed cast_vote lookup, {len(batches)} batches")
    synced, totals = iso(), Counter()
    for batch in batches:
        first = batch * m["batch_size"]
        if set_kind(m) == "saml":
            names = [voter_uuid(m["namespace"], first + r) for r in range(m["batch_size"])]
        else:
            count = min(m["batch_size"], m.get("count", m["batch_size"] * m["batches"]) - first)
            names = [f"{m['username_prefix']}{first + r}" for r in range(count)]
        users = psql("postgres-keycloak", f"""
            select u.id from user_entity u join realm r on r.id = u.realm_id and r.name = {sql_literal(m['realm'])}
            where u.username = any({sql_array(names)})""")
        voted = psql("postgres", f"""
            select count(distinct voter_id_string) from sequent_backend.cast_vote
            where tenant_id = {sql_literal(tenant)} and election_event_id = {sql_literal(m['election_event_id'])}
              and election_id = {sql_literal(m['election_id'])} and voter_id_string = any({sql_array(users)})""") \
            if users else ["0"]
        entry = {"batch": batch, "mode": "sync", "planned": len(names), "users": len(users), "voted": int(voted[0]),
                 "synced_at": synced}
        ledger_append(set_dir, entry)
        totals.update(users=entry["users"], voted=entry["voted"], planned=entry["planned"])
        print(f"batch {batch:>4}: users {entry['users']:>6}/{entry['planned']}  voted {entry['voted']:>6}", flush=True)
    print(f"total: users {totals['users']}/{totals['planned']}, voted {totals['voted']}; "
          f"ledger: {set_dir / 'ledger.jsonl'}")
    return 0


# ================================================================ generate-voters

CSV_HEADER = "username,area_name,email,email_verified,hashed_password,password_salt,num_of_iterations\n"


def write_voter_shard(job):
    path, first, last, prefix, area, tail = job
    partial = Path(str(path) + ".partial")
    with open(os.open(partial, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), "w") as f:
        f.write(CSV_HEADER)
        f.writelines(f"{prefix}{i},{area},{prefix}{i}@example.invalid,{tail}\n" for i in range(first, last))
    partial.replace(path)
    return path


def cmd_generate_voters(cfg):
    if "," in cfg.area or "," in cfg.prefix:
        fail("--area and --prefix can't contain commas")
    out = cfg.out
    out.mkdir(parents=True, exist_ok=True)
    os.chmod(out, 0o700)
    pw_path = cfg.password_file or out / "voter-password.txt"
    if not pw_path.exists():
        write_private(pw_path, "".join(secrets.choice("abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789")
                                       for _ in range(20)))
        log(f"new shared voter password in {pw_path}")
    password = pw_path.read_text().strip()
    salt = secrets.token_bytes(16)
    digest = hashlib.pbkdf2_hmac("sha256", password.encode(), salt, cfg.iterations)
    tail = f"true,{base64.b64encode(digest).decode()},{base64.b64encode(salt).decode()},{cfg.iterations}"
    shards = out / "shards"
    shards.mkdir(mode=0o700, exist_ok=True)
    first, last = cfg.start, cfg.start + cfg.count
    jobs = [(shards / f"voters-{n:03d}.csv", a, min(a + cfg.shard_size, last), cfg.prefix, cfg.area, tail)
            for n, a in enumerate(range(first, last, cfg.shard_size))]
    at = time.time()
    with fork_context().Pool(min(len(jobs), cfg.jobs)) as pool:
        paths = pool.map(write_voter_shard, jobs)
    full = None
    if not cfg.no_full:
        full = out / f"voters-{cfg.count}.csv"
        partial = Path(str(full) + ".partial")
        with open(os.open(partial, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), "wb") as f:
            f.write(CSV_HEADER.encode())
            for path in paths:
                with open(path, "rb") as shard:
                    shard.readline()
                    shutil.copyfileobj(shard, f, 1 << 20)
        partial.replace(full)
    note = HASH_POLICY_NOTE.format(iterations=cfg.iterations)
    (out / "IMPORT-NOTE.txt").write_text(
        f"{cfg.count} voters {cfg.prefix}{first}..{cfg.prefix}{last - 1}, area {cfg.area}, one shared password "
        f"({pw_path.name}), pre-hashed pbkdf2-sha256/{cfg.iterations} with one shared salt.\n\n{note}\n")
    log(f"{cfg.count} voters ({cfg.prefix}{first}..{cfg.prefix}{last - 1}) in {time.time() - at:.1f}s: "
        f"{len(paths)} shard(s) in {shards}" + (f", full file {full}" if full else ""))
    print("\n" + note)
    return 0


# ================================================================ prepare-ballots

def keycloak_admin(cfg, realm):
    status, body = get_json(cfg, f"{cfg.keycloak_url}/realms/master/protocol/openid-connect/token",
                            FORM_HEADERS, urllib.parse.urlencode({"grant_type": "password", "client_id": "admin-cli",
                                                                  "username": cfg.admin_user,
                                                                  "password": cfg.admin_password}))
    if status != 200 or not body:
        return None
    auth = {"Authorization": "Bearer " + body["access_token"]}

    def get(path):
        status, data = get_json(cfg, f"{cfg.keycloak_url}/admin/realms/{realm}{path}", auth)
        if status != 200:
            fail(f"Keycloak admin GET {path}: HTTP {status}")
        return data
    return get


def check_hash_policy(cfg, realm):
    get = keycloak_admin(cfg, realm)
    if get is None:
        log("hash policy: not checked (no Keycloak admin access); verify it by hand:")
        print(HASH_POLICY_NOTE.format(iterations=cfg.iterations))
        return
    policy = get("").get("passwordPolicy") or ""
    algorithm = re.search(r"hashAlgorithm\(([^)]*)\)", policy)
    iterations = re.search(r"hashIterations\((\d+)\)", policy)
    if algorithm and algorithm.group(1) == "pbkdf2-sha256" and iterations and int(iterations.group(1)) == cfg.iterations:
        log(f"hash policy OK: {policy}")
        return
    log(f"WARNING hash policy mismatch: realm passwordPolicy is {policy or '(empty)'!r}")
    print(HASH_POLICY_NOTE.format(iterations=cfg.iterations))


ENCRYPT_CHUNK = 100
ENCRYPT_LOOP = """count=$1; shift
while [ $# -gt 0 ]; do
"$0" load encrypt "$1" "$2" "$count" || { echo "($1)" >&2; exit 1; }
shift 2
done"""


class Encryptor:
    """`step-cli load encrypt`: the local binary when it runs here (devcontainer), else the same
    binary inside the devcontainer container via `docker exec` (the Docker host has no nix
    store), with paths translated through the container's workspace mount."""

    def __init__(self, container):
        self.prefix, self.binary, self.translate = [], str(STEP_CLI), str
        try:
            ok = subprocess.run([str(STEP_CLI), "--help"], capture_output=True, timeout=20).returncode == 0
        except (OSError, subprocess.TimeoutExpired):
            ok = False
        if ok:
            self.where = "local step-cli"
            return
        mounts = docker("inspect", container, "-f", "{{range .Mounts}}{{.Source}}\t{{.Destination}}\n{{end}}")
        if mounts is None:
            fail(f"step-cli doesn't run here ({STEP_CLI}) and there is no `{container}` container to run it in",
                 f"build it in the devcontainer: {BUILD_STEP_CLI}; or pass --devcontainer NAME")
        mapping = None
        for line in mounts.splitlines():
            source, _, destination = line.partition("\t")
            if source and str(ROOT).startswith(source.rstrip("/") + "/") or str(ROOT) == source:
                if mapping is None or len(source) > len(mapping[0]):
                    mapping = (source.rstrip("/"), destination.rstrip("/"))
        if mapping is None:
            fail(f"{ROOT} is not mounted into the `{container}` container; can't hand it the ballot files")

        def translate(path):
            path = str(path)
            if not path.startswith(mapping[0] + "/"):
                fail(f"{path} is outside the shared workspace mount {mapping[0]}")
            return mapping[1] + path[len(mapping[0]):]
        binary = translate(STEP_CLI)
        if docker("exec", container, "test", "-x", binary) is None:
            fail(f"step-cli release binary not found in the `{container}` container at {binary}",
                 f"build it: {BUILD_STEP_CLI}")
        self.prefix, self.binary, self.translate = ["docker", "exec", container], binary, translate
        self.where = f"step-cli in the `{container}` container"

    def __call__(self, style_path, choices_path, count):
        return self.many([(style_path, choices_path)], count)[0]

    def many(self, pairs, count):
        """`count` ballots for each (style, choices) pair, all in one `docker exec`: starting one
        takes far longer than encrypting an area's ballots."""
        paths = [self.translate(path) for pair in pairs for path in pair]
        result = subprocess.run(self.prefix + ["sh", "-c", ENCRYPT_LOOP, self.binary, str(count)] + paths,
                                capture_output=True)
        if result.returncode:
            fail(f"step-cli load encrypt failed: {result.stderr.decode(errors='replace').strip()[-500:]}")
        lines = result.stdout.splitlines(keepends=True)
        if len(lines) != count * len(pairs):
            fail(f"step-cli produced {len(lines)} ballots, expected {count * len(pairs)}")
        return [lines[i:i + count] for i in range(0, len(lines), count)]


def default_choices(style):
    decoded = []
    for contest in style["contests"]:
        if contest.get("is_acclaimed") is True:
            continue
        selected = max(contest["min_votes"], 1)
        candidates = contest["candidates"]
        if selected > contest["max_votes"] or selected > len(candidates):
            fail(f"contest {contest['id']}: can't choose a valid default ballot")
        decoded.append({
            "contest_id": contest["id"], "is_explicit_invalid": False, "is_decline_to_vote": False,
            "is_blank_ballot": False, "invalid_errors": [], "invalid_alerts": [],
            "choices": [{"id": c["id"], "selected": 0 if i < selected else -1, "write_in_text": None}
                        for i, c in enumerate(candidates)]})
    return decoded


def read_publication(cfg, access_token, election_id=None):
    """(election id, publication file, ballot style) as the portal sees them for this voter."""
    h, t = Http(cfg), {}
    auth = {"Authorization": "Bearer " + access_token, "Content-Type": "application/json"}
    status, _, data = h.request("POST", cfg.graphql_url, json.dumps({
        "query": "query Files($e: String!) { get_ballot_files_urls(election_event_id: $e) }",
        "variables": {"e": cfg.event_id}}), auth)
    files = ((json.loads(data).get("data") or {}).get("get_ballot_files_urls") or {}).get("files") or [] \
        if status == 200 else []
    if not files:
        fail(f"no publication files for the bootstrap voter (HTTP {status}): {data[:200]!r}",
             "is the election published and voting open?")
    election_id = election_id or sorted(f["election_id"] for f in files)[0]
    file = next((f for f in files if f["election_id"] == election_id), None)
    if not file:
        fail(f"no publication for election {election_id} for this voter",
             "drop --election-id: each area then uses the election its voters see")
    docs = {}
    for binding in ("event_url", "election_url", "summary_url", "style_url"):
        status, _, data = timed(h, t, binding, "GET", file["urls"][binding])
        if status != 200:
            fail(f"publication {binding}: HTTP {status}")
        docs[binding] = json.loads(data)
    wire = docs["style_url"]
    if isinstance(wire.get("ballot_eml_prefix"), str):
        eml = wire["ballot_eml_prefix"] + docs["event_url"]["ballot_eml_presentation"] + wire["ballot_eml_suffix"]
    else:
        eml = wire["ballot_eml"]
    return election_id, file, json.loads(eml) if isinstance(eml, str) else eml


def tenant_default():
    env = ROOT / ".devcontainer/.env"
    if env.exists():
        m = re.search(r"^TENANT_ID=\"?([0-9a-f-]{36})", env.read_text(), re.M)
        if m:
            return m.group(1)
    return None


def event_identity(cfg):
    """Event ids and endpoints from <event>/state.json, overridable by flags."""
    state_path = EVENTS / cfg.event / "state.json"
    state = json.loads(state_path.read_text()) if state_path.exists() else {}
    cfg.event_id = cfg.event_id or state.get("election_event_id")
    if not cfg.event_id:
        fail(f"no event id: {state_path} doesn't exist", "pass --event-id (and --tenant-id if not the dev tenant)")
    tenant = cfg.tenant_id or (re.match(r"tenant-([0-9a-f-]{36})-event-", state.get("realm", "")) or [None, None])[1] \
        or tenant_default()
    if not tenant:
        fail("no tenant id", "pass --tenant-id")
    cfg.tenant_id = tenant
    cfg.election_id = cfg.election_id or state.get("election_id")
    cfg.realm = state.get("realm") or f"tenant-{tenant}-event-{cfg.event_id}"
    cfg.keycloak_url = (cfg.keycloak_url or state.get("keycloak_url") or DEFAULT_KEYCLOAK).rstrip("/")
    cfg.graphql_url = cfg.graphql_url or state.get("graphql_url") or DEFAULT_GRAPHQL
    cfg.login_url = state.get("login_url") or \
        f"{cfg.portal_url.rstrip('/')}/tenant/{tenant}/event/{cfg.event_id}/login"
    cfg.oidc = f"{cfg.keycloak_url}/realms/{cfg.realm}/protocol/openid-connect/"
    return state


PASSWORD_ONLY = {"count": None, "prefix": None, "bootstrap_voter": None, "iterations": DEFAULT_ITERATIONS,
                 "skip_policy_check": False, "password_file": None}
SAML_ONLY = {"batches": None, "from_set": None, "idp_alias": "yourcompany-idp", "areas_limit": None, "namespace": "saml-load",
             "domain": "idp.example.org", "key_path": IDP_KEY, "cert_path": IDP_CERT, "bootstrap_concurrency": 16}
BOOTSTRAP_ATTEMPTS = 4
RESUME_FILE = "unfinished.json"
RESUME_AREAS = "unfinished-areas.jsonl"
RESUME_KEYS = ("realm", "idp_alias", "idp_entity_id", "sp_entity_id", "acs_url", "sources", "separator", "namespace",
               "domain", "batch_size", "batches", "rows_per_area", "cert_sha256", "election_event_id")
BOOTSTRAP_BACKOFF_S = 3


def cmd_prepare_ballots(cfg):
    kind = "saml" if cfg.saml else "password"
    own, other = (SAML_ONLY, PASSWORD_ONLY) if kind == "saml" else (PASSWORD_ONLY, SAML_ONLY)
    wrong = [name for name in other if name not in own and getattr(cfg, name) is not None
             and getattr(cfg, name) is not False]
    if wrong:
        fail(f"--{wrong[0].replace('_limit', '').replace('_path', '').replace('_', '-')} doesn't apply to "
             f"--{kind}", "see `loadtest.py prepare-ballots --help` for which options go with which kind")
    for name, default in own.items():
        if getattr(cfg, name) is None:
            setattr(cfg, name, default)
    if kind == "saml" and not cfg.batches:
        fail("prepare-ballots --saml needs --batches N (how many batches to encrypt)")
    out = EVENTS / cfg.event / "ballots" / cfg.name
    if out.exists() and (kind == "password" or (out / "manifest.json").exists() or not (out / RESUME_FILE).exists()):
        fail(f"{out} already exists; ballot sets are never overwritten", "pick another --name")
    state = event_identity(cfg)
    check_target(cfg, "one login per area to read its ballot; never votes" if kind == "saml"
                 else "one login to read the ballot; never votes")
    encrypt = Encryptor(cfg.devcontainer)
    log(f"encryption: {encrypt.where}")
    cfg.routes, notes = build_routes(cfg, route_urls(cfg))
    for note in notes:
        log("route " + note)
    try:
        return prepare_password(cfg, state, out, encrypt) if kind == "password" else prepare_saml(cfg, out, encrypt)
    except BaseException:
        if kind == "password" and out.exists() and not (out / "manifest.json").exists():
            shutil.rmtree(out, ignore_errors=True)
            log(f"removed the unfinished set {out}")
        elif kind == "saml" and (out / RESUME_FILE).exists():
            log(f"kept the unfinished set {out}: rerun the same command to continue where it stopped")
        raise


def prepare_password(cfg, state, out, encrypt):
    prefix = cfg.prefix or state.get("username_prefix") or DEFAULT_PREFIX
    count = cfg.count or state.get("count")
    if not count:
        fail("how many ballots? the event's state.json has no voter count", "pass --count (e.g. 1m)")
    if not cfg.skip_policy_check:
        check_hash_policy(cfg, cfg.realm)
    cfg.password = voter_password(cfg, out, {"event": cfg.event})
    voter = cfg.bootstrap_voter if cfg.bootstrap_voter is not None else (state.get("count") or count) - 1
    log(f"bootstrap login as {prefix}{voter} (reads the publication, never casts)")
    try:
        token = password_login(cfg, Http(cfg), {}, f"{prefix}{voter}")
    except (JourneyError, OSError) as e:
        fail(f"bootstrap login failed: {e}", "check the password, the endpoints / --route, and that the voter exists")
    election_id, file, style = read_publication(cfg, token, cfg.election_id)
    out.mkdir(parents=True)
    os.chmod(out, 0o700)
    (out / "style.json").write_text(json.dumps(style))
    (out / "choices.json").write_text(json.dumps(default_choices(style)))
    batches = -(-count // cfg.batch_size)
    started = time.time()

    def one(batch):
        n = min(cfg.batch_size, count - batch * cfg.batch_size)
        (out / f"{batch:06d}.jsonl").write_bytes(b"".join(encrypt(out / "style.json", out / "choices.json", n)))
        return batch

    with ThreadPoolExecutor(cfg.jobs) as pool:
        for done, _ in enumerate(pool.map(one, range(batches)), 1):
            if done % max(1, batches // 20) == 0 or done == batches:
                log(f"encrypted {done}/{batches} batches")
    manifest = {
        "kind": "password", "event": cfg.event, "election_event_id": cfg.event_id, "election_id": election_id,
        "election_external_id": state.get("election_external_id"), "area_name": state.get("area_name"),
        "tenant_id": cfg.tenant_id, "realm": cfg.realm, "login_url": cfg.login_url,
        "keycloak_url": cfg.keycloak_url, "graphql_url": cfg.graphql_url, "username_prefix": prefix,
        "style_id": file["id"], "publication_version": file["version"], "count": count,
        "batch_size": cfg.batch_size, "batches": batches, "encryption_seconds": round(time.time() - started, 1),
        "created": iso()}
    (out / "manifest.json").write_text(json.dumps(manifest, indent=2))
    log(f"ballot set ready: {out} ({count} ballots, {batches} batches x {cfg.batch_size})")
    return 0


def lookup_table_text(mapper, get):
    """(table, where it is kept): inline in the mapper, or the realm attribute named by lookup.table.name."""
    config = mapper["config"]
    inline, name = config.get("lookup.table") or "", (config.get("lookup.table.name") or "").strip()
    if not name:
        return inline, f"in the mapper '{mapper['name']}'"
    if inline.strip():
        fail(f"the mapper '{mapper['name']}' has both a lookup table and a table name; Keycloak rejects that",
             "clear one of the two in the mapper")
    attribute = LOOKUP_TABLE_ATTRIBUTE_PREFIX + name
    text = (get("").get("attributes") or {}).get(attribute) or ""
    if not text.strip():
        fail(f"the mapper '{mapper['name']}' uses the realm table '{name}', but the realm attribute "
             f"{attribute} is missing or empty", "import the area mapping again (Areas tab -> IdP Area Mapping)")
    return text, f"realm attribute {attribute}"


def parse_lookup_table(table):
    def expand(spec):
        first, sep, last = (part.strip() for part in spec.partition(".."))
        if not sep:
            return [first]
        m, digits = re.match(r"^(.*?)(\d+)$", first), re.search(r"(\d+)$", last)
        if not m or not digits:
            fail(f"unsupported lookup range: {spec}")
        lo, hi = m.group(2), digits.group(1)
        width = len(lo) if len(lo) == len(hi) else 0
        return [f"{m.group(1)}{n:0{width}d}" for n in range(int(lo), int(hi) + 1)]

    areas = {}
    for raw in table.splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if "=" in line:
            value, _, keys = line.partition("=")
            for cell in keys.split(","):
                areas.setdefault(value.strip(), []).extend(expand(cell))
        else:
            key, _, value = line.partition(",")
            areas.setdefault(value.strip(), []).append(key.strip())
    return areas


def resume_saml(out, m, area_ids):
    """Start an unfinished SAML set, or pick it up: {area index: area} of the areas already bootstrapped.
    It resumes only with the same options and area list; otherwise it says which option differs."""
    want = {key: m.get(key) for key in RESUME_KEYS}
    want["areas"] = hashlib.sha256("\n".join(area_ids).encode()).hexdigest()
    if not out.exists():
        out.mkdir(parents=True)
        os.chmod(out, 0o700)
        (out / RESUME_FILE).write_text(json.dumps(want))
        return {}
    have = json.loads((out / RESUME_FILE).read_text())
    differ = [key for key in want if have.get(key) != want[key]]
    if differ:
        fail(f"{out} is an unfinished set started with other options ({', '.join(differ)} differ)",
             "rerun with the same options to continue it, or pick another --name")
    done = {}
    if (out / RESUME_AREAS).exists():
        for line in (out / RESUME_AREAS).read_text().splitlines():
            try:
                area = json.loads(line)
            except ValueError:
                continue
            if (out / area["dir"] / "choices.json").exists():
                done[area["index"]] = area
    return done


def copy_areas(source, m, table, out, area_ids, done):
    """Take the area data of another set of the same event, so that a new set needs no login per area.
    The first area of each election is left out: its login shows whether the publication is still the
    same. Returns {area index: source area} of those."""
    old_dir, old = load_set(source, "saml")
    differ = [key for key in RESUME_KEYS if key not in ("namespace", "batch_size", "batches", "rows_per_area")
              and old.get(key) != m.get(key)]
    if differ:
        fail(f"{old_dir} doesn't fit this set ({', '.join(differ)} differ)", "prepare the set without --from-set")
    if old["namespace"] == m["namespace"]:
        fail(f"{old_dir} uses the same --namespace, so its voters may have voted already", "pass a new --namespace")
    by_id = {area["id"]: area for area in old["areas"]}
    changed = [a for a in area_ids if a not in by_id or by_id[a]["keys"] != table[a]]
    if changed:
        fail(f"{len(changed)} areas are new or have other login keys than in {old_dir}",
             "prepare the set without --from-set")
    checks, seen = {}, set()
    for index, area_id in enumerate(area_ids):
        election_id = by_id[area_id]["election_id"]
        if election_id not in seen:
            seen.add(election_id)
            checks[index] = by_id[area_id]
    todo = [i for i in range(len(area_ids)) if i not in done and i not in checks]

    def copy(index):
        area = by_id[area_ids[index]]
        directory = out / f"area-{index:04d}"
        directory.mkdir(exist_ok=True)
        for name in ("style.json", "choices.json"):
            shutil.copyfile(old_dir / area["dir"] / name, directory / name)
        return {**area, "index": index, "dir": directory.name}

    with ThreadPoolExecutor(8) as pool, open(out / RESUME_AREAS, "a") as progress:
        for area in pool.map(copy, todo):
            progress.write(json.dumps(area) + "\n")
            done[area["index"]] = area
    log(f"copied {len(todo)} areas from {old_dir.name}; {len(checks)} log in to check the publication")
    return checks


def prepare_saml(cfg, out, encrypt):
    if cfg.bootstrap_concurrency < 1:
        fail("--bootstrap-concurrency must be at least 1")
    for path in (cfg.key_path, cfg.cert_path):
        if not Path(path).is_file():
            fail(f"IdP signing file {path} not found", "pass --key/--cert for the IdP the realm trusts")
    get = keycloak_admin(cfg, cfg.realm)
    if get is None:
        fail("Keycloak admin login failed (the SAML set is built from the IdP and its mappers)",
             "pass --admin-user/--admin-password (or KEYCLOAK_ADMIN_PASSWORD)")
    idp = get(f"/identity-provider/instances/{cfg.idp_alias}")
    c = idp["config"]
    trusted = idp_certificates(c)
    if pem_body(cfg.cert_path) not in trusted:
        fail(f"the IdP '{cfg.idp_alias}' doesn't trust {cfg.cert_path}; this tool can't sign for it "
             f"(IdP certificate sha256: {', '.join(sorted(map(cert_fingerprint, trusted))) or 'none'}; "
             f"yours: {cert_fingerprint(pem_body(cfg.cert_path))})",
             "pass --key/--cert of the IdP the realm trusts")
    if "-----" in (c.get("signingCertificate") or ""):
        fail(f"the IdP '{cfg.idp_alias}' certificate field has PEM BEGIN/END lines; Keycloak's SAML broker "
             "can't parse that and answers every login with HTTP 500",
             f"set Identity providers -> {cfg.idp_alias} -> Validating X509 certificates to the base64 body only: "
             f"grep -v -- ----- {cfg.cert_path} | tr -d '\\n'")
    sso = next((cl for cl in get("/clients") if cl.get("protocol") == "saml"
                and (cl.get("attributes") or {}).get("saml_idp_initiated_sso_url_name")), None)
    if not sso:
        fail("no SAML client with an IdP-initiated SSO URL name in the realm")
    mappers = get(f"/identity-provider/instances/{cfg.idp_alias}/mappers")
    lookup = [mp_ for mp_ in mappers if mp_["identityProviderMapper"] == LOOKUP_MAPPER
              and any((mp_["config"].get(key) or "").strip() for key in ("lookup.table", "lookup.table.name"))]
    if len(lookup) != 1:
        found = ", ".join(f"{mp_['name']} ({mp_['identityProviderMapper']})" for mp_ in mappers) or "none"
        fail(f"expected exactly one lookup mapper with a table, found {len(lookup)}; mappers of "
             f"'{cfg.idp_alias}': {found}")
    lc = lookup[0]["config"]
    table_text, where = lookup_table_text(lookup[0], get)
    log(f"area table: {where}")
    sources = lc["sources"].split("##")
    if len(sources) != 2:
        fail(f"the lookup mapper's sources aren't two attributes: {sources}")
    table = parse_lookup_table(table_text)
    if not table:
        fail(f"the area table ({where}) has no rows")
    sso_name = sso["attributes"]["saml_idp_initiated_sso_url_name"]
    m = {"kind": "saml", "event": cfg.event, "realm": cfg.realm, "idp_alias": cfg.idp_alias,
         "idp_entity_id": c["idpEntityId"], "sp_entity_id": c["entityId"], "sso_client": sso_name,
         "acs_url": f"{cfg.keycloak_url}/realms/{cfg.realm}/broker/{cfg.idp_alias}/endpoint/clients/{sso_name}",
         "sources": sources, "separator": lc.get("separator", ":"), "lookup_mapper": lookup[0]["name"],
         "tenant_id": cfg.tenant_id, "election_event_id": cfg.event_id, "login_url": cfg.login_url,
         "keycloak_url": cfg.keycloak_url, "graphql_url": cfg.graphql_url, "namespace": cfg.namespace,
         "domain": cfg.domain, "batch_size": cfg.batch_size, "batches": cfg.batches,
         "key_path": str(Path(cfg.key_path).resolve()), "cert_path": str(Path(cfg.cert_path).resolve()),
         "cert_sha256": cert_fingerprint(pem_body(cfg.cert_path))}
    area_ids = sorted(table)[:cfg.areas_limit] if cfg.areas_limit else sorted(table)
    k = len(area_ids)
    m["rows_per_area"] = -(-cfg.batch_size // k)
    log(f"{k} areas, {m['rows_per_area']} ballots per area and batch, {cfg.batches} batches")
    if cfg.batch_size < k:
        log(f"WARNING --batch-size {cfg.batch_size} is below the {k} areas: only the first {cfg.batch_size} get votes")
    signer = RsaSigner(rsa_numbers(base64.b64decode(pem_body(cfg.key_path))))
    cert = pem_body(cfg.cert_path)
    cfg.acs_url = m["acs_url"]
    done_areas = resume_saml(out, m, area_ids)
    checks = copy_areas(cfg.from_set, m, table, out, area_ids, done_areas) if cfg.from_set else {}
    progress = open(out / RESUME_AREAS, "a", buffering=1)
    stop, lock = threading.Event(), threading.Lock()
    failed, streak = {}, [0]

    def bootstrap(index, area_id):
        boot = voter_uuid(f"{cfg.namespace}-boot", index)
        region, _, precinct = table[area_id][0].partition(m["separator"])
        for attempt in range(1, BOOTSTRAP_ATTEMPTS + 1):
            if stop.is_set():
                return None
            form = urllib.parse.urlencode({"SAMLResponse": saml_response(
                m, signer, cert, f"{boot}@{cfg.domain}", [(sources[0], region), (sources[1], precinct)], 300)})
            try:
                token, _ = saml_login(cfg, Http(cfg), {}, form)
                if jwt_claims(token).get("preferred_username") != boot:
                    raise JourneyError("the login returned a token for another user")
                election_id, file, style = read_publication(cfg, token, cfg.election_id)
                break
            except (JourneyError, OSError, Fatal) as e:
                if attempt == BOOTSTRAP_ATTEMPTS:
                    with lock:
                        failed[area_id] = str(e)
                        streak[0] += 1
                        if streak[0] >= max(10, 2 * cfg.bootstrap_concurrency) and not stop.is_set():
                            stop.set()
                            log(f"{streak[0]} areas in a row failed; stopping the bootstrap")
                    log(f"area {area_id}: bootstrap failed {attempt} times, last: {e}")
                    return None
                log(f"area {area_id}: bootstrap attempt {attempt} failed ({e}); retrying")
                stop.wait(BOOTSTRAP_BACKOFF_S * attempt)
        directory = out / f"area-{index:04d}"
        directory.mkdir(exist_ok=True)
        (directory / "style.json").write_text(json.dumps(style))
        (directory / "choices.json").write_text(json.dumps(default_choices(style)))
        area = {"index": index, "id": area_id, "dir": directory.name, "election_id": election_id,
                "style_id": file["id"], "publication_version": file["version"], "bootstrap_user": boot,
                "keys": table[area_id]}
        with lock:
            streak[0] = 0
            progress.write(json.dumps(area) + "\n")
        return area

    todo = [(index, area_id) for index, area_id in enumerate(area_ids) if index not in done_areas]
    if done_areas:
        log(f"resuming: {len(done_areas)} areas already bootstrapped, {len(todo)} to go")
    areas = [done_areas.get(index) for index in range(k)]
    if todo:
        log(f"bootstrap: one SAML login per area, {cfg.bootstrap_concurrency} at a time")
        at, every = time.time(), max(1, len(todo) // 20)
        pool = ThreadPoolExecutor(cfg.bootstrap_concurrency)
        try:
            futures = {pool.submit(bootstrap, index, area_id): index for index, area_id in todo}
            for done, future in enumerate(as_completed(futures), 1):
                areas[futures[future]] = future.result()
                if done % every == 0 or done == len(todo):
                    took = time.time() - at
                    log(f"bootstrap {done}/{len(todo)} areas in {took:.0f}s ({done / took:.1f}/s)"
                        + (f", {len(failed)} failed" if failed else "")
                        + (f", ~{(len(todo) - done) * took / done:.0f}s left" if done < len(todo) else ""))
        finally:
            stop.set()
            pool.shutdown(wait=True)
            progress.close()
    missing = [area_ids[i] for i, a in enumerate(areas) if a is None]
    if missing:
        reasons = Counter(failed.values())
        fail(f"{len(missing)} of {k} areas not bootstrapped ({k - len(missing)} done and kept)"
             + (": " + "; ".join(f"{n}x {r}" for r, n in reasons.most_common(3)) if reasons else ""),
             "fix the cause, then rerun the same command: it retries only the missing areas")
    stale = [i for i, a in checks.items()
             if any(areas[i][key] != a[key] for key in ("election_id", "style_id", "publication_version"))]
    if stale:
        shutil.rmtree(out)
        fail(f"the event was published again since {cfg.from_set} was prepared; removed {out}",
             "prepare the set without --from-set")
    for a in areas:
        a.pop("index", None)
    elections = Counter(a["election_id"] for a in areas)
    m["election_id"] = elections.most_common(1)[0][0]
    m["elections"] = dict(elections)
    if len(elections) > 1:
        log(f"{len(elections)} elections across the areas: " +
            ", ".join(f"{e} ({n} areas)" for e, n in elections.most_common()))
    started = time.time()

    total = m["rows_per_area"] * cfg.batches
    left = [a for a in areas if not (out / a["dir"] / f"{cfg.batches - 1:06d}.jsonl").exists()]
    if len(left) < k:
        log(f"resuming: {k - len(left)} areas already encrypted, {len(left)} to go")

    def encrypt_areas(chunk):
        directories = [out / area["dir"] for area in chunk]
        ballots = encrypt.many([(d / "style.json", d / "choices.json") for d in directories], total)
        for directory, lines in zip(directories, ballots):
            for b in range(cfg.batches):
                rows = lines[b * m["rows_per_area"]:(b + 1) * m["rows_per_area"]]
                part = directory / f"{b:06d}.jsonl.part"
                part.write_bytes(b"".join(rows))
                part.replace(directory / f"{b:06d}.jsonl")
        return len(chunk)

    chunks = [left[i:i + ENCRYPT_CHUNK] for i in range(0, len(left), ENCRYPT_CHUNK)]
    done = 0
    with ThreadPoolExecutor(cfg.jobs) as pool:
        for at, n in enumerate(pool.map(encrypt_areas, chunks), 1):
            done += n
            if at % max(1, len(chunks) // 10) == 0 or done == len(left):
                took = time.time() - started
                log(f"encrypted {done}/{len(left)} areas in {took:.0f}s"
                    + (f", ~{(len(left) - done) * took / done:.0f}s left" if done < len(left) else ""))
    m.update(areas=areas, encryption_seconds=round(time.time() - started, 1), created=iso())
    (out / "manifest.json").write_text(json.dumps(m))
    for name in (RESUME_FILE, RESUME_AREAS):
        (out / name).unlink()
    log(f"SAML ballot set ready: {out}")
    return 0


# ================================================================ run / run-login

def warn_if_busy():
    try:
        with open("/proc/loadavg") as f:
            load1 = float(f.read().split()[0])
    except (OSError, ValueError):
        return
    cpus = os.cpu_count() or 1
    if load1 > cpus * 0.5:
        log(f"note: host load is already {load1:.1f} on {cpus} CPUs; is another load test running?")


def cmd_load(cfg):
    cfg.mode = f"{cfg.command}-{cfg.kind}"
    cfg.login, cfg.action = cfg.kind, ACTIONS[cfg.command]
    cfg.unit_outcome, cfg.unit = UNITS[cfg.action]
    set_dir, m = load_set(cfg.ballots, cfg.login)
    cfg.set_dir, cfg.manifest = set_dir, m
    cfg.keycloak_url = (cfg.keycloak_url or m.get("keycloak_url") or DEFAULT_KEYCLOAK).rstrip("/")
    cfg.graphql_url = cfg.graphql_url or m.get("graphql_url") or DEFAULT_GRAPHQL
    cfg.realm, cfg.login_url = m["realm"], m["login_url"]
    cfg.event_id, cfg.election_id = m["election_event_id"], m["election_id"]
    cfg.style_id, cfg.publication_version = m.get("style_id"), m.get("publication_version")
    cfg.batch_size, cfg.prefix = m["batch_size"], m["username_prefix"]
    cfg.oidc = f"{cfg.keycloak_url}/realms/{cfg.realm}/protocol/openid-connect/"
    cfg.acs_url = m.get("acs_url")
    if cfg.acs_url and cfg.keycloak_url != (m.get("keycloak_url") or DEFAULT_KEYCLOAK).rstrip("/"):
        cfg.acs_url = cfg.keycloak_url + cfg.acs_url[len((m.get("keycloak_url") or DEFAULT_KEYCLOAK).rstrip("/")):]
    cfg.status_body = json.dumps({"operationName": "GetVoterStatus", "query": GET_VOTER_STATUS,
                                  "variables": {"electionEventId": cfg.event_id}}).encode()
    if not 0 < cfg.fraction <= 1:
        fail("--fraction must be in (0, 1]")
    if cfg.concurrency < 1:
        fail("--concurrency must be at least 1")
    cfg.batch_list = parse_batches(cfg.batches, m["batches"], used_batches(set_dir))
    if cfg.action == "vote" and not cfg.allow_used:
        voted = {e["batch"] for e in ledger_entries(set_dir) if e.get("cast") or e.get("voted")}
        if voted & set(cfg.batch_list):
            fail(f"batch {compact(voted & set(cfg.batch_list))} already has votes in this set's ledger",
                 "use another batch or a new set; --allow-used votes for the voters that are left")
    if cfg.login == "password":
        cfg.password = voter_password(cfg, set_dir, m)
    else:
        cfg.key_path = cfg.key_path or m.get("key_path") or IDP_KEY
        cfg.cert_path = cfg.cert_path or m.get("cert_path") or IDP_CERT
        for path in (cfg.key_path, cfg.cert_path):
            if not Path(path).is_file():
                fail(f"IdP signing file {path} not found", "pass --key/--cert for the IdP the realm trusts")
        if m.get("cert_sha256") and cert_fingerprint(pem_body(cfg.cert_path)) != m["cert_sha256"]:
            fail(f"{cfg.cert_path} is not the certificate this set was prepared with (sha256 {m['cert_sha256']}); "
                 "the realm would reject every login", f"pass the --key/--cert given to prepare-ballots "
                 f"({m.get('cert_path')})")
        log(f"SAML signing: {cfg.key_path} / {cfg.cert_path}")
        cfg.sign_jobs = cfg.sign_jobs or os.cpu_count() or 1
        if not has_cryptography():
            log("note: no `cryptography` package; SAML pre-signing falls back to pure Python (~10x slower, "
                "before each batch's clock starts)")
    sockets = 3
    if cfg.action == "warm":
        cfg.limit = min(cfg.limit or cfg.concurrency, cfg.concurrency)
        cfg.processes = cfg.processes or min(os.cpu_count() or 1, cfg.concurrency)
        sockets += cfg.threads
    how = plan_processes(cfg)
    raise_fd_limit(cfg.concurrency * sockets + 256)
    cfg.routes, cfg.route_notes = build_routes(cfg, route_urls(cfg))
    ctx = fork_context()
    stamp = time.strftime("%Y%m%d-%H%M%S")
    metrics = Path(cfg.metrics) if cfg.metrics else set_dir / "metrics" / f"{stamp}-{cfg.mode}.jsonl"
    results = set_dir / "results"
    log(f"{cfg.mode} on {set_dir.relative_to(EVENTS) if EVENTS in set_dir.parents else set_dir}: "
        f"batches {compact(cfg.batch_list)}, concurrency {cfg.concurrency} = {cfg.processes} process(es) x "
        f"{'/'.join(map(str, sorted(set(cfg.thread_counts), reverse=True)))} voters ({how})"
        + (f", ramp {cfg.ramp:g}s" if cfg.ramp else ""))
    for note in cfg.route_notes:
        log("route " + note)
    if cfg.dry_run:
        for batch in cfg.batch_list:
            items = build_items(cfg, batch, ctx)
            log(f"batch {batch}: {len(items)} voters ready (first {items[0].username if items else '-'})")
        log(f"dry run: nothing sent; metrics would go to {metrics}")
        return 0
    voters = len(cfg.batch_list) * len(selected_rows(cfg, cfg.batch_size))
    check_target(cfg, f"up to {voters} voters log in" + (" and vote" if cfg.action == "vote" else "; never votes"))
    if cfg.action == "warm":
        cfg.warm_sent, cfg.warm_failed = ctx.Value("q", 0), ctx.Value("q", 0)
    warn_if_busy()
    metrics.parent.mkdir(parents=True, exist_ok=True)
    results.mkdir(parents=True, exist_ok=True)
    cfg.batch_t0 = time.time()
    sampler = Sampler(cfg, metrics)
    log(f"metrics: {metrics} (sample every {cfg.sample_every:g}s, progress every {cfg.report_every:g}s)")
    summary = []
    try:
        for batch in cfg.batch_list:
            items = build_items(cfg, batch, ctx)
            if not items:
                log(f"batch {batch}: no voters selected")
                continue
            log(f"batch {batch}: {len(items)} voters, starting")
            result, interrupted = run_batch(cfg, sampler, batch, items, ctx)
            (results / f"{stamp}-{cfg.mode}-batch-{batch:06d}.json").write_text(json.dumps(result, indent=2))
            ledger_append(set_dir, {k: result[k] for k in (
                "batch", "mode", "planned", "cast", "already_voted", "logged_in", "warmed", "failed", "new_users",
                "existing_users", "started_at", "elapsed_seconds", "per_second", "full_load_per_second",
                "full_load_seconds", "concurrency", "limit", "fraction", "interrupted")})
            print_result(result)
            summary.append(result)
            if interrupted:
                break
    finally:
        totals = {o: sum(r[o] for r in summary) for o in OUTCOMES}
        elapsed = sum(r["elapsed_seconds"] for r in summary)
        sampler.close({"batches": [r["batch"] for r in summary], **totals, "elapsed_seconds": round(elapsed, 1),
                       "per_second": round(totals[cfg.unit_outcome] / elapsed, 2) if elapsed else 0,
                       "latency_ms": sampler.run.latency(REPORT_PHASES)})
    if len(summary) > 1:
        log(f"total: {' '.join(f'{o}={n}' for o, n in totals.items() if n)} in {elapsed:.0f}s -> "
            f"{totals[cfg.unit_outcome] / elapsed if elapsed else 0:.1f} {cfg.unit}/s")
    log(f"results: {results}  metrics: {metrics}  ledger: {set_dir / 'ledger.jsonl'}")
    log(f"csv: loadtest.py export-csv {metrics}")
    return 1 if totals["failed"] > cfg.max_failed else 0


def print_result(r):
    counts = " ".join(f"{o}={r[o]}" for o in OUTCOMES if r[o])
    kinds = f" (new users {r['new_users']}, existing {r['existing_users']})" if r["new_users"] or r["existing_users"] else ""
    print(f"batch {r['batch']} [{r['mode']}]: {counts or 'nothing done'}{kinds} in {r['elapsed_seconds']}s -> "
          f"{r['per_second']} {r['unit']}/s" + ("  (interrupted)" if r["interrupted"] else ""))
    if r["mode"].startswith("warm"):
        pass
    elif r["full_load_per_second"] is None:
        print(f"    full load: never held {r['concurrency']} voters in flight after the ramp; use a bigger batch")
    else:
        print(f"    full load: {r['full_load_per_second']} {r['unit']}/s over {r['full_load_seconds']:.0f}s, "
              "without the ramp and the end of the batch"
              + ("  (rough: use a bigger batch)" if r["full_load_seconds"] < FULL_LOAD_MIN_S else ""))
    print(f"    client {r['client_cpu_ms_per_voter']} ms CPU/voter, {r['client_cores_busy']} cores, "
          f"{r['new_connections']} new connections")
    lat = r["latency_ms"]
    names = [n for n in PHASE_ORDER if lat.get(n) and n not in ("event_url", "election_url", "summary_url")]
    names += sorted(n for n in lat if n.startswith("keycloak_ms@") and lat[n])
    for name in names:
        q = lat[name]
        print(f"    {name:22s} n={q['n']:>6} p50={q['p50']:>7} p95={q['p95']:>7} p99={q['p99']:>7} max={q['max']:>8} ms")
    if r["errors"]:
        print(f"    errors: {r['errors']}")


# ================================================================ export-csv

QUANTILES = ("n", "mean", "p50", "p95", "p99", "max")


def ordered_phases(names):
    known = [p for p in PHASE_ORDER if p in names]
    return known + sorted(n for n in names if n not in PHASE_ORDER)


def flat_latency(row, latency, phases):
    for phase in phases:
        q = latency.get(phase) or {}
        for k in QUANTILES:
            row[f"{phase}.{k}"] = q.get(k, "")


def export_samples(records, path):
    samples = [r for r in records if r["type"] == "sample"]
    phases = ordered_phases({p for s in samples for p in s.get("latency_ms", {})})
    host_keys = sorted({k for s in samples for k in s.get("host", {})})
    containers = sorted({c for s in samples for c in (s.get("containers") or {})})
    columns = ["ts", "epoch", "mode", "batch", "elapsed_s", "interval_s", "planned", "done", "in_flight",
               "batch_rate_per_s"]
    columns += [o for o in OUTCOMES] + [f"{o}_per_s" for o in OUTCOMES] + ["new_users", "existing_users"]
    columns += ["errors", "top_error"]
    columns += [f"{p}.{k}" for p in phases for k in QUANTILES]
    columns += [f"client.{k}" for k in ("cpu_s", "cores", "tx_mbps", "rx_mbps", "new_connections")]
    columns += [f"host.{k}" for k in host_keys]
    columns += [f"{c}.{k}" for c in containers for k in ("cores", "mem_mb")]
    with open(path, "w", newline="") as f:
        w = csv.DictWriter(f, columns, restval="")
        w.writeheader()
        for s in samples:
            row = {k: s.get(k, "") for k in columns[:10]}
            for o in OUTCOMES:
                row[o] = s["outcomes"].get(o, 0)
                row[f"{o}_per_s"] = s["rate_per_s"].get(o, 0)
            row["new_users"], row["existing_users"] = s["kinds"].get("new", 0), s["kinds"].get("existing", 0)
            errors = s.get("errors") or {}
            row["errors"] = sum(errors.values())
            row["top_error"] = max(errors, key=errors.get) if errors else ""
            flat_latency(row, s.get("latency_ms", {}), phases)
            row.update({f"client.{k}": v for k, v in s.get("client", {}).items()})
            row.update({f"host.{k}": v for k, v in s.get("host", {}).items()})
            for c, values in (s.get("containers") or {}).items():
                row.update({f"{c}.{k}": v for k, v in values.items()})
            w.writerow(row)
    return len(samples)


def export_batches(records, path):
    batches = [r for r in records if r["type"] == "batch"]
    phases = ordered_phases({p for b in batches for p in b.get("latency_ms", {})})
    columns = ["ts", "started_at", "mode", "batch", "planned", *OUTCOMES, "new_users", "existing_users",
               "elapsed_seconds", "per_second", "full_load_per_second", "full_load_seconds", "unit", "concurrency",
               "processes", "limit", "fraction", "interrupted",
               "client_cpu_ms_per_voter", "client_cores_busy", "client_mb_sent", "client_mb_received",
               "new_connections", "errors", "top_error"]
    columns += [f"{p}.{k}" for p in phases for k in QUANTILES]
    with open(path, "w", newline="") as f:
        w = csv.DictWriter(f, columns, restval="")
        w.writeheader()
        for b in batches:
            row = {k: b.get(k, "") for k in columns if "." not in k and k not in ("errors", "top_error")}
            errors = b.get("errors") or {}
            row["errors"] = sum(errors.values())
            row["top_error"] = max(errors, key=errors.get) if errors else ""
            flat_latency(row, b.get("latency_ms", {}), phases)
            w.writerow(row)
    return len(batches)


def cmd_export_csv(cfg):
    files = [Path(f) for f in cfg.files]
    if not files:
        set_dir, _ = load_set(cfg.ballots)
        found = sorted((set_dir / "metrics").glob("*.jsonl"))
        if not found:
            fail(f"no metrics files in {set_dir / 'metrics'}", "a `run` or `run-login` writes them")
        files = found[-1:] if not cfg.all else found
    for path in files:
        if not path.exists():
            fail(f"{path} doesn't exist")
        records = []
        for n, line in enumerate(path.read_text().splitlines(), 1):
            if line.strip():
                try:
                    records.append(json.loads(line))
                except ValueError:
                    log(f"{path}:{n}: skipped a partial line")
        stem = path.with_suffix("")
        if cfg.only in (None, "samples"):
            out = Path(f"{stem}.samples.csv")
            log(f"{out}: {export_samples(records, out)} samples")
        if cfg.only in (None, "batches"):
            out = Path(f"{stem}.batches.csv")
            log(f"{out}: {export_batches(records, out)} batches")
    return 0


# ================================================================ CLI

def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    top = p.add_subparsers(dest="command", required=True, metavar="COMMAND")

    def endpoints(sp):
        g = sp.add_argument_group("endpoints")
        g.add_argument("--keycloak-url", help="default: the set's (or state.json's), else " + DEFAULT_KEYCLOAK)
        g.add_argument("--graphql-url", help="default: the set's (or state.json's), else " + DEFAULT_GRAPHQL)
        g.add_argument("--route", choices=("auto", "off"), default="auto",
                       help="auto (default): connect localhost origins straight to the publishing container "
                            "(no docker-proxy / port forwarding); off: as given")
        g.add_argument("--backend-host", default=os.environ.get("LOAD_BACKEND_HOST"),
                       help="send every localhost origin to this host instead (overrides --route)")
        g.add_argument("--timeout", type=float, default=60, help="per-request socket timeout, s (default 60)")
        g.add_argument("--confirm-host", help="the remote Keycloak host this may send load to (default: ask)")
        g.add_argument("--allow-http", action="store_true", help="accept a remote http:// endpoint")

    def ballots(sp, help_text="ballot set folder, absolute or relative to the data folder (e.g. my-event/ballots/run-1)"):
        sp.add_argument("--ballots", help=help_text)

    def password_file(sp):
        sp.add_argument("--password-file", type=Path,
                        help="shared voter password (default: LOAD_PASSWORD, else the event's or the shared "
                             "voter-password.txt)")

    def idp_files(sp, default_text):
        sp.add_argument("--key", dest="key_path", help=f"IdP signing key, PEM (default: {default_text})")
        sp.add_argument("--cert", dest="cert_path", help=f"IdP certificate, PEM (default: {default_text})")

    v = top.add_parser("generate-voters", help="voter import CSV with a pre-hashed shared password",
                       description=HASH_POLICY_NOTE.format(iterations=DEFAULT_ITERATIONS),
                       formatter_class=argparse.RawDescriptionHelpFormatter)
    v.add_argument("--count", type=parse_count, required=True, help="voters: 25000 | 100k | 2m")
    v.add_argument("--area", required=True, help="area name every voter gets (the census area_name column)")
    v.add_argument("--out", type=Path, required=True, help="output folder")
    v.add_argument("--prefix", default=DEFAULT_PREFIX, help=f"username prefix (default {DEFAULT_PREFIX})")
    v.add_argument("--start", type=int, default=0, help="first voter number (default 0)")
    v.add_argument("--shard-size", type=parse_count, default=100_000, help="voters per shard file (default 100k)")
    v.add_argument("--iterations", type=int, default=DEFAULT_ITERATIONS,
                   help=f"PBKDF2 iterations; must match the realm policy (default {DEFAULT_ITERATIONS})")
    password_file(v)
    v.add_argument("--no-full", action="store_true", help="only the shard files, no single full CSV")
    v.add_argument("--jobs", type=int, default=os.cpu_count(), help="writer processes (default: all CPUs)")
    v.set_defaults(func=cmd_generate_voters)

    sp = top.add_parser("prepare-ballots", help="build a ballot set for --password or --saml logins")
    kind = sp.add_mutually_exclusive_group(required=True)
    kind.add_argument("--password", action="store_true", help="password-login event: encrypt ballot batches")
    kind.add_argument("--saml", action="store_true", help="SAML event: read the IdP and areas, per-area ballots")
    sp.add_argument("--event", required=True, help="event folder under the data folder (its state.json is read "
                                                   "when present)")
    sp.add_argument("--name", required=True, help="ballot set name (folder <event>/ballots/<name>)")
    sp.add_argument("--event-id", help="default: state.json")
    sp.add_argument("--election-id", help="default: state.json, else the first election the voter sees")
    sp.add_argument("--tenant-id", help="default: from the realm, else the dev tenant")
    sp.add_argument("--portal-url", default=DEFAULT_PORTAL, help=f"voting portal base (default {DEFAULT_PORTAL})")
    sp.add_argument("--batch-size", type=parse_count, default=DEFAULT_BATCH_SIZE, help="default 10k")
    sp.add_argument("--jobs", type=int, default=os.cpu_count(), help="parallel encryptions (default: all CPUs)")
    sp.add_argument("--admin-user", default=os.environ.get("KEYCLOAK_ADMIN", "admin"))
    sp.add_argument("--admin-password", default=os.environ.get("KEYCLOAK_ADMIN_PASSWORD", "admin"))
    sp.add_argument("--devcontainer", default=DEFAULT_DEVCONTAINER,
                    help="container that runs step-cli when it can't run here (default: devcontainer)")
    endpoints(sp)
    g = sp.add_argument_group("--password only")
    g.add_argument("--count", type=parse_count, help="ballots (default: the event's voter count)")
    g.add_argument("--prefix", help=f"username prefix (default: state.json, else {DEFAULT_PREFIX})")
    g.add_argument("--bootstrap-voter", type=int,
                   help="voter number that logs in to read the publication (default: the event's last)")
    g.add_argument("--iterations", type=int, help=f"expected PBKDF2 iterations (default {DEFAULT_ITERATIONS})")
    g.add_argument("--skip-policy-check", action="store_true", default=None,
                   help="don't check the realm's hash policy")
    password_file(g)
    g = sp.add_argument_group("--saml only")
    g.add_argument("--batches", type=int, help="how many batches to encrypt (required)")
    g.add_argument("--from-set", help="copy the areas' ballots from this set of the same event instead of one "
                                      "login per area (needs a new --namespace)")
    g.add_argument("--idp-alias", help="default: yourcompany-idp")
    g.add_argument("--areas", dest="areas_limit", type=int, help="use only the first N areas (default all)")
    g.add_argument("--bootstrap-concurrency", type=int,
                   help="bootstrap logins (one per area) in parallel (default 16)")
    g.add_argument("--namespace", help="NameID namespace; a new one means new voters (default saml-load)")
    g.add_argument("--domain", help="NameID domain (default idp.example.org)")
    idp_files(g, "the dev IdP's")
    sp.set_defaults(func=cmd_prepare_ballots)

    for command, text in (("run", "full voting journey"), ("run-login", "Keycloak only: the login, no vote"),
                          ("warm", "each voter repeats the status query, no vote")):
        group = top.add_parser(command, help=text).add_subparsers(dest="kind", required=True, metavar="LOGIN")
        for kind_name, kind_text in (("password", "password login per voter"),
                                     ("saml", "IdP-initiated SAML login per voter")):
            sp = group.add_parser(kind_name, help=kind_text)
            ballots(sp)
            sp.add_argument("-c", "--concurrency", type=int, required=True, help="voters in flight (the load scale)")
            sp.add_argument("--batches", required=True, help="4 | 4-9 | 4,6,10-12 | all | unused | unused:N")
            sp.add_argument("--processes", type=int,
                            help=f"worker processes (default: 1 per {VOTERS_PER_PROCESS} voters in flight, at most "
                                 "one per CPU)")
            sp.add_argument("--limit", type=int, help="only the first N voters of each batch")
            sp.add_argument("--fraction", type=float, default=1.0,
                            help="only this evenly spread fraction of the rows (e.g. run-login 0.5, then run: "
                                 "half new, half existing users)")
            sp.add_argument("--ramp", type=float, default=0, help="start the voters evenly over this many seconds")
            sp.add_argument("--dry-run", action="store_true", help="check preparation and build the batches; "
                                                                  "send nothing")
            sp.add_argument("--max-failed", type=int, default=0,
                            help="failed voters up to this number still exit with 0 (default 0)")
            if command == "run":
                sp.add_argument("--allow-used", action="store_true", help="accept batches that already have votes")
            if command == "warm":
                sp.add_argument("--seconds", type=float, default=240, help="how long each voter keeps asking "
                                                                           "(default 240)")
                sp.add_argument("--threads", type=int, default=4, help="parallel queries per voter (default 4)")
            g = sp.add_argument_group("metrics")
            g.add_argument("--sample-every", type=float, default=5, help="seconds between samples (default 5)")
            g.add_argument("--report-every", type=float, default=15, help="seconds between progress lines (default 15)")
            g.add_argument("--metrics", help="metrics JSONL file (default: <set>/metrics/<stamp>-<mode>.jsonl)")
            g.add_argument("--containers", choices=("auto", "off"), default="auto",
                           help="per-container CPU/memory from cgroups when visible (default auto)")
            endpoints(sp)
            if kind_name == "password":
                password_file(sp)
            else:
                g = sp.add_argument_group("SAML")
                idp_files(g, "the set's, else the dev IdP's")
                g.add_argument("--saml-validity", type=float, default=3600,
                               help="seconds a pre-signed SAML response stays valid; must cover the batch "
                                    "(default 3600)")
                g.add_argument("--sign-jobs", type=int, help="processes that pre-sign a batch (default: all CPUs)")
            sp.set_defaults(func=cmd_load, command=command)

    sp = top.add_parser("show-ledger", help="what each batch has been used for (local ledger)")
    ballots(sp, "ballot set (default: a one-line summary of every set)")
    sp.set_defaults(func=cmd_show_ledger)

    sp = top.add_parser("sync-ledger", help="re-derive users and votes per batch from the databases (local stack)")
    ballots(sp)
    sp.add_argument("--batches", help="default: all")
    sp.add_argument("--keycloak-url", help="default: the set's")
    sp.set_defaults(func=cmd_sync_ledger)

    sp = top.add_parser("export-csv", help="metrics JSONL -> <file>.samples.csv and <file>.batches.csv")
    sp.add_argument("files", nargs="*", help="metrics JSONL files (default: the newest of --ballots)")
    ballots(sp, "ballot set whose newest metrics file to export")
    sp.add_argument("--all", action="store_true", help="with --ballots: every metrics file of the set")
    sp.add_argument("--only", choices=("samples", "batches"), help="write only one of the two CSVs")
    sp.set_defaults(func=cmd_export_csv)

    cfg = p.parse_args(argv)
    try:
        return cfg.func(cfg) or 0
    except Fatal as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    except KeyboardInterrupt:
        print("interrupted", file=sys.stderr)
        return 130


if __name__ == "__main__":
    sys.exit(main())
