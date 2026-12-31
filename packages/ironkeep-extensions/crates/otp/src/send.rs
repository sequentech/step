// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! How a code gets to somebody.

use crate::{
    feedback,
    settings::{Courier, Settings},
};
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{Realm, text::Texts},
    ik_crypto::{Secret, random},
    ik_login::Turn,
    ik_store::UserRow,
    ik_web::Web,
};
use sequent_common::names::note;
use sequent_messaging::{
    self as messaging, Code, CodeTo, Post, State, VoterChannel,
    codes::{self, Refusal},
    destination,
    post::session_digest,
};
use std::{fmt, sync::OnceLock};

pub use sequent_messaging::Sent;

/// A way to reach somebody.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Channel {
    Sms,
    Email,
    /// The one that the user has chosen.
    Chosen(VoterChannel),
}

/// Where a code goes.
#[derive(Clone, PartialEq, Eq)]
pub struct Target {
    pub channel: Channel,
    /// The number, the address, or whatever the channel has.
    pub to: String,
}

impl fmt::Debug for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Target({:?}, {})", self.channel, mask(self))
    }
}

impl Target {
    /// The channel, as the platform calls it.
    pub(crate) fn name(&self) -> messaging::Channel {
        match &self.channel {
            Channel::Sms => messaging::Channel::Sms,
            Channel::Email => messaging::Channel::Email,
            Channel::Chosen(chosen) => chosen.channel,
        }
    }

    pub(crate) fn is_mail(&self) -> bool {
        self.name() == messaging::Channel::Email
    }
}

impl From<VoterChannel> for Target {
    fn from(channel: VoterChannel) -> Self {
        Self { to: channel.destination.clone(), channel: Channel::Chosen(channel) }
    }
}

/// What a message brings.
#[derive(Clone)]
pub struct Proof {
    /// Of this code only: whoever gets the same one twice gets one message.
    pub id: String,
    /// A code to type, or the address of a link to open.
    pub secret: Secret,
    pub is_link: bool,
}

impl Proof {
    pub(crate) fn code(code: &str) -> Self {
        Self { id: random::token(16), secret: Secret::new(code), is_link: false }
    }
}

/// A message with a code or a link.
#[derive(Clone)]
pub struct Message {
    pub target: Target,
    pub proof: Proof,
    /// How long it counts.
    pub seconds: i64,
    /// Millisecond since 1970 at which that ends.
    pub until: i64,
    /// In the language of whoever gets it.
    pub texts: Texts,
    /// The name of the login, which finds it again in events.
    pub login: String,
    /// None for somebody who enrolls.
    pub user: Option<UserRow>,
    /// The account that an enrollment has found.
    pub voter: Option<String>,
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
    /// The channel that the user has chosen, or the reason why it cannot be used now.
    fn chosen(&self, post: Post<'_>, user: &UserRow) -> Result<Target, Refusal>;

    /// What was sent, for the events that the platform reads.
    fn send<'a>(
        &'a self,
        web: &'a Web,
        realm: &'a Realm,
        message: &'a Message,
    ) -> BoxFuture<'a, Result<Vec<Sent>, NotSent>>;
}

/// The senders of the platform, as [`sequent_messaging`] knows them from the options of the server.
struct Platform;

impl Sender for Platform {
    fn chosen(&self, post: Post<'_>, user: &UserRow) -> Result<Target, Refusal> {
        codes::for_sign_in(post.realm, post.sender(), Some(user)).map(Target::from)
    }

    fn send<'a>(
        &'a self,
        web: &'a Web,
        realm: &'a Realm,
        message: &'a Message,
    ) -> BoxFuture<'a, Result<Vec<Sent>, NotSent>> {
        Box::pin(async move {
            let (target, proof) = (&message.target, &message.proof);
            let session = session_digest(&message.login);
            let courier = |courier| CodeTo::Courier { courier, email: Some(&target.to), number: Some(&target.to) };
            let to = match &target.channel {
                Channel::Sms => courier(Courier::Sms),
                Channel::Email => courier(Courier::Email),
                // Its link belongs on the page, see `messenger`. A neutral page is there before the link, and shows none.
                Channel::Chosen(chosen) if chosen.channel == messaging::Channel::Messenger => {
                    return Err(NotSent("this page shows no link of Messenger".to_owned()));
                }
                Channel::Chosen(channel) => CodeTo::Channel { channel, session: &session, may_reconnect: false },
            };
            let code = Code {
                id: &proof.id,
                secret: proof.secret.expose(),
                is_link: proof.is_link,
                seconds: message.seconds,
                until: message.until,
            };
            let post = Post::new(web, realm, &message.texts);
            let sent = post.send_code(message.user.as_ref(), message.voter.as_deref(), to, code).await;
            let outcome = sent.map_err(|why| NotSent(why.to_string()))?;
            if outcome.state == State::Failed {
                return Err(NotSent(outcome.reason.unwrap_or_else(|| "the sender has refused it".to_owned())));
            }
            if let Some(reference) = &outcome.sms_reference {
                feedback::note(web, realm, &proof.id, reference).await;
            }
            Ok(outcome.sent)
        })
    }
}

