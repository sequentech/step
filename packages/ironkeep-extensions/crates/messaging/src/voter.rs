// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Where an account gets its messages.

use crate::{channel::Channel, destination::normalize_number};
use ironkeep::{ik_model::Map, ik_store::UserRow};
use sequent_common::names::user;
use std::collections::BTreeSet;

/// A channel of somebody, and where it leads.
#[derive(Clone, PartialEq, Eq)]
pub struct VoterChannel {
    pub channel: Channel,
    /// An address, a number or an id of Messenger. Empty for Messenger as long as nobody is connected.
    pub destination: String,
    /// The page of Messenger that knows the id.
    pub page: Option<String>,
    pub source: Source,
}

/// How the account says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// By the name of the channel.
    Recorded,
    /// By a list of channels, as in the first release.
    VerifiedChannels,
    /// Not at all: it has an address or a number.
    Legacy,
}

/// The destination is personal, so it is masked.
impl std::fmt::Debug for VoterChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let shown = crate::destination::mask(self.channel, &self.destination);
        write!(f, "VoterChannel({}, {shown}, {:?})", self.channel, self.source)
    }
}

impl VoterChannel {
    pub fn new(channel: Channel, destination: impl Into<String>, source: Source) -> Self {
        let destination = destination.into();
        let destination = if channel.has_number() { normalize_number(&destination) } else { destination };
        Self { channel, destination, page: None, source }
    }

    pub fn messenger(id: impl Into<String>, page: impl Into<String>, source: Source) -> Self {
        Self { channel: Channel::Messenger, destination: id.into(), page: Some(page.into()), source }
    }

    /// The channel of a user. None if there is none, or if the one that is recorded has no destination: a message for one
    /// channel never goes to another one.
    pub fn of(user: &UserRow) -> Option<Self> {
        Self::resolve(user.email.as_deref(), &user.attributes.0)
    }

    pub fn resolve(email: Option<&str>, attributes: &Map<Vec<String>>) -> Option<Self> {
        let account = Account { email: email.filter(|email| !email.is_empty()), attributes };
        match shape(attributes) {
            Source::VerifiedChannels => account.verified(),
            Source::Recorded => account.recorded(),
            Source::Legacy => account.legacy(),
        }
    }
}

/// How the attributes say which channel somebody has, whether it can be used or not.
pub fn shape(attributes: &Map<Vec<String>>) -> Source {
    if attributes.get(user::VERIFIED_CHANNELS).is_some_and(|values| !values.is_empty()) {
        return Source::VerifiedChannels;
    }
    match first(attributes, user::MESSAGE_CHANNEL).and_then(Channel::parse) {
        Some(_) => Source::Recorded,
        None => Source::Legacy,
    }
}

/// The elections that somebody votes in, by id or by name.
pub fn elections(user: &UserRow) -> BTreeSet<String> {
    let named = user.attributes.0.get(user::AUTHORIZED_ELECTIONS).into_iter().flatten();
    named.filter(|election| !election.trim().is_empty()).cloned().collect()
}

/// The first value of an attribute, unless it is empty.
pub fn first<'a>(attributes: &'a Map<Vec<String>>, name: &str) -> Option<&'a str> {
    attributes.get(name)?.first().map(String::as_str).filter(|value| !value.is_empty())
}

struct Account<'a> {
    email: Option<&'a str>,
    attributes: &'a Map<Vec<String>>,
}

