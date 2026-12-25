// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! How the pages of the portals look, and the texts of all modules.

use ironkeep::{Extension, ik_core};

pub mod looks;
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
    ..Extension::NONE
};
