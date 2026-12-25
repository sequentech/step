// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! How the pages of the portals look, and their texts.

use ironkeep::Extension;

/// What this crate adds to the server.
pub const EXTENSION: Extension = Extension {
    name: "theme",
    core: ironkeep::ik_core::extend::Extension {
        name: "theme",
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