impl Account<'_> {
    fn first(&self, name: &str) -> Option<&str> {
        first(self.attributes, name)
    }

    fn verified(&self) -> Option<VoterChannel> {
        let values = self.attributes.get(user::VERIFIED_CHANNELS)?;
        let verified: Vec<Channel> = values.iter().filter_map(|value| Channel::parse(value)).collect();
        let recorded = self.first(user::MESSAGE_CHANNEL).and_then(Channel::parse);
        let all = recorded.into_iter().chain(Channel::ORDER).filter(|channel| verified.contains(channel));
        all.into_iter().find_map(|channel| {
            let destination = match channel {
                Channel::Messenger => return self.messenger(Source::VerifiedChannels),
                Channel::Whatsapp => self.first(user::WHATSAPP_NUMBER),
                Channel::Viber => self.first(user::VIBER_NUMBER),
                Channel::Sms => self.first(user::MOBILE_NUMBER),
                Channel::Email => self.email,
            };
            Some(VoterChannel::new(channel, destination?, Source::VerifiedChannels))
        })
    }

    fn recorded(&self) -> Option<VoterChannel> {
        let channel = self.first(user::MESSAGE_CHANNEL).and_then(Channel::parse)?;
        let number = self.first(user::MESSAGE_NUMBER);
        let destination = match channel {
            Channel::Messenger => return self.messenger(Source::Recorded),
            Channel::Whatsapp | Channel::Viber => number,
            Channel::Sms => number.or_else(|| self.first(user::MOBILE_NUMBER)),
            Channel::Email => self.email,
        };
        Some(VoterChannel::new(channel, destination?, Source::Recorded))
    }

    fn legacy(&self) -> Option<VoterChannel> {
        let mail = self.email.map(|mail| (Channel::Email, mail));
        let (channel, destination) = mail.or_else(|| Some((Channel::Sms, self.first(user::MOBILE_NUMBER)?)))?;
        Some(VoterChannel::new(channel, destination, Source::Legacy))
    }

    fn messenger(&self, source: Source) -> Option<VoterChannel> {
        let (id, page) = (self.first(user::MESSENGER_ID)?, self.first(user::MESSENGER_PAGE)?);
        Some(VoterChannel::messenger(id, page, source))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads attributes as `name=value;name=value`, with short names.
    fn attributes(text: &str) -> Map<Vec<String>> {
        let mut all: Map<Vec<String>> = Map::new();
        for (name, value) in text.split(';').filter_map(|pair| pair.split_once('=')) {
            all.entry(format!("sequent.read-only.{name}")).or_default().push(value.to_owned());
        }
        all
    }

    #[test]
    fn an_account_has_one_channel() {
        use Channel::*;
        use Source::*;
        let mail = Some("v@example.org");
        let cases = [
            // The first release.
            (
                mail,
                "verified-channels=SMS;verified-channels=EMAIL;mobile-number=+1",
                Some((Sms, "+1", VerifiedChannels)),
            ),
            (
                mail,
                "verified-channels=SMS;verified-channels=EMAIL;mobile-number=+1;message-channel=email",
                Some((Email, "v@example.org", VerifiedChannels)),
            ),
            (mail, "verified-channels=WHATSAPP;whatsapp-number=+2", Some((Whatsapp, "+2", VerifiedChannels))),
            (mail, "verified-channels=VIBER;viber-number=+3", Some((Viber, "+3", VerifiedChannels))),
            (mail, "verified-channels=VIBER;message-number=+3", None),
            (mail, "verified-channels=MESSENGER;messenger-id=7", None),
            (mail, "verified-channels=FAX", None),
            // A recorded one never becomes the mail.
            (mail, "message-channel=WHATSAPP;message-number=+4", Some((Whatsapp, "+4", Recorded))),
            (mail, "message-channel=WHATSAPP;mobile-number=+4", None),
            (mail, "message-channel=SMS;mobile-number=+5", Some((Sms, "+5", Recorded))),
            (mail, "message-channel=SMS;mobile-number=+5;message-number=+6", Some((Sms, "+6", Recorded))),
            (mail, "message-channel=MESSENGER;messenger-id=7;messenger-page=8", Some((Messenger, "7", Recorded))),
            (mail, "message-channel=MESSENGER;messenger-id=7", None),
            (None, "message-channel=EMAIL;mobile-number=+5", None),
            // From before there were channels.
            (mail, "mobile-number=+5", Some((Email, "v@example.org", Legacy))),
            (Some(""), "mobile-number=+5", Some((Sms, "+5", Legacy))),
            (None, "message-channel=FAX;mobile-number=+5", Some((Sms, "+5", Legacy))),
            (None, "mobile-number=", None),
            // One number, however it was written.
            (None, "message-channel=VIBER;message-number=+34 (600) 123-456", Some((Viber, "+34600123456", Recorded))),
        ];
        for (email, text, expected) in cases {
            let found = VoterChannel::resolve(email, &attributes(text));
            let found = found.as_ref().map(|found| (found.channel, found.destination.as_str(), found.source));
            assert_eq!(found, expected, "{email:?} {text}");
        }
    }

    #[test]
    fn a_channel_does_not_show_its_destination() {
        let shown = format!("{:?}", VoterChannel::new(Channel::Email, "voter@example.org", Source::Legacy));
        assert!(!shown.contains("voter@"), "{shown}");
    }
}
