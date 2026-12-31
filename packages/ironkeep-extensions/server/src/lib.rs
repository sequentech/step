// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The modules of the platform, for a program that is Ironkeep with them.

use ironkeep::Extension;

/// All modules of this repository.
pub fn extensions() -> Vec<Extension> {
    vec![
        sequent_messaging::EXTENSION,
        sequent_otp::EXTENSION,
        sequent_recovery::EXTENSION,
        sequent_links::EXTENSION,
        sequent_enrollment::EXTENSION,
        sequent_enrollment::form::EXTENSION,
        sequent_scan::EXTENSION,
        sequent_conditions::EXTENSION,
        sequent_operations::EXTENSION,
        sequent_theme::EXTENSION,
    ]
}
