# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
from __future__ import annotations

from ..text import fold, norm_name
from .base import Stage


def _date(yymmdd: str) -> str:
    if len(yymmdd) != 6 or not yymmdd.isdigit():
        return yymmdd
    yy = int(yymmdd[:2])
    return f"{1900 + yy if yy > 40 else 2000 + yy}-{yymmdd[2:4]}-{yymmdd[4:]}"


# The composite check digit does not cover MRZ line 1 (the names): full confidence only when
# the MRZ names also agree with the printed VIZ names (calibration distance 0).
NAME_CONF_UNCONFIRMED = 0.85


def _name_conf(ok: dict, cal: dict) -> float:
    if not ok.get("composite"):
        return 0.5
    d = (cal.get("surname_distance"), cal.get("given_names_distance"))
    return 1.0 if d == (0, 0) else NAME_CONF_UNCONFIRMED


class Normalise(Stage):
    def run(self, ctx):
        mrz = ctx.get("mrz") or {}
        ok = mrz.get("check_digits_ok", {})
        name_conf = _name_conf(ok, ctx.get("calibration") or {})
        f = lambda v, c, s, **kw: {"value": v, "conf": round(float(c), 4), "source": s, **kw}  # noqa
        fields = {
            "surname": f(norm_name(mrz.get("surname", "")), name_conf if mrz.get("surname") else 0, "mrz"),
            "given_names": f(norm_name(mrz.get("given_names", "")),
                             name_conf if mrz.get("given_names") else 0, "mrz"),
            "date_of_birth": f(_date(mrz.get("date_of_birth", "")),
                               1.0 if ok.get("date_of_birth") else 0.3, "mrz"),
            "document_number": f(mrz.get("document_number", ""),
                                 1.0 if ok.get("document_number") else 0.3, "mrz"),
        }
        # Prefer the printed (VIZ) surname/given names when they carry diacritics the MRZ lost.
        anchors = ctx.get("anchors") or {}
        for k in ("surname", "given_names"):
            ln = anchors.get(k)
            if ln and fold(norm_name(ln["text"])) == fields[k]["value"] and                     norm_name(ln["text"]) != fields[k]["value"]:
                fields[k]["printed"] = norm_name(ln["text"])
        mr = ctx.get("middle_read")
        src = anchors.get("middle_source")
        decision = ctx.get("middle") or {"present": None, "source": "uncertain", "why": ""}
        if decision["present"] is True and mr:
            fields["middle_name"] = f(mr["printed"], mr["conf"], f"viz_{src}+reread", present=True,
                                      folded=fold(mr["printed"]), agree=mr["agree"])
        elif decision["present"] is False:
            # Not applicable (non-PHL) or an empty field under the label: no middle name.
            c = name_conf if decision["source"] == "not_applicable_non_PHL" else \
                min(name_conf, 0.95)
            fields["middle_name"] = f(None, c, decision["source"], present=False, folded=None)
        else:
            fields["middle_name"] = f(None, 0.0, decision["source"] if decision["present"] is None
                                      else "uncertain", present=None, folded=None)
        ctx["fields"] = fields
        return [f"{k}: {v['value']!r} ({v['conf']:.2f}, {v['source']})" for k, v in fields.items()]
