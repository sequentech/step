// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The link that a voter gets after a manual verification.

use super::{
    CONFIG,
    platform::{Phase, Platform, Verification},
};
use crate::settings::{is_on, of_step};
use futures_util::future::BoxFuture;
use http::StatusCode;
use ironkeep::{
    ik_core::{
        Error, Result,
        address::VERIFY_EMAIL,
        event::EventKind,
        user::{UPDATE_PASSWORD, set_action},
    },
    ik_login::{Kind, Move, Page, Turn, extend::LinkKind},
    ik_store::UserRow,
};
use sequent_common::{
    names::user::MOBILE_NUMBER,
    portal::{PortalPage, portal_url},
};
use sequent_links::bridge;
use sequent_messaging::{Courier, Notice, NoticeTo, Ours, Post, mail::Confirmation, voter::first};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub(super) const KIND: &str = "manual-verification-token";

/// Says that somebody of the staff has seen the document of the voter.
const VALIDATED: (&str, &str) = ("sequent.read-only.id-card-number-validated", "VERIFIED");
/// The names of clients for machines in offices end with this.
const KIOSK: &str = "-kiosk";

/// What a link says besides who it is for.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Claims {
    /// Where the voter goes in the end. Without it, to where the application begins.
    #[serde(rename = "reduri", skip_serializing_if = "Option::is_none")]
    pub redirect_uri: Option<String>,
    #[serde(flatten)]
    pub verification: Verification,
}

impl Claims {
    pub fn into_map(self) -> Result<Map<String, Value>> {
        match serde_json::to_value(self) {
            Ok(Value::Object(claims)) => Ok(claims),
            _ => Err(Error::internal("the claims of a link are no object")),
        }
    }
}

/// `manual-verification-token`: whoever opens it is the voter, chooses a password, and is logged in. It works once.
pub(crate) struct Link;

impl LinkKind for Link {
    fn id(&self) -> &'static str {
        KIND
    }

    /// Programs that look at messages open links too, and the platform lets each one be used only once.
    fn question(&self, turn: &Turn, _: &Map<String, Value>) -> Option<Page> {
        let text = |key: &'static str| turn.texts.get(key, &[]).into_owned();
        let asked = format!("{} {}", text("confirmExecutionOfActions"), text("requiredAction.UPDATE_PASSWORD"));
        Some(Page::new(Kind::Info, text("executeActionsSubject")).text(asked))
    }

    fn follow<'a>(&'a self, turn: &'a mut Turn, claims: &'a Map<String, Value>) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async move {
            let claims =
                Claims::deserialize(claims).map_err(|_| Error::internal("the claims of a link cannot be read"))?;
            let Some(user) = turn.user().map(|user| user.id.clone()) else { return Ok(Move::Skip) };
            // Everything that can go wrong comes before the question to the platform, and that before all changes.
            let wish = bridge::Claims { redirect_uri: claims.redirect_uri, ..bridge::Claims::default() };
            if let Some(end) = bridge::begin(turn, &wish).await? {
                return Ok(end);
            }
            if !turn.can_do(UPDATE_PASSWORD) {
                tracing::warn!(realm = turn.realm.name, "a voter has to choose a password, but the action is off");
                return Ok(refuse(turn));
            }
            let (platform, realm) = (Platform::get(), &turn.realm.name);
            if !platform.allows(&turn.web, realm, &user, Phase::Redeem, &claims.verification).await {
                return Ok(refuse(turn));
            }
            redeem(turn, &user).await
        })
    }
}

/// Nothing has changed, and the link still counts, for example if the platform was only out of reach.
fn refuse(turn: &Turn) -> Move {
    turn.refuse("not_allowed", StatusCode::FORBIDDEN, "link.invalid", &[])
}

