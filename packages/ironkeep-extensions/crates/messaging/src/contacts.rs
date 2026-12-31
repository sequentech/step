// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The contact that somebody has proven: how it gets into the account, who has it already, and what is one at all.

use crate::{
    channel::Channel,
    destination::normalize_number,
    voter::{Source, VoterChannel},
};
use ironkeep::{
    ik_core::{App, Realm, Result},
    ik_model::Map,
    ik_store::{Page, UserFilter, UserRow},
};
use regex::Regex;
use sequent_common::{
    Notes,
    moment::instant,
    names::{self, note, user},
};
use serde_json::json;
use std::{collections::BTreeSet, sync::LazyLock};

/// The value of the setting for the holders of a contact that stands for no limit.
const NO_LIMIT: usize = 0;
const DEFAULT_LIMIT: usize = 1;
/// More holders than this are not counted.
const MOST_HOLDERS: usize = 1000;

static CONTACT: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"\+[1-9][0-9]{6,14}|[^\s"'<>@]+@[^\s"'<>@]+\.[A-Za-z]{2,}"#).ok());

/// The version of the words that people agree to when they choose a messaging app.
pub fn consent_version(realm: &Realm) -> &str {
    realm.attribute(names::realm::CONSENT_VERSION).filter(|version| !version.trim().is_empty()).unwrap_or("1")
}

/// What the note [`note::VERIFIED_CONSENT`] says when somebody agreed to messages on this channel.
pub fn consent_value(version: &str, channel: Channel) -> String {
    format!("{version}:{channel}")
}

/// What somebody has proven in this login. `user` helps with a mail address that the notes do not repeat.
pub fn verified(notes: &impl Notes, user: Option<&UserRow>) -> Option<VoterChannel> {
    let channel = Channel::parse(&notes.text(note::VERIFIED_CHANNEL)?)?;
    if channel == Channel::Messenger {
        let (id, page) = (notes.filled(note::VERIFIED_MESSENGER_ID)?, notes.filled(note::VERIFIED_MESSENGER_PAGE)?);
        return Some(VoterChannel::messenger(id, page, Source::Recorded));
    }
    let of_user = || user?.email.clone().filter(|_| channel == Channel::Email);
    let destination = notes.filled(note::VERIFIED_DESTINATION).or_else(of_user)?;
    Some(VoterChannel::new(channel, destination, Source::Recorded))
}

/// Who asked for the consent, and for which words of theirs.
#[derive(Clone, Copy, Debug)]
pub struct Consent<'a> {
    pub organization: &'a str,
    pub version: &'a str,
    /// Millisecond since 1970.
    pub now: i64,
}

/// Writes what was proven into an account: this channel is the only one from now on. None if nothing was proven, and then
/// nothing changes.
pub fn persist(row: &mut UserRow, notes: &impl Notes, consent: Consent<'_>) -> Option<Channel> {
    let Some(proven) = verified(notes, Some(row)) else {
        if notes.text(note::VERIFIED_CHANNEL).is_some() {
            tracing::warn!("A verified channel has no verified destination, so nothing is saved");
        }
        return None;
    };
    let channel = proven.channel;
    let agreed = notes.text(note::VERIFIED_CONSENT) == Some(consent_value(consent.version, channel));
    let agreement = agreed.then(|| {
        json!({
            "at": instant(consent.now),
            "version": consent.version,
            "organization": consent.organization,
            "channel": channel,
        })
        .to_string()
    });
    let attributes = &mut row.attributes.0;
    save(attributes, &proven);
    set(attributes, user::MESSAGE_CONSENT, agreement);
    tracing::info!(%channel, agreed, "The channel of an account was saved");
    Some(channel)
}

/// Writes the id that an account of Messenger has at the new page of the election event. The consent stays.
pub fn reconnect_messenger(row: &mut UserRow, id: &str, page: &str) {
    save(&mut row.attributes.0, &VoterChannel::messenger(id, page, Source::Recorded));
}

fn save(attributes: &mut Map<Vec<String>>, to: &VoterChannel) {
    let of = |is_wanted: bool| is_wanted.then(|| to.destination.clone());
    let is_messenger = to.channel == Channel::Messenger;
    set(attributes, user::MESSAGE_CHANNEL, Some(to.channel.name().to_owned()));
    set(attributes, user::MESSAGE_NUMBER, of(to.channel.has_number()));
    set(attributes, user::MESSENGER_ID, of(is_messenger));
    set(attributes, user::MESSENGER_PAGE, to.page.clone().filter(|_| is_messenger));
    // What the first release wrote would count more.
    for old in [user::VERIFIED_CHANNELS, user::WHATSAPP_NUMBER, user::VIBER_NUMBER] {
        attributes.remove(old);
    }
}

