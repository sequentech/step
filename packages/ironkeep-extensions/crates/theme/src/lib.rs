// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! How the pages of the portals look, and the texts of all modules.

use ironkeep::{Asset, Extension, ik_core, ik_login};

pub mod looks;
pub mod pages;
pub mod settings;
pub mod texts;

/// What this crate adds to the server.
pub const EXTENSION: Extension = Extension {
    name: "theme",
    core: ik_core::extend::Extension {
        kinds: include_str!("kinds.tsv"),
        texts: texts::SHARED,
        looks: looks::ALL,
        ..ik_core::extend::Extension::NONE
    },
    login: ik_login::extend::Extension { surrounds: &[&pages::Pages], ..ik_login::extend::Extension::NONE },
    assets: &[
        Asset {
            path: "web/accessibility.js",
            kind: "text/javascript; charset=utf-8",
            content: include_bytes!("../../../web/dist/accessibility.js"),
        },
        Asset {
            path: "web/language.js",
            kind: "text/javascript; charset=utf-8",
            content: include_bytes!("../../../web/dist/language.js"),
        },
    ],
    ..Extension::NONE
};
