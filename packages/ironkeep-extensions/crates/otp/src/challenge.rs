// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! A code that somebody has to type: when one is sent, how often it can be tried, and whether it is right.
//!
//! Until somebody has proven something, all that a login remembers travels in its link, so an old link brings back an old
//! state. That is why the code, the time of the last message and the number of wrong codes are in the database, under the
//! name of the login. All servers and all links to the same login see the same.

use crate::{messenger::Chat, settings::Settings};
use ironkeep::{
    ik_core::Result,
    ik_crypto::{digest, encoding::hex, random},
    ik_login::Turn,
};
use serde::{Deserialize, Serialize};
use std::fmt::Write;

/// The kinds of the tickets.
const CODES: &str = "message-otp";
const TRIES: &str = "message-otp-tries";
/// No login lasts longer. Milliseconds.
pub(crate) const MEMORY: i64 = 24 * 3600 * 1000;
/// Nobody types more than that.
const LONGEST: usize = 64;

/// The last message with a code. There is one of it even if nothing was sent, where the page must not tell that.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Sent {
    /// The id of the user that it is for. None if there is no user yet, or nobody has that name.
    user: Option<String>,
    /// What the code proves: the address or the number that it went to, where that is new.
    pub contact: Option<String>,
    salt: String,
    /// None as soon as the code cannot be used any more, and if there was none.
    code: Option<String>,
    /// Milliseconds since 1970.
    at: i64,
    until: i64,
    /// Nobody could send it.
    pub has_failed: bool,
    /// Where the user gets the code, if it is Messenger.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<Chat>,
}

/// What is known about a code when a request begins.
#[derive(Clone, Debug)]
pub(crate) struct Challenge {
    /// The login and the step in it.
    key: String,
    pub sent: Option<Sent>,
    /// For who comes first.
    uses: i32,
    /// Wrong codes so far.
    tries: i64,
}

/// What a code that somebody typed is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Guess {
    Right {
        is_test: bool,
    },
    /// It was right before.
    Expired,
    Wrong,
    /// There is none to compare it with.
    Missing,
}

/// Random digits, each of them as likely as the others.
pub(crate) fn digits(length: usize) -> String {
    let mut code = String::with_capacity(length);
    while code.len() < length {
        let [byte] = random::array::<1>();
        // The six last values would make some digits likelier.
        if byte < 250 {
            // Writing into a string cannot fail.
            let _ = write!(code, "{}", byte % 10);
        }
    }
    code
}

fn hash(salt: &str, code: &str) -> String {
    hex(digest::sha256(format!("{salt} {code}")))
}

impl Sent {
    fn new(turn: &Turn, settings: &Settings, contact: Option<String>, code: Option<&str>, now: i64) -> Self {
        let salt = random::token(16);
        Self {
            user: turn.user().map(|user| user.id.clone()),
            contact,
            code: code.map(|code| hash(&salt, code)),
            salt,
            at: now,
            until: now.saturating_add(millis(settings.ttl)),
            has_failed: false,
            chat: None,
        }
    }

    /// Compares in the same time whatever is typed.
    fn check(&self, user: Option<&str>, typed: &str, test: Option<&str>, now: i64) -> Guess {
        // Somebody may have gone back and typed another name since.
        let Some(code) = self.code.as_deref().filter(|_| self.user.as_deref() == user) else { return Guess::Missing };
        let typed = hash(&self.salt, typed);
        let is_same = |code: &str| digest::ct_eq(code.as_bytes(), typed.as_bytes());
        let (is_real, is_test) = (is_same(code), test.is_some_and(|test| is_same(&hash(&self.salt, test))));
        match is_real | is_test {
            false => Guess::Wrong,
            true if self.until < now => Guess::Expired,
            true => Guess::Right { is_test: !is_real },
        }
    }
}

fn millis(time: std::time::Duration) -> i64 {
    i64::try_from(time.as_millis()).unwrap_or(i64::MAX)
}

/// How many seconds nobody can ask for another message. Not even a message that nobody could send makes that shorter.
fn wait(sent: Option<&Sent>, settings: &Settings, now: i64) -> i64 {
    let Some(sent) = sent else { return 0 };
    let left = sent.at.saturating_add(millis(settings.resend_after)).saturating_sub(now);
    // Rounded up: at zero it works.
    left.max(0).saturating_add(999).div_euclid(1000)
}

