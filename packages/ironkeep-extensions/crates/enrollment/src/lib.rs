// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Voters enroll: windows, the form, and the match with the census.

use ironkeep::Extension;

/// What this crate adds to the server.
pub const EXTENSION: Extension = Extension {
    name: "enrollment",
    core: ironkeep::ik_core::extend::Extension {
        name: "enrollment",
        kinds: include_str!("kinds.tsv"),
        texts: &[],
        mappers: &[],
        listeners: &[],
        carriers: &[],
        discretion: None,
    },
    login: ironkeep::ik_login::extend::Extension { steps: &[], conditions: &[], actions: &[], parts: &[], links: &[] },
    routes: None,
    start: None,
};
