// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The app for codes that voters can choose in the form as their second factor. They set it up once the code that went to
//! their address has proven it, and before the application goes out: with it goes what a later login needs. The voter of
//! the census gets the app when the application is accepted.

use super::{
    application::{NewCredential, SecondFactor},
    note, typed,
};
use ik_core::{Error, Result, settings::OtpPolicy, setup::new_otp_secret};
use ik_crypto::{
    Secret,
    encoding::base32,
    otp::{otpauth_uri, verify_hotp, verify_totp},
};
use ik_login::{Button, Field, FieldKind, Kind, Page, Turn, qr};
use ik_web::Params;
use ironkeep::{ik_core, ik_crypto, ik_login, ik_web};
use sequent_common::names::note::{VERIFIED_CHANNEL, VERIFIED_DESTINATION};
use sequent_messaging::Channel;
use serde_json::json;

/// The field with the code that the app shows.
const CODE: &str = "totp";
/// The apps that the page names. Any other one does as well.
const APPS: [&str; 2] = ["totpAppGoogleName", "totpAppMicrosoftAuthenticatorName"];

/// Whether the voter wants an app that has not shown yet that it works.
pub(super) fn is_pending(turn: &Turn) -> bool {
    is_wanted(turn) && !is_confirmed(turn)
}

fn is_wanted(turn: &Turn) -> bool {
    turn.note(note::SECOND_FACTOR) == Some(SecondFactor::AuthenticatorApp)
}

fn is_confirmed(turn: &Turn) -> bool {
    typed(turn, note::APP_CONFIRMED).as_deref() == Some("true")
}

/// What the voter gets for later logins. Nothing, unless the voter still wants the app and it works.
pub(super) fn credential(turn: &Turn, now: i64) -> Result<Option<NewCredential>> {
    if !is_wanted(turn) || !is_confirmed(turn) {
        return Ok(None);
    }
    let secret = known_secret(turn)?.filter(|secret| !secret.is_empty());
    Ok(secret.map(|secret| NewCredential::app(&secret, &turn.realm.settings.otp, now)))
}

/// The page to set the app up.
pub(super) fn page(turn: &mut Turn) -> Result<Page> {
    page_with(turn, None)
}

/// Looks at the code from the app. Gives the page once more if it is wrong.
pub(super) fn confirm(turn: &mut Turn, form: &Params) -> Result<Option<Page>> {
    let Some(secret) = known_secret(turn)? else { return page(turn).map(Some) };
    let code: String = form.get(CODE).unwrap_or_default().split_whitespace().collect();
    if code.is_empty() {
        return page_with(turn, Some("missingTotpMessage")).map(Some);
    }
    if !is_right(&turn.realm.settings.otp, &secret, &code, turn.web.clock.now()) {
        return page_with(turn, Some("invalidTotpMessage")).map(Some);
    }
    turn.set_note(note::APP_CONFIRMED, "true");
    Ok(None)
}

fn is_right(policy: &OtpPolicy, secret: &Secret, code: &str, now: i64) -> bool {
    let (key, params) = (secret.expose().as_bytes(), policy.params());
    let window = u32::try_from(policy.window).unwrap_or(0);
    if policy.counter_based {
        let first = u64::try_from(policy.initial_counter).unwrap_or(0);
        return verify_hotp(key, code, first, window, params).is_some();
    }
    verify_totp(key, code, now, window, None, params).is_some()
}

/// Under which name the login seals the secret, since logins are stored as they are.
fn context(turn: &Turn) -> String {
    format!("enrollment app {}", turn.realm.id)
}

fn known_secret(turn: &Turn) -> Result<Option<Secret>> {
    let Some(sealed) = turn.note::<String>(note::APP_SECRET) else { return Ok(None) };
    let secret = turn.web.vault.open(&context(turn), &sealed);
    secret.map(Some).map_err(|error| Error::internal(error.to_string()))
}

/// The address that a code has proven: the app shows it as the name of the account.
fn account(turn: &Turn) -> Option<String> {
    let channel = Channel::parse(&typed(turn, VERIFIED_CHANNEL)?);
    let address = typed(turn, VERIFIED_DESTINATION)?;
    (channel == Some(Channel::Email)).then(|| address.trim().to_owned())
}

