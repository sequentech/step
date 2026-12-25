// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Which channel a code goes to, and why it goes to none.

use crate::{
    channel::{Channel, Courier, Reason},
    offer::{Offer, Unknown, for_codes},
    sender::Sender,
    voter::{Source, VoterChannel, elections, shape},
};
use ironkeep::{ik_core::Realm, ik_store::UserRow};
use sequent_common::{
    Notes,
    names::{field, note},
};

/// Why somebody gets no code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NoContact,
    NotOffered,
    NotDelivered,
}

impl Refusal {
    /// The key of the text for people.
    pub fn text_key(self) -> &'static str {
        match self {
            Self::NoContact => "messageOtp.auth.noChannel",
            Self::NotOffered => "messageOtp.auth.channelNotOffered",
            Self::NotDelivered => "messageOtp.auth.channelUnavailable",
        }
    }

    /// The same for the log and the events.
    pub fn reason(self) -> Reason {
        match self {
            Self::NoContact => Reason::NoContactChannel,
            Self::NotOffered => Reason::NotOfferedForCodes,
            Self::NotDelivered => Reason::NoSender,
        }
    }
}

/// The channel for a user who signs in.
pub fn for_sign_in(realm: &Realm, sender: Sender<'_>, user: Option<&UserRow>) -> Result<VoterChannel, Refusal> {
    let user = user.ok_or(Refusal::NoContact)?;
    let channel = VoterChannel::of(user).ok_or(Refusal::NoContact)?;
    if !sender.is_deliverable(channel.channel) {
        return Err(Refusal::NotDelivered);
    }
    let offered = for_codes(Offer::of(realm).as_ref(), &elections(user), Unknown::EveryChannel);
    if offered.contains(&channel.channel) { Ok(channel) } else { Err(Refusal::NotOffered) }
}

/// The channel for somebody who enrolls: what the form says, if the form offered it. `mobile` is the note with the number
/// for SMS.
pub fn for_enrollment(
    realm: &Realm,
    sender: Sender<'_>,
    notes: &impl Notes,
    mobile: &str,
) -> Result<VoterChannel, Refusal> {
    let page = || Offer::of(realm).and_then(|offer| Some(offer.messenger_page()?.id.clone()));
    enrollment(sender, notes, mobile, page)
}

fn enrollment(
    sender: Sender<'_>,
    notes: &impl Notes,
    mobile: &str,
    page: impl Fn() -> Option<String>,
) -> Result<VoterChannel, Refusal> {
    let Some(channel) = notes.text(field::OTP_CHANNEL).as_deref().and_then(Channel::parse) else {
        let mail = notes.filled(note::EMAIL).map(|mail| (Channel::Email, mail));
        let (channel, destination) =
            mail.or_else(|| Some((Channel::Sms, notes.filled(mobile)?))).ok_or(Refusal::NoContact)?;
        return Ok(VoterChannel::new(channel, destination, Source::Legacy));
    };
    if !sender.is_deliverable(channel) {
        return Err(Refusal::NotDelivered);
    }
    let offered = notes.text(note::OFFERED_CHANNELS).unwrap_or_default();
    if !Channel::parse_list(&offered).contains(&channel) {
        return Err(Refusal::NotOffered);
    }
    let name = match channel {
        // Nobody is connected yet: the link of the code does that.
        Channel::Messenger => {
            return Ok(VoterChannel { page: page(), ..VoterChannel::new(channel, "", Source::Recorded) });
        }
        Channel::Email => note::EMAIL,
        Channel::Sms => mobile,
        Channel::Whatsapp => field::WHATSAPP_NUMBER,
        Channel::Viber => field::VIBER_NUMBER,
    };
    let destination = notes.filled(name).ok_or(Refusal::NoContact)?;
    Ok(VoterChannel::new(channel, destination, Source::Recorded))
}

/// The courier of a step for this user. An account that says which channel it has gets codes only there, whatever the step
/// says. `user` is none for somebody who enrolls.
pub fn courier_for(configured: Courier, user: Option<&UserRow>) -> Courier {
    match (configured, user) {
        (Courier::Chosen | Courier::None, _) | (_, None) => configured,
        (_, Some(user)) if shape(&user.attributes.0) == Source::Legacy => configured,
        _ => Courier::Chosen,
    }
}

/// The page of Messenger that the election event has now, if the account knows another one. Its id there says nothing to
/// the new page, so nothing gets to the user until they connect again.
pub fn page_change(realm: &Realm, channel: &VoterChannel) -> Option<String> {
    let is_connected = channel.channel == Channel::Messenger && !channel.destination.trim().is_empty();
    let known = channel.page.as_ref().filter(|_| is_connected)?;
    let now = Offer::of(realm)?.messenger_page()?.id.clone();
    (now != *known).then_some(now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironkeep::ik_model::Map;

    #[test]
    fn an_enrollment_gets_the_code_where_the_form_says() {
        use Channel::*;
        let mail = "email=v@example.org";
        let cases = [
            ("", Err(Refusal::NoContact)),
            (mail, Ok((Email, "v@example.org", Source::Legacy))),
            ("mobile=+34", Ok((Sms, "+34", Source::Legacy))),
            ("email= ;mobile= +34 ", Ok((Sms, "+34", Source::Legacy))),
            ("sequent.otp-channel=SMS;mobile=+34", Err(Refusal::NotOffered)),
            ("sequent.otp-channel=SMS;sequent.offered-otp-channels=EMAIL;mobile=+34", Err(Refusal::NotOffered)),
            (
                "sequent.otp-channel=sms;sequent.offered-otp-channels=EMAIL,SMS;mobile=+34",
                Ok((Sms, "+34", Source::Recorded)),
            ),
            ("sequent.otp-channel=EMAIL;sequent.offered-otp-channels=EMAIL;mobile=+34", Err(Refusal::NoContact)),
            // Nobody sends to messaging apps here.
            (
                "sequent.otp-channel=WHATSAPP;sequent.offered-otp-channels=WHATSAPP;sequent.whatsapp-number=+1",
                Err(Refusal::NotDelivered),
            ),
        ];
        for (text, expected) in cases {
            let pairs = text.split(';').filter_map(|pair| pair.split_once('='));
            let notes: Map<String> = pairs.map(|(name, value)| (name.to_owned(), value.to_owned())).collect();
            let found = enrollment(Sender::None, &notes, "mobile", || None);
            let found = found.as_ref().map(|found| (found.channel, found.destination.as_str(), found.source));
            assert_eq!(found.map_err(|refusal| *refusal), expected, "{text}");
        }
    }
}
