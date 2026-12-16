// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The seam between the browser lane's libraries and the browser driver.
//!
//! The browser lane's Python libraries (`PortalVoter`, `BallotBehaviour`,
//! `BallotLayout`, `VoterOptions`, `EventBranding`, `AdminPortal`) mix keywords
//! that drive a Playwright page with keywords that only author the fixture,
//! read the stack or check what the page keywords recorded. The second kind is
//! ported: each library is a native struct holding all of the Python
//! instance's state, page state included, and its native keywords replace the
//! pending ones of the same name ([`crate::registry::Registry::merge`]). The
//! page keywords stay pending (`pending.json`) until the browser driver adds
//! them.
//!
//! How the driver plugs in:
//!
//! - [`Page`] is the page handle. It is a placeholder: the driver replaces the
//!   alias with its own page type. A library that owns a page (`PortalVoter`,
//!   `AdminPortal`) keeps it in a `page: Option<Page>` field, `None` until the
//!   driver's "fresh browser session" keyword opens one; the libraries that
//!   read the voter's page (`BallotBehaviour`, `BallotLayout`, `VoterOptions`,
//!   `EventBranding`) borrow `PortalVoter`'s with `ctx.with_library`, as the
//!   Python ones read `PortalVoter.page`.
//! - Each library module has a `page_keywords()` function, empty for now, that
//!   its `library()` appends to the native keywords. The driver puts its page
//!   keywords there, in the same module, so they share the struct.
//! - The fields the page keywords set and the ported keywords read
//!   (`review_id`, `challenged`, `next_seen`, `visits`, ...) are public, named
//!   and typed as the Python attributes, and documented where they are
//!   declared; a page keyword fills them exactly as its Python original does.
//! - The selectors, product-specific selectors and pure readings the page
//!   keywords need are ported as constants and functions next to them
//!   ([`super::observations`] for the shared ones).

use super::portal_voter::PortalVoter;
use crate::exec::Ctx;
use crate::library::Failure;

/// The browser driver's page handle.
pub type Page = crate::browser::client::Page;

/// Python's error for an attribute of a page that is not open.
pub fn none_attribute(attribute: &str) -> Failure {
    Failure::fail(format!(
        "AttributeError: 'NoneType' object has no attribute '{attribute}'"
    ))
}

/// A copy of the page handle a library holds (handles share the page), failing
/// as [`open`] does when none is open.
///
/// # Errors
/// When no browser session is open.
pub fn page_of(page: &Option<Page>, attribute: &str) -> Result<Page, Failure> {
    page.clone().ok_or_else(|| none_attribute(attribute))
}

/// `PortalVoter`'s page, which `BallotBehaviour`, `BallotLayout` and
/// `VoterOptions` read as `BuiltIn().get_library_instance("PortalVoter").page`.
///
/// # Errors
/// When `PortalVoter` is not imported or no browser session is open.
pub fn voter_page(ctx: &mut Ctx<'_>) -> Result<Page, Failure> {
    ctx.with_library::<PortalVoter, _>("PortalVoter", |voter, _| page_of(&voter.page, "locator"))?
}

/// The visible texts of the elements matching `selector`, each stripped.
///
/// # Errors
/// The driver's error.
pub fn texts(page: &Page, selector: &str) -> Result<Vec<String>, Failure> {
    Ok(page
        .locator(selector)
        .all_inner_texts()?
        .into_iter()
        .map(|text| text.trim().to_string())
        .collect())
}

/// `" ".join(text.split())`: runs of white space as one space, none at the ends.
pub fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `timeout_ms // 1000`, as the failure texts print a wait.
pub fn seconds(timeout_ms: f64) -> i64 {
    (timeout_ms / 1000.0).floor() as i64
}

/// The page a library holds, failing as the Python libraries do when none is
/// open (`'NoneType' object has no attribute ...`).
///
/// # Errors
/// When no browser session is open.
pub fn open<'a>(page: &'a mut Option<Page>, attribute: &str) -> Result<&'a mut Page, Failure> {
    page.as_mut().ok_or_else(|| none_attribute(attribute))
}
