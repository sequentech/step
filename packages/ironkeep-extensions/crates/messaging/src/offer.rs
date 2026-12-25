// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Which channels an election event offers. The platform publishes it as an attribute of the realm.

use crate::channel::{Channel, Purpose};
use ironkeep::ik_core::Realm;
use sequent_common::names;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

const VERSION: i64 = 1;
/// What realms offer for codes that say nothing about channels.
const WITHOUT_OFFER: [Channel; 2] = [Channel::Email, Channel::Sms];

/// The offer of an election event.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Offer {
    channels: BTreeMap<Channel, Entry>,
    /// The channels of the elections that do not offer all, by id.
    elections: HashMap<String, BTreeSet<Channel>>,
    /// The ids of the elections that have a name, by it.
    names: HashMap<String, BTreeSet<String>>,
    page: Option<MessengerPage>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Entry {
    purposes: Vec<Purpose>,
    sender: Option<String>,
}

/// The page of Messenger that writes to people.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessengerPage {
    pub id: String,
    pub username: Option<String>,
    name: Option<String>,
}

impl MessengerPage {
    /// What people call it.
    pub fn display_name(&self) -> &str {
        self.name.as_deref().or(self.username.as_deref()).unwrap_or(&self.id)
    }
}

/// What to do with an election that the offer does not know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    /// It gets only what all elections with limits offer.
    CommonChannels,
    /// It has no limits.
    EveryChannel,
}

impl Offer {
    /// The offer of a realm. None if it has none, or one that this version cannot read.
    pub fn of(realm: &Realm) -> Option<Self> {
        Self::parse(realm.attribute(names::realm::MESSAGING)?)
    }

    pub fn parse(text: &str) -> Option<Self> {
        if text.trim().is_empty() {
            return None;
        }
        let Ok(root) = serde_json::from_str::<Value>(text) else {
            tracing::warn!("The channels of a realm are not JSON, so it offers none of them");
            return None;
        };
        if root.get("version").and_then(Value::as_i64) != Some(VERSION) {
            tracing::warn!("The channels of a realm are in a version that is not known");
            return None;
        }
        let mut offer = Self::default();
        for node in list(root.get("channels")) {
            offer.add(node);
        }
        offer.elections = members(root.get("election_channels"))
            .map(|(id, allowed)| (id.clone(), list(Some(allowed)).filter_map(channel).collect()))
            .collect();
        for id in offer.elections.keys() {
            offer.names.entry(key(id)).or_default().insert(id.clone());
        }
        for (id, labels) in members(root.get("election_labels")) {
            let labels = list(Some(labels)).filter_map(|label| text_of(Some(label)));
            for name in labels.chain([id.as_str()]) {
                offer.names.entry(key(name)).or_default().insert(id.clone());
            }
        }
        Some(offer)
    }

    /// The first entry of a channel wins.
    fn add(&mut self, node: &Value) {
        let Some(channel) = node.get("channel").and_then(channel) else { return };
        if self.channels.contains_key(&channel) {
            return;
        }
        let purposes = list(node.get("purposes")).filter_map(|purpose| serde_json::from_value(purpose.clone()).ok());
        let sender = text_of(node.get("sender_label")).map(str::to_owned);
        self.channels.insert(channel, Entry { purposes: purposes.collect(), sender });
        let page = node.get("messenger_page").filter(|_| channel == Channel::Messenger);
        let part = |name| page.and_then(|page| text_of(page.get(name))).map(str::to_owned);
        if let Some(id) = part("page_id") {
            self.page = Some(MessengerPage { id, username: part("username"), name: part("name") });
        }
    }

    /// The channels for somebody who votes in these elections: each one that any of them offers. Without elections it is
    /// what all of them offer.
    pub fn channels_for<'a>(
        &self,
        purpose: Purpose,
        elections: impl IntoIterator<Item = &'a String>,
        unknown: Unknown,
    ) -> Vec<Channel> {
        let elections: Vec<&String> = elections.into_iter().collect();
        let is_offered = |channel: &Channel| {
            if elections.is_empty() {
                return self.is_common(*channel);
            }
            elections.iter().any(|election| self.offers(*channel, election, unknown))
        };
        self.with_purpose(purpose).into_iter().filter(is_offered).collect()
    }

    /// All channels for this purpose, whatever the elections say.
    pub fn with_purpose(&self, purpose: Purpose) -> Vec<Channel> {
        let has_purpose = |channel: &Channel| self.channels.get(channel).is_some_and(|e| e.purposes.contains(&purpose));
        Channel::ORDER.into_iter().filter(has_purpose).collect()
    }

    fn is_common(&self, channel: Channel) -> bool {
        self.elections.values().all(|allowed| allowed.contains(&channel))
    }

    /// Several elections can share a name. Then all of them must offer the channel.
    fn offers(&self, channel: Channel, election: &str, unknown: Unknown) -> bool {
        match self.names.get(&key(election)) {
            Some(ids) => ids.iter().all(|id| self.elections.get(id).is_none_or(|allowed| allowed.contains(&channel))),
            None => unknown == Unknown::EveryChannel || self.is_common(channel),
        }
    }

    /// The name that people see as the sender.
    pub fn sender(&self, channel: Channel) -> Option<&str> {
        self.channels.get(&channel)?.sender.as_deref()
    }

    pub fn messenger_page(&self) -> Option<&MessengerPage> {
        self.page.as_ref()
    }
}

