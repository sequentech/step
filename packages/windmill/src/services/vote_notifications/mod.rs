// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Vote notifications: a signed HTTP notification to a service outside the
//! platform when a voter has cast all their ballots, or each time they have
//! voted in an election.
//!
//! A tenant configures them for all its election events ([`settings`]), and
//! turns them on with the policy there and the one of each election event. A
//! vote of an election event that has both enabled is inserted with a pending
//! notification ([`status`]), and sends the `notify_voter` task once it is
//! committed. The task decides for the voter, one decision at a time
//! ([`notify`]): which notifications their committed votes give under the
//! policies of the election event ([`event`]), and which of those no vote
//! carries yet ([`carriers`]). It then sends the [`webhook`] request, a JWT
//! signed with the tenant's [`keys`], to the endpoint the settings name, which
//! has to be outside the platform's network ([`receivers`]), and writes the
//! outcome on the vote that carries the notification. A worker notifies a
//! limited number of voters at once ([`slots`]).
//!
//! The state is in columns of `cast_vote`. A notification to be sent again,
//! and a vote whose task could not be sent or was lost, stay pending, and
//! the `review_vote_notifications` task decides for their voters again when
//! they are due. The [`reconcile`] document, built from the votes, lists
//! every notification they give.
//!
//! An administrator saves the settings and reads how the notifications of an
//! election event went through [`admin`].

pub mod admin;
mod backoff;
mod carriers;
pub(crate) mod event;
pub mod keys;
pub(crate) mod notify;
mod receivers;
pub mod reconcile;
pub mod resend;
pub mod settings;
pub(crate) mod slots;
pub(crate) mod status;
pub mod webhook;

#[cfg(test)]
mod admin_tests;
#[cfg(test)]
mod event_tests;
#[cfg(test)]
mod notify_tests;
#[cfg(test)]
mod reconcile_tests;
#[cfg(test)]
mod resend_tests;
#[cfg(test)]
mod review_tests;
#[cfg(test)]
mod test_fixture;
#[cfg(test)]
mod tls_tests;
