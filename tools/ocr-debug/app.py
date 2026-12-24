# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""OCR debug tool: phones capture a passport data page, the laptop shows the OCR pipeline.

Run with ./run.sh (creates a venv). Serves HTTPS on 8443 (camera needs a secure
context) and plain HTTP on 8080 (home page + file-input fallback).
"""
from __future__ import annotations

import argparse
import asyncio
import datetime as dt
import importlib
import ipaddress
import json
import os
import secrets
import socket
import sys
import time
import traceback
from pathlib import Path

import segno
import uvicorn
import yaml
from fastapi import FastAPI, File, Form, HTTPException, Request, UploadFile
from fastapi.responses import FileResponse, HTMLResponse, JSONResponse

import pipeline_mvp

HERE = Path(__file__).resolve().parent
DATA = Path(os.environ.get("OCR_DEBUG_DATA", HERE / "data"))
CAPTURES = DATA / "captures"
CERTS = DATA / "certs"
STATIC = HERE / "static"
CONFIG = HERE / "config.yaml"

STATE = {"host_ip": "127.0.0.1", "targets": [], "https_port": 8443, "http_port": 8080}


# ------------------------------------------------------------------ network / certs
def detect_lan_ip() -> str:
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    try:
        s.connect(("10.255.255.255", 1))  # no packet is sent
        return s.getsockname()[0]
    except OSError:
        return "127.0.0.1"
    finally:
        s.close()


def interface_ips() -> list[tuple[str, str]]:
    """Every non-loopback, non-link-local IPv4 as (interface, ip); primary route first."""
    out = []
    try:
        import psutil

        for iface, addrs in psutil.net_if_addrs().items():
            for a in addrs:
                if a.family != socket.AF_INET:
                    continue
                ip = ipaddress.ip_address(a.address)
                if ip.is_loopback or ip.is_link_local:
                    continue
                out.append((iface, a.address))
    except Exception as e:  # psutil missing or failing: fall back to the default-route IP
        print(f"interface enumeration failed: {e}", flush=True)
    primary = detect_lan_ip()
    if primary != "127.0.0.1" and primary not in [ip for _, ip in out]:
        out.append(("default", primary))
    out.sort(key=lambda t: (t[1] != primary, t[0], t[1]))
    return out


def ensure_cert(ips: list[str]) -> tuple[Path, Path]:
    """Self-signed cert with localhost + every given IP as SANs; regenerated when the IP set changes."""
    from cryptography import x509
    from cryptography.hazmat.primitives import hashes, serialization
    from cryptography.hazmat.primitives.asymmetric import ec
    from cryptography.x509.oid import NameOID

    CERTS.mkdir(parents=True, exist_ok=True)
    cert_p, key_p, ip_p = CERTS / "cert.pem", CERTS / "key.pem", CERTS / "ips.txt"
    ips = sorted({i for i in ips if i and i != "127.0.0.1"})
    want = ",".join(ips)
    if cert_p.exists() and key_p.exists() and ip_p.exists() and ip_p.read_text().strip() == want:
        return cert_p, key_p
    key = ec.generate_private_key(ec.SECP256R1())
    name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, f"ocr-debug {ips[0] if ips else 'localhost'}")])
    sans = [x509.DNSName("localhost"), x509.IPAddress(ipaddress.ip_address("127.0.0.1"))]
    sans += [x509.IPAddress(ipaddress.ip_address(i)) for i in ips]
    now = dt.datetime.now(dt.timezone.utc)
    cert = (
        x509.CertificateBuilder().subject_name(name).issuer_name(name).public_key(key.public_key())
        .serial_number(x509.random_serial_number())
        .not_valid_before(now - dt.timedelta(days=1)).not_valid_after(now + dt.timedelta(days=397))
        .add_extension(x509.SubjectAlternativeName(sans), critical=False)
        .add_extension(x509.BasicConstraints(ca=False, path_length=None), critical=True)
        .sign(key, hashes.SHA256())
    )
    key_p.write_bytes(key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8,
                                        serialization.NoEncryption()))
    cert_p.write_bytes(cert.public_bytes(serialization.Encoding.PEM))
    ip_p.write_text(want)
    print(f"generated self-signed cert for localhost, 127.0.0.1, {want}", flush=True)
    return cert_p, key_p


# ------------------------------------------------------------------ config / pipelines
def load_config() -> dict:
    try:
        return yaml.safe_load(CONFIG.read_text()) or {}
    except Exception as e:  # keep serving with defaults if the YAML is mid-edit
        return {"_config_error": str(e)}


def _viz_ocr_paths() -> list[Path]:
    paths = []
    if os.environ.get("VIZ_OCR_PATH"):
        paths.append(Path(os.environ["VIZ_OCR_PATH"]))
    paths.append(HERE.parent.parent / "packages" / "viz-ocr")
    out = []
    for p in paths:
        out += [p, p / "src"]
    return out


def load_viz_ocr(cfg: dict):
    """Import viz_ocr fresh when config `reload_viz_ocr` is true (default), so edits apply without restart."""
    for p in _viz_ocr_paths():
        if p.is_dir() and str(p) not in sys.path:
            sys.path.insert(0, str(p))
    if cfg.get("reload_viz_ocr", True):
        for m in [m for m in sys.modules if m == "viz_ocr" or m.startswith("viz_ocr.")]:
            del sys.modules[m]
    try:
        mod = importlib.import_module("viz_ocr")
        if not callable(getattr(mod, "run", None)):
            return None, "viz_ocr has no run()"
        return mod, None
    except Exception as e:
        return None, f"{type(e).__name__}: {e}"


def viz_ocr_config(mod, cfg: dict):
    """viz_ocr's own pipeline YAML, re-read on every request (hot reload). config.yaml
    `viz_ocr_config:` may point at another file; default is the package's pipeline.yaml."""
    path = cfg.get("viz_ocr_config") or str(Path(mod.__file__).parent / "pipeline.yaml")
    p = Path(path)
    if not p.is_absolute():
        p = HERE / p
    try:
        return yaml.safe_load(p.read_text()), str(p)
    except Exception as e:
        return None, f"default (could not read {p}: {e})"


