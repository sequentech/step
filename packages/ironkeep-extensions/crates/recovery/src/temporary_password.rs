// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `forgot-password-send-new-password`: sends somebody a password that ends soon. The account gets it only once it is on its
//! way, so that a message that nobody can send locks nobody out.

use crate::{
    expiry::end,
    notice::{self, NOT_SENT},
    pace::Pace,
    settings::{Settings, Unreadable, complain},
};
use futures_util::future::BoxFuture;
use http::StatusCode;
use ironkeep::{
    ik_core::{App, Realm, Result, event::EventKind, policy::Owner, profile::By, user::NewCredentials},
    ik_crypto::{Secret, random},
    ik_login::{Move, Turn, extend::Step},
    ik_store::UserRow,
};
use sequent_messaging::{Mail, Notice};

pub struct TemporaryPassword;

const ID: &str = "forgot-password-send-new-password";
const CHARACTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789.-!¡?¿*:;&()=@#$%";
/// Passwords that are tried until the realm accepts one.
const TRIES: usize = 50;
/// Shorter ones are too easy to guess, longer ones do not fit into messages.
const LEAST: i64 = 8;
const MOST: i64 = 128;

struct Rules {
    characters: Vec<char>,
    length: usize,
    /// Seconds.
    lifespan: i64,
    end: String,
}

impl Rules {
    fn read(settings: &impl Settings) -> std::result::Result<Self, Unreadable> {
        let characters = settings.text("passwordChars").filter(|text| !text.is_empty()).unwrap_or(CHARACTERS);
        let mut characters: Vec<char> = characters.chars().filter(|c| !c.is_whitespace() && !c.is_control()).collect();
        characters.sort_unstable();
        characters.dedup();
        if characters.len() < 10 {
            return Err(Unreadable("passwordChars"));
        }
        let length = settings.number("passwordLength", 12, LEAST)?;
        let length = usize::try_from(length.min(MOST)).map_err(|_| Unreadable("passwordLength"))?;
        Ok(Self { characters, length, lifespan: settings.number("passwordExpiration", 7200, 1)?, end: end(settings) })
    }

    fn password(&self) -> Secret {
        Secret::new((0..self.length).filter_map(|_| pick(&self.characters)).collect::<String>())
    }

    /// A password that the realm accepts. None if these characters do not make one.
    async fn accepted(&self, app: &App, realm: &Realm, user: &UserRow) -> Option<Secret> {
        let owner = || Owner { username: &user.username, email: user.email.as_deref() };
        for _ in 0..TRIES {
            let password = self.password();
            if app.check_new_password(realm, &password, owner()).await.is_ok() {
                return Some(password);
            }
        }
        None
    }
}

/// One of them, each as likely as the others.
fn pick(characters: &[char]) -> Option<char> {
    let count = u32::try_from(characters.len()).ok().filter(|count| *count > 0)?;
    let fair = u32::MAX - u32::MAX % count;
    loop {
        let number = u32::from_le_bytes(random::array());
        if number < fair {
            return characters.get(usize::try_from(number % count).ok()?).copied();
        }
    }
}

impl Step for TemporaryPassword {
    fn id(&self) -> &'static str {
        ID
    }

    fn needs_user(&self) -> bool {
        true
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let (pace, rules) = match (Pace::read(turn), Rules::read(turn)) {
                (Ok(pace), Ok(rules)) => (pace, rules),
                (Err(why), _) | (_, Err(why)) => {
                    complain(&turn.realm, ID, why);
                    return Ok(turn.refuse(
                        "invalid_config",
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "internalServerError",
                        &[],
                    ));
                }
            };
            // An error of ours must not come sooner than the page.
            let result = renew(turn, &rules).await;
            pace.keep().await;
            result?;
            Ok(notice::back_to_login(turn, "newPassword.success.neutral.message"))
        })
    }
}

async fn renew(turn: &Turn, rules: &Rules) -> Result<()> {
    let Some(user) = turn.user().filter(|user| user.enabled) else { return Ok(()) };
    if !notice::has_room(turn, user).await? {
        notice::note(turn, user, Some((NOT_SENT, "Too many messages"))).await;
        return Ok(());
    }
    let Some(password) = rules.accepted(&turn.web, &turn.realm, user).await else {
        let reason = "The settings of the step do not make passwords that the realm accepts";
        tracing::error!(realm = turn.realm.name, step = ID, reason);
        notice::note(turn, user, Some(("password_rejected", reason))).await;
        return Ok(());
    };
    let name = turn.realm.display_name();
    let message = Notice {
        key: "newPassword.message.text".to_owned(),
        args: vec![name.to_owned(), password.expose().to_owned()],
        sms_args: None,
        mail: Mail::new_password(&turn.texts, name, password.expose()),
    };
    if let Err(reason) = notice::send(turn, user, &message).await {
        notice::note(turn, user, Some((NOT_SENT, &reason))).await;
        return Ok(());
    }
    let until = turn.web.clock.now().saturating_add(rules.lifespan);
    // It is stored together with the password. The end counts whether the profile of the realm knows the attribute or not,
    // and a change by an administrator would lose it then.
    let change = |_: &UserRow, user: &mut UserRow| {
        let end = user.attributes.0.entry(rules.end.clone()).or_default();
        // One that stays the same goes with the password before.
        let until = if *end == [until.to_string()] { until.saturating_add(1) } else { until };
        *end = vec![until.to_string()];
        Ok(())
    };
    // The message promises that the user is asked for another one at once.
    let new = NewCredentials { password: Some(password), is_temporary: true, ..NewCredentials::default() };
    if let Err(error) = turn.web.update_user_by(&turn.realm, By::Mapper, &user.id, new, change).await {
        notice::note(turn, user, Some(("password_rejected", &error.to_string()))).await;
        return if error.is_callers() { Ok(()) } else { Err(error) };
    }
    turn.web.record(&turn.realm, turn.event(EventKind::UpdatePassword).user(&user.id)).await;
    notice::note(turn, user, None).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::settings::tests::table;
    use std::collections::BTreeSet;

    #[test]
    fn passwords_have_the_characters_of_the_realm() {
        let rules = Rules::read(&table(&[("passwordChars", "abcdefghij"), ("passwordLength", "20")])).unwrap();
        let (one, other) = (rules.password(), rules.password());
        assert_eq!(one.expose().len(), 20);
        assert!(one.expose().chars().all(|c| ('a'..='j').contains(&c)));
        assert_ne!(one.expose(), other.expose());
        let seen: BTreeSet<char> = (0..1000).filter_map(|_| pick(&rules.characters)).collect();
        assert_eq!(seen.len(), 10);
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn settings_that_make_weak_passwords_are_refused() {
        let read =
            |settings: &[(&str, &str)]| Rules::read(&table(settings)).map(|rules| (rules.length, rules.lifespan));
        assert_eq!(read(&[]), Ok((12, 7200)));
        assert_eq!(read(&[("passwordLength", "100000")]), Ok((128, 7200)));
        assert_eq!(read(&[("passwordLength", "3")]), Err(Unreadable("passwordLength")));
        assert_eq!(read(&[("passwordChars", "aaaaaaaaaaaaab")]), Err(Unreadable("passwordChars")));
        assert_eq!(read(&[("passwordExpiration", "0")]), Err(Unreadable("passwordExpiration")));
    }
}
