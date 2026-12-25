// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Enrollments from the first page to the last one, with a stand-in for the platform.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic, reason = "tests may fail")]

mod support;

use ironkeep::ik_crypto::otp::{OtpParams, totp};
use serde_json::{Value, json};
use support::{
    PASSWORD, PHONE, Shown, Site, Steps, VALIDATED, WAYS, asked, asked_to_reject, codes, decide, listed, typed,
    when_address_is_taken,
};

const REFUSED: &str = "sequent-registration-rejected-finish";

/// The page without the id of the enrollment, which is another one each time.
fn plain(page: &Shown) -> String {
    let id = regex::Regex::new("[0-9A-Za-z_-]{20,}").unwrap();
    id.replace_all(&page.text(), "ID").into_owned()
}

/// Reads the key as an app does.
fn key(base32: &str) -> Vec<u8> {
    let (mut key, mut bits, mut count) = (Vec::new(), 0_u32, 0);
    for letter in base32.chars() {
        bits = bits << 5 | u32::try_from("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".find(letter).unwrap()).unwrap();
        count += 5;
        if count >= 8 {
            count -= 8;
            key.push(u8::try_from(bits >> count & 0xff).unwrap());
        }
    }
    key
}

fn accepted(user: &str, application: &str) -> Value {
    json!({
        "user_id": user, "application_id": application, "application_status": "ACCEPTED", "mismatches": 0,
        "fields_match": {"firstName": true, "lastName": true},
    })
}

#[tokio::test]
async fn an_accepted_voter_can_log_in() {
    let mut site = Site::new(json!([listed("v-acosta", "Acosta")]), Steps::default()).await;
    let voter = site.user("v-acosta").await;
    decide("Acosta", accepted(&voter.id, "3f0c1c52-0000-4000-8000-00000000000a"));
    let address = "acosta@example.org";
    let (mut browser, page) = site.enroll(&typed("Acosta", address)).await;
    assert_eq!((page.kind(), page.status), ("sequent-registration-finish", 200), "{page:?}");

    let voter = site.user("v-acosta").await;
    assert_eq!(voter.email.as_deref(), Some(address));
    assert_eq!(voter.attributes.0.get("embassy").unwrap(), &["Synthetic Post"]);
    assert_eq!(site.credentials("v-acosta").await, ["message-otp", "password"]);
    assert_eq!(site.accounts().await, ["v-acosta"]);
    let asked = asked("Acosta");
    assert_eq!(asked.len(), 1);
    assert!(!asked[0].to_string().contains(PASSWORD));

    // Another look at the last page asks nobody again, and nobody is logged in by it.
    assert!(!browser.open("auth").await.is_in());
    let mut browser = site.browser();
    let page = browser.open("auth").await;
    let page = browser.answer(&page, &[("username", "v-acosta"), ("password", PASSWORD)]).await;
    assert!(page.is_in(), "{page:?}");
    assert!(site.mail.take().is_some_and(|mail| mail.to == address));
}

#[tokio::test]
async fn whoever_is_not_accepted_gets_nothing() {
    let site = Site::new(json!([listed("v-bravo", "Bravo")]), Steps::default()).await;
    let before = site.user("v-bravo").await;
    let nobody = json!({"application_status": "REJECTED"});
    let differs = json!({
        "user_id": before.id, "application_status": "REJECTED", "mismatches": 1,
        "fields_match": {"firstName": true, "embassy": false},
    });
    let pending = json!({"user_id": before.id, "application_status": "PENDING"});
    // The platform says that it accepts somebody who is not there.
    let gone = json!({"user_id": "3f0c1c52-0000-4000-8000-00000000dead", "application_status": "ACCEPTED"});
    for (at, (decision, kind)) in
        [(nobody, REFUSED), (differs, REFUSED), (pending, "sequent-registration-manual-finish"), (gone, REFUSED)]
            .into_iter()
            .enumerate()
    {
        decide("Bravo", decision);
        let address = format!("bravo-{at}@example.org");
        let (_, page) = site.enroll(&typed("Bravo", &address)).await;
        assert_eq!(page.kind(), kind, "{at} {page:?}");
        assert!(!page.text().contains(&before.id) && !page.text().contains("v-bravo"), "{page:?}");
        let after = site.user("v-bravo").await;
        assert_eq!((after.email, after.attributes.0), (None, before.attributes.0.clone()), "{at}");
        assert_eq!(site.credentials("v-bravo").await, Vec::<String>::new(), "{at}");
        assert_eq!(site.accounts().await, ["v-bravo"], "{at}");
    }
    // No decision at all.
    let (_, page) = site.enroll(&typed("Unheard", "unheard@example.org")).await;
    assert_eq!(page.kind(), "error");
    assert_eq!(site.accounts().await, ["v-bravo"]);
}

