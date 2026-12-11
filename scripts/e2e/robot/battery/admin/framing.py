# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Bring a captured element into view clear of a region that must stay out of the picture.

A page header can stay drawn at the top of the window while the page scrolls under it, so an
element in view may still sit under it. The element is scrolled with the mouse wheel, as a user
would, and the capture is refused when the region still overlaps it.
"""

from scripts.e2e.robot.battery.portal import browser_session as session

MARGIN_PX = 16


def overlaps(a, b):
    """Whether two bounding boxes ({x, y, width, height}) share any area."""
    return (
        a["x"] < b["x"] + b["width"]
        and b["x"] < a["x"] + a["width"]
        and a["y"] < b["y"] + b["height"]
        and b["y"] < a["y"] + a["height"]
    )


def lift(target, region, margin=MARGIN_PX):
    """Wheel distance (negative scrolls up) that moves `target` below `region`, or 0 when it is
    clear of it or the region is not above it."""
    if not overlaps(target, region) or region["y"] > target["y"]:
        return 0
    return target["y"] - (region["y"] + region["height"]) - margin


def clear_of(page, target, region, what, timeout_ms=5_000, step_ms=100):
    """Scroll `target` (one element) into view and out from under `region` (a selector matching
    one element); fail when `what` still overlaps it."""
    target.scroll_into_view_if_needed(timeout=session.TRANSITION_MS)
    cover = session.the_one(page.locator(region), f"The {what}")
    box, covered = target.bounding_box(), cover.bounding_box()
    if box is None:
        raise AssertionError(f"The element to capture is not drawn, so it cannot be kept clear of the {what}")
    distance = lift(box, covered) if covered else 0
    if distance:
        page.mouse.move(box["x"] + box["width"] / 2, box["y"] + box["height"] / 2)
        page.mouse.wheel(0, distance)
        for _ in range(max(1, timeout_ms // step_ms)):
            box, covered = target.bounding_box(), cover.bounding_box()
            if not (box and covered and overlaps(box, covered)):
                break
            page.wait_for_timeout(step_ms)
    if box and covered and overlaps(box, covered):
        raise AssertionError(f"Screenshot refused: the {what} still overlaps the element to capture")
    return target
