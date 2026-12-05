# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""Re-read the middle-name box from native pixels (raw + CLAHE [+ Tesseract]) and vote."""

from __future__ import annotations

import shutil
import subprocess
from collections import defaultdict

import cv2
import numpy as np

from .. import ocr_engine
from ..text import fold, norm_name
from .base import Stage


def tesseract_read(img: np.ndarray, timeout: float = 10.0) -> tuple[str, float] | None:
    exe = shutil.which("tesseract")
    if not exe:
        return None
    ok, buf = cv2.imencode(".png", img)
    try:
        r = subprocess.run([exe, "stdin", "stdout", "--psm", "7", "-l", "eng"],
                           input=buf.tobytes(), capture_output=True, timeout=timeout)
    except (subprocess.SubprocessError, OSError):
        return None
    return r.stdout.decode("utf-8", "replace").strip(), 0.7  # no per-line conf; fixed weight


class Reread(Stage):
    defaults = {"pad_mm": 1.0, "min_height_px": 48, "use_tesseract": True,
                "include_page_read": True}

    def crop_native(self, ctx, box):
        x, y, w, h = box
        pad = self.p("pad_mm") * ctx["page_ppm"]
        pq = np.float32([[x - pad, y - pad], [x + w + pad, y - pad], [x + w + pad, y + h + pad],
                         [x - pad, y + h + pad]]).reshape(-1, 1, 2)
        oq = cv2.perspectiveTransform(pq, np.linalg.inv(ctx["H"])).reshape(-1, 2)
        f = ctx["px_per_mm"] / ctx["page_ppm"]  # native px per canonical px
        ow, oh = (w + 2 * pad) * f, (h + 2 * pad) * f
        up = max(1.0, self.p("min_height_px") / max(1.0, oh))
        ow, oh = int(round(ow * up)), int(round(oh * up))
        dst = np.float32([[0, 0], [ow, 0], [ow, oh], [0, oh]])
        M = cv2.getPerspectiveTransform(oq.astype(np.float32), dst)
        crop = cv2.warpPerspective(ctx["img"], M, (ow, oh), flags=cv2.INTER_CUBIC,
                                   borderMode=cv2.BORDER_REPLICATE)
        return crop, h * f  # crop, text box height in native px

    def run(self, ctx):
        anchors = ctx.get("anchors") or {}
        mid = anchors.get("middle_name")
        if not mid:
            ctx["middle_votes"] = []
            return ["no middle-name box to re-read"]
        crop, native_h = self.crop_native(ctx, mid["box"])
        ctx["middle_native_box_h"] = float(native_h)
        g = cv2.cvtColor(crop, cv2.COLOR_BGR2GRAY)
        clahe = cv2.cvtColor(cv2.createCLAHE(clipLimit=2.0, tileGridSize=(4, 4)).apply(g),
                             cv2.COLOR_GRAY2BGR)
        ctx.image("middle_raw", crop)
        ctx.image("middle_clahe", clahe)
        votes = []
        if self.p("include_page_read"):
            votes.append({"engine": "page", "text": mid["text"], "conf": mid["conf"]})
        for name, im in (("raw", crop), ("clahe", clahe)):
            t, c = ocr_engine.read_line(im)
            votes.append({"engine": name, "text": t, "conf": c})
        if self.p("use_tesseract"):
            tr = tesseract_read(clahe)
            if tr is not None:
                votes.append({"engine": "tesseract", "text": tr[0], "conf": tr[1]})
        # Vote on the folded form; weight = confidence.
        groups = defaultdict(list)
        for v in votes:
            key = fold(norm_name(v["text"]))
            if key:
                groups[key].append(v)
        total = sum(v["conf"] for v in votes) or 1.0
        winner = max(groups.items(), key=lambda kv: sum(v["conf"] for v in kv[1]), default=None)
        ctx["middle_votes"] = votes
        if winner is None:
            ctx.reasons.append("reread: no readable text in middle-name box")
            return [f"{v['engine']}: {v['text']!r} {v['conf']:.3f}" for v in votes]
        key, vs = winner
        # Printed form: prefer a reading that kept diacritics (e.g. Ñ), else the most confident.
        printed = max(vs, key=lambda v: (norm_name(v["text"]) != key, v["conf"]))
        conf = sum(v["conf"] for v in vs) / total * max(v["conf"] for v in vs)
        ctx["middle_read"] = {"printed": norm_name(printed["text"]), "folded": key,
                              "conf": float(conf), "agree": f"{len(vs)}/{len(votes)}"}
        return [f"{v['engine']}: {v['text']!r} {v['conf']:.3f}" for v in votes] +             [f"vote: {key} ({len(vs)}/{len(votes)}), conf {conf:.3f}"]
