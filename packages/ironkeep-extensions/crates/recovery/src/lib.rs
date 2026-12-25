// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Forgotten passwords, passwords with an end, and logins by any attribute.

mod choose_user;
mod dates;
mod expiry;
mod multi_attribute;
mod notice;
mod pace;
mod recaptcha;
mod reset_link;
mod resolver;
mod sealed;
mod settings;
mod temporary_password;

use ironkeep::{Asset, Extension, ik_core, ik_login};

/// What this crate adds to the server.
pub const EXTENSION: Extension = Extension {
    name: "recovery",
    core: ik_core::extend::Extension {
        kinds: include_str!("kinds.tsv"),
        password_attributes: Some(expiry::ends),
        ..ik_core::extend::Extension::NONE
    },
    login: ik_login::extend::Extension {
        steps: &[
            &choose_user::ChooseUser,
            &temporary_password::TemporaryPassword,
            &reset_link::ResetLink,
            &expiry::Expiry,
            &multi_attribute::Form,
            &multi_attribute::Direct,
        ],
        ..ik_login::extend::Extension::NONE
    },
    assets: &[Asset {
        path: "web/recaptcha.js",
        kind: "text/javascript; charset=utf-8",
        content: include_bytes!("../../../web/dist/recaptcha.js"),
    }],
    ..Extension::NONE
};