def normalize_viz_result(res: dict) -> dict:
    """Map viz_ocr's richer result onto what the pages show (keeps the originals)."""
    info = res.get("pipeline")
    if isinstance(info, dict):
        res["pipeline_info"] = info
        res["pipeline"] = f"viz_ocr {info.get('version', '')}".strip()
    else:
        res.setdefault("pipeline", "viz_ocr")
    fields = res.get("fields") or {}
    if any(isinstance(v, dict) for v in fields.values()):
        res["fields_detail"] = fields
        res["fields"] = {k: (v.get("value") if isinstance(v, dict) else v) or None for k, v in fields.items()}
        mn = fields.get("middle_name")
        if isinstance(mn, dict):
            res["fields"]["middle_name_present"] = mn.get("present", True if mn.get("value") else None)
            res["fields"]["middle_name_status"] = mn.get("source")
    mrz = res.get("mrz")
    if isinstance(mrz, dict) and isinstance(res.get("fields"), dict) and not res["fields"].get("issuing_state"):
        rl = mrz.get("raw_lines") or []
        st = mrz.get("issuing_state") or (rl[0][2:5] if rl and len(rl[0]) >= 5 else None)
        if st:
            res["fields"]["issuing_state"] = st
    if isinstance(mrz, dict) and mrz.get("raw_lines") and not mrz.get("line1"):
        rl = mrz["raw_lines"]
        mrz["line1"], mrz["line2"] = (rl + ["", ""])[:2]
    if isinstance(mrz, dict) and not mrz.get("raw_lines") and not mrz.get("surname"):
        res["mrz"] = None  # empty MRZ -> "no MRZ" in the UI
    return res


def available_pipelines() -> dict:
    cfg = load_config()
    mod, err = load_viz_ocr(cfg)
    default = (cfg.get("pipeline") or "auto").lower()
    resolved = ("viz_ocr" if mod is not None else "inline") if default == "auto" else default
    if resolved == "rust" and not rust_health(cfg):
        resolved = "viz_ocr (rust down)" if mod is not None else "inline (rust down)"
    return {"inline": True, "viz_ocr": mod is not None, "viz_ocr_error": err,
            "rust": rust_health(cfg), "rust_url": rust_url(cfg),
            "viz_ocr_file": getattr(mod, "__file__", None), "default": default, "default_resolved": resolved}


