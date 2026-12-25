// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! People log in, and forget their passwords, in realms whose flows have the steps of this crate.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing, clippy::large_futures)]

mod attributes;
mod expiry;
mod forgotten;
mod sending;
mod support;
