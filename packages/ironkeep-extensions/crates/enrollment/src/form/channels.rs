// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Over which channel somebody wants to get codes, which the form can ask. The choice goes together with a consent.

use super::entered::{CHANNEL, CONSENT, SECOND_FACTOR, VIBER, WHATSAPP};
use ironkeep::{ik_core::Realm, ik_web::Params};
use sequent_messaging::{
    Channel, Offer,
    offer::{Unknown, for_codes},
};

/// What the form asks about codes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Policy {
    #[default]
    Nothing,
    Codes,
    /// Codes, or an app that makes them for those who choose mail.
    CodesOrApp,
}

impl Policy {
    /// Unknown words ask for nothing.
    pub fn parse(setting: Option<&str>) -> Self {
        match setting.map(str::trim) {
            Some("OTP_CHANNELS") => Self::Codes,
            Some("OTP_CHANNELS_AND_AUTHENTICATOR_APP") => Self::CodesOrApp,
            _ => Self::Nothing,
        }
    }

    pub fn asks(self) -> bool {
        self != Self::Nothing
    }

    /// The second factors that people can choose, by name.
    pub fn factors(self) -> &'static [&'static str] {
        match self {
            Self::Nothing => &[],
            Self::Codes => &[MESSAGE_CODE],
            Self::CodesOrApp => &[MESSAGE_CODE, APP],
        }
    }
}

const MESSAGE_CODE: &str = "MESSAGE_CODE";
pub const APP: &str = "AUTHENTICATOR_APP";
const CONSENT_VERSION: &str = "sequent.message-consent-version";
/// The field with the number for SMS.
pub const MOBILE: &str = "sequent.read-only.mobile-number";

/// The channels for the voters of a post. One that the offer does not know gets only what all of them have.
pub fn offered(realm: &Realm, post: Option<&str>) -> Vec<Channel> {
    let post = post.map(str::trim).filter(|post| !post.is_empty()).map(str::to_owned);
    for_codes(Offer::of(realm).as_ref(), &post, Unknown::CommonChannels)
}

/// The version of the consent that counts today.
pub fn consent_version(realm: &Realm) -> &str {
    realm.attribute(CONSENT_VERSION).map(str::trim).filter(|version| !version.is_empty()).unwrap_or("1")
}

/// What the field of the consent has if somebody has agreed: for one version, and for one channel only.
pub fn consent(version: &str, channel: Channel) -> String {
    format!("{version}:{channel}")
}

/// The consent in an answer, if it is about the channel in it.
pub fn given_consent(typed: &Params, version: &str) -> Option<String> {
    let consent = consent(version, Channel::parse(typed.get(CHANNEL)?)?);
    // Without scripts all of them are there, and somebody may tick more than one.
    typed.all(CONSENT).any(|given| given == consent).then_some(consent)
}

/// What is wrong with a choice: the fields, and the keys of the texts about them.
pub fn check(policy: Policy, offered: &[Channel], version: &str, typed: &Params) -> Vec<(&'static str, &'static str)> {
    let Some(channel) = typed.get(CHANNEL).and_then(Channel::parse) else {
        return vec![(CHANNEL, "messaging.channelChoice.required")];
    };
    let given = |name: &str| typed.get(name).map(str::trim).filter(|text| !text.is_empty());
    let factor = given(SECOND_FACTOR).unwrap_or(MESSAGE_CODE);
    let is_offered = policy.factors().contains(&factor) && (factor != APP || channel == Channel::Email);
    if !offered.contains(&channel) || !is_offered {
        return vec![(CHANNEL, "messaging.channelChoice.notAvailable")];
    }
    let number = match channel {
        Channel::Sms => Some(MOBILE),
        Channel::Whatsapp => Some(WHATSAPP),
        Channel::Viber => Some(VIBER),
        Channel::Email | Channel::Messenger => None,
    };
    let mut wrong = Vec::new();
    if let Some(field) = number
        && !given(field).is_some_and(sequent_messaging::destination::is_number)
    {
        wrong.push((field, "messaging.number.invalid"));
    }
    if channel == Channel::Email && given("email").is_none() {
        wrong.push(("email", "missingEmailMessage"));
    }
    if given_consent(typed, version).is_none() {
        wrong.push((CONSENT, "messaging.consent.required"));
    }
    wrong
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOT_AVAILABLE: (&str, &str) = (CHANNEL, "messaging.channelChoice.notAvailable");
    const NO_CONSENT: (&str, &str) = (CONSENT, "messaging.consent.required");
    const NO_NUMBER: &str = "messaging.number.invalid";

    #[test]
    fn a_choice_needs_an_offer_an_address_and_a_consent() {
        use Policy::{Codes, CodesOrApp};
        let offered = [Channel::Whatsapp, Channel::Sms, Channel::Email];
        let (channel, consent, factor) =
            ("sequent.otp-channel=", "&sequent.message-consent=", "&sequent.second-factor=");
        let mail = format!("{channel}EMAIL&email=a%40example.org{consent}2:EMAIL");
        let cases = [
            (Codes, String::new(), vec![(CHANNEL, "messaging.channelChoice.required")]),
            (Codes, format!("{channel}FAX"), vec![(CHANNEL, "messaging.channelChoice.required")]),
            (Codes, format!("{channel}VIBER"), vec![NOT_AVAILABLE]),
            (Codes, mail.clone(), vec![]),
            (Codes, format!("{mail}{factor}MESSAGE_CODE"), vec![]),
            (Codes, format!("{mail}{factor}AUTHENTICATOR_APP"), vec![NOT_AVAILABLE]),
            (Codes, format!("{mail}{factor}OTHER"), vec![NOT_AVAILABLE]),
            (CodesOrApp, format!("{mail}{factor}AUTHENTICATOR_APP"), vec![]),
            (CodesOrApp, format!("{channel}SMS{factor}AUTHENTICATOR_APP"), vec![NOT_AVAILABLE]),
            (Codes, format!("{channel}EMAIL&email=+{consent}2:EMAIL"), vec![("email", "missingEmailMessage")]),
            // The consent is for one version and one channel.
            (Codes, format!("{channel}EMAIL&email=a%40example.org{consent}1:EMAIL"), vec![NO_CONSENT]),
            (Codes, format!("{channel}EMAIL&email=a%40example.org{consent}2:SMS"), vec![NO_CONSENT]),
            (Codes, format!("{channel}EMAIL&email=a%40example.org{consent}2:SMS{consent}2:EMAIL"), vec![]),
            (Codes, format!("{channel}SMS&{MOBILE}=%2B34600000000{consent}2:SMS"), vec![]),
            (Codes, format!("{channel}SMS&{MOBILE}=600000000{consent}2:SMS"), vec![(MOBILE, NO_NUMBER)]),
            (Codes, format!("{channel}WHATSAPP&{MOBILE}=%2B34600000000"), vec![(WHATSAPP, NO_NUMBER), NO_CONSENT]),
        ];
        for (policy, typed, wrong) in cases {
            assert_eq!(check(policy, &offered, "2", &Params::parse(&typed).unwrap()), wrong, "{typed}");
        }
    }

    #[test]
    fn unknown_policies_ask_for_nothing() {
        for (setting, policy) in [
            (None, Policy::Nothing),
            (Some("NONE"), Policy::Nothing),
            (Some("other"), Policy::Nothing),
            (Some("OTP_CHANNELS"), Policy::Codes),
            (Some(" OTP_CHANNELS_AND_AUTHENTICATOR_APP "), Policy::CodesOrApp),
        ] {
            assert_eq!(Policy::parse(setting), policy);
        }
    }
}
