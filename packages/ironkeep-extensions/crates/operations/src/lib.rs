// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the platform around the server needs from it: events for its log, silence about where voters are, and what the
//! phone line asks for.

mod details;
mod diagnostics;
mod ivr;
mod listener;
mod log;
mod network;
mod privacy;
mod queue;
mod representation;
mod task;
mod trust;

use ironkeep::{Extension, ik_core, ik_login};

/// What this crate adds to the server.
pub const EXTENSION: Extension = Extension {
    name: "operations",
    core: ik_core::extend::Extension {
        kinds: include_str!("kinds.tsv"),
        listeners: &[&listener::ElectoralLog],
        discretion: Some(&privacy::Privacy),
        options: trust::OPTIONS,
        roots: &[&trust::Bundle],
        ..ik_core::extend::Extension::NONE
    },
    login: ik_login::extend::Extension { ..ik_login::extend::Extension::NONE },
    routes: Some(ivr::routes),
    check: Some(listener::check),
    start: Some(listener::start),
    ..Extension::NONE
};