/// The secret stays the same when the page is shown again, or the voter would have to scan it again.
fn page_with(turn: &mut Turn, wrong: Option<&str>) -> Result<Page> {
    let account =
        account(turn).ok_or_else(|| Error::internal("an app for codes needs an address that a code has proven"))?;
    let secret = match known_secret(turn)? {
        Some(secret) => secret,
        None => {
            let secret = new_otp_secret();
            let sealed = turn.web.vault.seal(&context(turn), secret.expose().as_bytes());
            turn.set_note(note::APP_SECRET, sealed);
            secret
        }
    };
    let (texts, policy) = (&turn.texts, &turn.realm.settings.otp);
    let params = policy.params();
    let counter = policy.counter_based.then(|| u64::try_from(policy.initial_counter).unwrap_or(0));
    let (issuer, key) = (turn.realm.display_name(), secret.expose().as_bytes());
    let uri = otpauth_uri(issuer, &account, key, counter, params);
    let line = |label: &str, value: String| json!({"label": texts.get(label, &[]), "value": value});
    let kind = if counter.is_some() { "loginTotp.hotp" } else { "loginTotp.totp" };
    let is_manual = Params::parse(&turn.call.query).is_ok_and(|query| query.get("mode") == Some("manual"));
    // As the page has it on which users set up an app later.
    let data = json!({
        "account": account,
        "issuer": issuer,
        "digits": params.digits,
        "secret": in_groups(&base32(key)),
        "qr": qr::picture(&uri),
        "uri": uri,
        "apps": APPS.iter().map(|name| texts.get(name, &[])).collect::<Vec<_>>(),
        "manual": [
            line("loginTotpType", texts.get(kind, &[]).into_owned()),
            line("loginTotpAlgorithm", params.alg.as_str().trim_start_matches("Hmac").to_owned()),
            line("loginTotpDigits", params.digits.to_string()),
            match counter {
                Some(counter) => line("loginTotpCounter", counter.to_string()),
                None => line("loginTotpInterval", params.period.to_string()),
            },
        ],
        "mode": if is_manual { "manual" } else { "qr" },
    });
    let code = Field::new(CODE, FieldKind::Code, texts.get("authenticatorCode", &[])).required();
    let wrong = wrong.map(|key| texts.get(key, &[]).into_owned());
    let code = Field { autofocus: true, ..code.autocomplete("one-time-code").error(wrong) };
    let page = Page::new(Kind::ConfigureTotp, texts.get("enrollmentAuthenticatorAppTitle", &[]));
    let page = page.text(texts.get("configure-totp.text", &[])).data(data);
    Ok(page.form(vec![code], vec![Button::primary(texts.get("doSubmit", &[]))]))
}

/// People type it, so there is a space after every four letters.
fn in_groups(key: &str) -> String {
    let mut text = String::with_capacity(key.len() + key.len() / 4);
    for (at, letter) in key.chars().enumerate() {
        if at > 0 && at % 4 == 0 {
            text.push(' ');
        }
        text.push(letter);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use ik_crypto::otp::{OtpAlg, totp};

    #[test]
    fn only_codes_of_the_secret_are_right() {
        let policy = OtpPolicy {
            counter_based: false,
            algorithm: OtpAlg::Sha1,
            digits: 6,
            period: 30,
            initial_counter: 0,
            window: 1,
            reusable: false,
        };
        let (secret, now) = (Secret::new("synthetic-secret-1234"), 1_700_000_000);
        let code = |time| totp(secret.expose().as_bytes(), time, policy.params()).unwrap();
        for (typed, is_accepted) in [
            (code(now), true),
            // The clock of a phone may be a little off.
            (code(now - 30), true),
            (code(now - 120), false),
            ("abcdef".to_owned(), false),
            (code(now) + "0", false),
        ] {
            assert_eq!(is_right(&policy, &secret, &typed, now), is_accepted, "{typed}");
        }
        assert!(!is_right(&policy, &Secret::new("another-secret"), &code(now), now));
    }

    #[test]
    fn keys_are_shown_in_groups() {
        assert_eq!(in_groups("ABCDEFGHIJ"), "ABCD EFGH IJ");
        assert_eq!(in_groups(""), "");
    }
}
