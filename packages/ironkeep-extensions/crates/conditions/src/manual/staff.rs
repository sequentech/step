// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Who may ask for links: whoever may manage the users of the realm, as in the Admin API.

use http::StatusCode;
use ironkeep::{
    ik_core::{
        Client, Realm,
        create::admin_client_id,
        import::{MASTER, REALM_MANAGEMENT},
        token::{Holder, Interest, LONGEST, Refusal},
    },
    ik_crypto::jws,
    ik_store::UserRow,
    ik_web::{Call, Fault, Web},
};
use serde_json::{Map, Value};
use std::sync::Arc;

/// The role that it takes.
const MANAGE_USERS: &str = "manage-users";

/// Somebody who may manage the users of a realm.
pub(super) struct Staff {
    /// The realm that they are from: the one of the voters, or the first realm, which has the administrators of all.
    home: Arc<Realm>,
    holder: Holder,
    /// The client whose roles say what they may do in the realm of the voters.
    gate: Arc<Client>,
}

impl Staff {
    /// Finds out who sends a request about users of this realm, and refuses who may not do that. Administrators of other
    /// realms are strangers here, even those of the tenant that the event belongs to.
    pub async fn identify(web: &Web, realm: &Realm, call: &Call) -> Result<Self, Fault> {
        let text = call.access_token().ok_or_else(unauthorized)?;
        let home = issuing_realm(text).ok_or_else(unauthorized)?;
        let home = web.realm(&home).await?.filter(|home| home.settings.enabled).ok_or_else(unauthorized)?;
        call.check_https(&home)?;
        // The issuer in the token is the address of its realm, which may have one of its own.
        let place = call.clone().in_realm(&home);
        let holder =
            Box::pin(web.presented(&home, &place, text, Interest::Roles)).await.map_err(|refusal| match refusal {
                Refusal::Failed(error) => Fault::from(error),
                _ => unauthorized(),
            })?;
        let gate = gate(&home, realm).ok_or_else(forbidden)?;
        let gate = web.client(&home, &gate).await?.ok_or_else(forbidden)?;
        let staff = Self { home, holder, gate };
        if staff.has(web, [MANAGE_USERS]).await? { Ok(staff) } else { Err(forbidden()) }
    }

    /// Refuses links to users who can do something in their realm that this one cannot do. Whoever opens such a link is
    /// that user.
    pub async fn check_power_over(&self, web: &Web, realm: &Realm, user: &UserRow) -> Result<(), Fault> {
        let roles = web.user_roles(&web.store.get().await?, &realm.id, &user.id).await?;
        let powers = roles.roles.iter().filter(|role| role.client_name.as_deref() == Some(REALM_MANAGEMENT));
        let is_below = self.has(web, powers.map(|role| role.name.as_str())).await?;
        if is_below { Ok(()) } else { Err(forbidden()) }
    }

    async fn has(&self, web: &Web, roles: impl IntoIterator<Item = &str> + Send) -> Result<bool, Fault> {
        let rights = web.rights(&web.store.get().await?, &self.home, &self.holder, &self.gate).await?;
        Ok(roles.into_iter().all(|role| rights.has(role)))
    }
}

fn unauthorized() -> Fault {
    Fault::new(StatusCode::UNAUTHORIZED, "invalid_token", "Bearer token required")
}

fn forbidden() -> Fault {
    Fault::new(StatusCode::FORBIDDEN, "access_denied", "The caller may not do this")
}

/// The client whose roles say what somebody from `home` may do in `realm`, if that can be anything.
fn gate(home: &Realm, realm: &Realm) -> Option<String> {
    if home.name == MASTER {
        Some(admin_client_id(&realm.name))
    } else {
        (home.id == realm.id).then(|| REALM_MANAGEMENT.to_owned())
    }
}

/// The name of the realm that a token claims to be from. Nothing has been checked yet.
fn issuing_realm(token: &str) -> Option<String> {
    let claims: Map<String, Value> = jws::parse(token, LONGEST).ok()?.claims().ok()?;
    let (_, name) = claims.get("iss")?.as_str()?.rsplit_once("/realms/")?;
    // Realms of events have names that need no escapes, and neither has the first one.
    Some(name.to_owned())
}
