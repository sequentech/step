// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Forgotten passwords, passwords with an end, and logins by any attribute.

use ironkeep::{Extension, ik_core, ik_login};

/// What this crate adds to the server.
pub const EXTENSION: Extension = Extension {
    name: "recovery",
    core: ik_core::extend::Extension { kinds: include_str!("kinds.tsv"), ..ik_core::extend::Extension::NONE },
    login: ik_login::extend::Extension { ..ik_login::extend::Extension::NONE },
    ..Extension::NONE
};
