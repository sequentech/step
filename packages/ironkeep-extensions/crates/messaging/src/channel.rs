// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The channels, what they are for, and what can happen to a message.

use serde::{Deserialize, Serialize};
use std::fmt;

/// A way to reach somebody.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Channel {
    Email,
    Sms,
    Whatsapp,
    Viber,
    Messenger,
}

impl Channel {
    /// All of them, in the order in which people see them.
    pub const ORDER: [Self; 5] = [Self::Whatsapp, Self::Viber, Self::Messenger, Self::Sms, Self::Email];
    /// Those of an app for messages.
    pub const APPS: [Self; 3] = [Self::Whatsapp, Self::Viber, Self::Messenger];

    /// Reads a name in any case, with any space around it.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        Self::ORDER.into_iter().find(|channel| channel.name().eq_ignore_ascii_case(text))
    }

    /// Reads names with commas between. What is unknown is left out, and nothing is there twice.
    pub fn parse_list(text: &str) -> Vec<Self> {
        let mut channels = Vec::new();
        for channel in text.split(',').filter_map(Self::parse) {
            if !channels.contains(&channel) {
                channels.push(channel);
            }
        }
        channels
    }

    /// The names of channels, with commas between.
    pub fn list(channels: &[Self]) -> String {
        channels.iter().map(|channel| channel.name()).collect::<Vec<_>>().join(",")
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Email => "EMAIL",
            Self::Sms => "SMS",
            Self::Whatsapp => "WHATSAPP",
            Self::Viber => "VIBER",
            Self::Messenger => "MESSENGER",
        }
    }

    /// The key of the text that people see for it.
    pub fn label_key(self) -> &'static str {
        match self {
            Self::Email => "messageChannel.EMAIL",
            Self::Sms => "messageChannel.SMS",
            Self::Whatsapp => "messageChannel.WHATSAPP",
            Self::Viber => "messageChannel.VIBER",
            Self::Messenger => "messageChannel.MESSENGER",
        }
    }

    /// Whether it goes to a phone number.
    pub fn has_number(self) -> bool {
        matches!(self, Self::Whatsapp | Self::Viber | Self::Sms)
    }

    pub fn is_app(self) -> bool {
        Self::APPS.contains(&self)
    }

    /// Whether this server sends it by itself if no other sender does.
    pub fn is_ours(self) -> bool {
        matches!(self, Self::Email | Self::Sms)
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// What a message is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Purpose {
    Otp,
    Notice,
}

/// How far a message got.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum State {
    Queued,
    Accepted,
    Delivered,
    Failed,
    #[serde(other)]
    Unknown,
}

impl State {
    pub fn parse(text: &str) -> Self {
        [Self::Queued, Self::Accepted, Self::Delivered, Self::Failed]
            .into_iter()
            .find(|state| state.name() == text)
            .unwrap_or(Self::Unknown)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Queued => "QUEUED",
            Self::Accepted => "ACCEPTED",
            Self::Delivered => "DELIVERED",
            Self::Failed => "FAILED",
            Self::Unknown => "UNKNOWN",
        }
    }
}

/// Whether a code goes to the channel that the user has now or to the one before a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Recipient {
    VoterChannel,
    PreviousChannel,
}

/// The setting [`sequent_common::names::setting::MESSAGE_COURIER`]: what a step sends its codes with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Courier {
    Sms,
    Email,
    #[default]
    Both,
    None,
    /// The channel of the user.
    Chosen,
}

impl Courier {
    /// Reads the setting. Without one it is [`Self::Both`]. None if nobody knows the value: a step refuses then.
    pub fn parse(text: Option<&str>) -> Option<Self> {
        let text = text.unwrap_or_default().trim();
        if text.is_empty() {
            return Some(Self::Both);
        }
        [Self::Sms, Self::Email, Self::Both, Self::None, Self::Chosen]
            .into_iter()
            .find(|courier| courier.name().eq_ignore_ascii_case(text))
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Sms => "SMS",
            Self::Email => "EMAIL",
            Self::Both => "BOTH",
            Self::None => "NONE",
            Self::Chosen => "CHOSEN",
        }
    }

    pub fn has_sms(self) -> bool {
        matches!(self, Self::Sms | Self::Both)
    }

    pub fn has_mail(self) -> bool {
        matches!(self, Self::Email | Self::Both)
    }

    /// The one that sends to a channel of this server.
    pub fn of(channel: Channel) -> Option<Self> {
        match channel {
            Channel::Email => Some(Self::Email),
            Channel::Sms => Some(Self::Sms),
            _ => None,
        }
    }
}

/// Why something was not sent, in words for the log and the events. Other parts of the platform look for some of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Reason {
    #[error("No contact channel")]
    NoContactChannel,
    #[error("Channel not offered for codes")]
    NotOfferedForCodes,
    #[error("Channel not offered for notices")]
    NotOfferedForNotices,
    #[error("No sender delivers the channel")]
    NoSender,
    #[error("A code step doesn't send to the voter's channel")]
    CodeStepMissesChannel,
    #[error("The SMS provider sends only codes")]
    OnlyCodes,
    #[error("Not sent: the voter is connected to another Messenger Page")]
    OtherPage,
    #[error("Messenger reconnect needs a signed-in password")]
    ReconnectNeedsPassword,
    #[error("The temporary password was sent but could not be set")]
    PasswordNotSet,
    #[error("The sign-in link is sent only by email")]
    LinkOnlyByMail,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_read_in_any_case() {
        let cases = [
            ("EMAIL", Some(Channel::Email)),
            (" sms\u{a0}", Some(Channel::Sms)),
            ("\u{3000}WhatsApp\n", Some(Channel::Whatsapp)),
            ("viber", Some(Channel::Viber)),
            ("Messenger", Some(Channel::Messenger)),
            ("", None),
            ("ſms", None),
            ("vıber", None),
            ("E-MAIL", None),
        ];
        for (text, expected) in cases {
            assert_eq!(Channel::parse(text), expected, "{text:?}");
        }
        assert_eq!(Channel::parse_list("SMS, email,,fax,sms"), [Channel::Sms, Channel::Email]);
        assert_eq!(Channel::list(&[Channel::Sms, Channel::Email]), "SMS,EMAIL");
        for channel in Channel::ORDER {
            assert_eq!(serde_json::to_value(channel).unwrap(), channel.name());
            assert_eq!(channel.label_key(), format!("messageChannel.{channel}"));
        }
    }

    #[test]
    fn a_courier_is_both_unless_it_says_something() {
        let cases = [
            (None, Some(Courier::Both)),
            (Some(""), Some(Courier::Both)),
            (Some("chosen"), Some(Courier::Chosen)),
            (Some("SMS"), Some(Courier::Sms)),
            (Some("NONE"), Some(Courier::None)),
            (Some("pigeon"), None),
        ];
        for (text, expected) in cases {
            assert_eq!(Courier::parse(text), expected, "{text:?}");
        }
    }

    #[test]
    fn a_state_that_nobody_knows_is_unknown() {
        for (text, expected) in [("QUEUED", State::Queued), ("FAILED", State::Failed), ("LOST", State::Unknown)] {
            assert_eq!(State::parse(text), expected);
            assert_eq!(serde_json::from_str::<State>(&format!("\"{text}\"")).unwrap(), expected);
        }
    }
}
