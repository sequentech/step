// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The sender that brings messages to the channels which this server does not know: another part of the platform, or none.

use crate::{
    channel::{Channel, Purpose, Reason, Recipient, State},
    harvest::Harvest,
};
use ironkeep::ik_core::{App, Realm};
use sequent_common::names;
use serde::{Deserialize, Serialize};

/// Whether a realm may use another sender than this server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Policy {
    #[default]
    HarvestWhenConfigured,
    /// Nothing is ever given to another sender.
    KeycloakOnly,
}

impl Policy {
    /// Reads a policy. None if there is none. What nobody knows sends nothing elsewhere.
    pub fn parse(text: Option<&str>) -> Option<Self> {
        let text = text?.trim();
        if text.is_empty() {
            return None;
        }
        if text.eq_ignore_ascii_case("HARVEST_WHEN_CONFIGURED") {
            return Some(Self::HarvestWhenConfigured);
        }
        if !text.eq_ignore_ascii_case("KEYCLOAK_ONLY") {
            tracing::warn!("The policy for senders is not known, so messages stay with this server");
        }
        Some(Self::KeycloakOnly)
    }
}

/// Who sends the messages of a realm for the channels that it knows. This server sends the others.
#[derive(Clone, Copy, Debug)]
pub enum Sender<'a> {
    /// Nobody else.
    None,
    Harvest(&'a Harvest),
}

impl<'a> Sender<'a> {
    /// The one for a realm: either the realm or the whole server can say that there is no other sender.
    pub fn choose(harvest: Option<&'a Harvest>, server: Policy, realm: &Realm) -> Self {
        let own = Policy::parse(realm.attribute(names::realm::SENDER_POLICY)).unwrap_or_default();
        match harvest {
            Some(harvest) if server != Policy::KeycloakOnly && own != Policy::KeycloakOnly => Self::Harvest(harvest),
            _ => Self::None,
        }
    }

    pub fn channels(self) -> &'a [Channel] {
        match self {
            Self::None => &[],
            Self::Harvest(harvest) => harvest.channels(),
        }
    }

    pub fn delivers(self, channel: Channel) -> bool {
        self.channels().contains(&channel)
    }

    /// Whether a message gets to this channel at all, through this sender or from this server.
    pub fn is_deliverable(self, channel: Channel) -> bool {
        channel.is_ours() || self.delivers(channel)
    }

    /// Gives a message away. A failure is part of the answer.
    pub async fn send(self, app: &App, message: &Message<'_>) -> Receipt {
        match self {
            Self::None => Receipt::failed("unsupported-channel"),
            Self::Harvest(harvest) => harvest.send(app, message).await,
        }
    }

    /// Asks for a link that opens a chat of Messenger, in which the user gets the code.
    pub async fn create_link(self, app: &App, wish: &LinkWish<'_>) -> Result<Link, NoLink> {
        self.harvest()?.create_link(app, wish).await
    }

    pub async fn link_status(self, app: &App, link: &LinkRef<'_>) -> Result<LinkStatus, NoLink> {
        self.harvest()?.link_status(app, link).await
    }

    /// Says that the code of the link was right. The answer has the account that it went to.
    pub async fn confirm_link(self, app: &App, link: &LinkRef<'_>) -> Result<LinkStatus, NoLink> {
        self.harvest()?.confirm_link(app, link).await
    }

    fn harvest(self) -> Result<&'a Harvest, NoLink> {
        match self {
            Self::None => Err(NoLink::NoSender),
            Self::Harvest(harvest) => Ok(harvest),
        }
    }
}

/// Why there is no link of Messenger, or no news of one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoLink {
    #[error("{}", Reason::NoSender)]
    NoSender,
    #[error("the sender does not answer")]
    NoAnswer,
    #[error("the sender answers with status {0}")]
    Refused(u16),
    #[error("the answer of the sender cannot be read")]
    Unreadable,
}

/// A message for somebody. Its names are those of the interface between the parts of the platform.
#[derive(Clone, Copy, Serialize)]
pub struct Message<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub election_event_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voter_id: Option<&'a str>,
    /// None if nobody knows one: the sender writes down that the notice reached nobody.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<Channel>,
    pub purpose: Purpose,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination: Option<&'a str>,
    pub language: &'a str,
    pub content: &'a Content,
    /// The same message with the same key is sent once.
    pub logical_key: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<&'a str>,
    pub template_key: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub election_ids: Option<&'a [String]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recipient: Option<Recipient>,
}