#[tokio::test]
async fn an_address_of_somebody_else_takes_the_acceptance_back() {
    let address = "castro@example.org";
    let mut other = listed("v-other", "Other");
    other["email"] = address.into();
    let voters = json!([listed("v-castro", "Castro"), other]);
    // The code step lets the address pass, as if the other one had got it only now.
    let code = json!({"max-receiver-reuse": "0"});
    let site = Site::new(voters, Steps { code, ..Steps::default() }).await;
    let voter = site.user("v-castro").await;
    for (at, (status, kind)) in [(200, REFUSED), (409, "error"), (503, "error")].into_iter().enumerate() {
        let application = format!("3f0c1c52-0000-4000-8000-0000000000c{at}");
        decide("Castro", accepted(&voter.id, &application));
        when_address_is_taken(&application, status);
        let (_, page) = site.enroll(&typed("Castro", address)).await;
        assert_eq!(page.kind(), kind, "{status} {page:?}");
        assert_eq!(asked_to_reject(&application), 1, "{status}");
        assert_eq!(site.user("v-castro").await.email, None, "{status}");
        assert_eq!(site.credentials("v-castro").await, Vec::<String>::new(), "{status}");
        assert_eq!(site.accounts().await.len(), 2, "{status}");
    }
}

#[tokio::test]
async fn an_address_that_is_taken_gets_no_further_than_the_code() {
    let address = "dizon@example.org";
    let mut other = listed("v-other", "Other");
    other["email"] = address.into();
    let site = Site::new(json!([listed("v-dizon", "Dizon"), other]), Steps::default()).await;
    let (_, page) = site.enroll(&typed("Dizon", address)).await;
    assert_eq!(page.kind(), "code", "{page:?}");
    assert!(asked("Dizon").is_empty());
    assert_eq!(site.user("v-dizon").await.email, None);
}

#[tokio::test]
async fn strangers_learn_the_same_from_every_form() {
    let mut known = listed("v-duarte", "Duarte");
    known["email"] = "duarte1@example.org".into();
    let site = Site::new(json!([known]), Steps::default()).await;
    let mut pages = Vec::new();
    for (last_name, address) in [("Duarte", "duarte1@example.org"), ("Nobody", "duarte2@example.org")] {
        let mut browser = site.browser();
        let page = browser.open("registrations").await;
        assert!(!page.names().contains(&"username") && !page.names().contains(&VALIDATED), "{page:?}");
        let page = browser.answer(&page, &typed(last_name, address)).await;
        assert_eq!(page.kind(), "code", "{page:?}");
        pages.push(plain(&page).replace(address, "ADDRESS"));
    }
    assert_eq!(pages[0], pages[1]);
}

#[tokio::test]
async fn the_form_looks_the_voter_up_itself_if_it_is_told_to() {
    let form = json!({"search-attributes": "lastName,dateOfBirth", "unset-attributes": VALIDATED});
    let mut enrolled = listed("v-estrada", "Estrada");
    enrolled["attributes"][VALIDATED] = json!(["yes"]);
    let voters = json!([listed("v-flores", "Flores"), listed("v-gil-1", "Gil"), listed("v-gil-2", "Gil"), enrolled]);
    let site = Site::new(voters, Steps { form, ..Steps::default() }).await;
    let mut refused = Vec::new();
    for (last_name, is_found) in [("Flores", true), ("Gil", false), ("Nobody", false), ("Estrada", false)] {
        let address = format!("{}@example.org", last_name.to_lowercase());
        let mut browser = site.browser();
        let page = browser.open("registrations").await;
        let page = browser.answer(&page, &typed(last_name, &address)).await;
        assert_eq!(page.kind(), if is_found { "code" } else { "register" }, "{last_name} {page:?}");
        assert_eq!(codes(&address).len(), usize::from(is_found), "{last_name}");
        if !is_found {
            assert!(!page.text().contains(PASSWORD), "{page:?}");
            refused.push(plain(&page).replace(last_name, "NAME").replace(&address, "ADDRESS"));
        }
    }
    // Nobody and two are the same.
    assert_eq!(refused[0], refused[1]);
    assert_eq!(site.accounts().await.len(), 4);
    let events = site.events().await;
    let refused: Vec<_> = events.iter().filter(|(name, _)| name.starts_with("REGISTER")).collect();
    assert!(refused.iter().any(|(name, _)| name == "REGISTER_ERROR User not found"), "{refused:?}");
    let said = format!("{refused:?}");
    assert!(!said.contains("@example.org") && !said.contains(PASSWORD), "{said}");
}

