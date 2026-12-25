// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! How a code gets to somebody.

use crate::settings::{Courier, Settings};
use futures_util::future::BoxFuture;
use ironkeep::{ik_core::Realm, ik_crypto::Secret, ik_login::Turn, ik_store::UserRow, ik_web::Web};
use std::{fmt, sync::OnceLock};

/// A way to reach somebody.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Channel {
    Sms,
    Email,
    /// One that the user has chosen, by the name that the platform has for it.
    Chosen(String),
}

/// Where a code goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub channel: Channel,
    /// The number, the address, or whatever the channel has.
    pub to: String,
}

/// A message with a code, in the language of whoever gets it.
#[derive(Clone)]
pub struct Message {
    pub target: Target,
    /// For channels that send templates of their own, and for tests.
    pub code: Secret,
    pub minutes: u64,
    pub sender: String,
    /// Mails have one.
    pub subject: Option<String>,
    pub text: Secret,
    pub html: Option<Secret>,
    /// The name of the login, which finds it again in events.
    pub login: String,
    pub user: Option<String>,
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Message")
            .field("channel", &self.target.channel)
            .field("login", &self.login)
            .finish_non_exhaustive()
    }
}

/// Why a message was not sent. For the log: it must name neither the code nor the contact.
#[derive(Debug)]
pub struct NotSent(pub String);

/// Sends messages.
pub trait Sender: Send + Sync {
    /// The channel that the user has chosen, if it can be used now.
    fn chosen(&self, realm: &Realm, user: &UserRow) -> Option<Target>;

    fn send<'a>(&'a self, web: &'a Web, realm: &'a Realm, message: &'a Message) -> BoxFuture<'a, Result<(), NotSent>>;
}

static SENDER: OnceLock<&'static dyn Sender> = OnceLock::new();

/// Says who sends the codes. This works once, before the first login. Without it nobody gets a code, and so nobody gets in.
pub fn install_sender(sender: &'static dyn Sender) {
    if SENDER.set(sender).is_err() {
        tracing::debug!("there is somebody who sends codes already");
    }
}

/// Where a code for the user goes. Whoever has chosen a channel is reached there, whatever the step says.
pub(crate) fn targets(turn: &Turn, settings: &Settings, user: &UserRow) -> Vec<Target> {
    if settings.courier == Courier::None {
        return Vec::new();
    }
    let chosen = SENDER.get().and_then(|sender| sender.chosen(&turn.realm, user));
    if chosen.is_some() || settings.courier == Courier::Chosen {
        return chosen.into_iter().collect();
    }
    let phone = user.attributes.0.get(&settings.phone).and_then(|values| values.first()).map(String::as_str);
    contacts(settings.courier, phone, user.email.as_deref())
}

pub(crate) fn contacts(courier: Courier, phone: Option<&str>, email: Option<&str>) -> Vec<Target> {
    let target = |channel, to: Option<&str>| {
        let to = to.map(str::trim).filter(|to| !to.is_empty())?.to_owned();
        Some(Target { channel, to })
    };
    let sms = target(Channel::Sms, phone).filter(|_| matches!(courier, Courier::Both | Courier::Sms));
    let mail = target(Channel::Email, email).filter(|_| matches!(courier, Courier::Both | Courier::Email));
    sms.into_iter().chain(mail).collect()
}

/// The messages with this code, one for each target.
pub(crate) fn messages(turn: &Turn, settings: &Settings, targets: Vec<Target>, code: &str) -> Vec<Message> {
    let minutes = settings.ttl.as_secs() / 60;
    let realm = turn.realm.display_name();
    let (texts, count) = (&turn.texts, minutes.to_string());
    let args = [realm, code, count.as_str()];
    let text = |key: &str| texts.get(key, &args).into_owned();
    let message = |target: Target| {
        let (subject, body, html) = match &target.channel {
            Channel::Sms => (None, text("messageOtp.sendCode.sms.text"), None),
            Channel::Chosen(_) => (None, text("messageOtp.sendCode.message.text"), None),
            Channel::Email => (
                Some(text("messageOtp.sendCode.email.subject")),
                text("messageOtp.sendCode.email.textBody"),
                Some(Secret::new(text("messageOtp.sendCode.email.htmlBody"))),
            ),
        };
        Message {
            target,
            code: Secret::new(code),
            minutes,
            sender: settings.sender.clone(),
            subject,
            text: Secret::new(body),
            html,
            login: turn.id().to_owned(),
            user: turn.user().map(|user| user.id.clone()),
        }
    };
    targets.into_iter().map(message).collect()
}

/// Sends the messages. It is enough if one of them gets away.
pub(crate) async fn send(web: &Web, realm: &Realm, messages: &[Message]) -> Result<(), NotSent> {
    let Some(sender) = SENDER.get() else { return Err(NotSent("nobody sends messages".to_owned())) };
    let sent = futures_util::future::join_all(messages.iter().map(|message| sender.send(web, realm, message))).await;
    let mut failures = Vec::new();
    for result in sent {
        match result {
            Ok(()) => return Ok(()),
            Err(NotSent(why)) => failures.push(why),
        }
    }
    Err(NotSent(if failures.is_empty() { "there is no contact".to_owned() } else { failures.join("; ") }))
}

/// A contact that says enough to whoever knows it.
pub(crate) fn mask(target: &Target) -> String {
    let count = target.to.chars().count();
    match target.to.split_once('@') {
        Some((name, domain)) => {
            let first: String = name.chars().take(if name.chars().count() > 3 { 2 } else { 1 }).collect();
            format!("{first}***@{domain}")
        }
        // The last digits, and never most of them.
        None => format!("***{}", target.to.chars().skip(count - (count / 3).min(4)).collect::<String>()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_go_where_the_step_says() {
        let (phone, email) = (Some("+34600000000"), Some("ada@x.test"));
        for (courier, phone, email, channels) in [
            (Courier::Both, phone, email, vec![Channel::Sms, Channel::Email]),
            (Courier::Both, None, email, vec![Channel::Email]),
            (Courier::Both, Some(" "), None, vec![]),
            (Courier::Sms, phone, email, vec![Channel::Sms]),
            (Courier::Email, phone, email, vec![Channel::Email]),
            (Courier::Email, phone, None, vec![]),
            (Courier::None, phone, email, vec![]),
        ] {
            let found: Vec<_> = contacts(courier, phone, email).into_iter().map(|target| target.channel).collect();
            assert_eq!(found, channels, "{courier:?} {phone:?} {email:?}");
        }
    }

    #[test]
    fn contacts_are_not_shown_in_full() {
        for (to, shown) in [
            ("ada@x.test", "a***@x.test"),
            ("adalovelace@x.test", "ad***@x.test"),
            ("+34600123456", "***3456"),
            ("123", "***3"),
            ("", "***"),
        ] {
            assert_eq!(mask(&Target { channel: Channel::Sms, to: to.to_owned() }), shown);
        }
    }
}
