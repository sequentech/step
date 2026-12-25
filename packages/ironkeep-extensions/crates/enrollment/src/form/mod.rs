// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The form in which voters enroll, and the pages around it.

use ironkeep::{Extension, ik_core, ik_login};

pub mod channels;
pub mod consent;
mod deferred;
pub mod entered;
pub mod finish;
mod hints;
mod steps;
mod window_check;
pub mod windows;

/// The form, apart from the match with the census.
pub const EXTENSION: Extension = Extension {
    name: "enrollment-form",
    core: ik_core::extend::Extension { kinds: include_str!("kinds.tsv"), ..ik_core::extend::Extension::NONE },
    login: ik_login::extend::Extension {
        steps: &[&steps::RedirectToRegister, &steps::ShowFinish],
        parts: &[&window_check::WindowCheck, &hints::Prefills, &deferred::Deferred],
        families: &[hints::FAMILY],
        ..ik_login::extend::Extension::NONE
    },
    ..Extension::NONE
};
