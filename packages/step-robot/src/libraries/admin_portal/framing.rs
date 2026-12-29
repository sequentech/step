// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Brings a captured element into view clear of a region that must stay out of
//! the picture. Ported from `scripts/e2e/robot/battery/admin/framing.py`.
//!
//! A page header can stay drawn at the top of the window while the page
//! scrolls under it, so an element in view may still sit under it. The element
//! is scrolled with the mouse wheel, as a user would, and the capture is
//! refused when the region still overlaps it.

use crate::browser::session::{the_one, TRANSITION_MS};
use crate::browser::{Error, Locator, Page, Rect, Wait};
use crate::library::Failure;

pub const MARGIN_PX: f64 = 16.0;
/// How long the region may take to leave the element after the wheel.
pub const TIMEOUT_MS: f64 = 5_000.0;
pub const STEP_MS: f64 = 100.0;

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

/// An element measured on the page: the target or the covering region.
pub trait Framed {
    /// `scroll_into_view_if_needed(timeout=…)`.
    ///
    /// # Errors
    /// The driver's error.
    fn scroll_into_view(&self, timeout: f64) -> Result<(), Error>;
    /// `bounding_box()`.
    ///
    /// # Errors
    /// The driver's error.
    fn bounding_box(&self) -> Result<Option<Rect>, Error>;
}

/// The page's mouse and clock.
pub trait Wheel {
    /// `mouse.move(x, y)`.
    ///
    /// # Errors
    /// The driver's error.
    fn move_to(&self, x: f64, y: f64) -> Result<(), Error>;
    /// `mouse.wheel(dx, dy)`.
    ///
    /// # Errors
    /// The driver's error.
    fn wheel(&self, delta_x: f64, delta_y: f64) -> Result<(), Error>;
    /// `wait_for_timeout(ms)`.
    ///
    /// # Errors
    /// The driver's error.
    fn wait_for_timeout(&self, timeout: f64) -> Result<(), Error>;
}

impl Framed for Locator {
    fn scroll_into_view(&self, timeout: f64) -> Result<(), Error> {
        self.scroll_into_view_if_needed_with(Wait::ms(timeout))
    }

    fn bounding_box(&self) -> Result<Option<Rect>, Error> {
        Locator::bounding_box(self)
    }
}

impl Wheel for Page {
    fn move_to(&self, x: f64, y: f64) -> Result<(), Error> {
        self.mouse().move_to(x, y)
    }

    fn wheel(&self, delta_x: f64, delta_y: f64) -> Result<(), Error> {
        self.mouse().wheel(delta_x, delta_y)
    }

    fn wait_for_timeout(&self, timeout: f64) -> Result<(), Error> {
        Page::wait_for_timeout(self, timeout)
    }
}

/// Scrolls `target` (one element) into view and out from under `region` (a
/// selector matching one element); fails when `what` still overlaps it.
///
/// # Errors
/// The region does not match one element, the target is not drawn, or the
/// region still overlaps it.
pub fn clear_of(page: &Page, target: &Locator, region: &str, what: &str) -> Result<(), Failure> {
    clear_of_with(
        page,
        target,
        || the_one(&page.locator(region), &format!("The {what}")),
        what,
        TIMEOUT_MS,
        STEP_MS,
    )
}

/// [`clear_of`] with the covering region found by `cover`, after the target is
/// scrolled into view.
///
/// # Errors
/// As [`clear_of`].
pub fn clear_of_with<P: Wheel, T: Framed, C: Framed>(
    page: &P,
    target: &T,
    cover: impl FnOnce() -> Result<C, Failure>,
    what: &str,
    timeout_ms: f64,
    step_ms: f64,
) -> Result<(), Failure> {
    target.scroll_into_view(TRANSITION_MS)?;
    let cover = cover()?;
    let (mut found, mut covered) = (target.bounding_box()?, cover.bounding_box()?);
    let Some(drawn) = found else {
        return Err(Failure::fail(format!(
            "The element to capture is not drawn, so it cannot be kept clear of the {what}"
        )));
    };
    let distance = covered.map_or(0.0, |region| lift(&drawn, &region, MARGIN_PX));
    if distance != 0.0 {
        page.move_to(drawn.x + drawn.width / 2.0, drawn.y + drawn.height / 2.0)?;
        page.wheel(0.0, distance)?;
        let steps = (timeout_ms / step_ms).floor().max(1.0) as u64;
        for _ in 0..steps {
            (found, covered) = (target.bounding_box()?, cover.bounding_box()?);
            if !still_under(found, covered) {
                break;
            }
            page.wait_for_timeout(step_ms)?;
        }
    }
    if still_under(found, covered) {
        return Err(Failure::fail(format!(
            "Screenshot refused: the {what} still overlaps the element to capture"
        )));
    }
    Ok(())
}

