// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Browsers follow links, in realms whose flows have the steps of this crate.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing, clippy::large_futures)]

mod idp_linking;
mod one_time;
mod redirect;
mod smart_link;
mod support;