# ------------------------------------------------------------------ rust service (viz-ocr-service)
def rust_url(cfg: dict | None = None) -> str:
    cfg = cfg if cfg is not None else load_config()
    return (os.environ.get("VIZ_OCR_URL") or cfg.get("rust_url") or "http://localhost:5080").rstrip("/")


def rust_health(cfg: dict | None = None, timeout: float = 0.5) -> bool:
    import urllib.request

    try:
        with urllib.request.urlopen(rust_url(cfg) + "/healthz", timeout=timeout) as r:
            return r.status == 200
    except Exception:
        return False


MRZ_ONLY_STAGES = ("Decode", "Quality", "MrzLocate", "Rectify", "MrzRead")


def python_mrz(image: bytes, cfg: dict) -> dict | None:
    """MRZ from the Python pipeline (decode..mrz_read only): stands in for what Scanovate
    hands Keycloak, which sends it to the Rust service as `expect`."""
    mod, err = load_viz_ocr(cfg)
    if mod is None:
        return None
    vcfg, _ = viz_ocr_config(mod, cfg)
    vcfg = dict(vcfg or mod.default_config())
    vcfg["stages"] = [st for st in vcfg.get("stages", []) if st.get("class") in MRZ_ONLY_STAGES]
    return (mod.run(image, vcfg, debug=False) or {}).get("mrz")


def expect_from_mrz(mrz: dict | None) -> dict:
    """CONTRACT.md `expect`: surname, given_names, date_of_birth (YYMMDD), document_number.
    Dates and numbers only when their check digit verifies (Scanovate validates them)."""
    m = mrz or {}
    ok = m.get("check_digits_ok") or {}
    return {"surname": m.get("surname") or None, "given_names": m.get("given_names") or None,
            "date_of_birth": m.get("date_of_birth") if ok.get("date_of_birth") else None,
            "document_number": m.get("document_number") if ok.get("document_number") else None}


def run_rust(image: bytes, cfg: dict | None = None, mrz: dict | None = None) -> dict:
    """POST the capture to the Rust service's /v1/read; map the reply onto the page format."""
    import base64
    import urllib.error
    import urllib.request

    cfg = cfg if cfg is not None else load_config()
    t = time.perf_counter()
    if mrz is None:
        try:
            mrz = python_mrz(image, cfg)
        except Exception:
            mrz = None
    body = json.dumps({"document_type": "philippinePassport",
                       "image": base64.b64encode(image).decode(),
                       "expect": expect_from_mrz(mrz), "fields": ["middle_name"]}).encode()
    req = urllib.request.Request(rust_url(cfg) + "/v1/read", data=body,
                                 headers={"Content-Type": "application/json"}, method="POST")
    try:
        with urllib.request.urlopen(req, timeout=float(cfg.get("rust_timeout_s", 30))) as r:
            rs = json.loads(r.read())
    except urllib.error.HTTPError as e:
        return {"pipeline": "rust", "error": f"HTTP {e.code}: {e.read()[:300]!r}", "tier": "error",
                "stages": [], "lines": [], "mrz": mrz, "fields": {}, "image": {}}
    except Exception as e:
        return {"pipeline": "rust", "error": f"rust service at {rust_url(cfg)}: {type(e).__name__}: {e}",
                "tier": "error", "stages": [], "lines": [], "mrz": mrz, "fields": {}, "image": {},
                "_rust_unreachable": True}
    mid = (rs.get("fields") or {}).get("middle_name") or {}
    m = mrz or {}
    res = {
        "pipeline": f"rust {(rs.get('pipeline') or {}).get('version', '')}".strip(),
        "pipeline_info": rs.get("pipeline"),
        "tier": rs.get("tier"), "reasons": rs.get("reasons") or [],
        "fields": {"surname": m.get("surname") or None, "given_names": m.get("given_names") or None,
                   "middle_name": mid.get("value") or None, "middle_name_present": mid.get("present"),
                   "middle_name_status": "rust", "date_of_birth": m.get("date_of_birth") or None,
                   "document_number": m.get("document_number") or None,
                   "nationality": m.get("nationality") or None},
        "fields_detail": {"middle_name": {**mid, "source": "rust"}},
        "calibration": rs.get("calibration"),
        "mrz": dict(m, line1=(m.get("raw_lines") or ["", ""])[0],
                    line2=((m.get("raw_lines") or ["", ""]) + [""])[1]) if m.get("raw_lines") else None,
        "image": {"w": (rs.get("image") or {}).get("width"), "h": (rs.get("image") or {}).get("height"),
                  "cap_height_px": (rs.get("image") or {}).get("cap_height_px")},
        "timings_ms": rs.get("timings_ms"), "stages": [], "lines": [],
        "rust": rs, "expect_sent": {k: v is not None for k, v in expect_from_mrz(mrz).items()},
    }
    res["_wall_ms"] = round((time.perf_counter() - t) * 1000, 1)
    return res


