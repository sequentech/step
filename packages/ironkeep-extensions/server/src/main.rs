// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Ironkeep with the modules of the platform.

use std::process::ExitCode;

fn main() -> ExitCode {
    ironkeep::run(sequent_ironkeep::extensions())
}
