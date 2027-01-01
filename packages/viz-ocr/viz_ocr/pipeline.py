# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""Pipeline runner: loads the YAML stage list and produces the result dict."""

from __future__ import annotations

import functools
import hashlib
import json
import time
from importlib import resources

import yaml

from . import __version__
from .mrz import empty_mrz
from .stages import REGISTRY
from .stages.base import Context, StageError


@functools.lru_cache(maxsize=1)
def _default_yaml() -> str:
    return resources.files("viz_ocr").joinpath("pipeline.yaml").read_text("utf-8")


def default_config() -> dict:
    return yaml.safe_load(_default_yaml())


def config_sha256(config: dict) -> str:
    return hashlib.sha256(json.dumps(config, sort_keys=True, separators=(",", ":"),
                                     default=str).encode()).hexdigest()


def build(config: dict) -> list:
    stages = []
    for st in config.get("stages", []):
        cls = REGISTRY.get(st["class"])
        if cls is None:
            raise ValueError(f"unknown stage class {st['class']!r}")
        stages.append(cls(st.get("id", st["class"]), st.get("params") or {}))
    return stages


def _backend():
    try:
        from .ocr_engine import backend

        return backend()
    except Exception:  # noqa: BLE001
        return None


def _public_line(ln: dict) -> dict:
    return {"text": ln["text"], "conf": round(ln["conf"], 4), "box": ln["box"]}


def run(image_bytes: bytes, config: dict | None = None, debug: bool = True) -> dict:
    """Run the staged VIZ OCR pipeline on an encoded image. Never raises on bad input."""
    config = default_config() if config is None else config
    ctx = Context(image_bytes, debug)
    stage_out, timings = [], {}
    t_all = time.perf_counter()
    for stage in build(config):
        t0 = time.perf_counter()
        try:
            notes = stage.run(ctx) or []
            failed = None
        except StageError as e:
            notes, failed = [str(e)], str(e)
        except Exception as e:  # noqa: BLE001 - report, don't crash the debug tool
            notes, failed = [f"{type(e).__name__}: {e}"], f"{stage.id}: {type(e).__name__}: {e}"
        ms = round((time.perf_counter() - t0) * 1000, 1)
        timings[stage.id] = ms
        entry = {"id": stage.id, "ms": ms, "notes": [str(n) for n in notes],
                 "images": ctx.take_images() if debug else {}}
        if failed:
            entry["error"] = failed
        stage_out.append(entry)
        if failed:
            ctx.reasons.append(failed)
            break
    timings["total"] = round((time.perf_counter() - t_all) * 1000, 1)

    img = ctx.get("img")
    h, w = (img.shape[:2] if img is not None else (0, 0))
    cap = ctx.get("middle_native_box_h")
    mrz = dict(ctx.get("mrz") or empty_mrz())
    empty_field = {"value": "", "conf": 0.0, "source": "none"}
    fields = ctx.get("fields") or {k: dict(empty_field) for k in
                                   ("surname", "given_names", "middle_name", "date_of_birth",
                                    "document_number")}
    if "present" not in fields["middle_name"]:
        fields["middle_name"].update(value=None, present=None, source="uncertain", folded=None)
    return {
        "stages": stage_out,
        "mrz": mrz,
        "lines": [_public_line(ln) for ln in ctx.get("lines", [])],
        "fields": fields,
        "calibration": ctx.get("calibration") or {"surname_distance": None,
                                                  "given_names_distance": None},
        "tier": ctx.get("tier", "C"),
        "reasons": ctx.reasons,
        "image": {"w": int(w), "h": int(h),
                  # det boxes are padded; cap height of upper-case text is ~0.7 of the box
                  "cap_height_px": round(cap * 0.7, 1) if cap else None},
        "quality": ctx.get("quality"),
        "timings_ms": timings,
        "pipeline": {"version": __version__, "config_version": config.get("version"),
                     "config_sha256": config_sha256(config),
                     "rectify_mode": ctx.get("rectify_mode"),
                     "ocr_backend": _backend()},
    }
