// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Enrollments from the first page to the last one, with a stand-in for the platform.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic, reason = "tests may fail")]

mod support;

use ironkeep::ik_crypto::otp::{OtpParams, totp};
use serde_json::{Value, json};
use support::{
    PASSWORD, PHONE, Shown, Site, Steps, VALIDATED, WAYS, asked, asked_to_reject, codes, decide, decide_together,
    listed, typed, when_address_is_taken,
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

/// The census comes into the realm without a look at the profile.
#[tokio::test]
async fn what_the_profile_says_about_the_census_keeps_nobody_out() {
    let profile = json!({
        "firstName": {"validations": {"person-name-prohibited-characters": {}}},
        "embassy": {"validations": {"options": {"options": ["Synthetic Post"]}}},
    });
    let mut voter = listed("v-kahn", "Kahn");
    (voter["firstName"], voter["attributes"]["embassy"]) = ("Eve (Ma.)".into(), json!(["Closed Post"]));
    let lookup = json!({"update-attributes": "email"});
    let site = Site::new(json!([voter]), Steps { profile, lookup, ..Steps::default() }).await;
    let voter = site.user("v-kahn").await;
    decide("Kahn", accepted(&voter.id, "3f0c1c52-0000-4000-8000-0000000000b1"));
    let address = "kahn@example.org";
    let (_, page) = site.enroll(&typed("Kahn", address)).await;
    assert_eq!(page.kind(), "sequent-registration-finish", "{page:?}");
    let voter = site.user("v-kahn").await;
    assert_eq!((voter.email.as_deref(), voter.email_verified), (Some(address), true));
    assert_eq!(voter.first_name.as_deref(), Some("Eve (Ma.)"));
    assert_eq!(voter.attributes.0["embassy"], ["Closed Post"]);
    assert_eq!(site.credentials("v-kahn").await, ["message-otp", "password"]);
}

#[tokio::test]
async fn nobody_is_done_with_a_channel_that_the_profile_refuses() {
    for allowed in ["SMS", "EMAIL"] {
        let rules = json!({"options": {"options": [allowed]}});
        let profile = json!({"sequent.read-only.message-channel": {"validations": rules}});
        let form = json!({"form-mode": "REGISTRATION", "channel-choice-policy": "OTP_CHANNELS"});
        let code = json!({"messageCourierAttribute": "CHOSEN", "max-receiver-reuse": "0"});
        // So nothing has to be sent at the end.
        let lookup = json!({"auto-login": "true"});
        let steps = Steps { profile, form, code, lookup, ..Steps::default() };
        let site = Site::new(json!([listed("v-prado", "Prado")]), steps).await;
        let voter = site.user("v-prado").await;
        decide("Prado", accepted(&voter.id, "3f0c1c52-0000-4000-8000-0000000000b5"));
        let mut fields = typed("Prado", "prado@example.org");
        let number = "+34600000003";
        fields.extend([(PHONE, number), ("sequent.otp-channel", "SMS"), ("sequent.message-consent", "1:SMS")]);
        let mut browser = site.browser();
        let page = browser.open("registrations").await;
        let page = browser.answer(&page, &fields).await;
        assert_eq!(page.kind(), "code", "{page:?}");
        let page = browser.answer(&page, &[("code", codes(number).last().unwrap())]).await;
        assert_eq!((page.is_in(), page.kind() == "error"), (allowed == "SMS", allowed == "EMAIL"), "{page:?}");
    }
}

#[tokio::test]
async fn whoever_accepts_the_terms_in_the_form_is_not_asked_again() {
    let actions = json!([{"alias": "TERMS_AND_CONDITIONS", "enabled": true}]);
    let mut voter = listed("v-lopez", "Lopez");
    voter["requiredActions"] = json!(["TERMS_AND_CONDITIONS"]);
    let site = Site::new(json!([voter]), Steps { actions, ..Steps::default() }).await;
    let voter = site.user("v-lopez").await;
    decide("Lopez", accepted(&voter.id, "3f0c1c52-0000-4000-8000-0000000000b2"));
    let mut fields = typed("Lopez", "lopez@example.org");
    fields.push(("termsAccepted", "on"));
    let (_, page) = site.enroll(&fields).await;
    assert_eq!(page.kind(), "sequent-registration-finish", "{page:?}");
    let voter = site.user("v-lopez").await;
    assert_eq!(voter.required_actions, Vec::<String>::new());
    let since: i64 = voter.attributes.0["terms_and_conditions"][0].parse().unwrap();
    assert!((0..60).contains(&(site.clock.now() - since)), "{since}");
}

#[tokio::test]
async fn a_voter_enrolls_once_even_at_the_same_moment() {
    let lookup = json!({"update-attributes": format!("email,{PHONE}"), "unset-attributes": PHONE});
    let site = Site::new(json!([listed("v-mora", "Mora")]), Steps { lookup, ..Steps::default() }).await;
    let voter = site.user("v-mora").await;
    decide("Mora", accepted(&voter.id, "3f0c1c52-0000-4000-8000-0000000000b3"));
    decide_together("Mora", 2);
    let fields = |address, number, password| {
        let mut fields = typed("Mora", address);
        fields.retain(|(name, _)| !name.starts_with("password"));
        fields.extend([(PHONE, number), ("password", password), ("password-confirm", password)]);
        fields
    };
    let one = ("mora1@example.org", "+34600000001", "Correct-horse-1");
    let other = ("mora2@example.org", "+34600000002", "Correct-horse-2");
    let (first, second) = (fields(one.0, one.1, one.2), fields(other.0, other.1, other.2));
    let ((_, first), (_, second)) = tokio::join!(site.enroll(&first), site.enroll(&second));
    let is_done = |page: &Shown| page.kind() == "sequent-registration-finish";
    assert!(is_done(&first) != is_done(&second), "{first:?} {second:?}");
    let ((address, number, password), refused) = if is_done(&first) { (one, second) } else { (other, first) };
    assert_eq!(refused.kind(), "error", "{refused:?}");
    let events = site.events().await;
    let error = format!("REGISTER_ERROR User Attributes Not Unset: {PHONE}");
    assert_eq!(events.iter().filter(|(name, _)| *name == error).count(), 1, "{events:?}");

    let voter = site.user("v-mora").await;
    assert_eq!((voter.email.as_deref(), &voter.attributes.0[PHONE][..]), (Some(address), &[number.to_owned()][..]));
    let mut browser = site.browser();
    let page = browser.open("auth").await;
    let page = browser.answer(&page, &[("username", "v-mora"), ("password", password)]).await;
    assert!(page.is_in(), "{page:?}");
}

#[tokio::test]
async fn a_form_says_nothing_about_the_voter_of_the_one_before() {
    let form = json!({"search-attributes": "lastName,dateOfBirth"});
    let lookup = json!({"update-attributes": format!("email,{VALIDATED}")});
    let mut verified = listed("v-navarro", "Navarro");
    verified["attributes"][VALIDATED] = json!(["VERIFIED"]);
    let voters = json!([verified, listed("v-ortega", "Ortega")]);
    let site = Site::new(voters, Steps { form, lookup, ..Steps::default() }).await;
    let voter = site.user("v-ortega").await;
    decide("Ortega", accepted(&voter.id, "3f0c1c52-0000-4000-8000-0000000000b4"));
    let mut browser = site.browser();
    let page = browser.open("registrations").await;
    let page = browser.answer(&page, &typed("Navarro", "navarro@example.org")).await;
    assert_eq!(page.kind(), "code", "{page:?}");
    let page = browser.answer(&page, &[("back", "true")]).await;
    assert_eq!(page.kind(), "register", "{page:?}");
    // Codes go out only after a while again.
    site.clock.advance(120);
    let address = "ortega@example.org";
    let page = browser.answer(&page, &typed("Ortega", address)).await;
    assert_eq!(page.kind(), "code", "{page:?}");
    let page = browser.answer(&page, &[("resend", "true")]).await;
    let page = browser.answer(&page, &[("code", codes(address).last().unwrap())]).await;
    assert_eq!(page.kind(), "sequent-registration-finish", "{page:?}");
    let voter = site.user("v-ortega").await;
    assert_eq!((voter.email.as_deref(), voter.attributes.0.get(VALIDATED)), (Some(address), None));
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

/// What the page has is what the server takes: one checkbox for each channel, with the words about that channel.
#[tokio::test]
async fn every_channel_has_a_consent_of_its_own() {
    let form = json!({"form-mode": "REGISTRATION", "channel-choice-policy": "OTP_CHANNELS_AND_AUTHENTICATOR_APP"});
    let site = Site::new(json!([]), Steps { form, ..Steps::default() }).await;
    let mut browser = site.browser();
    let page = browser.open("registrations").await;
    let about = |channel: &str| json!({"name": "sequent.otp-channel", "value": channel});
    let choices: Vec<_> = page.field("sequent.otp-channel")["options"].as_array().unwrap().to_vec();
    let consents = |page: &Shown| -> Vec<Value> {
        let fields = page.page["form"]["fields"].as_array().unwrap().iter();
        fields.filter(|field| field["name"] == "sequent.message-consent").cloned().collect()
    };
    assert!(choices.len() > 1);
    for (choice, consent) in choices.iter().zip(consents(&page)) {
        let channel = choice["value"].as_str().unwrap();
        assert_eq!((&consent["when"], &consent["value"]), (&about(channel), &json!(format!("1:{channel}"))));
        assert_eq!((&consent["kind"], &consent["checked"]), (&json!("checkbox"), &Value::Null), "{consent}");
    }
    assert_eq!(consents(&page).len(), choices.len());
    let app = page.field("sequent.second-factor");
    assert_eq!((&app["when"], &app["value"]), (&about("EMAIL"), &json!("AUTHENTICATOR_APP")), "{app}");

    let mut fields = typed("Kessler", "kessler@example.org");
    fields.push(("sequent.otp-channel", "EMAIL"));
    let page = browser.answer(&page, &fields).await;
    assert_eq!(page.field("sequent.otp-channel")["value"], "EMAIL", "{page:?}");
    assert!(!page.errors().is_empty() && page.errors().iter().all(|error| !error.contains("{0}")), "{page:?}");
    let own = consents(&page).into_iter().find(|consent| consent["when"] == about("EMAIL")).unwrap();
    assert!(own["error"].is_string(), "{own}");
    // The page sends what the field has.
    fields.push(("sequent.message-consent", own["value"].as_str().unwrap()));
    let page = browser.answer(&page, &fields).await;
    assert_eq!(page.kind(), "code", "{page:?}");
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

#[tokio::test]
async fn a_login_by_the_form_can_ask_for_a_pin() {
    let mut voter = listed("v-abad", "Abad");
    voter["credentials"] = json!([{"type": "password", "value": "0234567890123456"}]);
    let form = json!({"form-mode": "LOGIN", "search-attributes": "lastName,dateOfBirth"});
    let realm = json!({
        "credential-input-policy": "structured", "credential-input-pattern": "dddd-dddd-dddd-dddd",
        "credential-input-placeholder": "#",
    });
    let site = Site::new(json!([voter]), Steps { form, realm, ..Steps::default() }).await;
    let mut browser = site.browser();
    let mut page = browser.open("registrations").await;
    let field = page.field("password");
    assert_eq!((&field["label"], &field["placeholder"]), (&json!("PIN"), &json!("####-####-####-####")));
    assert_eq!(field["pattern"], Value::Null, "browsers would take it for a regular expression");
    let answer =
        |pin| [("lastName", "Abad"), ("dateOfBirth", "1980-02-03"), ("email", "a@example.org"), ("password", pin)];
    for (pin, kind) in [("0234-5678-9012-3457", "register"), ("0234-5678-9012-3456", "code")] {
        page = browser.answer(&page, &answer(pin)).await;
        assert_eq!(page.kind(), kind, "{pin} {page:?}");
    }
}

#[tokio::test]
async fn a_link_can_fill_in_what_people_may_edit() {
    let profile = json!({
        "firstName": {"annotations": {"loginHintPrefillPolicy": "READ_ONLY"}},
        "embassy": {"annotations": {"loginHintPrefillPolicy": "IGNORE"}},
    });
    let accept = || json!({"prefill-parameters-policy": "ACCEPT"});
    let hints = format!(
        "&login_hint__firstName=Eve&login_hint__lastName=Kalaw&login_hint__embassy=Elsewhere&login_hint__{VALIDATED}=VERIFIED\
         &login_hint__username=somebody"
    );
    let site =
        Site::new(json!([listed("v-kalaw", "Kalaw")]), Steps { form: accept(), profile, ..Steps::default() }).await;
    let mut browser = site.browser();
    let page = browser.open_with("registrations", &hints).await;
    let shown = |page: &Shown, name: &str| (page.field(name)["value"].clone(), page.field(name)["readonly"] == true);
    assert_eq!(shown(&page, "firstName"), (json!("Eve"), true), "{page:?}");
    assert_eq!(shown(&page, "lastName"), (json!("Kalaw"), false));
    assert_eq!(shown(&page, "embassy"), (Value::Null, false));
    assert!(!page.text().contains("VERIFIED") && !page.text().contains("somebody"), "{page:?}");

    // Whoever changes what is fixed gets it back. What else they have typed stays.
    let mut other = typed("Kalaw-Reyes", "kalaw@example.org");
    other[0].1 = "Adam";
    let page = browser.answer(&page, &other).await;
    assert_eq!(page.kind(), "register", "{page:?}");
    assert_eq!(page.field("firstName")["error"], "This field was prefilled and cannot be changed", "{page:?}");
    assert_eq!(shown(&page, "firstName"), (json!("Eve"), true));
    assert_eq!(shown(&page, "lastName"), (json!("Kalaw-Reyes"), false));
    assert!(codes("kalaw@example.org").is_empty());
    let page = browser.answer(&page, &typed("Kalaw", "kalaw@example.org")).await;
    assert_eq!(page.kind(), "code", "{page:?}");
    // The voter is as unproven as with any other form.
    assert_eq!(site.user("v-kalaw").await.attributes.0.get(VALIDATED), None);
}

#[tokio::test]
async fn hints_count_only_where_the_flow_takes_them() {
    let known = |page: &Shown| page.field("lastName")["value"].clone();
    let site = Site::new(json!([]), Steps::default()).await;
    let page = site.browser().open_with("registrations", "&login_hint__lastName=Lim").await;
    assert_eq!((page.kind(), known(&page)), ("register", Value::Null), "{page:?}");
    // Wrong ones do not get as far as the flow.
    for bad in ["&login_hint__lastName=", "&login_hint__a=1&login_hint__a=2", "&login_hint__first%20name=x"] {
        for what in ["registrations", "auth"] {
            let page = site.browser().open_with(what, bad).await;
            let told = json!({"error": "invalid_request", "error_description": "Invalid login hint parameters"});
            assert_eq!((page.status, page.page), (400, told), "{what} {bad}");
        }
    }
    let six: String = (0..6).map(|at| format!("&login_hint__f{at}=v")).collect();
    assert_eq!(site.browser().open_with("registrations", &six).await.status, 400);
}

#[tokio::test]
async fn a_part_of_the_form_takes_hints_too() {
    let steps = Steps { before: &["login-hint-registration-prefill"], ..Steps::default() };
    let site = Site::new(json!([]), steps).await;
    let mut browser = site.browser();
    let page = browser.open_with("registrations", "&login_hint__lastName=Mabini").await;
    assert_eq!(page.field("lastName")["value"], "Mabini", "{page:?}");
    // A form that comes back has what was typed.
    let page = browser.answer(&page, &[("lastName", "Mabini-Cruz"), ("email", "")]).await;
    assert_eq!((page.kind(), &page.field("lastName")["value"]), ("register", &json!("Mabini-Cruz")), "{page:?}");
}

#[tokio::test]
async fn events_say_what_was_typed_but_never_how_to_reach_somebody() {
    let form = json!({"search-attributes": "lastName,dateOfBirth"});
    let mut voter = listed("v-navarro", "Navarro");
    voter["attributes"][PHONE] = json!(["+639171234567"]);
    let site = Site::new(json!([voter]), Steps { form, ..Steps::default() }).await;
    let mut browser = site.browser();
    let page = browser.open("registrations").await;
    let mut fields = typed("Navarro", "navarro@example.org");
    fields.extend([(PHONE, "+639177654321"), ("type", "SENT"), ("unknown", "field")]);
    let mut weak = fields.clone();
    weak.retain(|(name, _)| *name != "password");
    weak.push(("password", "short"));
    let page = browser.answer(&page, &weak).await;
    assert_eq!(page.kind(), "register", "{page:?}");
    let page = browser.answer(&page, &fields).await;
    assert_eq!(page.kind(), "code", "{page:?}");
    let events = site.events().await;
    let names: Vec<_> = events.iter().map(|(name, _)| name.split(' ').next().unwrap()).collect();
    assert_eq!(names[..2], ["REGISTER_ERROR", "REGISTER"], "{events:?}");
    for (name, said) in &events[..2] {
        assert_eq!(said["lastName"], "Navarro", "{name} {said}");
        assert_eq!((&said["embassy"], &said["register_method"]), (&json!("Synthetic Post"), &json!("form")), "{name}");
        assert_eq!(said["authenticator_class_name"], "DeferredRegistrationUserCreation", "{name}");
        let census: Value = serde_json::from_str(said["user_attributes"].as_str().unwrap()).unwrap();
        assert_eq!(
            (&census["username"], &census["dateOfBirth"]),
            (&json!("v-navarro"), &json!("1980-02-03")),
            "{name}"
        );
        assert!(said.get("type").is_none() && said.get("unknown").is_none(), "{name} {said}");
        let said = said.to_string();
        for secret in ["navarro@", "+63", PASSWORD, "short"] {
            assert!(!said.contains(secret), "{name} {secret} {said}");
        }
    }
}

/// The notice of the consent, with the text that somebody has approved for one version of it.
fn notice(version: &str) -> Value {
    json!({
        "scope": "TRANSACTIONAL", "consentVersion": version,
        "notice": {"en": "Synthetic notice."}, "consentLabel": {"en": "Synthetic label."},
    })
}

#[tokio::test]
async fn a_consent_before_the_button_needs_an_approved_text() {
    let form = || {
        json!({
            "form-mode": "REGISTRATION", "channel-choice-policy": "OTP_CHANNELS",
            "messaging-consent-placement": "BEFORE_SUBMIT",
        })
    };
    let code = || json!({"messageCourierAttribute": "CHOSEN"});
    let mut fields = typed("Ocampo", "ocampo@example.org");
    fields.push(("sequent.otp-channel", "EMAIL"));
    let mut agreed = fields.clone();
    agreed.push(("sequent.message-consent", "1:EMAIL"));

    let realm = json!({"sequent.message-consent-placement": notice("1").to_string()});
    let site = Site::new(json!([]), Steps { form: form(), code: code(), realm, ..Steps::default() }).await;
    let mut browser = site.browser();
    let page = browser.open("registrations").await;
    assert_eq!(page.page["data"]["messagingConsentPlacement"], notice("1"), "{page:?}");
    let page = browser.answer(&page, &fields).await;
    assert_eq!(page.kind(), "register", "{page:?}");
    let page = browser.answer(&page, &agreed).await;
    assert_eq!(page.kind(), "code", "{page:?}");

    // Without a text for this version nobody can agree to anything.
    let realm = json!({"sequent.message-consent-placement": notice("2").to_string()});
    let site = Site::new(json!([]), Steps { form: form(), code: code(), realm, ..Steps::default() }).await;
    let mut browser = site.browser();
    let page = browser.open("registrations").await;
    assert_eq!(page.page["data"].get("messagingConsentPlacement"), None, "{page:?}");
    let page = browser.answer(&page, &agreed).await;
    assert_eq!(page.kind(), "register", "{page:?}");
    assert_eq!(codes("ocampo@example.org").len(), 1);
    let events = site.events().await;
    assert_eq!(events[0].0, "REGISTER_ERROR invalid_registration");
}

#[tokio::test]
async fn posts_take_enrollments_only_in_their_window() {
    // The clock of the tests decides.
    let probe = Site::new(json!([]), Steps::default()).await;
    let day = 24 * 60 * 60;
    let at = |days: i64| jiff::Timestamp::from_second(probe.clock.now() + days * day).unwrap().to_string();
    let window = |opens: Option<i64>, closes: Option<i64>| {
        json!({
            "election_id": "e1", "opens_at": opens.map(at), "closes_at": closes.map(at), "time_zone": "Asia/Dubai",
            "close_time_zone": "Asia/Manila",
        })
    };
    let windows = json!({
        "Open Post": window(Some(-1), Some(1)), "Later Post": window(Some(1), Some(2)),
        "Late Post": window(Some(-2), Some(-1)), "Odd Post": {"problem": "ambiguous-post"},
    });
    let realm = json!({"enrollment_windows": windows.to_string()});
    let steps = Steps { before: &["enrollment-window-check"], realm, ..Steps::default() };
    let site = Site::new(json!([]), steps).await;
    for (post, state, remark) in [
        ("Open Post", Some("open"), None),
        ("Later Post", Some("before"), Some("Enrollment for the Later Post is not open now.")),
        ("Late Post", Some("closed"), Some("Enrollment for the Late Post is not open now.")),
        (
            "Odd Post",
            Some("not-configured"),
            Some(
                "Enrollment for the Odd Post can't be checked right now, so it isn't accepted. Please contact the election officials.",
            ),
        ),
        ("Synthetic Post", None, None),
    ] {
        let address = format!("{}@example.org", post.replace(' ', "-").to_lowercase());
        let mut browser = site.browser();
        let page = browser.open("registrations").await;
        let rows = page.page["data"]["enrollmentWindows"].as_array().unwrap();
        assert_eq!(rows.len(), 4, "{page:?}");
        let row = rows.iter().find(|row| row["embassy"] == post);
        assert_eq!(row.and_then(|row| row["state"].as_str()), state, "{post}");
        let mut fields = typed("Padilla", &address);
        fields[3].1 = post;
        let page = browser.answer(&page, &fields).await;
        assert_eq!(page.kind(), if remark.is_some() { "register" } else { "code" }, "{post} {page:?}");
        assert_eq!(page.errors(), remark.into_iter().collect::<Vec<_>>(), "{post}");
        let (kind, details) = site.events().await.remove(0);
        assert_eq!(kind, if remark.is_some() { "REGISTER_ERROR invalid_registration" } else { "REGISTER" }, "{post}");
        assert_eq!(details["embassy"], post);
    }
}

#[tokio::test]
async fn a_form_with_the_password_of_the_realm_asks_for_it_once() {
    let form = json!({"form-mode": "REGISTRATION", "password-required": "false"});
    let steps = Steps { form, after: &["registration-password-action"], ..Steps::default() };
    let site = Site::new(json!([listed("v-quizon", "Quizon")]), steps).await;
    let voter = site.user("v-quizon").await;
    decide("Quizon", accepted(&voter.id, "3f0c1c52-0000-4000-8000-0000000000b1"));
    let mut browser = site.browser();
    let page = browser.open("registrations").await;
    for name in ["password", "password-confirm"] {
        assert_eq!(page.names().iter().filter(|field| **field == name).count(), 1, "{page:?}");
    }
    let mut weak = typed("Quizon", "quizon@example.org");
    weak.truncate(5);
    let page =
        browser.answer(&page, &[&weak[..], &[("password", "short"), ("password-confirm", "short")]].concat()).await;
    assert_eq!((page.kind(), page.errors().len()), ("register", 1), "{page:?}");
    let (mut browser, page) = site.enroll(&typed("Quizon", "quizon@example.org")).await;
    assert_eq!(page.kind(), "sequent-registration-finish", "{page:?}");
    assert_eq!(site.credentials("v-quizon").await, ["message-otp", "password"]);
    let page = browser.open("auth").await;
    let page = browser.answer(&page, &[("username", "v-quizon"), ("password", PASSWORD)]).await;
    assert!(page.is_in(), "{page:?}");
}

#[tokio::test]
async fn no_two_voters_may_share_what_is_unique() {
    let number = |id: &str, name: &str, number: &str| {
        let mut voter = listed(id, name);
        voter["attributes"]["embassy"] = json!([number]);
        voter
    };
    let voters =
        json!([number("v-ramos", "Ramos", "A1"), number("v-other", "Other", "A1"), number("v-sison", "Sison", "B2")]);
    let form = json!({"search-attributes": "lastName", "unique-attributes": "embassy"});
    let site = Site::new(voters, Steps { form, ..Steps::default() }).await;
    for (name, number, kind) in [("Ramos", "A1", "register"), ("Sison", "B2", "code"), ("Sison", "C3", "code")] {
        let address = format!("{}-{number}@example.org", name.to_lowercase());
        let mut fields = typed(name, &address);
        fields[3].1 = number;
        let mut browser = site.browser();
        let page = browser.open("registrations").await;
        let page = browser.answer(&page, &fields).await;
        assert_eq!(page.kind(), kind, "{name} {number} {page:?}");
    }
    assert_eq!(site.events().await[0].0, "REGISTER_ERROR User Attributes Not Unique: embassy");
}

#[tokio::test]
async fn a_login_by_the_form_ends_at_the_application() {
    let form = json!({"form-mode": "LOGIN", "search-attributes": "lastName,dateOfBirth"});
    let code = json!({"deferredUserAttribute": "false"});
    let mut voter = listed("v-tolentino", "Tolentino");
    (voter["credentials"], voter["email"]) =
        (json!([{"type": "password", "value": PASSWORD}]), "tolentino@example.org".into());
    let site = Site::new(json!([voter]), Steps { form, code, is_login: true, ..Steps::default() }).await;
    let mut browser = site.browser();
    let page = browser.open("registrations").await;
    let answer =
        [("lastName", "Tolentino"), ("dateOfBirth", "1980-02-03"), ("email", "t@example.org"), ("password", PASSWORD)];
    let page = browser.answer(&page, &answer).await;
    assert_eq!(page.kind(), "code", "{page:?}");
    // The code goes to the address of the account, whatever was typed.
    assert!(codes("t@example.org").is_empty());
    let sent = codes("tolentino@example.org");
    let page = browser.answer(&page, &[("code", sent.last().unwrap())]).await;
    assert!(page.is_in(), "{page:?}");
    let events: Vec<_> = site.events().await.into_iter().map(|(kind, _)| kind).collect();
    assert_eq!(events, ["REGISTER", "LOGIN"]);
}

#[tokio::test]
async fn an_accepted_voter_can_be_logged_in_at_once() {
    let lookup = json!({"auto-login": "true"});
    let site = Site::new(json!([listed("v-uy", "Uy")]), Steps { lookup, ..Steps::default() }).await;
    let voter = site.user("v-uy").await;
    decide("Uy", accepted(&voter.id, "3f0c1c52-0000-4000-8000-0000000000d1"));
    let (mut browser, page) = site.enroll(&typed("Uy", "uy@example.org")).await;
    assert!(page.is_in(), "{page:?}");
    // The browser has a session now.
    assert!(browser.open("auth").await.is_in());
    let events = site.events().await;
    assert_eq!((events[2].0.as_str(), &events[2].1["auto_login"]), ("LOGIN", &json!("true")));
}

#[tokio::test]
async fn whoever_is_enrolled_already_hears_that_and_nothing_else() {
    let mut enrolled = listed("v-villar", "Villar");
    enrolled["attributes"][VALIDATED] = json!(["VERIFIED"]);
    enrolled["credentials"] = json!([{"type": "password", "value": PASSWORD}]);
    let form = json!({"search-attributes": "lastName,dateOfBirth", "unset-attributes": VALIDATED});
    let steps = Steps { form, knows_enrolled: true, ..Steps::default() };
    let site = Site::new(json!([enrolled, listed("v-wenceslao", "Wenceslao")]), steps).await;
    let before = site.user("v-villar").await;
    let mut browser = site.browser();
    let page = browser.open("registrations").await;
    let page = browser.answer(&page, &typed("Villar", "villar@example.org")).await;
    assert_eq!((page.kind(), page.status), ("sequent-message-finish", 200), "{page:?}");
    assert!(codes("villar@example.org").is_empty() && asked("Villar").is_empty());
    // It leads to a login, and nobody is logged in yet.
    let page = browser.open("auth").await;
    assert_eq!(page.kind(), "username-password", "{page:?}");
    let after = site.user("v-villar").await;
    assert_eq!((after.email, after.attributes.0), (before.email, before.attributes.0));
    // The others go on.
    let mut browser = site.browser();
    let page = browser.open("registrations").await;
    let page = browser.answer(&page, &typed("Wenceslao", "wenceslao@example.org")).await;
    assert_eq!(page.kind(), "code", "{page:?}");
}
