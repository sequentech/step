// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! People log in with codes that they get in messages.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing, clippy::large_futures)]

mod actions;
mod confirm;
mod contact;
mod enroll;
mod feedback;
mod link;
mod mail;
mod messenger;
mod reset;
mod step;
mod support;
mod trustee;
