// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What all pages for logging in have besides the look of the realm, and in which language they are.

use crate::settings::{self, Settings};
use ironkeep::{
    ik_core::{
        Realm,
        text::{Block, BlockKind, Rich, Span, Texts, Wishes},
    },
    ik_crypto::Secret,
    ik_login::{
        Kind, Page,
        extend::{Surround, View},
    },
    ik_web::{self, Call},
};
use sequent_common::pin::Pin;
use serde_json::json;
use std::sync::LazyLock;

/// The language that somebody has chosen in one of the portals. It ends with the browser's session, and is the primary part
/// of a tag, except for Catalan, which the portals call `cat`.
const LANGUAGE_COOKIE: &str = "USER_LANGUAGE";

pub struct Pages;

impl Surround for Pages {
    fn page(&self, view: &View<'_>, page: &mut Page) {
        let settings = Settings::of(view.realm);
        if settings.accessibility {
            let data = settings::accessibility_data(view.texts);
            page.element("sequent-accessibility", "theme/web/accessibility.js", data);
        }
        let language = is_decided(view.realm).then(|| language_for_portals(view)).flatten();
        let data = json!({"cookie": LANGUAGE_COOKIE, "language": language});
        page.element("sequent-language", "theme/web/language.js", data);
        page.footer = footer(view.texts, &VERSION);
        if is_registration(&view.call.path) {
            // Nobody has to show their screen to vote.
            page.forbid("display-capture");
        }
        if matches!(page.kind, Kind::UsernamePassword | Kind::Username) {
            login(settings, view, page);
        }
        if matches!(page.kind, Kind::UsernamePassword | Kind::Password)
            && let Some(pin) = Pin::of(view.realm)
        {
            ask_for_pin(&pin, view.texts, page);
        }
    }

    fn password(&self, realm: &Realm, typed: Secret) -> Secret {
        let digits = Pin::of(realm).and_then(|pin| pin.digits(typed.expose()));
        digits.map_or(typed, Secret::new)
    }

    fn language<'a>(&self, call: &'a Call, realm: &'a Realm, wishes: &mut Wishes<'a>) {
        if !is_decided(realm) {
            return;
        }
        // What the browser, the application or the account say does not count, only what somebody has chosen here or in a portal.
        *wishes = Wishes {
            kc_locale: wishes.kc_locale,
            cookie: chosen(call).or(wishes.cookie),
            accept_language: forced(realm),
            ..Wishes::default()
        };
    }
}

/// `language_detection_policy`: whether the realm decides about the language, until somebody chooses another one.
fn is_decided(realm: &Realm) -> bool {
    realm.attribute("language_detection_policy") == Some("force-default")
}

/// With which language the portals go on: that of the page, or the one that the realm wants if it is not among those of the
/// realm. If somebody has chosen such a language, there is nothing to say: the choice stays as it is.
fn language_for_portals<'a>(view: &View<'a>) -> Option<&'a str> {
    let is_here = |tag: &str| {
        let shown = view.realm.choose_locale(&Wishes { cookie: Some(tag), ..Wishes::default() });
        primary(shown).eq_ignore_ascii_case(primary(tag))
    };
    match chosen(view.call) {
        Some(tag) => is_here(tag).then(|| view.texts.locale()),
        None => forced(view.realm).filter(|tag| !is_here(tag)).or_else(|| Some(view.texts.locale())),
    }
}

/// What somebody has chosen in a portal.
fn chosen(call: &Call) -> Option<&str> {
    ik_web::cookie(&call.headers, LANGUAGE_COOKIE).map(of_portal)
}

fn forced(realm: &Realm) -> Option<&str> {
    realm.attribute("forced_language_code").map(of_portal)
}

/// A tag without its region.
fn primary(tag: &str) -> &str {
    tag.split(['-', '_']).next().unwrap_or(tag)
}

/// The tag of a language that the portals know by a name of their own.
fn of_portal(name: &str) -> &str {
    if name.eq_ignore_ascii_case("cat") { "ca" } else { name }
}

fn is_registration(path: &str) -> bool {
    ["/login-actions/registration", "/protocol/openid-connect/registrations"].iter().any(|end| path.ends_with(end))
}