impl Challenge {
    /// `name` tells the steps and actions of a login that send codes from each other.
    pub async fn find(turn: &Turn, name: &str) -> Result<Self> {
        let key = format!("{} {name}", turn.id());
        let (realm, now) = (&turn.realm.id, turn.web.clock.millis());
        let conn = turn.web.store.get().await?;
        let ticket = conn.ticket::<Sent>(realm, CODES, &key, now).await?;
        let tries = conn.counted(realm, TRIES, &key, now).await?;
        let (sent, uses) = ticket.map_or((None, 0), |ticket| (Some(ticket.data), ticket.uses));
        Ok(Self { key, sent, uses, tries })
    }

    /// The id of the message with the last code.
    pub fn message(&self) -> Option<String> {
        self.sent.as_ref().map(|sent| hash(&sent.salt, "message"))
    }

    /// Whether there were so many wrong codes that this login gets no further. New codes do not change that.
    pub fn is_over(&self, settings: &Settings) -> bool {
        self.tries >= settings.tries
    }

    /// The seconds until somebody can ask for another message.
    pub fn wait(&self, turn: &Turn, settings: &Settings) -> i64 {
        wait(self.sent.as_ref(), settings, turn.web.clock.millis())
    }

    /// Whether the last message was for this user and, where a code proves one, for this contact.
    pub fn is_for(&self, turn: &Turn, contact: Option<&str>) -> bool {
        let user = turn.user().map(|user| &user.id);
        self.sent.as_ref().is_some_and(|sent| sent.user.as_ref() == user && sent.contact.as_deref() == contact)
    }

    /// Whether the page has to send something when it is shown: the last message of this login was for somebody else, or
    /// there was none. After one the time has to pass first, or going back would send as many messages as one likes.
    pub fn wants_message(&self, turn: &Turn, settings: &Settings, contact: Option<&str>) -> bool {
        !self.is_for(turn, contact) && self.wait(turn, settings) == 0
    }

    /// Notes a new code before it is sent. False if another request was faster: then this one sends nothing. The code
    /// before does not count any more.
    pub async fn renew(
        &mut self,
        turn: &Turn,
        settings: &Settings,
        contact: Option<String>,
        code: Option<&str>,
    ) -> Result<bool> {
        let now = turn.web.clock.millis();
        let sent = Sent::new(turn, settings, contact, code, now);
        let (realm, conn) = (&turn.realm.id, turn.web.store.get().await?);
        let is_first = match self.sent {
            Some(_) => conn.update_ticket(realm, CODES, &self.key, self.uses, &sent).await?,
            None => conn.insert_ticket(realm, CODES, &self.key, &sent, now.saturating_add(MEMORY)).await?,
        };
        drop(conn);
        if is_first {
            self.uses = if self.sent.is_some() { self.uses.saturating_add(1) } else { 0 };
            self.sent = Some(sent);
        } else if let Some(ticket) = turn.web.store.get().await?.ticket::<Sent>(realm, CODES, &self.key, now).await? {
            (self.sent, self.uses) = (Some(ticket.data), ticket.uses);
        }
        Ok(is_first)
    }

    /// The code cannot be used any more. False if another request was faster.
    pub async fn close(&mut self, turn: &Turn, has_failed: bool) -> Result<bool> {
        let Some(sent) = &mut self.sent else { return Ok(false) };
        (sent.code, sent.has_failed) = (None, has_failed);
        let conn = turn.web.store.get().await?;
        let is_first = conn.update_ticket(&turn.realm.id, CODES, &self.key, self.uses, sent).await?;
        self.uses = self.uses.saturating_add(1);
        Ok(is_first)
    }

    /// Notes the chat of the code, or how far the user got in it. If another request was faster, that one counts.
    pub async fn note_chat(&mut self, turn: &Turn, chat: Chat) -> Result<()> {
        let Some(sent) = &mut self.sent else { return Ok(()) };
        sent.chat = Some(chat);
        let conn = turn.web.store.get().await?;
        if conn.update_ticket(&turn.realm.id, CODES, &self.key, self.uses, sent).await? {
            self.uses = self.uses.saturating_add(1);
        }
        Ok(())
    }

