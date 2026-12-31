// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The settings of `message-otp-authenticator`. The required actions that send codes go by those of the realm too.

use ironkeep::{
    ik_core::{Realm, flow::Requirement},
    ik_login::Turn,
};
use std::time::Duration;

pub use sequent_messaging::Courier;

/// As flows name the step.
pub const STEP: &str = "message-otp-authenticator";
/// The attribute with the number for SMS, if the setting names no other.
pub const MOBILE_NUMBER: &str = "sequent.read-only.mobile-number";

/// The names of the settings. Realms have them, so none of them can change, not even the one with the typing error.
pub mod key {
    pub const COURIER: &str = "messageCourierAttribute";
    pub const LENGTH: &str = "length";
    pub const TTL: &str = "ttl";
    pub const SENDER: &str = "senderId";
    pub const PHONE: &str = "telUserAttribute";
    pub const DEFERRED: &str = "deferredUserAttribute";
    pub const AUTO_CREATE: &str = "autoCreateCredentialAttribute";
    pub const LINK: &str = "one-time-link";
    pub const RESEND: &str = "resendCoudActivationTimer";
    pub const TRIES: &str = "max-code-attempts";
    pub const DISCLOSURE: &str = "code-page-disclosure";
    pub const TEST_MODE: &str = "test-mode";
    pub const TEST_CODE: &str = "test-mode-code";
    pub const REUSE: &str = "max-receiver-reuse";
    pub const COUNTRIES: &str = "valid-country-codes";
    pub const PROGRESS: &str = "code-progress-policy";
}

/// What the page for the code tells about the account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disclosure {
    /// Where the code went.
    Named,
    /// Nothing, not even whether there is an account.
    Neutral,
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub courier: Courier,
    pub length: usize,
    pub ttl: Duration,
    pub sender: String,
    /// The attribute with the number, and in enrollments the note.
    pub phone: String,
    /// There is no user yet: the contacts are in the notes of the login.
    pub is_deferred: bool,
    /// Whoever has a contact counts as set up, without the credential.
    pub auto_create: bool,
    /// A link instead of a code.
    pub is_link: bool,
    pub resend_after: Duration,
    pub tries: i64,
    pub disclosure: Disclosure,
    /// A code that is as good as the one that was sent. For tests of whole installations only.
    pub test_code: Option<String>,
    /// So many accounts can have the same contact. None if there is no limit.
    pub reuse: Option<i64>,
    /// How numbers have to begin. Any beginning will do if there is none.
    pub countries: Vec<String>,
    /// The page says which of the codes of this login it asks for, if there is more than one.
    pub has_progress: bool,
}

impl Settings {
    /// Of the step whose turn it is.
    pub fn of(turn: &Turn) -> Self {
        Self::read(|name| turn.setting(name))
    }

    /// Of the first such step of the realm that is switched on, for what sends codes without being that step.
    pub fn of_realm(realm: &Realm) -> Self {
        let steps = realm.flows.iter().flat_map(|flow| &flow.executions);
        let mut steps = steps.filter(|step| step.authenticator.as_deref() == Some(STEP));
        let step = steps.find(|step| step.requirement != Requirement::Disabled);
        let config = step.and_then(|step| realm.authenticator_config(step.config.as_deref()?));
        Self::read(|name| config?.get(name).map(String::as_str).filter(|value| !value.is_empty()))
    }

