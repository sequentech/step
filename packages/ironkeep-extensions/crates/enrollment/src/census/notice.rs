// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Tells voters by mail or message what came out of their application.

use super::{
    platform::Status,
    result::{Outcome, courier, mobile_attribute},
    typed,
};
use ironkeep::{ik_core::event::EventKind, ik_login::Turn, ik_model::Map, ik_store::UserRow};
use sequent_common::tenant::{PortalPage, portal_url};
use sequent_messaging::{
    Courier, Notice, NoticeTo, Ours, Post, mail::Confirmation, notice::MOBILE, post::record, voter::first,
};

/// Where the voter votes.
const POST: &str = "embassy";
/// The names of clients for machines in offices end with this.
const KIOSK: &str = "-kiosk";

/// Tells somebody that the application waits, or that it was turned down. False if that has failed.
pub(super) async fn undecided(turn: &Turn, outcome: &Outcome) -> bool {
    let nothing = turn.texts.get("empty", &[]);
    let fields = outcome.shown().iter();
    let fields: Vec<_> =
        fields.map(|(label, value)| (label.clone(), value.clone().unwrap_or_else(|| nothing.to_string()))).collect();
    let (realm, reason) = (turn.realm.display_name(), outcome.reason.as_deref().unwrap_or_default());
    let notice = match outcome.status {
        Status::Pending => Notice::pending(&turn.texts, realm, reason, &fields),
        _ => Notice::rejected(&turn.texts, realm, reason, &fields),
    };
    let to = NoticeTo::of_enrollment(turn, mobile_attribute(turn));
    send(turn, &to, typed(turn, "email"), typed(turn, MOBILE), &notice).await
}

/// Tells a voter that they can log in from now on, and with what. False if that has failed.
pub(super) async fn accepted(turn: &Turn, voter: &UserRow, fields_match: Option<&Map<bool>>) -> bool {
    if courier(turn) == Some(Courier::None) {
        return true;
    }
    let mobile = first(&voter.attributes.0, mobile_attribute(turn));
    let (enrollment_url, login_url) = (portal(turn, PortalPage::Enroll).await, portal(turn, PortalPage::Login).await);
    let is_same_post = fields_match.and_then(|fields| fields.get(POST)) == Some(&true);
    let about = Confirmation {
        realm: turn.realm.display_name(),
        username: voter.email.as_deref().or(mobile).unwrap_or(&voter.username),
        enrollment_url: &enrollment_url,
        login_url: &login_url,
        is_kiosk: turn.client.name().ends_with(KIOSK),
        other_post: (!is_same_post).then(|| first(&voter.attributes.0, POST).unwrap_or_default()),
    };
    let notice = Notice::confirmed(&turn.texts, &about, mobile);
    let (email, mobile) = (voter.email.clone(), mobile.map(str::to_owned));
    send(turn, &NoticeTo::of_user(Some(voter)), email, mobile, &notice).await
}

/// An address of the voting portal. A message without it still says that the voter is enrolled.
async fn portal(turn: &Turn, page: PortalPage) -> String {
    let url = portal_url(&turn.web, &turn.realm, page).await.unwrap_or_else(|error| {
        tracing::error!(%error, "the address of the voting portal cannot be read");
        None
    });
    if url.is_none() {
        tracing::warn!(realm = turn.realm.name, "a message has no address of the voting portal");
    }
    url.unwrap_or_default()
}

async fn send(turn: &Turn, to: &NoticeTo, email: Option<String>, number: Option<String>, notice: &Notice) -> bool {
    let courier = courier(turn).unwrap_or(Courier::None);
    match Post::of(turn).send_notice(to, Ours { courier, email, number }, notice, None).await {
        Ok(outcome) => {
            record(turn, EventKind::Register, &outcome.sent).await;
            // The platform has tried and has written that down. It is no reason to hide the decision from the voter.
            if !outcome.is_on_its_way() {
                tracing::error!(key = notice.key, reason = outcome.failure(), "a voter does not hear of a decision");
            }
            true
        }
        Err(error) => {
            tracing::error!(key = notice.key, %error, "a voter does not hear of a decision");
            false
        }
    }
}