/// The platform has agreed: the voter is verified from now on.
async fn redeem(turn: &mut Turn, id: &str) -> Result<Move> {
    let Some(user) = turn.web.note_user(&turn.realm, id, verify).await? else { return Ok(Move::Skip) };
    turn.set_proven_user(user.clone());
    turn.demand(UPDATE_PASSWORD);
    let realm = turn.realm.clone();
    let settings = of_step(&realm, CONFIG);
    let setting = |name: &str| settings.and_then(|settings| settings.get(name)).cloned();
    if is_on(setting("auto-2fa").as_deref()) {
        sequent_otp::credential::ensure(turn).await?;
    }
    let mobile = setting("telUserAttribute").filter(|name| !name.trim().is_empty());
    let mobile = first(&user.attributes.0, mobile.as_deref().unwrap_or(MOBILE_NUMBER)).map(str::to_owned);
    match Courier::parse(setting("messageCourierAttribute").as_deref()) {
        Some(Courier::None) => {}
        Some(courier) => confirm(turn, &user, courier, mobile).await,
        None => tracing::warn!(realm = turn.realm.name, "nobody knows how to tell a voter: check {CONFIG}"),
    }
    turn.web.record(&turn.realm, turn.event(EventKind::ResetPassword)).await;
    Ok(Move::Pass)
}

/// Changes the account. True, because it has to be stored.
fn verify(user: &mut UserRow) -> bool {
    user.email_verified = true;
    set_action(user, VERIFY_EMAIL, false);
    set_action(user, UPDATE_PASSWORD, true);
    user.attributes.0.insert(VALIDATED.0.to_owned(), vec![VALIDATED.1.to_owned()]);
    true
}

/// Tells the voter that they can log in from now on, and with what. They are in already, so a failure is only noted.
async fn confirm(turn: &Turn, user: &UserRow, courier: Courier, mobile: Option<String>) {
    let (enrollment_url, login_url) = (portal(turn, PortalPage::Enroll).await, portal(turn, PortalPage::Login).await);
    let about = Confirmation {
        realm: turn.realm.display_name(),
        username: user.email.as_deref().or(mobile.as_deref()).unwrap_or(&user.username),
        enrollment_url: &enrollment_url,
        login_url: &login_url,
        is_kiosk: turn.client.name().ends_with(KIOSK),
        other_post: None,
    };
    let notice = Notice::confirmed(&turn.texts, &about, mobile.as_deref());
    let ours = Ours { courier, email: user.email.clone(), number: mobile };
    match Post::of(turn).send_notice(&NoticeTo::of_user(Some(user)), ours, &notice, None).await {
        Ok(outcome) if outcome.is_on_its_way() => {}
        Ok(outcome) => tracing::error!(reason = outcome.failure(), "a voter does not hear of a manual verification"),
        Err(error) => tracing::error!(%error, "a voter does not hear of a manual verification"),
    }
}

/// An address of the application. A message without it still says that the voter can log in.
async fn portal(turn: &Turn, page: PortalPage) -> String {
    let url = portal_url(&turn.web, &turn.realm, page).await.unwrap_or_else(|error| {
        tracing::error!(%error, "the address of the voting portal cannot be read");
        None
    });
    url.unwrap_or_default()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn links_say_where_they_lead_and_which_verification_they_are_for() {
        let some = |text: &str| Some(text.to_owned());
        let table = [
            (None, None, None, json!({})),
            (some("https://vote.example/"), None, None, json!({"reduri": "https://vote.example/"})),
            (None, some("i"), some("p"), json!({"mv_intent": "i", "mv_proof": "p"})),
        ];
        for (redirect_uri, initiation, proof, expected) in table {
            let verification = Verification { initiation, proof };
            let claims = Claims { redirect_uri, verification }.into_map().unwrap();
            assert_eq!(json!(claims), expected);
            assert_eq!(Claims::deserialize(&claims).unwrap().into_map().unwrap(), claims);
        }
    }

    #[test]
    fn a_verified_voter_has_to_choose_a_password() {
        let mut user = UserRow { required_actions: vec![VERIFY_EMAIL.to_owned()], ..UserRow::default() };
        assert!(verify(&mut user) && user.email_verified);
        assert_eq!(user.required_actions, [UPDATE_PASSWORD]);
        assert_eq!(json!(user.attributes.0), json!({"sequent.read-only.id-card-number-validated": ["VERIFIED"]}));
    }
}
