// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Conditions, certificates, manual verification, security questions and claims for the platform.

mod accounts;
mod claims;
mod conditions;
mod manual;
mod security_question;
mod settings;
mod x509;

pub use manual::Platform;

use ironkeep::{Extension, ik_core, ik_login};

/// What this crate adds to the server.
pub const EXTENSION: Extension = Extension {
    name: "conditions",
    core: ik_core::extend::Extension {
        kinds: include_str!("kinds.tsv"),
        texts: &[("en", include_str!("../texts/en.txt"))],
        mappers: &[&claims::Attribute, &claims::AuthorizedElections],
        options: x509::OPTIONS,
        ..ik_core::extend::Extension::NONE
    },
    login: ik_login::extend::Extension {
        steps: &[
            &accounts::AddAttribute,
            &accounts::RemoveAttribute,
            &accounts::RequirePasskey,
            &accounts::Register,
            &manual::Config,
            &security_question::Question,
            &x509::Classifier,
            &x509::Resolution,
        ],
        conditions: &[
            &conditions::ByClient,
            &conditions::HasAttribute,
            &conditions::HasNote,
            &conditions::EmailVerified,
        ],
        actions: &[&security_question::QuestionAction],
        links: &[&manual::Link],
        ..ik_login::extend::Extension::NONE
    },
    routes: Some(manual::router),
    ..Extension::NONE
};
