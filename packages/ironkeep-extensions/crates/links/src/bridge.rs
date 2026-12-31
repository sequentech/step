// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The login bridge: links that log a user in to an application. A step sends one by mail, see [`crate::smart_link`]. An
//! endpoint that knows already who somebody is makes one and sends the browser there at once.

use futures_util::future::BoxFuture;
use http::StatusCode;
use ironkeep::{
    ik_core::{Error, Result, address::VERIFY_EMAIL, profile::By, redirect, user::set_action},
    ik_crypto::random,
    ik_login::{Kind, Move, Page, Turn, extend::LinkKind},
    ik_store::UserRow,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The type of the links that work once.
pub const ONCE: &str = "smart-link";
/// The type of those that work as often as somebody opens them, until their time is up.
pub const REUSABLE: &str = "smart-link-reusable";

/// The note with the id of the user who has opened the link that this login waits for.
const OPENED: &str = "smart-link.opened";
/// How a client wants to prove that a code is for it.
const CHALLENGE: &str = "pkce.code.challenge.method";

pub(crate) struct Bridge(pub &'static str);

/// What a link says.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Claims {
    /// Where the browser goes in the end. It has to be an address of the application. Without one it is that of its home
    /// page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redirect_uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scopes: Option<String>,
    pub remember_me: bool,
    /// Whether the link proves that the mail address of the user is right.
    pub mark_email_verified: bool,
    /// The address that the link was sent to. It only counts as long as the user has this address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mailed_to: Option<String>,
    /// The id of the login that waits for the link.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waits: Option<String>,
}

impl Claims {
    /// For [`ironkeep::ik_login::extend::NewLink`].
    pub fn into_map(self) -> Result<Map<String, Value>> {
        match serde_json::to_value(self) {
            Ok(Value::Object(claims)) => Ok(claims),
            _ => Err(Error::internal("the claims of a link are no object")),
        }
    }

    fn read(claims: &Map<String, Value>) -> Result<Self> {
        Self::deserialize(claims).map_err(|error| Error::internal(format!("the claims of a link: {error}")))
    }
}

/// Whether the user of this login has opened the link that it waits for.
pub(crate) fn is_opened(turn: &Turn, user: &UserRow) -> bool {
    turn.note::<String>(OPENED).is_some_and(|opened| opened == user.id)
}

impl LinkKind for Bridge {
    fn id(&self) -> &'static str {
        self.0
    }

    fn works_once(&self) -> bool {
        self.0 == ONCE
    }

    /// Nobody asks about a link that an endpoint of ours sends the browser to.
    fn question(&self, turn: &Turn, claims: &Map<String, Value>) -> Option<Page> {
        claims.get("mailed-to")?;
        let name = turn.texts.resolve(turn.realm.display_name());
        Some(Page::new(Kind::Info, turn.texts.get("loginTitle", &[&name])))
    }

    fn follow<'a>(&'a self, turn: &'a mut Turn, claims: &'a Map<String, Value>) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async move {
            let claims = Claims::read(claims)?;
            let Some(user) = turn.user().cloned() else { return Ok(Move::Skip) };
            if claims.mailed_to.is_some() && claims.mailed_to != user.email {
                return Ok(turn.refuse(
                    "expired_code",
                    StatusCode::BAD_REQUEST,
                    "expiredActionTokenNoSessionMessage",
                    &[],
                ));
            }
            let is_waiting = claims.waits.as_deref() == Some(turn.id());
            if !is_waiting && let Some(end) = begin(turn, &claims).await? {
                return Ok(end);
            }
            let user = if claims.mark_email_verified { confirm(turn, user).await? } else { user };
            if is_waiting {
                // The step that has sent the link has its turn again, and knows how the flow names this proof.
                turn.set_note(OPENED, &user.id);
                turn.set_user(user);
            } else {
                turn.set_proven_user(user);
            }
            Ok(Move::Pass)
        })
    }
}

/// Begins a login for the application of the link, as if that had asked for it.
pub async fn begin(turn: &mut Turn, claims: &Claims) -> Result<Option<Move>> {
    let address = claims.redirect_uri.clone().or_else(|| home(turn));
    let mut params = vec![("response_type", "code")];
    params.extend(address.as_deref().map(|address| ("redirect_uri", address)));
    params.extend(claims.scopes.as_deref().map(|scopes| ("scope", scopes)));
    // Such an application cannot do anything with a code that it has not asked for: it sees the session, and asks for one
    // of its own. So nobody gets to know what belongs to this challenge.
    let method = turn.client.attribute(CHALLENGE).filter(|method| !method.is_empty()).map(str::to_owned);
    let challenge = random::token(32);
    if let Some(method) = &method {
        params.extend([("code_challenge", challenge.as_str()), ("code_challenge_method", method)]);
    }
    let end = turn.ask_for(&params).await?;
    if claims.remember_me && end.is_none() {
        turn.read_remember(&[("rememberMe".to_owned(), "on".to_owned())].into_iter().collect());
    }
    Ok(end)
}

/// Where the application begins, if people may come back there from a login.
fn home(turn: &Turn) -> Option<String> {
    let urls = &turn.call.urls;
    let registered = redirect::registered(&turn.client, urls);
    let home = turn.client.base_url(urls).and_then(|address| redirect::find(&registered, &address));
    home.or_else(|| redirect::only(&registered))
}

/// The link has reached the user, or somebody vouches for the address.
async fn confirm(turn: &Turn, user: UserRow) -> Result<UserRow> {
    if user.email.is_none() || user.email_verified {
        return Ok(user);
    }
    let confirm = |now: &mut UserRow| {
        if now.email == user.email {
            now.email_verified = true;
            set_action(now, VERIFY_EMAIL, false);
        }
        Ok(())
    };
    let (_, user) = turn.web.update_user(&turn.realm, By::Mapper, &user.id, confirm).await?;
    Ok(user)
}
