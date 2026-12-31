// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

pub mod counting_algorithm;
mod error;
pub mod tally;

mod do_tally;
pub use do_tally::*;

#[cfg(test)]
mod lookup_tests;