    /// What is not there, or makes no sense, has the value that a new step gets.
    pub fn read<'a>(get: impl Fn(&str) -> Option<&'a str>) -> Self {
        let get = |name: &str| get(name).map(str::trim).filter(|value| !value.is_empty());
        let is_on = |name: &str| get(name).is_some_and(|value| value.eq_ignore_ascii_case("true"));
        let number = |name: &str, usual: u32, most: u32| {
            get(name).and_then(|text| text.parse::<u32>().ok()).unwrap_or(usual).min(most)
        };
        let is_deferred = is_on(key::DEFERRED);
        let is_named = get(key::DISCLOSURE).is_some_and(|value| value.eq_ignore_ascii_case("NAMED"));
        let tries = number(key::TRIES, 5, 1000);
        Self {
            courier: Courier::parse(get(key::COURIER)).unwrap_or_else(|| {
                tracing::error!(setting = key::COURIER, "a step sends no codes: nobody knows this way");
                Courier::None
            }),
            // Shorter ones could be guessed.
            length: number(key::LENGTH, 6, 32).max(4) as usize,
            ttl: Duration::from_secs(number(key::TTL, 300, 24 * 3600).into()),
            sender: get(key::SENDER).unwrap_or("Keycloak").to_owned(),
            phone: get(key::PHONE).unwrap_or(MOBILE_NUMBER).to_owned(),
            is_deferred,
            auto_create: is_on(key::AUTO_CREATE),
            is_link: is_on(key::LINK),
            resend_after: Duration::from_secs(number(key::RESEND, 60, 24 * 3600).into()),
            // None at all would lock everybody out.
            tries: if tries == 0 { 5 } else { tries.into() },
            // Who enrolls has typed the contact just now.
            disclosure: if is_deferred || is_named { Disclosure::Named } else { Disclosure::Neutral },
            // It has to be written down: what the console proposes is no code of a realm that has none.
            test_code: get(key::TEST_CODE).filter(|_| is_on(key::TEST_MODE)).map(str::to_owned),
            reuse: Some(number(key::REUSE, 1, u32::MAX)).filter(|most| *most > 0).map(Into::into),
            countries: get(key::COUNTRIES)
                .unwrap_or_default()
                .split("##")
                .flat_map(|part| part.split(','))
                .map(str::trim)
                .filter(|code| !code.is_empty())
                .map(str::to_owned)
                .collect(),
            has_progress: get(key::PROGRESS) == Some("SHOW"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(values: &[(&str, &'static str)]) -> Settings {
        Settings::read(|name| values.iter().find(|(known, _)| *known == name).map(|(_, value)| *value))
    }

    #[test]
    fn what_is_missing_has_its_usual_value() {
        let usual = with(&[]);
        assert_eq!((usual.courier, usual.length, usual.ttl.as_secs()), (Courier::Both, 6, 300));
        assert_eq!((usual.resend_after.as_secs(), usual.tries, usual.reuse), (60, 5, Some(1)));
        assert_eq!((usual.disclosure, usual.phone.as_str()), (Disclosure::Neutral, MOBILE_NUMBER));
        assert!(usual.test_code.is_none() && usual.countries.is_empty() && !usual.is_link && !usual.is_deferred);
        assert!(!usual.has_progress);
    }

    #[test]
    fn settings_mean_what_they_did() {
        for (text, courier) in [
            ("BOTH", Courier::Both),
            ("SMS", Courier::Sms),
            ("EMAIL", Courier::Email),
            ("CHOSEN", Courier::Chosen),
            ("NONE", Courier::None),
            ("PIGEON", Courier::None),
        ] {
            assert_eq!(with(&[(key::COURIER, text)]).courier, courier, "{text}");
        }
        for (text, disclosure) in [
            ("NAMED", Disclosure::Named),
            ("named", Disclosure::Named),
            ("NEUTRAL", Disclosure::Neutral),
            ("x", Disclosure::Neutral),
        ] {
            assert_eq!(with(&[(key::DISCLOSURE, text)]).disclosure, disclosure, "{text}");
        }
        for (text, is_shown) in [("SHOW", true), ("NONE", false), ("unknown", false)] {
            assert_eq!(with(&[(key::PROGRESS, text)]).has_progress, is_shown, "{text}");
        }
        assert_eq!(with(&[(key::DEFERRED, "true")]).disclosure, Disclosure::Named);
        assert_eq!(with(&[(key::REUSE, "0")]).reuse, None);
        assert_eq!(with(&[(key::COUNTRIES, "+34##+63")]).countries, ["+34", "+63"]);
        assert_eq!(with(&[(key::TEST_CODE, "111111")]).test_code, None, "only in test mode");
        assert_eq!(with(&[(key::TEST_MODE, "true"), (key::TEST_CODE, "111111")]).test_code.as_deref(), Some("111111"));
        assert_eq!(with(&[(key::TEST_MODE, "true")]).test_code, None);
    }

    #[test]
    fn an_empty_setting_is_none() {
        for empty in ["", " ", "\t"] {
            let names = [key::TEST_CODE, key::COURIER, key::PHONE, key::SENDER, key::COUNTRIES];
            let values = names.map(|name| (name, empty)).into_iter().chain([(key::TEST_MODE, "true")]);
            let read = with(&values.collect::<Vec<_>>());
            assert_eq!((read.test_code, read.courier, read.phone.as_str()), (None, Courier::Both, MOBILE_NUMBER));
            assert!(read.sender == "Keycloak" && read.countries.is_empty(), "{empty:?}");
        }
    }

    #[test]
    fn numbers_that_would_open_or_close_the_door_do_not_count() {
        let odd = with(&[(key::LENGTH, "1"), (key::TRIES, "0"), (key::TTL, "-5"), (key::RESEND, "soon")]);
        assert_eq!((odd.length, odd.tries, odd.ttl.as_secs(), odd.resend_after.as_secs()), (4, 5, 300, 60));
    }
}
