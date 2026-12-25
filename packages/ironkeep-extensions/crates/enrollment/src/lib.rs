// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Voters enroll: windows, the form, and the match with the census.

pub mod census;

use ironkeep::{Extension, ik_core, ik_login};

/// What this crate adds to the server.
pub const EXTENSION: Extension = Extension {
    name: "enrollment",
    core: ik_core::extend::Extension { kinds: concat!(include_str!("census/kinds.tsv"), include_str!("kinds.tsv")), ..ik_core::extend::Extension::NONE },
    login: ik_login::extend::Extension { steps: &[&census::Lookup], ..ik_login::extend::Extension::NONE },
    ..Extension::NONE
};

pub mod form;
