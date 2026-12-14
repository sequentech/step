// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Vote notifications: a signed HTTP notification to a service outside the
//! platform when a voter has cast all their ballots.
//!
//! An election event enables them with the `vote_notification` annotation
//! ([`settings`]). A vote of such an election event is stored with a pending
//! [`marker`] in its own annotations, and sends the `notify_vote_cast` task
//! once it is committed. The task builds the vote's [`event`] from the
//! committed votes, asks the [`contract`] whether it is notified of, and
//! [`notify`] sends the request, signed with the election event's [`keys`],
//! and writes the outcome in the marker. The contract is the [`webhook`]: a
//! signed JWT posted to the endpoint the settings name.
//!
//! No table is added: the marker is the notification's state. A vote whose
//! task could not be sent or was lost keeps a pending marker, and the
//! `review_vote_notifications` task sends it again. The [`reconcile`]
//! document, built from the votes, lists every notification with its status.

pub mod backoff;
pub mod contract;
pub mod event;
pub mod keys;
pub mod marker;
pub mod notify;
pub mod reconcile;
pub mod settings;
pub mod webhook;

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod event_tests;
