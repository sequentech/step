// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Playwright's errors, with the Python client's texts.
//!
//! A failed call reads `<Class>.<method>: <server message>` plus the call log,
//! as `playwright._impl` rewrites it, and shows like Robot shows the Python
//! exception: `TimeoutError: Locator.click: Timeout 30000ms exceeded.` (Robot
//! leaves the class name off a plain `Error`). The Explorer's failure
//! interpretation matches these texts.

use std::fmt;

use crate::library::Failure;

/// A Playwright error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// The Python class: `TimeoutError`, `TargetClosedError` or `Error`.
    pub name: String,
    /// The message, with the API name in front once a call failed.
    pub message: String,
}

impl Error {
    /// A plain `Error`.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            name: "Error".into(),
            message: message.into(),
        }
    }

    /// A `TimeoutError`.
    pub fn timeout(message: impl Into<String>) -> Self {
        Self {
            name: "TimeoutError".into(),
            message: message.into(),
        }
    }

    /// A `TargetClosedError`; Playwright's text when no reason is known.
    pub fn target_closed(reason: Option<&str>) -> Self {
        Self {
            name: "TargetClosedError".into(),
            message: reason
                .filter(|reason| !reason.is_empty())
                .unwrap_or("Target page, context or browser has been closed")
                .to_string(),
        }
    }

    /// Whether this is a `TimeoutError` (Python: `except TimeoutError`).
    pub fn is_timeout(&self) -> bool {
        self.name == "TimeoutError"
    }

    /// Whether this is a `TargetClosedError`.
    pub fn is_target_closed(&self) -> bool {
        self.name == "TargetClosedError"
    }

    /// The error as the API call `api` (`Locator.click`) raises it.
    pub fn in_call(mut self, api: &str) -> Self {
        if !api.is_empty() {
            self.message = format!("{api}: {}", self.message);
        }
        self
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.name == "Error" || self.name.is_empty() {
            formatter.write_str(&self.message)
        } else {
            write!(formatter, "{}: {}", self.name, self.message)
        }
    }
}

impl std::error::Error for Error {}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Failure::fail(error.to_string())
    }
}

/// A result of the driver.
pub type Result<T, E = Error> = std::result::Result<T, E>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_like_robot_shows_the_python_exception() {
        let timeout = Error::timeout("Timeout 500ms exceeded.").in_call("Locator.click");
        assert_eq!(
            timeout.to_string(),
            "TimeoutError: Locator.click: Timeout 500ms exceeded."
        );
        let plain = Error::new("Error: strict mode violation").in_call("Locator.click");
        assert_eq!(
            plain.to_string(),
            "Locator.click: Error: strict mode violation"
        );
        assert_eq!(
            Error::target_closed(None).to_string(),
            "TargetClosedError: Target page, context or browser has been closed"
        );
        assert_eq!(
            Failure::from(timeout).message,
            "TimeoutError: Locator.click: Timeout 500ms exceeded."
        );
    }
}
