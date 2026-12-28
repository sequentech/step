// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Runs STEP's Robot Framework test data (`.robot` and `.resource` files)
//! without Robot Framework or Python: the parser, the executor and every
//! keyword library are Rust, and results are written as Robot's
//! `output.xml` so existing report tools keep working.

// The one exception, the inherited project lock's descriptor, allows it where it borrows it
// (`tools::project_lock`).
#![deny(unsafe_code)]

// Keep keyword libraries and harness tools on the same runtime types.
pub use robot_rust::{
    builtin, exec, expr, library, model, names, output, parser, plain_library, select, suite,
    value, vars,
};

pub mod browser;
pub mod explorer;
pub mod libraries;
pub mod registry;
#[cfg(test)]
mod test_support;
pub mod tools;
