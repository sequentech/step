// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Steps that change the account or lead elsewhere, and never ask anybody.

use futures_util::future::BoxFuture;
use http::StatusCode;
use ironkeep::{
    ik_core::{Realm, Result, user::set_action},
    ik_login::{Move, Turn, extend::Step},
    ik_store::UserRow,
};

/// `add-user-attribute`: gives the user an attribute with one value, in place of those that it had.
pub(crate) struct AddAttribute;
/// `remove-user-attribute`: takes an attribute from the user.
pub(crate) struct RemoveAttribute;
/// `require-passkey-registration`: the user has to register a passkey before the login is complete. The step for passkeys
/// itself refuses whoever has none, so this stands where they get to instead.
pub(crate) struct RequirePasskey;
/// `redirect-to-register`: leads from the login to the form for new users.
pub(crate) struct Register;

/// The required action that registers a passkey.
const PASSKEY_ACTION: &str = "webauthn-register-passwordless";
const ATTRIBUTE: &str = "userAttribute";

impl Step for AddAttribute {
    fn id(&self) -> &'static str {
        "add-user-attribute"
    }

    fn needs_user(&self) -> bool {
        true
    }

    fn is_silent(&self) -> bool {
        true
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let Some(name) = turn.setting(ATTRIBUTE).map(str::to_owned) else { return Ok(Move::Pass) };
            // Without a value the name stands for it: other steps ask whether there is anything.
            let value = turn.setting("userAttributeValue").unwrap_or(&name).to_owned();
            change(turn, |user| user.attributes.0.insert(name, vec![value.clone()]) != Some(vec![value])).await
        })
    }
}

impl Step for RemoveAttribute {
    fn id(&self) -> &'static str {
        "remove-user-attribute"
    }

    fn needs_user(&self) -> bool {
        true
    }

    fn is_silent(&self) -> bool {
        true
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let Some(name) = turn.setting(ATTRIBUTE).map(str::to_owned) else { return Ok(Move::Pass) };
            change(turn, |user| user.attributes.0.remove(&name).is_some()).await
        })
    }
}

/// Changes the account, for good. Whoever is gone meanwhile cannot log in.
async fn change(turn: &mut Turn, change: impl FnOnce(&mut UserRow) -> bool) -> Result<Move> {
    let Some(id) = turn.user().map(|user| user.id.clone()) else { return Ok(Move::Skip) };
    let Some(user) = turn.web.note_user(&turn.realm, &id, change).await? else { return Ok(Move::Skip) };
    turn.set_user(user);
    Ok(Move::Pass)
}

impl Step for RequirePasskey {
    fn id(&self) -> &'static str {
        "require-passkey-registration"
    }

    fn needs_user(&self) -> bool {
        true
    }

    fn is_silent(&self) -> bool {
        true
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let action = turn.realm.required_action(PASSKEY_ACTION);
            if action.is_none_or(|action| action.enabled != Some(true)) {
                // Nobody gets in with less than a passkey only because the realm does not let anybody register one.
                tracing::warn!(realm = turn.realm.name, "users have to register a passkey, but the action is off");
                let (error, text) = ("invalid_user_credentials", "credentialSetupRequired");
                return Ok(turn.refuse(error, StatusCode::BAD_REQUEST, text, &[]));
            }
            change(turn, |user| set_action(user, PASSKEY_ACTION, true)).await
        })
    }
}

impl Step for Register {
    fn id(&self) -> &'static str {
        "redirect-to-register"
    }

    fn is_silent(&self) -> bool {
        true
    }

    fn is_ready(&self, _: &Realm) -> bool {
        false
    }

    fn start<'a>(&'a self, _: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async { Ok(Move::Go("login-actions/registration".into())) })
    }
}
