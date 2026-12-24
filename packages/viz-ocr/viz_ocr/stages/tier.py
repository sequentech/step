# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
from __future__ import annotations

from .base import Stage


class Tier(Stage):
    defaults = {"a_conf": 0.90, "b_conf": 0.75, "b_distance": 1}

    def run(self, ctx):
        cal = ctx.get("calibration") or {}
        mrz = ctx.get("mrz") or {}
        mid = (ctx.get("fields") or {}).get("middle_name", {"value": "", "conf": 0})
        d = [cal.get("surname_distance"), cal.get("given_names_distance")]
        dmax = None if any(x is None for x in d) else max(d)
        checks = all((mrz.get("check_digits_ok") or {}).values()) and bool(mrz.get("check_digits_ok"))
        conf = mid["conf"]
        present = mid.get("present")
        if present is None:
            tier = "C"  # uncertain: guard rejected the candidate / no label
        elif present is False:
            # No middle name (non-PHL, or empty field under the label): tier from other fields.
            if dmax == 0 and checks:
                tier = "A"
            elif checks or (dmax is not None and dmax <= self.p("b_distance")):
                tier = "B"
            else:
                tier = "C"
        elif not mid["value"]:
            tier = "C"
        elif dmax == 0 and checks and conf >= self.p("a_conf"):
            tier = "A"
        elif (dmax is not None and dmax <= self.p("b_distance")) or conf >= self.p("b_conf"):
            tier = "B"
        else:
            tier = "C"
        if tier == "A" and ctx.get("middle_glare"):
            tier = "B"  # glare may hide letters (e.g. a cut-off final letter)
            ctx.reasons.append("tier: capped at B (glare near the middle-name field)")
        if tier == "A" and ctx.get("middle_spacing_uncertain"):
            tier = "B"
            ctx.reasons.append("tier: capped at B (word spacing inferred from geometry)")
        if tier == "A" and ctx.get("middle_enye_restored"):
            tier = "B"  # Ñ came from our tilde detector, not the recogniser: confirm
            ctx.reasons.append("tier: capped at B (Ñ restored from a tilde mark)")
        if tier != "A":
            if dmax is None:
                ctx.reasons.append("tier: calibration lines not found")
            elif dmax > 0:
                ctx.reasons.append(f"tier: calibration distance {dmax}")
            if not checks:
                ctx.reasons.append("tier: MRZ check digits not all OK")
            if present and conf < self.p("a_conf"):
                ctx.reasons.append(f"tier: middle-name conf {conf:.2f} < {self.p('a_conf')}")
        ctx["tier"] = tier
        return [f"tier {tier}", f"max distance {dmax}", f"checks {checks}", f"conf {conf:.3f}"]
