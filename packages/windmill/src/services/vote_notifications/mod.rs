// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Vote notifications: a signed HTTP notification to a service outside the
//! platform when a voter has cast all their ballots.
//!
//! A tenant enables them for all its election events with `vote_notification`
//! in its settings ([`settings`]). A vote of such a tenant is stored with a
//! pending [`marker`] in its own annotations, and sends the
//! `notify_vote_cast` task once it is committed. The task reads from the
//! committed votes whether the voter has cast all their ballots ([`event`]),
//! and [`notify`] then sends the [`webhook`] request, a JWT signed with the
//! tenant's [`keys`], to the endpoint the settings name, and writes the
//! outcome in the marker.
//!
//! No table is added: the marker is the notification's state. A vote whose
//! task could not be sent or was lost keeps a pending marker, and the
//! `review_vote_notifications` task sends it again. The [`reconcile`]
//! document, built from the votes, lists every voter who cast all their
//! ballots.

mod backoff;
pub(crate) mod event;
pub mod keys;
pub(crate) mod marker;
pub(crate) mod notify;
pub mod reconcile;
pub mod settings;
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