#[tokio::test]
async fn the_form_wants_everything_to_be_right() {
    let site = Site::new(json!([]), Steps { form: json!({"form-mode": "REGISTRATION"}), ..Steps::default() }).await;
    let mut browser = site.browser();
    let mut page = browser.open("registrations").await;
    assert_eq!(page.names().iter().filter(|name| **name == "password").count(), 1, "{page:?}");
    let good = typed("Haro", "haro@example.org");
    for (name, value) in [("password", "short"), ("password-confirm", "Another-one-8"), ("email", ""), ("email", "no")]
    {
        let answer: Vec<_> =
            good.iter().map(|(field, usual)| (*field, if *field == name { value } else { usual })).collect();
        page = browser.answer(&page, &answer).await;
        assert_eq!(page.kind(), "register", "{name}={value} {page:?}");
        assert!(!page.errors().is_empty(), "{name}={value} {page:?}");
    }
    let page = browser.answer(&page, &good).await;
    assert_eq!(page.kind(), "code", "{page:?}");
}

#[tokio::test]
async fn a_list_begins_with_what_the_profile_ticks() {
    let site = Site::new(json!([]), Steps { form: json!({"form-mode": "REGISTRATION"}), ..Steps::default() }).await;
    let mut browser = site.browser();
    let page = browser.open("registrations").await;
    assert_eq!(page.field(WAYS)["values"], json!(["email"]), "{page:?}");
    // Whoever has taken it away does not get it back.
    let page = browser.answer(&page, &[("firstName", "Eve"), (WAYS, PHONE)]).await;
    assert_eq!(page.field(WAYS)["values"], json!([PHONE]), "{page:?}");
    let page = browser.answer(&page, &[("firstName", "Eve")]).await;
    assert_eq!(page.field(WAYS)["values"], Value::Null, "{page:?}");
}

#[tokio::test]
async fn an_app_can_take_the_place_of_codes_by_mail() {
    let form = json!({"form-mode": "REGISTRATION", "channel-choice-policy": "OTP_CHANNELS_AND_AUTHENTICATOR_APP"});
    // Voters choose the channel in the form, so the code goes there.
    let code = json!({"messageCourierAttribute": "CHOSEN"});
    let site = Site::new(json!([listed("v-ibarra", "Ibarra")]), Steps { form, code, ..Steps::default() }).await;
    let voter = site.user("v-ibarra").await;
    decide("Ibarra", accepted(&voter.id, "3f0c1c52-0000-4000-8000-0000000000a1"));
    let mut fields = typed("Ibarra", "ibarra@example.org");
    fields.extend([
        ("sequent.otp-channel", "EMAIL"),
        ("sequent.message-consent", "1:EMAIL"),
        ("sequent.second-factor", "AUTHENTICATOR_APP"),
    ]);
    let (mut browser, page) = site.enroll(&fields).await;
    assert_eq!(page.kind(), "configure-totp", "{page:?}");
    assert!(asked("Ibarra").is_empty());
    let secret = page.page["data"]["secret"].as_str().unwrap().replace(' ', "");
    let page = browser.answer(&page, &[("totp", "000000")]).await;
    assert_eq!((page.kind(), page.errors().len()), ("configure-totp", 1), "{page:?}");
    assert_eq!(page.page["data"]["secret"].as_str().unwrap().replace(' ', ""), secret);
    let code = totp(&key(&secret), site.clock.now(), OtpParams::default()).unwrap();
    let page = browser.answer(&page, &[("totp", &code)]).await;
    assert_eq!(page.kind(), "sequent-registration-finish", "{page:?}");
    assert_eq!(site.credentials("v-ibarra").await, ["otp", "password"]);
}

#[tokio::test]
async fn the_form_can_be_a_login() {
    let form = json!({"form-mode": "LOGIN", "search-attributes": "lastName,dateOfBirth"});
    let mut voter = listed("v-jurado", "Jurado");
    voter["credentials"] = json!([{"type": "password", "value": PASSWORD}]);
    let site = Site::new(json!([voter]), Steps { form, ..Steps::default() }).await;
    let mut browser = site.browser();
    let mut page = browser.open("registrations").await;
    assert!(!page.names().contains(&"password-confirm"), "{page:?}");
    let answer = |last_name, password| {
        [("lastName", last_name), ("dateOfBirth", "1980-02-03"), ("email", "j@example.org"), ("password", password)]
    };
    for (last_name, password) in [("Jurado", "Wrong-one-9"), ("Nobody", PASSWORD), ("Jurado", "")] {
        page = browser.answer(&page, &answer(last_name, password)).await;
        assert_eq!(page.kind(), "register", "{last_name} {page:?}");
    }
    let page = browser.answer(&page, &answer("Jurado", PASSWORD)).await;
    assert_eq!(page.kind(), "code", "{page:?}");
}