/// The password of the realm is a PIN. Whoever types a wrong one reads that, whether or not there is such a name.
fn ask_for_pin(pin: &Pin, texts: &Texts, page: &mut Page) {
    let Some(form) = &mut page.form else { return };
    for field in form.fields.iter_mut().filter(|field| ["username", "password"].contains(&field.name.as_ref())) {
        field.error = field.error.take().map(|_| Pin::error(texts));
        if field.name == "password" {
            pin.ask(texts, field);
        }
    }
}

/// The page that asks who somebody is, with their password or without.
fn login(settings: Settings, view: &View<'_>, page: &mut Page) {
    let text = |key: &str| view.texts.optional(key, &[]).filter(|text| !text.trim().is_empty());
    page.text = page.text.take().or_else(|| text("loginAccountSubtitle").map(Into::into));
    let Some(form) = &mut page.form else { return };
    let hint = view.wish.and_then(|wish| wish.login_hint.as_deref()).filter(|hint| !hint.is_empty());
    match form.fields.iter_mut().find(|field| field.name == "username") {
        Some(field) => {
            field.help = field.help.take().or_else(|| text("loginUsernameHint").map(Into::into));
            field.readonly |= settings.locks_hinted_username && hint.is_some() && field.value.as_deref() == hint;
        }
        // Forms with other questions in place of the name can ask for the credential first.
        None if settings.credential_first => {
            if let Some(at) = form.fields.iter().position(|field| field.name == "password") {
                form.fields.iter_mut().for_each(|field| field.autofocus = false);
                if let Some(before) = form.fields.get_mut(..=at) {
                    before.rotate_right(1);
                }
                form.fields.iter_mut().take(1).for_each(|field| field.autofocus = true);
            }
        }
        None => {}
    }
}

/// The version of the platform that is running, and the number of its sources.
struct Version {
    version: Option<String>,
    hash: Option<String>,
}

static VERSION: LazyLock<Version> = LazyLock::new(|| Version::of(|name| std::env::var(name).ok()));

impl Version {
    fn of(variable: impl Fn(&str) -> Option<String>) -> Self {
        let read = |name: &str| variable(name).map(|value| value.trim().to_owned()).filter(|value| !value.is_empty());
        Self { version: read("APP_RELEASE").or_else(|| read("APP_VERSION")), hash: read("APP_HASH") }
    }
}

/// The words of the realm, and then the version.
fn footer(texts: &Texts, version: &Version) -> Option<Rich> {
    let mut words = texts.rich("loginFooter", &[]).unwrap_or_default();
    let known = [("system.version", &version.version), ("system.hash", &version.hash)];
    let known: Vec<_> =
        known.iter().filter_map(|(key, value)| Some(format!("{} {}", texts.get(key, &[]), value.as_ref()?))).collect();
    if !known.is_empty() {
        let span = Span { text: known.join(" · "), strong: false, em: false, href: None };
        words.0.push(Block { kind: BlockKind::Paragraph, spans: vec![span] });
    }
    Some(words).filter(|words| !words.0.is_empty())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn the_footer_names_the_version_if_there_is_one() {
        ironkeep::install(vec![crate::EXTENSION]);
        let texts = Texts::ours("en");
        let of = |list: &[(&str, &str)]| {
            let read = |name: &str| list.iter().find(|(known, _)| *known == name).map(|(_, value)| (*value).to_owned());
            footer(&texts, &Version::of(read)).map(|words| {
                words.0.iter().flat_map(|block| &block.spans).map(|span| span.text.clone()).collect::<Vec<_>>()
            })
        };
        assert_eq!(of(&[]).unwrap(), ["Powered by Sequent Tech Inc"]);
        assert_eq!(of(&[("APP_VERSION", "v1"), ("APP_HASH", " ")]).unwrap()[1], "Version: v1");
        let all = [("APP_VERSION", "v1"), ("APP_RELEASE", "v1.2"), ("APP_HASH", "abc")];
        assert_eq!(of(&all).unwrap()[1], "Version: v1.2 · Hash: abc");
    }

    #[test]
    fn registrations_have_two_addresses() {
        assert!(is_registration("/realms/r/login-actions/registration"));
        assert!(is_registration("/realms/r/protocol/openid-connect/registrations"));
        assert!(!is_registration("/realms/r/login-actions/authenticate"));
    }
}
