# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
# Regenerate python-1.65.3.json: python3 expectations.py <dir holding the playwright 1.65.3 package> > python-1.65.3.json
"""Selector, escape and serialization expectations from the installed Playwright 1.65.3 client."""
import json, math, re, sys
sys.path.insert(0, sys.argv[1])
from playwright._impl.isomorphic import locator_utils as lu
from playwright._impl.isomorphic.string_utils import escape_for_text_selector, escape_for_attribute_selector
from playwright._impl.isomorphic.url_match import glob_to_regex_pattern
from playwright._impl.js_handle import serialize_argument
from playwright._impl.locator import Locator

def rx(pattern, flags=""):
    f = 0
    if "i" in flags: f |= re.I
    if "s" in flags: f |= re.S
    if "m" in flags: f |= re.M
    return re.compile(pattern, f)

def tm(spec):
    # spec: {"text": s} or {"regex": p, "flags": f}
    return spec["text"] if "text" in spec else rx(spec["regex"], spec.get("flags", ""))

texts = [{"text": t} for t in ["Hi", "Some \"quoted\" text", "back\\slash", "new\nline", "tab\tandé accents ñ", "", "a >> b", "emoji 🗳️", "ctrl\u0001x"]] + [
    {"regex": r"^\s*Council\s*$"}, {"regex": "a\"b'c`d", "flags": "i"}, {"regex": r"\"already\"", "flags": "ms"},
    {"regex": r"x >> y"}, {"regex": r"\\\"two"}, {"regex": "\"\""}, {"regex": r"\S"}]
out = {"text_selector": [], "attribute_selector": [], "role": [], "get_by": [], "chains": [], "serialize": [], "re_escape": [], "glob": []}
for spec in texts:
    for exact in (False, True):
        out["text_selector"].append({"input": spec, "exact": exact, "out": escape_for_text_selector(tm(spec), exact)})
        out["attribute_selector"].append({"input": spec, "exact": exact, "out": escape_for_attribute_selector(tm(spec), exact)})

role_cases = [
    ("button", {}), ("button", {"name": {"text": "Save"}}), ("tab", {"name": {"text": "Areas"}, "exact": True}),
    ("option", {"name": {"text": "Europe/Madrid \"x\""}}), ("cell", {"name": {"regex": r"^\s*Ballot\s*$", "flags": "i"}}),
    ("checkbox", {"checked": True, "disabled": False, "selected": True, "expanded": False, "include_hidden": True, "level": 2, "pressed": True, "name": {"text": "n"}, "exact": False}),
    ("heading", {"level": 1}), ("menuitemradio", {}), ("combobox", {"name": {"text": "Time zone"}, "exact": True}),
    ("dialog", {"description": {"text": "desc"}, "exact": True}),
]
for role, opts in role_cases:
    kwargs = {k: (tm(v) if k in ("name", "description") else v) for k, v in opts.items()}
    out["role"].append({"role": role, "options": opts, "out": lu.get_by_role_selector(role, **kwargs)})
for spec in texts[:4] + texts[-3:]:
    for exact in (None, False, True):
        out["get_by"].append({"kind": "text", "input": spec, "exact": exact, "out": lu.get_by_text_selector(tm(spec), exact=exact)})
        out["get_by"].append({"kind": "label", "input": spec, "exact": exact, "out": lu.get_by_label_selector(tm(spec), exact=exact)})

class Frame:
    _loop = None
    _dispatcher_fiber = None
F = Frame()
def L(sel, **kw):
    return Locator(F, sel, **kw)
def filt(loc, **kw):
    a=dict(has_text=None, has_not_text=None, has=None, has_not=None, visible=None); a.update(kw)
    return loc.filter(**a)
def sub(loc, sel, **kw):
    a=dict(has_text=None, has_not_text=None, has=None, has_not=None); a.update(kw)
    return loc.locator(sel, **a)
chains = []
base = L(".election-item")
chains.append(("filter has", filt(base, has=L(".election-title", has_text=rx(r"^\s*Council \"A\"\s*$")))._selector))
chains.append(("locator has_text", L(".candidate-title", has_text="Alice").\
    _selector))
chains.append(("locator has", L(".candidate-item", has=L(".candidate-title", has_text="Alice"))._selector))
chains.append(("nth first last", L("a").first._selector + " | " + L("a").last._selector + " | " + L("a").nth(3)._selector))
chains.append(("chain", sub(base, "xpath=ancestor::div[1]")._selector))
chains.append(("chain locator", sub(base, L("b").first)._selector))
chains.append(("has_not has_not_text", filt(base, has_not=L("x"), has_not_text="y")._selector))
chains.append(("filter visible", filt(base, visible=True)._selector))
chains.append(("get_by_label in locator", sub(L("#sidebar"), lu.get_by_label_selector("Search", exact=True))._selector))
chains.append(("role in locator", sub(L("form"), lu.get_by_role_selector("button", name="Save", exact=True))._selector))
chains.append(("filter regex S", filt(L(".status"), has_text=re.compile(r"\S"))._selector))
chains.append(("and or", base.and_(L("c"))._selector + " | " + base.or_(L("d"))._selector))
out["chains"] = [{"name": n, "out": s} for n, s in chains]

values = [None, True, False, 0, 1, -7, 2.5, -0.0, float("nan"), float("inf"), float("-inf"), "", "text", [1, "a", None],
          {"a": 1, "b": [True, {"c": "d"}], "e": None}, [[1], [2, [3]]], {"nested": {"deep": {"x": [1.5]}}}]
for v in values:
    out["serialize"].append({"label": repr(v), "out": serialize_argument(v)})
for s in ["Alice", "Council (2026)", "a.b*c?d+e", "x-y z#&~", "tab\tnew\nline", "ñandú", "[a]{b}|c^$\\", "under_score", "quote'\"`"]:
    out["re_escape"].append({"input": s, "out": re.escape(s)})
for g in ["**/login", "http://h/*/x?y", "**/admin/{a,b}/**", "*.js", "http://h/a.b+c", "**/*"]:
    out["glob"].append({"input": g, "out": glob_to_regex_pattern(g)})
print(json.dumps(out, ensure_ascii=False, indent=1, default=str))
