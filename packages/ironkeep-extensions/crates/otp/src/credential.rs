// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `message-otp`: the credential of whoever has received a code once. There is nothing secret in it: it only says that the
//! user logs in this way.

use ironkeep::{
    ik_core::{Result, credential},
    ik_crypto::random,
    ik_login::Turn,
    ik_store::CredentialRow,
};

/// As users have it.
pub const TYPE: &str = "message-otp";

/// What Keycloak has written into those that exist.
const DATA: &str = r#"{"setup":true}"#;
const SECRET: &str = r#"{"nothing":"nothing"}"#;

pub(crate) async fn has_one(turn: &mut Turn) -> Result<bool> {
    Ok(turn.credentials().await?.iter().any(|row| row.kind == TYPE))
}

/// Whether the user has set up something else than a password.
pub(crate) async fn has_second_factor(turn: &mut Turn) -> Result<bool> {
    let first = [credential::PASSWORD, credential::PASSWORD_HISTORY];
    Ok(turn.credentials().await?.iter().any(|row| !first.contains(&row.kind.as_str())))
}

/// Gives the user one, unless there is one already.
pub async fn ensure(turn: &mut Turn) -> Result<()> {
    let Some(user) = turn.user().map(|user| user.id.clone()) else { return Ok(()) };
    // Two answers at the same time make one credential.
    let tx = turn.web.store.begin().await?;
    if tx.lock_user(&turn.realm.id, &user).await?.is_none() {
        return Ok(());
    }
    let rows = tx.credentials(&user).await?;
    if rows.iter().any(|row| row.kind == TYPE) {
        return Ok(());
    }
    let id = random::uuid();
    let row = CredentialRow {
        secret: credential::seal(&turn.web.vault, &id, SECRET),
        id,
        user,
        kind: TYPE.to_owned(),
        label: None,
        created_at: Some(turn.web.clock.millis()),
        priority: rows.iter().map(|row| row.priority).max().unwrap_or(0).saturating_add(10),
        data: DATA.to_owned(),
    };
    tx.insert_credential(&row).await?;
    tx.commit().await?;
    turn.forget_credentials();
    Ok(())
}