fn still_under(target: Option<Rect>, region: Option<Rect>) -> bool {
    matches!((target, region), (Some(target), Some(region)) if overlaps(&target, &region))
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use super::*;

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    /// An element whose box the fake page's wheel can move.
    #[derive(Clone)]
    struct Box_ {
        rect: Rc<Cell<Rect>>,
        scrolled: Rc<Cell<usize>>,
    }

    impl Box_ {
        fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
            Self {
                rect: Rc::new(Cell::new(rect(x, y, width, height))),
                scrolled: Rc::new(Cell::new(0)),
            }
        }
    }

    impl Framed for Box_ {
        fn scroll_into_view(&self, _: f64) -> Result<(), Error> {
            self.scrolled.set(self.scrolled.get() + 1);
            Ok(())
        }

        fn bounding_box(&self) -> Result<Option<Rect>, Error> {
            Ok(Some(self.rect.get()))
        }
    }

    /// The page's content moves by the wheel distance; the bar stays where it is drawn.
    struct WheelPage {
        target: Box_,
        moves: bool,
        wheels: RefCell<Vec<f64>>,
    }

    impl Wheel for WheelPage {
        fn move_to(&self, _: f64, _: f64) -> Result<(), Error> {
            Ok(())
        }

        fn wheel(&self, _: f64, delta_y: f64) -> Result<(), Error> {
            self.wheels.borrow_mut().push(delta_y);
            if self.moves {
                let mut moved = self.target.rect.get();
                moved.y -= delta_y;
                self.target.rect.set(moved);
            }
            Ok(())
        }

        fn wait_for_timeout(&self, _: f64) -> Result<(), Error> {
            Ok(())
        }
    }

    fn frame(
        bar: &Box_,
        target: &Box_,
        moves: bool,
        timeout_ms: f64,
    ) -> (WheelPage, Result<(), Failure>) {
        let page = WheelPage {
            target: target.clone(),
            moves,
            wheels: RefCell::new(Vec::new()),
        };
        let cover = bar.clone();
        let result = clear_of_with(&page, target, || Ok(cover), "app bar", timeout_ms, STEP_MS);
        (page, result)
    }

    #[test]
    fn boxes_that_only_touch_do_not_overlap() {
        assert!(!overlaps(
            &rect(0.0, 0.0, 10.0, 64.0),
            &rect(0.0, 64.0, 10.0, 30.0)
        ));
        assert!(overlaps(
            &rect(0.0, 0.0, 10.0, 64.0),
            &rect(0.0, 40.0, 10.0, 30.0)
        ));
    }

    #[test]
    fn a_control_under_the_bar_is_scrolled_down_below_it() {
        let (bar, target) = (
            Box_::new(0.0, 0.0, 1200.0, 64.0),
            Box_::new(300.0, 20.0, 400.0, 56.0),
        );
        let (page, result) = frame(&bar, &target, true, TIMEOUT_MS);
        assert!(result.is_ok());
        assert_eq!(*page.wheels.borrow(), vec![-(64.0 - 20.0 + MARGIN_PX)]);
        assert!(!overlaps(&target.rect.get(), &bar.rect.get()));
    }

    #[test]
    fn a_control_already_clear_is_not_scrolled() {
        let (bar, target) = (
            Box_::new(0.0, 0.0, 1200.0, 64.0),
            Box_::new(300.0, 200.0, 400.0, 56.0),
        );
        let (page, result) = frame(&bar, &target, true, TIMEOUT_MS);
        assert!(result.is_ok());
        assert!(page.wheels.borrow().is_empty());
        assert_eq!(target.scrolled.get(), 1);
    }

    #[test]
    fn a_control_still_under_the_bar_is_refused() {
        let (bar, target) = (
            Box_::new(0.0, 0.0, 1200.0, 64.0),
            Box_::new(300.0, 20.0, 400.0, 56.0),
        );
        let (_, result) = frame(&bar, &target, false, 300.0);
        let message = result
            .err()
            .map(|failure| failure.message)
            .unwrap_or_default();
        assert!(message.contains("app bar still overlaps"), "{message}");
    }

    #[test]
    fn a_region_beside_the_element_needs_no_scroll() {
        let (actions, logo) = (rect(900.0, 0.0, 300.0, 47.0), rect(20.0, 5.0, 120.0, 37.0));
        assert!(lift(&logo, &actions, MARGIN_PX) == 0.0);
    }
}
