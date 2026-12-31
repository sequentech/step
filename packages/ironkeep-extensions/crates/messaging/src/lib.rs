// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! How codes and notices get to people: mail, SMS, messaging apps, and the ways to send them.
//!
//! - [`VoterChannel`] says which channel an account has, [`Offer`] which ones an election event offers, and
//!   [`codes`] which one a code goes to.
//! - [`Post`] sends for one realm and language. [`Post::send_code`] sends a code or a link, [`Post::send_notice`]
//!   something that people should know.
//! - [`contacts`] keeps what somebody has proven, and counts who has a contact already.
//! - Logs and events get contacts only through [`destination::mask`], and never what a message says.

pub mod aws;
pub mod carriers;
pub mod change;
pub mod channel;
pub mod codes;
pub mod config;
pub mod contacts;
pub mod destination;
pub mod harvest;
pub mod mail;
pub mod notice;
pub mod offer;
pub mod post;
mod routes;
pub mod sender;
pub mod sms;
pub mod voter;

pub use channel::{Channel, Courier, Purpose, Reason, Recipient, State};
pub use config::Messaging;
pub use mail::Mail;
pub use notice::{Notice, NoticeOutcome, NoticeTo, Ours};
pub use offer::Offer;
pub use post::{Code, CodeOutcome, CodeTo, NotSent, Post, Sent};
pub use voter::{Source, VoterChannel};

use ironkeep::{Extension, ik_core, ik_login};

/// What this crate adds to the server.
pub const EXTENSION: Extension = Extension {
    name: "messaging",
    core: ik_core::extend::Extension {
        name: "messaging",
        kinds: include_str!("kinds.tsv"),
        options: config::OPTIONS,
        carriers: &[&aws::ses::Ses, &carriers::Dummy],
        ..ik_core::extend::Extension::NONE
    },
    login: ik_login::extend::Extension::NONE,
    routes: Some(routes::router),
    ..Extension::NONE
};
