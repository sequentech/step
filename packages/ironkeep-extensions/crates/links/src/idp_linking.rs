// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `idp-linking-authenticator`: finds the user of somebody who has logged in at another provider for the first time, by an
//! attribute that an administrator has filled with what the provider will say, such as their address or an id.
//!
//! Users cannot change that attribute, so who has it is the user, and nobody has to prove more. The account at the provider
//! takes the place of one that the user had there before: what administrators write counts.

use futures_util::future::BoxFuture;
use http::StatusCode;
use ironkeep::{
    ik_core::{Result, identity::Identity},
    ik_login::{
        Move, Turn,
        extend::{IDENTITY, Step},
    },
    ik_store::{Page, UserFilter, UserRow},
};

const CLAIM: &str = "idp-claim";
const ATTRIBUTE: &str = "user-attribute";
const DEFAULT_CLAIM: &str = "email";
const DEFAULT_ATTRIBUTE: &str = "linked_idp_identities";

pub struct IdpLinking;

impl Step for IdpLinking {
    fn id(&self) -> &'static str {
        "idp-linking-authenticator"
    }

    fn is_silent(&self) -> bool {
        true
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(find(turn))
    }
}

async fn find(turn: &mut Turn) -> Result<Move> {
    let (claim, attribute) = (turn.setting(CLAIM), turn.setting(ATTRIBUTE));
    if claim.is_none() && attribute.is_none() {
        // Nobody has set this step up.
        return Ok(Move::Skip);
    }
    let claim = claim.unwrap_or(DEFAULT_CLAIM);
    let attribute = attribute.unwrap_or(DEFAULT_ATTRIBUTE).to_owned();
    let Some(mut identity) = turn.note::<Identity>(IDENTITY) else { return Ok(Move::Skip) };
    let Some(value) = claimed(&identity, claim).map(str::to_owned) else { return Ok(Move::Skip) };
    let (realm, provider) = (turn.realm.name.clone(), identity.provider.clone());

    let mut users = users_with(turn, &attribute, &value).await?;
    let (Some(user), more) = (users.pop(), users) else { return Ok(Move::Skip) };
    if !more.is_empty() {
        tracing::error!(realm, provider, attribute, "more than one user is meant by one account of a provider");
        let key = "identityProviderUnexpectedErrorMessage";
        return Ok(turn.refuse("identity_provider_error", StatusCode::BAD_REQUEST, key, &[]));
    }
    tracing::info!(realm, provider, attribute, user = user.id, "found the user of an account of a provider");
    identity.replaces = true;
    turn.set_note(IDENTITY, identity);
    turn.set_proven_user(user);
    Ok(Move::Pass)
}

/// At most two: more do not matter.
async fn users_with(turn: &Turn, attribute: &str, value: &str) -> Result<Vec<UserRow>> {
    let filter = UserFilter {
        attributes: vec![(attribute.to_owned(), value.to_owned())],
        people: true,
        ..UserFilter::default()
    };
    let conn = turn.web.store.get().await?;
    let mut users = conn.users(&turn.realm.id, &filter, Page::ALL).await?;
    // The search does not tell upper from lower case, but ids of a provider can differ in nothing else.
    users.retain(|user| {
        user.attributes.0.get(attribute).is_some_and(|values| values.iter().any(|known| known == value))
    });
    users.truncate(2);
    Ok(users)
}

/// What the provider says about the account under the name that administrators know it by. What somebody has typed on the
/// page for the profile is not its word.
fn claimed<'a>(identity: &'a Identity, claim: &str) -> Option<&'a str> {
    let field = |name: &str| identity.told(name).first().map(String::as_str);
    let value = match claim.to_ascii_lowercase().as_str() {
        // Many providers let people type any address, and so does our page. Then it says nothing about who they are.
        "email" => field("email").filter(|_| {
            if !identity.owns_email {
                tracing::warn!(
                    provider = identity.provider,
                    "the address of an account is not verified: nobody is linked"
                );
            }
            identity.owns_email
        }),
        "username" => Some(identity.username.as_str()),
        "id" | "sub" => Some(identity.subject.as_str()),
        "firstname" | "first_name" => field("firstName"),
        "lastname" | "last_name" => field("lastName"),
        _ => field(claim),
    };
    value.filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity() -> Identity {
        let fields = [
            ("email", "test@example.com"),
            ("username", "changed"),
            ("firstName", "Alice"),
            ("lastName", "Smith"),
            ("SAFE_ID", "SAFE-12345"),
            ("empty", ""),
        ];
        Identity {
            provider: "far".into(),
            subject: "subject-abc".into(),
            username: "testuser".into(),
            fields: fields.into_iter().map(|(name, value)| (name.to_owned(), vec![value.to_owned()])).collect(),
            owns_email: true,
            ..Identity::default()
        }
    }

    #[test]
    fn claims_have_the_names_that_administrators_know() {
        let table = [
            ("email", Some("test@example.com")),
            ("EMAIL", Some("test@example.com")),
            ("username", Some("testuser")),
            ("id", Some("subject-abc")),
            ("sub", Some("subject-abc")),
            ("firstname", Some("Alice")),
            ("first_name", Some("Alice")),
            ("lastname", Some("Smith")),
            ("last_name", Some("Smith")),
            ("SAFE_ID", Some("SAFE-12345")),
            ("safe_id", None),
            ("empty", None),
            ("other", None),
        ];
        for (claim, expected) in table {
            assert_eq!(claimed(&identity(), claim), expected, "{claim}");
        }
    }

    #[test]
    fn addresses_that_anybody_could_type_find_nobody() {
        let identity = Identity { owns_email: false, ..identity() };
        assert_eq!(claimed(&identity, "email"), None);
        assert_eq!(claimed(&identity, "sub"), Some("subject-abc"));
    }
}
