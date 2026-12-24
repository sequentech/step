// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Runs STEP's Robot Framework test data (`.robot` and `.resource` files)
//! without Robot Framework or Python: the parser, the executor and every
//! keyword library are Rust, and results are written as Robot's
//! `output.xml` so existing report tools keep working.

// The one exception, the inherited project lock's descriptor, allows it where it borrows it
// (`tools::project_lock`).
#![deny(unsafe_code)]

pub mod browser;
pub mod builtin;
pub mod exec;
pub mod explorer;
pub mod expr;
pub mod libraries;
pub mod library;
pub mod model;
pub mod names;
pub mod output;
pub mod parser;
pub mod registry;
pub mod select;
pub mod suite;
#[cfg(test)]
mod test_support;
pub mod tools;
pub mod value;
pub mod vars;