fn set(attributes: &mut Map<Vec<String>>, name: &str, value: Option<String>) {
    match value {
        Some(value) => attributes.insert(name.to_owned(), vec![value]),
        None => attributes.remove(name),
    };
}

/// How many accounts may have the same contact: the setting [`names::setting::MAX_RECEIVER_REUSE`]. None if there is no
/// limit. What cannot be read is the strictest one.
pub fn limit(configured: Option<&str>) -> Option<usize> {
    let configured = configured.map(str::trim).filter(|text| !text.is_empty());
    let limit = configured.map_or(DEFAULT_LIMIT, |text| {
        text.parse().unwrap_or_else(|_| {
            tracing::warn!("The limit for accounts with the same contact is not a number, so it is {DEFAULT_LIMIT}");
            DEFAULT_LIMIT
        })
    });
    (limit != NO_LIMIT).then_some(limit)
}

/// The ids of the accounts that have a contact. `mobile` is the attribute with the number for SMS.
pub async fn holders(
    app: &App,
    realm: &Realm,
    channel: Channel,
    contact: &str,
    mobile: &str,
) -> Result<BTreeSet<String>> {
    let contact = if channel.has_number() { normalize_number(contact) } else { contact.trim().to_owned() };
    // The database could not even ask for a text with a zero in it.
    if contact.is_empty() || contact.contains('\0') {
        return Ok(BTreeSet::new());
    }
    let conn = app.store.get().await?;
    if channel == Channel::Email {
        let users = conn.users_by_emails(&realm.id, &[&contact.to_lowercase()]).await?;
        return Ok(users.into_iter().map(|user| user.id).collect());
    }
    let attributes: &[&str] = match channel {
        Channel::Messenger => &[user::MESSENGER_ID],
        _ => &[user::MESSAGE_NUMBER, mobile],
    };
    let mut holders = BTreeSet::new();
    for name in attributes.iter().filter(|name| !name.trim().is_empty()) {
        let filter = UserFilter { attributes: vec![((*name).to_owned(), contact.clone())], ..UserFilter::default() };
        let most = i64::try_from(MOST_HOLDERS).unwrap_or(i64::MAX);
        let users = conn.users(&realm.id, &filter, Page { first: 0, max: Some(most) }).await?;
        holders.extend(users.into_iter().map(|user| user.id));
    }
    Ok(holders)
}

/// Whether so many accounts have a contact that no other one may have it.
pub async fn is_at_limit(
    app: &App,
    realm: &Realm,
    channel: Channel,
    contact: &str,
    mobile: &str,
    configured: Option<&str>,
) -> Result<bool> {
    let Some(limit) = limit(configured) else { return Ok(false) };
    Ok(holders(app, realm, channel, contact, mobile).await?.len() >= limit)
}

/// Whether something says how to reach a person, by its name or by what it looks like. It must not get into events then.
pub fn is_contact(name: &str, value: &str) -> bool {
    let lower = name.to_lowercase();
    let is_name = user::CONTACTS.contains(&name)
        || lower == "email"
        || lower.ends_with(".email")
        || ["mobile", "phone", "whatsapp", "viber", "messenger"].iter().any(|part| lower.contains(part));
    // Without the pattern everything is one.
    is_name || CONTACT.as_ref().is_none_or(|pattern| pattern.is_match(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contacts_are_known_by_name_or_look() {
        let cases = [
            ("email", "", true),
            ("profile.EMAIL", "", true),
            ("sequent.read-only.message-consent", "{}", true),
            ("homePhone", "none", true),
            ("country", "Spain", false),
            ("note", "call +34600111222", true),
            ("note", "write to voter@example.org.", true),
            ("note", "1 + 1 @ 3", false),
            ("emails", "", false),
        ];
        for (name, value, expected) in cases {
            assert_eq!(is_contact(name, value), expected, "{name} {value}");
        }
    }

    #[test]
    fn the_limit_is_one_unless_it_is_a_number() {
        let cases = [
            (None, Some(1)),
            (Some(" "), Some(1)),
            (Some("3"), Some(3)),
            (Some("0"), None),
            (Some("-1"), Some(1)),
            (Some("many"), Some(1)),
        ];
        for (text, expected) in cases {
            assert_eq!(limit(text), expected, "{text:?}");
        }
    }
}