def run_pipeline(image: bytes, choice: str | None) -> dict:
    cfg = load_config()
    explicit = bool(choice)
    choice = (choice or cfg.get("pipeline") or "auto").lower()
    if choice == "inline-mvp":
        choice = "inline"
    notes = []
    t = time.perf_counter()
    if choice == "rust":
        res = run_rust(image, cfg)
        if not res.get("_rust_unreachable") or explicit:
            res["_config"] = {"rust_url": rust_url(cfg)}
            res["_notes"] = notes
            return res
        # config default is rust but the service is down: keep the tool usable
        notes.append(f"rust service unreachable at {rust_url(cfg)} (./run.sh rust-up); used viz_ocr")
        choice = "auto"
    if choice in ("auto", "viz_ocr"):
        mod, err = load_viz_ocr(cfg)
        if mod is not None:
            try:
                vcfg, vsrc = viz_ocr_config(mod, cfg)
                res = mod.run(image, vcfg)
                res = normalize_viz_result(res)
                res["_wall_ms"] = round((time.perf_counter() - t) * 1000, 1)
                res["_config"] = {"source": vsrc, "viz_ocr": vcfg}
                res["_notes"] = notes
                return res
            except Exception:
                tb = traceback.format_exc()
                if choice == "viz_ocr":
                    return {"pipeline": "viz_ocr", "error": tb, "stages": [], "lines": [], "mrz": None,
                            "fields": {}, "tier": "error", "image": {}, "_config": cfg}
                notes.append("viz_ocr raised, fell back to inline:\n" + tb)
        elif choice == "viz_ocr":
            return {"pipeline": "viz_ocr", "error": f"viz_ocr not importable: {err}", "stages": [], "lines": [],
                    "mrz": None, "fields": {}, "tier": "error", "image": {}, "_config": cfg}
        else:
            notes.append(f"viz_ocr not importable ({err}); using inline MVP")
    try:
        res = pipeline_mvp.run(image, cfg)
    except Exception:
        res = {"pipeline": "inline-mvp", "error": traceback.format_exc(), "stages": [], "lines": [], "mrz": None,
               "fields": {}, "tier": "error", "image": {}}
    res["_wall_ms"] = round((time.perf_counter() - t) * 1000, 1)
    res["_notes"] = notes
    res["_config"] = cfg
    return res


# ------------------------------------------------------------------ storage
def new_capture_dir() -> Path:
    ts = dt.datetime.now().strftime("%Y%m%d-%H%M%S")
    d = CAPTURES / f"{ts}-{secrets.token_hex(3)}"
    d.mkdir(parents=True)
    return d


def capture_dir(cid: str) -> Path:
    d = (CAPTURES / cid).resolve()
    if d.parent != CAPTURES.resolve() or not d.is_dir():
        raise HTTPException(404, "no such capture")
    return d


def summary(d: Path) -> dict:
    meta, res = {}, {}
    try:
        meta = json.loads((d / "meta.json").read_text())
    except Exception:
        pass
    try:
        res = json.loads((d / "result.json").read_text())
    except Exception:
        pass
    mrz = res.get("mrz") or {}
    return {
        "id": d.name,
        "device": meta.get("device_label") or "",
        "mode": meta.get("mode"),
        "capture_mode": meta.get("capture_mode"),
        "camera": meta.get("camera_label") or (meta.get("camera") or {}).get("track_label"),
        "camera_id": meta.get("camera_id_hash"),
        "facing": meta.get("facing_mode"),
        "track": f"{meta['track_w']}x{meta['track_h']}" if meta.get("track_w") else None,
        "ua": meta.get("user_agent", "")[:120],
        "pipeline": res.get("pipeline"),
        "tier": res.get("tier"),
        "fields": res.get("fields") or {},
        "check_digits_ok": mrz.get("check_digits_ok"),
        "image": res.get("image"),
        "ms": res.get("_wall_ms"),
        "error": bool(res.get("error")),
    }


