// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the platform around the server needs from it. So far that is the phone line.

mod ivr;

use ironkeep::{Extension, ik_core, ik_login};

/// What this crate adds to the server.
pub const EXTENSION: Extension = Extension {
    name: "operations",
    core: ik_core::extend::Extension { kinds: include_str!("kinds.tsv"), ..ik_core::extend::Extension::NONE },
    login: ik_login::extend::Extension { ..ik_login::extend::Extension::NONE },
    routes: Some(ivr::routes),
    ..Extension::NONE
};
