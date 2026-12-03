// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The notifier consumes the voter events queue and delivers the
//! notifications that plugins build from its events. It knows nothing about
//! any endpoint's contract: a plugin decides whether an event produces a
//! notification, builds each request and reads each response. The notifier
//! stores the notifications, signs for the plugin, sends, retries and keeps
//! the record.

pub mod backoff;
pub mod config;
pub mod consumer;
pub mod delivery;
pub mod keys;
pub mod metrics;
pub mod plugin;
pub mod reconcile;
pub mod registry;
pub mod secrets;
pub mod store;
pub mod wasm;
