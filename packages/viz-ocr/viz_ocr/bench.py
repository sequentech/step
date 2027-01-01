# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""Accuracy over the synthetic variant suite: python -m viz_ocr.bench [N] [--hard|--device]."""

from __future__ import annotations

import sys
from collections import Counter, defaultdict

from . import run, synth


def bench(n: int = 30, seed: int = 1, verbose: bool = True, kinds=None) -> dict:
    rows = []
    for name, person, dist in synth.variants(n, seed, kinds):
        img, truth = synth.make(person, dist)
        r = run(img, debug=False)
        mid = r["fields"]["middle_name"]
        rows.append({
            "name": name, "kind": name.split("-", 1)[1],
            "truth": truth["middle_name"], "got": mid["value"] or "",
            "folded_ok": (mid.get("folded") or "") == truth["middle_name_folded"],
            "printed_ok": mid["value"] == truth["middle_name"],
            "mrz_ok": all(r["mrz"]["check_digits_ok"].values())
            and r["mrz"].get("raw_lines") == truth["mrz"],
            "tier": r["tier"], "conf": mid["conf"], "ms": r["timings_ms"]["total"],
            "reasons": r["reasons"],
        })
        if verbose:
            x = rows[-1]
            print(f"{name:12s} {x['truth']:12s} -> {x['got']:12s} folded_ok={x['folded_ok']!s:5s} "
                  f"mrz_ok={x['mrz_ok']!s:5s} tier={x['tier']} conf={x['conf']:.2f} "
                  f"{x['ms']:.0f}ms {'; '.join(x['reasons'])[:120]}", flush=True)
    by = defaultdict(list)
    for x in rows:
        by[x["kind"]].append(x)
    by["ALL"] = rows
    table = {}
    for k, xs in by.items():
        table[k] = {
            "n": len(xs),
            "middle_folded": sum(x["folded_ok"] for x in xs),
            "middle_printed": sum(x["printed_ok"] for x in xs),
            "mrz": sum(x["mrz_ok"] for x in xs),
            "tiers": dict(Counter(x["tier"] for x in xs)),
            "wrong_but_tier_A": sum(x["tier"] == "A" and not x["folded_ok"] for x in xs),
            "mean_ms": round(sum(x["ms"] for x in xs) / len(xs)),
        }
    if verbose:
        print("\n| variant | n | middle (folded) | middle (printed, Ñ kept) | MRZ exact+checks | "
              "tiers | wrong & tier A | mean ms |\n|---|---|---|---|---|---|---|---|")
        for k, t in table.items():
            print(f"| {k} | {t['n']} | {t['middle_folded']}/{t['n']} | {t['middle_printed']}/{t['n']} "
                  f"| {t['mrz']}/{t['n']} | {t['tiers']} | {t['wrong_but_tier_A']} | {t['mean_ms']} |")
    return {"rows": rows, "table": table}


if __name__ == "__main__":
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    hard = "--hard" in sys.argv
    device = "--device" in sys.argv
    kinds = synth.HARD_KINDS if hard else synth.DEVICE_KINDS if device else None
    bench(int(args[0]) if args else (20 if hard or device else 30), kinds=kinds)