static SENDER: OnceLock<&'static dyn Sender> = OnceLock::new();

/// Says who sends the codes in place of the senders of the platform, for tests. This works once, before the first login.
pub fn install_sender(sender: &'static dyn Sender) {
    if SENDER.set(sender).is_err() {
        tracing::debug!("there is somebody who sends codes already");
    }
}

fn sender() -> &'static dyn Sender {
    SENDER.get().copied().unwrap_or(&Platform)
}

/// Where a code for the user goes. Whoever has chosen a channel is reached there, whatever the step says.
pub(crate) fn targets(turn: &Turn, settings: &Settings, user: &UserRow) -> Vec<Target> {
    if codes::courier_for(settings.courier, Some(user)) == Courier::Chosen {
        return known(turn, sender().chosen(Post::of(turn), user));
    }
    let phone = user.attributes.0.get(&settings.phone).and_then(|values| values.first()).map(String::as_str);
    contacts(settings.courier, phone, user.email.as_deref())
}

/// The same for somebody who enrolls: the contacts are what the form has noted.
pub(crate) fn targets_of_form(turn: &Turn, settings: &Settings) -> Vec<Target> {
    if settings.courier == Courier::Chosen {
        let sender = Post::of(turn).sender();
        return known(turn, codes::for_enrollment(&turn.realm, sender, turn, &settings.phone).map(Target::from));
    }
    let (phone, email) = (turn.note::<String>(&settings.phone), turn.note::<String>(note::EMAIL));
    contacts(settings.courier, phone.as_deref(), email.as_deref())
}

fn known(turn: &Turn, target: Result<Target, Refusal>) -> Vec<Target> {
    match target {
        Ok(target) => vec![target],
        Err(refusal) => {
            let (realm, login) = (&turn.realm.name, turn.id());
            tracing::info!(realm, login, why = %refusal.reason(), "there is no channel for a code");
            Vec::new()
        }
    }
}

pub(crate) fn contacts(courier: Courier, phone: Option<&str>, email: Option<&str>) -> Vec<Target> {
    let target = |channel, to: Option<&str>| {
        let to = to.map(str::trim).filter(|to| !to.is_empty())?.to_owned();
        Some(Target { channel, to })
    };
    let phone = phone.map(destination::normalize_number);
    let sms = target(Channel::Sms, phone.as_deref()).filter(|_| courier.has_sms());
    let mail = target(Channel::Email, email).filter(|_| courier.has_mail());
    sms.into_iter().chain(mail).collect()
}

/// The messages with this code or link, one for each target.
pub(crate) fn messages(turn: &Turn, settings: &Settings, targets: Vec<Target>, proof: &Proof) -> Vec<Message> {
    let seconds = i64::try_from(settings.ttl.as_secs()).unwrap_or(i64::MAX);
    let until = turn.web.clock.millis().saturating_add(seconds.saturating_mul(1000));
    let voter = settings.is_deferred.then(|| turn.note::<String>(note::USER_ID)).flatten();
    let message = |target| Message {
        target,
        proof: proof.clone(),
        seconds,
        until,
        texts: turn.texts.clone(),
        login: turn.id().to_owned(),
        user: turn.user().cloned(),
        voter: voter.clone(),
    };
    targets.into_iter().map(message).collect()
}

/// Sends the messages. It is enough if one of them gets away.
pub(crate) async fn send(web: &Web, realm: &Realm, messages: &[Message]) -> Result<Vec<Sent>, NotSent> {
    let results =
        futures_util::future::join_all(messages.iter().map(|message| sender().send(web, realm, message))).await;
    let (mut sent, mut failures, mut is_sent) = (Vec::new(), Vec::new(), false);
    for result in results {
        match result {
            Ok(more) => {
                is_sent = true;
                sent.extend(more);
            }
            Err(NotSent(why)) => failures.push(why),
        }
    }
    let why = if failures.is_empty() { "there is no contact".to_owned() } else { failures.join("; ") };
    if !is_sent {
        return Err(NotSent(why));
    }
    if !failures.is_empty() {
        tracing::warn!(realm = realm.name, why, "a code went to one contact and not to the other");
    }
    Ok(sent)
}

/// A contact that says enough to whoever knows it.
pub(crate) fn mask(target: &Target) -> String {
    destination::display(target.name(), &target.to)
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
}
