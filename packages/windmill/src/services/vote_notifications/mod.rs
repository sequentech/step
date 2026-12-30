// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Vote notifications: a signed HTTP notification to a service outside the
//! platform when a voter has cast all their ballots.
//!
//! A tenant enables them for all its election events with `vote_notification`
//! in its settings ([`settings`]). A vote of such a tenant is inserted with a
//! pending notification ([`status`]), and sends the `notify_voter` task once
//! it is committed. The task decides for the voter, one decision at a time
//! ([`notify`]): whether their committed votes show that they cast all their
//! ballots ([`event`]), and whether they were notified of already. It then
//! sends the [`webhook`] request, a JWT signed with the tenant's [`keys`],
//! to the endpoint the settings name, and writes the outcome on one of the
//! voter's votes.
//!
//! The state is in two columns of `cast_vote`. A notification to be sent
//! again, and a vote whose task could not be sent or was lost, stay pending,
//! and the `review_vote_notifications` task decides for their voters again
//! when they are due. The [`reconcile`] document, built from the votes,
//! lists every voter who cast all their ballots.

mod backoff;
pub(crate) mod event;
pub mod keys;
pub(crate) mod notify;
pub mod reconcile;
pub mod settings;
pub(crate) mod status;
pub mod webhook;

#[cfg(test)]
mod event_tests;
#[cfg(test)]
mod notify_tests;
#[cfg(test)]
mod reconcile_tests;
#[cfg(test)]
mod review_tests;
#[cfg(test)]
mod test_fixture;
#[cfg(test)]
mod tls_tests;