/// The channels for codes. A realm without an offer has mail and SMS.
pub fn for_codes<'a>(
    offer: Option<&Offer>,
    elections: impl IntoIterator<Item = &'a String>,
    unknown: Unknown,
) -> Vec<Channel> {
    match offer {
        Some(offer) => offer.channels_for(Purpose::Otp, elections, unknown),
        None => WITHOUT_OFFER.to_vec(),
    }
}

fn key(name: &str) -> String {
    name.trim().to_lowercase()
}

fn channel(node: &Value) -> Option<Channel> {
    Channel::parse(node.as_str()?)
}

fn text_of(node: Option<&Value>) -> Option<&str> {
    node?.as_str().filter(|text| !text.trim().is_empty())
}

fn list(node: Option<&Value>) -> impl Iterator<Item = &Value> {
    node.and_then(Value::as_array).into_iter().flatten()
}

fn members(node: Option<&Value>) -> impl Iterator<Item = (&String, &Value)> {
    node.and_then(Value::as_object).into_iter().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVENT: &str = r#"{"version": 1,
        "channels": [
            {"channel": "EMAIL", "purposes": ["OTP", "NOTICE"], "sender_label": "Office"},
            {"channel": "SMS", "purposes": ["OTP"], "sender_label": " "},
            {"channel": "WHATSAPP", "purposes": ["OTP", "PARTY"]},
            {"channel": "MESSENGER", "purposes": ["NOTICE"],
             "messenger_page": {"page_id": "77", "username": "office", "name": ""}},
            {"channel": "SMS", "purposes": ["NOTICE"], "sender_label": "Second"},
            {"channel": "FAX", "purposes": ["OTP"]}],
        "election_channels": {"e1": ["EMAIL", "sms"], "e2": ["EMAIL", "WHATSAPP"]},
        "election_labels": {"e1": ["North", "Shared"], "e2": ["South", "Shared"], "e3": ["Free"]}}"#;

    #[test]
    fn elections_limit_the_channels() {
        use Channel::*;
        let offer = Offer::parse(EVENT).unwrap();
        let cases: [(&[&str], Unknown, &[Channel]); 9] = [
            (&[], Unknown::EveryChannel, &[Email]),
            (&["e1"], Unknown::EveryChannel, &[Sms, Email]),
            (&["e2"], Unknown::EveryChannel, &[Whatsapp, Email]),
            (&["e1", "e2"], Unknown::EveryChannel, &[Whatsapp, Sms, Email]),
            (&[" north "], Unknown::EveryChannel, &[Sms, Email]),
            (&["Shared"], Unknown::EveryChannel, &[Email]),
            (&["free"], Unknown::CommonChannels, &[Whatsapp, Sms, Email]),
            (&["elsewhere"], Unknown::EveryChannel, &[Whatsapp, Sms, Email]),
            (&["elsewhere"], Unknown::CommonChannels, &[Email]),
        ];
        for (elections, unknown, expected) in cases {
            let elections: Vec<String> = elections.iter().map(|&election| election.to_owned()).collect();
            let found = offer.channels_for(Purpose::Otp, &elections, unknown);
            assert_eq!(found, expected, "{elections:?} {unknown:?}");
        }
        assert_eq!(offer.with_purpose(Purpose::Notice), [Messenger, Email]);
        assert_eq!((offer.sender(Email), offer.sender(Sms), offer.sender(Viber)), (Some("Office"), None, None));
        assert_eq!(offer.messenger_page().unwrap().display_name(), "office");
    }

    #[test]
    fn what_cannot_be_read_is_no_offer() {
        for text in ["", " ", "{", "[]", r#"{"version": 2, "channels": []}"#, r#"{"channels": []}"#] {
            assert_eq!(Offer::parse(text), None, "{text}");
        }
        assert_eq!(for_codes(None, &[], Unknown::EveryChannel), [Channel::Email, Channel::Sms]);
        let empty = Offer::parse(r#"{"version": 1, "channels": "SMS", "election_channels": []}"#).unwrap();
        assert!(for_codes(Some(&empty), &[], Unknown::EveryChannel).is_empty());
    }
}
