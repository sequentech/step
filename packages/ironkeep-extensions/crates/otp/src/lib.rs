// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! One-time codes in messages: the login step, the required actions around it, and what goes with them.
//!
//! The rules for codes are in [`challenge`]: they are random, only a hash of the last one is stored, and wrong codes and
//! messages are counted for each login in the database, so all servers count together. [`send`] is where the messages
//! leave, through the senders of the platform.

use ironkeep::{Extension, ik_core, ik_login};

mod actions;
mod challenge;
mod contact;
pub mod credential;
mod feedback;
mod messenger;
mod page;
mod reset;
mod selector;
pub mod send;
pub mod settings;
mod step;
mod trustee;

/// What this crate adds to the server.
pub const EXTENSION: Extension = Extension {
    name: "otp",
    core: ik_core::extend::Extension { kinds: include_str!("kinds.tsv"), ..ik_core::extend::Extension::NONE },
    login: ik_login::extend::Extension {
        steps: &[&step::MessageOtp, &reset::MESSAGE_OTP, &reset::ALL_OTP, &trustee::RunnerPassword],
        actions: &[
            &actions::MESSAGE,
            &actions::MOBILE,
            &actions::EMAIL,
            &actions::VERIFY_EMAIL,
            &contact::CONTACT_CHANGE,
            &contact::OLD_CONTACT_CHANGE,
            &selector::Selector,
        ],
        ..ik_login::extend::Extension::NONE
    },
    ..Extension::NONE
};