def store_and_run(image: bytes, meta: dict, pipeline: str | None) -> dict:
    d = new_capture_dir()
    (d / "input.jpg").write_bytes(image)
    (d / "meta.json").write_text(json.dumps(meta, indent=2))
    res = run_pipeline(image, pipeline)
    res["id"] = d.name
    (d / "result.json").write_text(json.dumps(res))
    return res


# ------------------------------------------------------------------ app
app = FastAPI(title="OCR debug tool")

import camera_debug  # noqa: E402

app.include_router(camera_debug.make_router(DATA, STATIC))


def _page(name: str) -> HTMLResponse:
    return HTMLResponse((STATIC / name).read_text(), headers={"Cache-Control": "no-store"})


@app.get("/", response_class=HTMLResponse)
def home():
    return _page("index.html")


@app.get("/capture", response_class=HTMLResponse)
def capture_page():
    return _page("capture.html")


@app.get("/captures/{cid}", response_class=HTMLResponse)
def result_page(cid: str):
    capture_dir(cid)
    return _page("result.html")


@app.get("/api/info")
def info():
    ip, hp, sp = STATE["host_ip"], STATE["http_port"], STATE["https_port"]
    url = f"https://{ip}:{sp}/capture"
    qr = segno.make(url, error="m").svg_inline(scale=10, border=2)
    targets = [{"iface": iface, "ip": tip, "capture_url": f"https://{tip}:{sp}/capture",
                "http_capture_url": f"http://{tip}:{hp}/capture",
                "qr_svg": segno.make(f"https://{tip}:{sp}/capture", error="m").svg_inline(scale=10, border=2),
                "camdebug_url": f"https://{tip}:{sp}/camera-debug"}
               for iface, tip in STATE["targets"]]
    return {"targets": targets, "capture_url": url, "http_capture_url": f"http://{ip}:{hp}/capture", "home_https": f"https://{ip}:{sp}/",
            "home_http": f"http://{ip}:{hp}/", "qr_svg": qr, "pipelines": available_pipelines(),
            "config_error": load_config().get("_config_error")}


@app.get("/api/captures")
def list_captures(limit: int = 30):
    if not CAPTURES.exists():
        return []
    ds = sorted((p for p in CAPTURES.iterdir() if p.is_dir()), reverse=True)[:limit]
    return [summary(d) for d in ds]


@app.get("/api/captures/{cid}")
def get_capture(cid: str):
    d = capture_dir(cid)
    res = json.loads((d / "result.json").read_text()) if (d / "result.json").exists() else {}
    meta = json.loads((d / "meta.json").read_text()) if (d / "meta.json").exists() else {}
    return {"id": cid, "meta": meta, "result": res}


@app.get("/captures/{cid}/input.jpg")
def get_input(cid: str):
    return FileResponse(capture_dir(cid) / "input.jpg", media_type="image/jpeg")


@app.post("/api/captures/{cid}/rerun")
def rerun(cid: str, pipeline: str | None = None):
    d = capture_dir(cid)
    res = run_pipeline((d / "input.jpg").read_bytes(), pipeline)
    res["id"] = cid
    res["_rerun_at"] = dt.datetime.now().isoformat(timespec="seconds")
    (d / "result.json").write_text(json.dumps(res))
    return JSONResponse(res)


LABEL_FIELDS = ("surname", "given_names", "middle_name", "date_of_birth", "document_number", "nationality")


@app.get("/api/captures/{cid}/label")
def get_label(cid: str):
    p = capture_dir(cid) / "label.json"
    return json.loads(p.read_text()) if p.exists() else {}


@app.put("/api/captures/{cid}/label")
async def put_label(cid: str, request: Request):
    """Ground truth confirmed/corrected by the operator. fields: {name: value}; a missing key
    means "not labelled"; middle_name null means "no middle name"."""
    d = capture_dir(cid)
    body = await request.json()
    raw = body.get("fields") if isinstance(body, dict) else None
    if not isinstance(raw, dict):
        raise HTTPException(400, "expected {fields: {...}}")
    fields = {}
    for k in LABEL_FIELDS:
        if k not in raw:
            continue
        v = raw[k]
        if v is None and k == "middle_name":
            fields[k] = None
        elif isinstance(v, str) and v.strip():
            fields[k] = v.strip().upper()
    label = {"fields": fields, "saved_at": dt.datetime.now().isoformat(timespec="seconds"),
             "confirmed": [k for k in body.get("confirmed", []) if k in fields]}
    (d / "label.json").write_text(json.dumps(label, indent=2))
    return label