/// What a message says, in each form that a channel may want.
#[derive(Clone, Default, Serialize)]
pub struct Content {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
    pub template_parameters: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// What became of a message.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Receipt {
    pub message_id: Option<String>,
    #[serde(default = "unknown")]
    pub state: State,
    pub reason: Option<String>,
}

fn unknown() -> State {
    State::Unknown
}

impl Receipt {
    pub fn new(state: State, reason: impl Into<String>) -> Self {
        Self { message_id: None, state, reason: Some(reason.into()) }
    }

    pub fn failed(reason: impl Into<String>) -> Self {
        Self::new(State::Failed, reason)
    }
}

/// What a link of Messenger should do.
#[derive(Clone, Copy, Serialize)]
pub struct LinkWish<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub election_event_id: Option<&'a str>,
    /// Stands for the login, without telling its key.
    pub auth_session: &'a str,
    pub challenge: &'a str,
    pub code: &'a str,
    pub language: &'a str,
    pub content: &'a Content,
    pub expires_at: &'a str,
    /// The only account that may open it, and the page that knows it by this id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_recipient: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_page: Option<&'a str>,
}

/// A link that was made before.
#[derive(Clone, Copy, Serialize)]
pub struct LinkRef<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<&'a str>,
    pub reference: &'a str,
    pub auth_session: &'a str,
    pub challenge: &'a str,
}

#[derive(Clone, Deserialize)]
pub struct Link {
    pub reference: String,
    pub link: String,
    pub link_word: Option<String>,
    pub expires_at: Option<String>,
    pub page_id: Option<String>,
}

#[derive(Clone, Deserialize)]
pub struct LinkStatus {
    #[serde(default)]
    pub state: LinkState,
    /// The account that opened it.
    pub page_scoped_id: Option<String>,
    pub page_id: Option<String>,
}

/// How far somebody got with a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(from = "String", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LinkState {
    Pending,
    CodeSent,
    Confirmed,
    /// Also what nobody knows: it cannot be used.
    #[default]
    Expired,
    Replaced,
}

impl LinkState {
    pub fn parse(text: &str) -> Self {
        [Self::Pending, Self::CodeSent, Self::Confirmed, Self::Replaced]
            .into_iter()
            .find(|state| state.name() == text)
            .unwrap_or_default()
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::CodeSent => "CODE_SENT",
            Self::Confirmed => "CONFIRMED",
            Self::Expired => "EXPIRED",
            Self::Replaced => "REPLACED",
        }
    }
}

impl From<String> for LinkState {
    fn from(text: String) -> Self {
        Self::parse(&text)
    }
}

/// Everything here is about one person, so that logs get only what kind of thing it is.
macro_rules! redacted {
    ($($name:ident $(<$life:lifetime>)?),*) => {$(
        impl std::fmt::Debug for $name $(<$life>)? {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(concat!(stringify!($name), "(***)"))
            }
        }
    )*};
}
redacted!(Content, Link, LinkStatus, Message<'_>, LinkWish<'_>, LinkRef<'_>);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_policy_that_nobody_knows_sends_nothing_elsewhere() {
        let cases = [
            (None, None),
            (Some(" "), None),
            (Some("harvest_when_configured"), Some(Policy::HarvestWhenConfigured)),
            (Some("KEYCLOAK_ONLY"), Some(Policy::KeycloakOnly)),
            (Some("harvest"), Some(Policy::KeycloakOnly)),
        ];
        for (text, expected) in cases {
            assert_eq!(Policy::parse(text), expected, "{text:?}");
        }
    }

    #[test]
    fn answers_may_have_more_or_less_than_expected() {
        let receipt: Receipt = serde_json::from_str(r#"{"state": "ACCEPTED", "message_id": "7", "more": 1}"#).unwrap();
        assert_eq!(receipt, Receipt { message_id: Some("7".to_owned()), state: State::Accepted, reason: None });
        assert_eq!(serde_json::from_str::<Receipt>("{}").unwrap().state, State::Unknown);
        let status: LinkStatus = serde_json::from_str(r#"{"state": "MELTED"}"#).unwrap();
        assert_eq!(status.state, LinkState::Expired);
        assert_eq!(serde_json::from_str::<LinkStatus>(r#"{"state": "CODE_SENT"}"#).unwrap().state, LinkState::CodeSent);
    }

    #[test]
    fn nothing_personal_is_logged() {
        let content = Content { text: "Your code is 123456".to_owned(), ..Content::default() };
        assert_eq!(format!("{content:?}"), "Content(***)");
    }
}
