// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Logins by link: smart links, one-time links, the login bridge, and accounts of other providers.

mod idp_linking;
mod redirect;

use ironkeep::{Extension, ik_core, ik_login};

pub const EXTENSION: Extension = Extension {
    name: "links",
    core: ik_core::extend::Extension { kinds: include_str!("kinds.tsv"), ..ik_core::extend::Extension::NONE },
    login: ik_login::extend::Extension { steps: &[&idp_linking::IdpLinking], ..ik_login::extend::Extension::NONE },
    routes: Some(redirect::router),
    ..Extension::NONE
};
