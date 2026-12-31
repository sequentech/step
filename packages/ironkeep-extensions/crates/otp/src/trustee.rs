// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `sequent-trustee-runner-password`: the password of the accounts with which the platform runs trustees by itself. They
//! log in without pages, so nobody could set up a second factor there. Everything about such a login has to be as the
//! platform makes it, or the password counts for nothing.

use futures_util::future::BoxFuture;
use http::StatusCode;
use ironkeep::{
    ik_core::Result,
    ik_login::{
        Move, Turn,
        extend::{Step, built_in},
    },
    ik_model::ClientRep,
    ik_store::UserRow,
};

pub(crate) struct RunnerPassword;

/// The realm of the platform itself, which is the only one with such accounts.
const TENANT: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
const CLIENT: &str = "sequent-trustee-runner";
const FLOW: &str = "Sequent Trustee Runner Password Grant";
const USERS: [&str; 6] = ["trustee1", "trustee2", "trustee3", "trustee4", "trustee5", "trustee6"];
const GROUP: &str = "trustee";
/// Notes the id of the user whose password was right.
const VERIFIED: &str = "sequent.trustee-runner.password-verified";
/// Checks the password.
const PASSWORD: &str = "direct-grant-validate-password";

/// A client that can do nothing but this.
fn is_runner(client: &ClientRep) -> bool {
    let is_on = |flag: Option<bool>| flag == Some(true);
    client.client_id.as_deref() == Some(CLIENT)
        && client.enabled != Some(false)
        && client.protocol.as_deref().is_none_or(|protocol| protocol == "openid-connect")
        && client.client_authenticator_type.as_deref().is_none_or(|kind| kind == "client-secret")
        && is_on(client.direct_access_grants_enabled)
        && !is_on(client.public_client)
        && !is_on(client.bearer_only)
        && client.standard_flow_enabled == Some(false)
        && !is_on(client.implicit_flow_enabled)
        && !is_on(client.service_accounts_enabled)
        && client.full_scope_allowed == Some(false)
}

fn is_trustee(user: &UserRow) -> bool {
    let has_only = |name: &str, value: &str| user.attributes.0.get(name).is_some_and(|own| own.as_slice() == [value]);
    user.enabled
        && USERS.contains(&user.username.as_str())
        && user.service_client.is_none()
        && has_only("trustee", &user.username)
        && has_only("tenant-id", TENANT)
}

async fn is_eligible(turn: &Turn) -> Result<bool> {
    let is_here = turn.realm.name.strip_prefix("tenant-") == Some(TENANT);
    let Some(user) = turn.user().filter(|user| is_here && is_runner(&turn.client.rep) && is_trustee(user)) else {
        return Ok(false);
    };
    let groups = turn.web.store.get().await?.groups_with_ancestors(&user.id).await?;
    Ok(groups.iter().any(|(group, is_direct)| *is_direct && group.parent.is_none() && group.name == GROUP))
}

/// Whether this login is such a one, and the password was right.
pub(crate) async fn is_verified(turn: &Turn) -> Result<bool> {
    let is_noted = turn.user().is_some_and(|user| turn.note::<String>(VERIFIED).as_ref() == Some(&user.id));
    Ok(is_noted && is_eligible(turn).await?)
}

impl Step for RunnerPassword {
    fn id(&self) -> &'static str {
        "sequent-trustee-runner-password"
    }

    fn checks(&self) -> &'static [&'static str] {
        &[ironkeep::ik_core::credential::PASSWORD]
    }

    fn needs_user(&self) -> bool {
        true
    }

    fn is_silent(&self) -> bool {
        true
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            turn.remove_note(VERIFIED);
            let is_ours = turn.flow_alias() == Some(FLOW) && turn.parameter("grant_type") == Some("password");
            let password = built_in(PASSWORD).filter(|_| is_ours);
            let (Some(password), true) = (password, is_eligible(turn).await?) else {
                let status = StatusCode::BAD_REQUEST;
                return Ok(turn.refuse("invalid_user_credentials", status, "invalidUserMessage", &[]));
            };
            let made = password.start(turn).await?;
            if let (Move::Pass, Some(user)) = (&made, turn.user().map(|user| user.id.clone())) {
                turn.set_note(VERIFIED, user);
            }
            Ok(made)
        })
    }
}
