# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Settings paths and literal values as a Robot case writes them.

A path is dotted: `presentation.grace_period_policy`. A numeric part indexes a
list and `candidates[Alice]` picks the list item whose English name is Alice.
Some stored settings are JSON text inside JSON (the event's `results_website`);
reading or writing below such a value decodes it transparently and keeps it text.
"""

import json
import re

MISSING = object()
_PART = re.compile(r"^(?P<key>[^\[\]]+)(?:\[(?P<name>[^\]]+)\])?$")


def literal(text):
    """A value as written in a case: JSON when it parses, otherwise plain text."""
    if not isinstance(text, str):
        return text
    try:
        return json.loads(text)
    except json.JSONDecodeError:
        return text


def english_name(item):
    if not isinstance(item, dict):
        return None
    presentation = item.get("presentation") or {}
    i18n = (presentation.get("i18n") or {}).get("en") or {}
    return (
        item.get("name")
        or (item.get("name_i18n") or {}).get("en")
        or i18n.get("name")
    )


def _parts(path):
    parts = []
    for part in path.split("."):
        match = _PART.match(part)
        if not match:
            raise ValueError(f"Unreadable settings path {path!r}")
        parts.append((match["key"], match["name"]))
    return parts


def _child(container, key, name):
    if isinstance(container, str):
        try:
            container = json.loads(container)
        except json.JSONDecodeError:
            return MISSING
    if isinstance(container, list):
        if not key.isdigit() or int(key) >= len(container):
            return MISSING
        value = container[int(key)]
    elif isinstance(container, dict):
        value = container.get(key, MISSING)
    else:
        return MISSING
    if name is not None and value is not MISSING:
        matches = [item for item in value or [] if english_name(item) == name]
        if len(matches) != 1:
            return MISSING
        value = matches[0]
    return value


def read(document, path):
    """The value at `path`, or MISSING when any part is absent."""
    value = document
    for key, name in _parts(path):
        value = _child(value, key, name)
        if value is MISSING:
            return MISSING
    return value


def _write(container, parts, value):
    (key, name), rest = parts[0], parts[1:]
    if isinstance(container, str):
        decoded = json.loads(container)
        return json.dumps(_write(decoded, parts, value), separators=(",", ":"))
    if name is not None:
        matches = [item for item in container[key] if english_name(item) == name]
        if len(matches) != 1:
            raise KeyError(f"No single {key} item named {name}")
        target, index = container[key], container[key].index(matches[0])
        if rest:
            target[index] = _write(matches[0], rest, value)
        elif value is MISSING:
            del target[index]
        else:
            target[index] = value
        return container
    slot = int(key) if isinstance(container, list) else key
    if not rest:
        if value is MISSING:
            if isinstance(container, dict):
                container.pop(key, None)
            else:
                del container[slot]
        else:
            container[slot] = value
        return container
    if isinstance(container, dict) and container.get(key) is None:
        container[key] = {}
    container[slot] = _write(container[slot], rest, value)
    return container


def write(document, path, value):
    """Set `path` to `value`, creating objects on the way; MISSING removes it."""
    return _write(document, _parts(path), value)


def show(value):
    if value is MISSING:
        return "absent"
    return json.dumps(value, sort_keys=True)