    /// Forgets the contact, for whoever wants to type another one. The time until the next message stays.
    pub async fn forget_contact(&mut self, turn: &Turn) -> Result<()> {
        if let Some(sent) = &mut self.sent {
            sent.contact = None;
        }
        self.close(turn, false).await.map(drop)
    }

    /// Counts a code that somebody has typed, before anybody looks at it: whoever sends many at the same time gets no more
    /// of them. False if it is one too many.
    pub async fn count(&mut self, turn: &Turn, settings: &Settings) -> Result<bool> {
        let now = turn.web.clock.millis();
        let conn = turn.web.store.get().await?;
        self.tries = conn.count(&turn.realm.id, TRIES, &self.key, now, now.saturating_add(MEMORY)).await?;
        Ok(self.tries <= settings.tries)
    }

    /// Whether this is the code. It says nothing about how often somebody has tried: see [`Self::count`].
    pub fn check(&self, turn: &Turn, typed: &str, test: Option<&str>) -> Guess {
        let typed: String = typed.split_whitespace().collect();
        if typed.len() > LONGEST {
            return Guess::Wrong;
        }
        let user = turn.user().map(|user| user.id.as_str());
        self.sent.as_ref().map_or(Guess::Missing, |sent| sent.check(user, &typed, test, turn.web.clock.millis()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(code: Option<&str>) -> Sent {
        let salt = "salt".to_owned();
        let code = code.map(|code| hash(&salt, code));
        Sent {
            user: Some("ada".to_owned()),
            contact: None,
            salt,
            code,
            at: 1_000,
            until: 301_000,
            has_failed: false,
            chat: None,
        }
    }

    #[test]
    fn codes_are_digits_and_differ() {
        for length in [4, 6, 32] {
            let code = digits(length);
            assert!(code.len() == length && code.bytes().all(|byte| byte.is_ascii_digit()), "{code}");
        }
        assert_ne!(digits(32), digits(32));
        let many = digits(20_000);
        for digit in '0'..='9' {
            let count = many.chars().filter(|other| *other == digit).count();
            assert!((1_700..2_300).contains(&count), "{digit}: {count}");
        }
    }

    #[test]
    fn only_the_code_of_the_user_is_right_and_only_for_a_while() {
        let right = |is_test| Guess::Right { is_test };
        for (code, user, typed, test, now, guess) in [
            (Some("123456"), "ada", "123456", None, 2_000, right(false)),
            (Some("123456"), "ada", "123456", None, 301_000, right(false)),
            (Some("123456"), "ada", "123456", None, 301_001, Guess::Expired),
            (Some("123456"), "ada", "123457", None, 2_000, Guess::Wrong),
            (Some("123456"), "ada", "", None, 2_000, Guess::Wrong),
            (Some("123456"), "bea", "123456", None, 2_000, Guess::Missing),
            (None, "ada", "123456", None, 2_000, Guess::Missing),
            // In test mode there still has to be a code.
            (Some("123456"), "ada", "000000", Some("000000"), 2_000, right(true)),
            (Some("123456"), "ada", "123456", Some("000000"), 2_000, right(false)),
            (Some("123456"), "ada", "000000", Some("000000"), 301_001, Guess::Expired),
            (None, "ada", "000000", Some("000000"), 2_000, Guess::Missing),
        ] {
            assert_eq!(sent(code).check(Some(user), typed, test, now), guess, "{user} {typed} {test:?} at {now}");
        }
    }

    #[test]
    fn another_message_has_to_wait() {
        let settings = Settings::read(|_| None);
        for (now, seconds) in [(1_000, 60), (1_001, 60), (2_000, 59), (60_999, 1), (61_000, 0), (99_000, 0)] {
            assert_eq!(wait(Some(&sent(None)), &settings, now), seconds, "at {now}");
        }
        assert_eq!(wait(None, &settings, 1_000), 0);
    }

    #[test]
    fn nobody_reads_the_code_in_the_database() {
        let stored = serde_json::to_string(&sent(Some("987654"))).unwrap();
        assert!(!stored.contains("987654"), "{stored}");
    }
}
