// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Brings a captured element into view clear of a region that must stay out
//! of the picture. Ported from `scripts/e2e/robot/battery/admin/framing.py`,
//! shared by the admin and portal lanes.
//!
//! A page header can stay drawn at the top of the window while the page
//! scrolls under it, so an element in view may still sit under it. The element
//! is scrolled with the mouse wheel, as a user would, and the capture is
//! refused when the region still overlaps it.

use crate::browser::session::{the_one, TRANSITION_MS};
use crate::browser::{Locator, Page, Rect, Wait};
use crate::library::Failure;

/// The gap left between the region and the lifted element, in px.
pub const MARGIN_PX: f64 = 16.0;

/// Whether two bounding boxes share any area.
pub fn overlaps(a: &Rect, b: &Rect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

/// Wheel distance (negative scrolls up) that moves `target` below `region`, or
/// 0 when it is clear of it or the region is not above it.
pub fn lift(target: &Rect, region: &Rect, margin: f64) -> f64 {
    if !overlaps(target, region) || region.y > target.y {
        return 0.0;
    }
    target.y - (region.y + region.height) - margin
}

/// Scrolls `target` (one element) into view and out from under `region` (a
/// selector matching one element), with the defaults `timeout_ms` 5000 and
/// `step_ms` 100 of [`clear_of`].
///
/// # Errors
/// As [`clear_of_within`].
pub fn clear_of(page: &Page, target: &Locator, region: &str, what: &str) -> Result<(), Failure> {
    clear_of_within(page, target, region, what, 5_000.0, 100.0)
}

/// Scrolls `target` into view and out from under `region`; fails when `what`
/// still overlaps it after `timeout_ms`, read every `step_ms`.
///
/// # Errors
/// When the region does not match one element, the target is not drawn, the
/// region still overlaps it, or the driver fails.
pub fn clear_of_within(
    page: &Page,
    target: &Locator,
    region: &str,
    what: &str,
    timeout_ms: f64,
    step_ms: f64,
) -> Result<(), Failure> {
    target.scroll_into_view_if_needed_with(Wait::ms(TRANSITION_MS))?;
    let cover = the_one(&page.locator(region), &format!("The {what}"))?;
    let (mut found, mut covered) = (target.bounding_box()?, cover.bounding_box()?);
    let Some(drawn) = found else {
        return Err(Failure::fail(format!(
            "The element to capture is not drawn, so it cannot be kept clear of the {what}"
        )));
    };
    let distance = covered.map_or(0.0, |covered| lift(&drawn, &covered, MARGIN_PX));
    if distance != 0.0 {
        page.mouse()
            .move_to(drawn.x + drawn.width / 2.0, drawn.y + drawn.height / 2.0)?;
        page.mouse().wheel(0.0, distance)?;
        let steps = ((timeout_ms / step_ms).floor() as i64).max(1);
        for _ in 0..steps {
            (found, covered) = (target.bounding_box()?, cover.bounding_box()?);
            if !still_over(found.as_ref(), covered.as_ref()) {
                break;
            }
            page.wait_for_timeout(step_ms)?;
        }
    }
    if still_over(found.as_ref(), covered.as_ref()) {
        return Err(Failure::fail(format!(
            "Screenshot refused: the {what} still overlaps the element to capture"
        )));
    }
    Ok(())
}

fn still_over(found: Option<&Rect>, covered: Option<&Rect>) -> bool {
    matches!((found, covered), (Some(found), Some(covered)) if overlaps(found, covered))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn boxes_overlap_only_when_they_share_area() {
        let bar = rect(0.0, 0.0, 10.0, 64.0);
        assert!(!overlaps(&bar, &rect(0.0, 64.0, 10.0, 10.0)));
        assert!(overlaps(&bar, &rect(0.0, 63.0, 10.0, 10.0)));
    }

    #[test]
    fn a_covered_element_is_lifted_below_the_region_with_a_margin() {
        let bar = rect(0.0, 0.0, 100.0, 64.0);
        assert_eq!(lift(&rect(0.0, 40.0, 50.0, 20.0), &bar, MARGIN_PX), -40.0);
        assert_eq!(lift(&rect(0.0, 100.0, 50.0, 20.0), &bar, MARGIN_PX), 0.0);
        // A region below the element's top is not lifted away.
        assert_eq!(
            lift(
                &rect(0.0, 0.0, 50.0, 80.0),
                &rect(0.0, 10.0, 100.0, 20.0),
                16.0
            ),
            0.0
        );
    }

    #[test]
    fn a_region_beside_the_element_needs_no_scroll() {
        let (actions, logo) = (rect(900.0, 0.0, 300.0, 47.0), rect(20.0, 5.0, 120.0, 37.0));
        assert_eq!(lift(&logo, &actions, MARGIN_PX), 0.0);
    }
}
