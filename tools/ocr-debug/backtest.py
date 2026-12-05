# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Backtest: re-run the current pipeline over every stored capture.

    ./run.sh backtest [--ids ID ...] [--limit N] [--baseline FILE] [--quiet]

Compares each capture against (1) the result stored at capture time, (2) the previous
backtest (data/backtest/*.json, newest) and (3) ground-truth labels
(data/captures/<id>/label.json, written from the result page).

Writes data/backtest/<timestamp>.json and <timestamp>.md. Both are ANONYMISED: ids, device
class, resolution, tiers, counts and booleans only, never names, numbers, dates or any field
value, so the summary can be relayed between sessions.

Exit status: 1 if any labelled field that matched in the baseline no longer matches, else 0.
"""
from __future__ import annotations

import argparse
import datetime as dt
import json
import re
import sys
import time
import unicodedata
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

LABEL_FIELDS = ("surname", "given_names", "middle_name", "date_of_birth", "document_number",
                "nationality")
SHORT = {"surname": "sur", "given_names": "giv", "middle_name": "mid", "date_of_birth": "dob",
         "document_number": "doc", "nationality": "nat"}
TIER_RANK = {"A": 3, "B": 2, "C": 1}


# ------------------------------------------------------------------ helpers (no values leave)
def ua_class(ua: str) -> str:
    u = (ua or "").lower()
    if "ipad" in u or ("macintosh" in u and "mobile" in u):
        return "ipad"
    if "iphone" in u:
        return "iphone"
    if "android" in u:
        return "android-phone" if "mobile" in u else "android-tablet"
    if "curl" in u or "python" in u or "headless" in u:
        return "script"
    if "macintosh" in u or "mac os" in u:
        return "mac"
    if "windows" in u:
        return "windows"
    if "linux" in u or "x11" in u:
        return "linux"
    return "other"


def _fold(s) -> str:
    t = unicodedata.normalize("NFD", str(s or ""))
    t = "".join(c for c in t if not unicodedata.combining(c)).upper()
    return re.sub(r"[^A-Z0-9]", "", t)


def _date(s) -> str:
    """Normalise to YYYYMMDD from YYYY-MM-DD, YYMMDD, DD/MM/YYYY, '15 JAN 1990'..."""
    t = str(s or "").strip().upper()
    months = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"]
    m = re.match(r"^(\d{1,2})\s*([A-Z]{3})[A-Z]*\s*(\d{4})$", t)
    if m and m.group(2) in months:
        return f"{m.group(3)}{months.index(m.group(2)) + 1:02d}{int(m.group(1)):02d}"
    d = re.sub(r"\D", "", t)
    if re.match(r"^\d{4}\D\d{1,2}\D\d{1,2}$", t):
        y, mo, da = re.split(r"\D", t)
        return f"{y}{int(mo):02d}{int(da):02d}"
    if re.match(r"^\d{1,2}\D\d{1,2}\D\d{4}$", t):
        da, mo, y = re.split(r"\D", t)
        return f"{y}{int(mo):02d}{int(da):02d}"
    if len(d) == 6:
        yy = int(d[:2])
        return f"{1900 + yy if yy > 40 else 2000 + yy}{d[2:]}"
    return d


def is_none(v) -> bool:
    return v is None or _fold(v) in ("", "NONE", "NA", "NIL")


def predicted(res: dict) -> dict:
    """Field values from a stored/new result (stays in memory, never written)."""
    f = res.get("fields") or {}
    det = res.get("fields_detail") or {}
    mrz = res.get("mrz") or {}

    def val(k):
        v = f.get(k)
        return v.get("value") if isinstance(v, dict) else v

    mid_present = f.get("middle_name_present")
    if mid_present is None and isinstance(det.get("middle_name"), dict):
        mid_present = det["middle_name"].get("present")
    if mid_present is None and isinstance(f.get("middle_name"), dict):
        mid_present = f["middle_name"].get("present")
    return {"surname": val("surname"), "given_names": val("given_names"),
            "middle_name": val("middle_name"), "middle_present": mid_present,
            "date_of_birth": val("date_of_birth") or mrz.get("date_of_birth"),
            "document_number": val("document_number") or mrz.get("document_number"),
            "nationality": val("nationality") or mrz.get("nationality")}


def field_match(k: str, label_v, pred: dict):
    if k == "middle_name":
        if is_none(label_v):  # labelled "no middle name"
            return pred.get("middle_present") is False
        return pred.get("middle_present") is not False and _fold(pred.get(k)) == _fold(label_v)
    if k == "date_of_birth":
        return bool(pred.get(k)) and _date(pred[k]) == _date(label_v)
    return bool(pred.get(k)) and _fold(pred.get(k)) == _fold(label_v)


def label_matches(label: dict | None, pred: dict) -> dict:
    if not label:
        return {}
    lf = label.get("fields") or {}
    return {k: field_match(k, lf[k], pred) for k in LABEL_FIELDS if k in lf}


def checks_ok(res: dict):
    """(passed, total) MRZ check digits, or None when no MRZ was parsed."""
    c = (res.get("mrz") or {}).get("check_digits_ok")
    return [sum(bool(v) for v in c.values()), len(c)] if isinstance(c, dict) and c else None


def resolution(res: dict, meta: dict) -> str | None:
    im = res.get("image") or {}
    if im.get("w"):
        return f"{im['w']}x{im['h']}"
    if meta.get("track_w"):
        return f"{meta['track_w']}x{meta['track_h']}"
    return None


def _load(p: Path) -> dict:
    try:
        return json.loads(p.read_text())
    except Exception:  # noqa: BLE001
        return {}


def latest_baseline(out_dir: Path) -> Path | None:
    files = sorted(p for p in out_dir.glob("*.json") if re.match(r"^\d{8}-\d{6}\.json$", p.name))
    return files[-1] if files else None


# ------------------------------------------------------------------ core
def run_backtest(captures: Path, out_dir: Path, ids=None, limit=None, baseline: Path | None = None,
                 progress=print, run_pipeline=None) -> dict:
    if run_pipeline is None:
        import app  # the exact code path the server uses (auto -> viz_ocr, inline fallback)

        run_pipeline = app.run_pipeline
    out_dir.mkdir(parents=True, exist_ok=True)
    baseline = baseline or latest_baseline(out_dir)
    base_rows = {r["id"]: r for r in _load(baseline).get("rows", [])} if baseline else {}
    dirs = sorted(p for p in captures.iterdir() if p.is_dir() and (p / "input.jpg").exists()) \
        if captures.exists() else []
    if ids:
        dirs = [d for d in dirs if d.name in set(ids)]
    if limit:
        dirs = dirs[-limit:]
    rows, t0 = [], time.time()
    for i, d in enumerate(dirs, 1):
        meta, before = _load(d / "meta.json"), _load(d / "result.json")
        label = _load(d / "label.json") or None
        t = time.perf_counter()
        try:
            after = run_pipeline((d / "input.jpg").read_bytes(), None)
        except Exception as e:  # noqa: BLE001
            after = {"error": f"{type(e).__name__}", "tier": "error"}
        ms = round((time.perf_counter() - t) * 1000)
        pb, pa = predicted(before), predicted(after)
        m_before, m_after = label_matches(label, pb), label_matches(label, pa)
        base = base_rows.get(d.name)
        # Reference for regressions: the previous backtest when it saw this capture with the
        # same label, otherwise the result stored at capture time.
        ref_src, ref = "capture", m_before
        if base and base.get("label_match") and set(base["label_match"]) == set(m_after):
            ref_src, ref = "baseline", base["label_match"]
        regress = sorted(k for k, ok in m_after.items() if ref.get(k) is True and not ok)
        fixed = sorted(k for k, ok in m_after.items() if ref.get(k) is False and ok)
        tb, ta = before.get("tier"), after.get("tier")
        tbase = (base or {}).get("tier_after")
        flags = []
        if regress:
            flags.append("REGRESS:" + ",".join(SHORT[k] for k in regress))
        if fixed:
            flags.append("fixed:" + ",".join(SHORT[k] for k in fixed))
        prev_tier = tbase or tb
        if prev_tier in TIER_RANK and ta in TIER_RANK:  # inline-MVP tiers are not A/B/C
            if TIER_RANK[ta] < TIER_RANK[prev_tier]:
                flags.append("tier-down")
            elif TIER_RANK[ta] > TIER_RANK[prev_tier]:
                flags.append("tier-up")
        cb, ca = checks_ok(before), checks_ok(after)
        fails = lambda c: None if c is None else c[1] - c[0]  # noqa: E731
        if cb is not None and (ca is None or fails(ca) > fails(cb)):
            flags.append("mrz-down")
        elif cb is not None and ca is not None and fails(ca) < fails(cb):
            flags.append("mrz-up")
        if after.get("error"):
            flags.append("error")
        changed = sorted(SHORT[k] for k in ("surname", "given_names", "middle_name",
                                            "date_of_birth", "document_number")
                         if _fold(pb.get(k)) != _fold(pa.get(k)))
        rows.append({
            "id": d.name, "device": ua_class(meta.get("user_agent", "")),
            "resolution": resolution(after, meta) or resolution(before, meta),
            "tier_before": tb, "tier_baseline": tbase, "tier_after": ta,
            "mrz_ok_before": cb, "mrz_ok_after": ca,
            "middle_present": pa.get("middle_present"),
            "middle_source": ((after.get("fields_detail") or {}).get("middle_name") or {}).get("source"),
            "labelled": bool(label), "label_match": m_after, "label_match_before": m_before,
            "ref": ref_src if label else None, "regressions": regress, "fixed": fixed,
            "changed_vs_capture": changed, "flags": flags, "ms": ms,
            "pipeline": str(after.get("pipeline") or "")[:40],
        })
        progress(f"[{i}/{len(dirs)}] {d.name} {tb}->{ta} {' '.join(flags)}")
    lab = [r for r in rows if r["labelled"]]
    per_field = {k: {"n": sum(k in r["label_match"] for r in lab),
                     "ok": sum(r["label_match"].get(k) is True for r in lab)} for k in LABEL_FIELDS}
    tiers = {t: sum(r["tier_after"] == t for r in rows) for t in ("A", "B", "C")}
    tiers_before = {t: sum(r["tier_before"] == t for r in rows) for t in ("A", "B", "C")}
    report = {
        "created": dt.datetime.now().isoformat(timespec="seconds"),
        "baseline": baseline.name if baseline else None,
        "n": len(rows), "labelled": len(lab), "seconds": round(time.time() - t0, 1),
        "tiers_before": tiers_before, "tiers_after": tiers, "per_field": per_field,
        "regressions": sum(bool(r["regressions"]) for r in rows),
        "fixed": sum(bool(r["fixed"]) for r in rows),
        "mrz_4of4_after": sum(r["mrz_ok_after"] == [4, 4] for r in rows),
        "rows": rows,
    }
    return report


def _tf(v):
    return "-" if v is None else ("T" if v else "F")


def summary_md(rep: dict) -> str:
    """Anonymised table: ids, device class, resolution, tiers, counts, booleans only."""
    pf = rep["per_field"]
    out = [f"# OCR backtest {rep['created']}",
           f"captures {rep['n']}, labelled {rep['labelled']}, baseline {rep['baseline'] or 'none'}, "
           f"{rep['seconds']} s",
           f"tiers before A/B/C {rep['tiers_before']['A']}/{rep['tiers_before']['B']}/"
           f"{rep['tiers_before']['C']} -> after {rep['tiers_after']['A']}/{rep['tiers_after']['B']}/"
           f"{rep['tiers_after']['C']}; MRZ 4/4 after {rep['mrz_4of4_after']}/{rep['n']}",
           "labelled field accuracy: " + ", ".join(f"{SHORT[k]} {v['ok']}/{v['n']}"
                                                   for k, v in pf.items() if v["n"]),
           f"captures with regressions: {rep['regressions']}, with fixes: {rep['fixed']}", "",
           "| id | device | res | tier | mrz | mid? | " + " | ".join(SHORT[k] for k in LABEL_FIELDS)
           + " | flags |",
           "|---|---|---|---|---|---|" + "---|" * len(LABEL_FIELDS) + "---|"]
    for r in rep["rows"]:
        tb = r["tier_before"] or "-"
        tier = f"{tb}->{r['tier_after']}" if not r["tier_baseline"] or r["tier_baseline"] == tb \
            else f"{tb}->{r['tier_baseline']}->{r['tier_after']}"
        mrz = "->".join("-" if c is None else f"{c[0]}/{c[1]}"
                        for c in (r["mrz_ok_before"], r["mrz_ok_after"]))
        lm = r["label_match"]
        out.append(f"| {r['id']} | {r['device']} | {r['resolution'] or '-'} | {tier} | {mrz} | "
                   f"{_tf(r['middle_present'])} | " + " | ".join(_tf(lm.get(k)) for k in LABEL_FIELDS)
                   + f" | {' '.join(r['flags'])} |")
    out.append("")
    out.append("mid? = middle name present (T/F/- uncertain); field columns = matches label "
               "(T/F, - unlabelled); mrz = check digits passed before->after.")
    return "\n".join(out) + "\n"


def write(rep: dict, out_dir: Path) -> tuple[Path, Path]:
    ts = dt.datetime.now().strftime("%Y%m%d-%H%M%S")
    pj, pm = out_dir / f"{ts}.json", out_dir / f"{ts}.md"
    pj.write_text(json.dumps(rep, indent=1))
    pm.write_text(summary_md(rep))
    return pj, pm


def main(argv=None) -> int:
    import app

    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--ids", nargs="*", help="only these capture ids")
    ap.add_argument("--limit", type=int, help="only the newest N captures")
    ap.add_argument("--baseline", type=Path, help="compare with this backtest json (default: newest)")
    ap.add_argument("--quiet", action="store_true")
    a = ap.parse_args(argv)
    out_dir = app.DATA / "backtest"
    rep = run_backtest(app.CAPTURES, out_dir, a.ids, a.limit, a.baseline,
                       progress=(lambda *_: None) if a.quiet else (lambda s: print(s, flush=True)))
    pj, pm = write(rep, out_dir)
    print()
    print(pm.read_text())
    print(f"wrote {pj} and {pm}")
    if rep["regressions"]:
        print(f"FAIL: {rep['regressions']} capture(s) with labelled-field regressions", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
