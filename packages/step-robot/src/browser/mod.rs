// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! A Playwright client: the browser driver of the e2e battery's browser lane.
//!
//! It speaks Playwright's own wire protocol (JSON messages over a WebSocket)
//! to a Playwright run-server of version [`PLAYWRIGHT_VERSION`], the server
//! the Python sync client used. Auto-waiting, actionability checks,
//! selectors and strict mode all stay on the server; this client only builds
//! the same calls the Python client builds and reads the same events.
//!
//! The API is synchronous and mirrors Python's: `page.locator(".x").click()`
//! is [`Page::locator`] then [`Locator::click`]; a keyword argument is a
//! `_with` variant taking an options struct (`click_with(Click::default().timeout(5000.0))`).
//! While a call waits for its answer the client dispatches the events that
//! arrive (`__create__`, navigations, network events), so listeners run inside
//! calls, as with the Python sync client.
//!
//! Errors carry Playwright's texts, for example
//! `TimeoutError: Page.wait_for_url: Timeout 90000ms exceeded.` followed by
//! the log, which the Election Test Explorer classifies.
//!
//! - [`protocol`]: selector builders, value (de)serialization, error texts.
//! - [`client`]: [`Browser`], [`BrowserContext`], [`Page`] and what pages emit.
//! - [`locator`]: [`Locator`] and the action options.
//! - [`session`]: the battery's shared browser session (`browser_session.py`).

mod connection;

pub mod client;
pub mod error;
pub mod locator;
pub mod protocol;
pub mod session;

pub use client::{
    ApiRequestContext, ApiResponse, Browser, BrowserContext, CdpSession, ContextOptions, Download,
    ElementHandle, EventKind, Frame, Goto, JsHandle, Keyboard, Listener, LoadState, Mouse, Page,
    PageEvent, Request, Response, UrlMatch, Viewport, WaitForUrl, DEFAULT_TIMEOUT,
};
pub use connection::PLAYWRIGHT_VERSION;
pub use error::{Error, Result};
pub use locator::{
    Check, Click, Fill, Filter, Locator, Point, Press, Rect, Screenshot, Wait, WaitFor, WaitState,
};
pub use protocol::{Arg, RoleOptions, TextMatch};
