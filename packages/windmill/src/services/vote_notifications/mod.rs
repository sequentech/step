// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Vote notifications: a signed HTTP notification to a service outside the
//! platform when a voter has cast all their ballots.
//!
//! An election event enables them with the `vote_notification` annotation
//! ([`settings`]). An accepted vote of such an election event then sends the
//! `notify_vote_cast` task once it is committed. The task builds the vote's
//! [`event`] from the committed votes, asks the [`contract`] whether it is
//! notified of, and [`notify`] sends the request, signed with the election
//! event's [`keys`]. The contract is the [`plugin`] the settings name, so no
//! receiver's contract is in here.
//!
//! Nothing is stored: the task is the notification's only state, and it is
//! retried as a task. A task that is never sent or is lost with the broker
//! leaves a voter the receiver was not told about; the [`reconcile`]
//! document, built from the votes, lists them all.

pub mod backoff;
pub mod contract;
pub mod event;
pub mod keys;
pub mod notify;
pub mod plugin;
pub mod reconcile;
pub mod settings;

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod event_tests;