BACKTEST = {"running": False, "progress": "", "report": None, "error": None}


def _backtest_job():
    import backtest

    try:
        rep = backtest.run_backtest(CAPTURES, DATA / "backtest",
                                    progress=lambda s: BACKTEST.update(progress=s))
        backtest.write(rep, DATA / "backtest")
        BACKTEST.update(report=rep, summary=backtest.summary_md(rep), error=None)
    except Exception:
        BACKTEST["error"] = traceback.format_exc()
    finally:
        BACKTEST["running"] = False


@app.get("/backtest", response_class=HTMLResponse)
def backtest_page():
    return _page("backtest.html")


@app.get("/api/backtest")
def backtest_status():
    return {k: BACKTEST.get(k) for k in ("running", "progress", "error", "summary", "report")}


@app.post("/api/backtest")
async def backtest_start():
    if not BACKTEST["running"]:
        BACKTEST.update(running=True, progress="starting", error=None)
        asyncio.get_running_loop().run_in_executor(None, _backtest_job)
    return {"running": True}


@app.post("/api/capture")
async def api_capture(request: Request, file: UploadFile = File(...), meta: str = Form("{}"),
                      pipeline: str | None = Form(None)):
    image = await file.read()
    if not image:
        raise HTTPException(400, "empty file")
    try:
        m = json.loads(meta) if meta else {}
    except json.JSONDecodeError:
        m = {"raw_meta": meta}
    m.setdefault("user_agent", request.headers.get("user-agent", ""))
    m.update({"filename": file.filename, "content_type": file.content_type, "bytes": len(image),
              "received_at": dt.datetime.now().isoformat(timespec="seconds"),
              "client": request.client.host if request.client else None,
              "scheme": request.url.scheme})
    res = await asyncio.to_thread(store_and_run, image, m, pipeline)
    return JSONResponse(res)


# ------------------------------------------------------------------ main
async def serve(args):
    cert, key = ensure_cert([STATE["host_ip"]] + [ip for _, ip in STATE["all_ips"]])
    servers = [
        uvicorn.Server(uvicorn.Config(app, host=args.bind, port=args.https_port, ssl_certfile=str(cert),
                                      ssl_keyfile=str(key), log_level="info")),
    ]
    if args.http_port:
        servers.append(uvicorn.Server(uvicorn.Config(app, host=args.bind, port=args.http_port, log_level="info")))
    await asyncio.gather(*(s.serve() for s in servers))


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--host-ip", help="show a single QR for this IP (default: one QR per interface IPv4)")
    ap.add_argument("--bind", default="0.0.0.0")
    ap.add_argument("--https-port", type=int, default=8443)
    ap.add_argument("--http-port", type=int, default=8080, help="0 disables plain HTTP")
    args = ap.parse_args()
    all_ips = interface_ips()
    if args.host_ip:
        targets = [("--host-ip", args.host_ip)]
    else:
        # QR per interface, minus container/VPN-tunnel bridges (still in the cert SANs)
        virt = ("docker", "br-", "veth", "virbr", "cni", "flannel", "vmnet", "utun", "awdl", "llw", "lo")
        targets = [t for t in all_ips if not t[0].startswith(virt)] or all_ips or [("localhost", "127.0.0.1")]
    STATE.update(host_ip=targets[0][1], targets=targets, all_ips=all_ips, https_port=args.https_port,
                 http_port=args.http_port)
    CAPTURES.mkdir(parents=True, exist_ok=True)
    ip = STATE["host_ip"]
    print(f"\n  OCR debug tool\n  Laptop:  http://localhost:{args.http_port}/   or  https://localhost:{args.https_port}/"
          + "".join(f"\n  Phones:  https://{tip}:{args.https_port}/capture  ({iface})" for iface, tip in targets)
          + "\n  (scan a QR on the home page)\n"
          f"  viz_ocr: {available_pipelines()}\n", flush=True)
    pipeline_mvp._engine()  # warm the OCR models
    asyncio.run(serve(args))


if __name__ == "__main__":
    main()
