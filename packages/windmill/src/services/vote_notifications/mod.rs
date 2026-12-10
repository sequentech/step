// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Vote notifications: a signed HTTP notification to a service outside the
//! platform when a voter has cast all their ballots.
//!
//! An election event enables them with the `vote_notification` annotation
//! ([`settings`]). The vote's transaction then stores a row in
//! `voter_event_outbox`; the relay ([`crate::services::voter_event_outbox`])
//! turns the row of a valid vote into a row of `notification_outbox` when the
//! [`contract`] gives it a key; and [`delivery`] sends the notifications that
//! are due, signing each attempt with the event's [`keys`]. The contract is
//! the [`plugin`] the settings name, so no receiver's contract is in here. Both steps are
//! tasks the beat schedules: the tables are the state, so a task that is lost
//! is made up for by the next one.

pub mod backoff;
pub mod contract;
pub mod delivery;
pub mod keys;
pub mod plugin;
pub mod reconcile;
pub mod settings;
pub mod store;

#[cfg(test)]
pub(crate) mod tests;
