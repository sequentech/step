# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""/camera-debug: front-camera / Center Stage behaviour probe (iPad mini).

Captures land in <data>/camera-debug/<timestamp>.json (+ .jpg when the page's
"save image" box is ticked). The data dir is git-ignored.
"""
from __future__ import annotations

import base64
import datetime as dt
import json
from pathlib import Path

from fastapi import APIRouter, HTTPException, Request
from fastapi.responses import HTMLResponse

MAX_BODY = 25 * 1024 * 1024


def make_router(data_dir: Path, static_dir: Path) -> APIRouter:
    router = APIRouter()
    out_dir = data_dir / "camera-debug"

    @router.get("/camera-debug", response_class=HTMLResponse)
    def camera_debug_page():
        return HTMLResponse((static_dir / "camera-debug.html").read_text(), headers={"Cache-Control": "no-store"})

    @router.post("/api/camera-debug")
    async def camera_debug_save(request: Request):
        body = await request.body()
        if len(body) > MAX_BODY:
            raise HTTPException(413, "too large")
        try:
            payload = json.loads(body or b"{}")
        except json.JSONDecodeError:
            raise HTTPException(400, "invalid JSON")
        if not isinstance(payload, dict):
            raise HTTPException(400, "expected a JSON object")
        image = payload.pop("image_data_url", None)
        out_dir.mkdir(parents=True, exist_ok=True)
        stamp = dt.datetime.now().strftime("%Y%m%d-%H%M%S-%f")
        payload["received_at"] = dt.datetime.now().isoformat(timespec="seconds")
        payload["client"] = request.client.host if request.client else None
        payload.setdefault("user_agent_header", request.headers.get("user-agent", ""))
        saved = {"json": f"{stamp}.json"}
        if isinstance(image, str) and image.startswith("data:image/"):
            try:
                raw = base64.b64decode(image.split(",", 1)[1])
            except Exception:
                raise HTTPException(400, "bad image data URL")
            (out_dir / f"{stamp}.jpg").write_bytes(raw)
            saved["image"] = f"{stamp}.jpg"
            payload["image_file"] = saved["image"]
        (out_dir / saved["json"]).write_text(json.dumps(payload, indent=2))
        return {"ok": True, "dir": str(out_dir), **saved}

    return router
