// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Logins with the certificate of a person: `x509-cert-classifier` notes who issued it, so that the flow can go on in the
//! way for this authority, and `x509-user-resolution` checks it and finds the user.
//!
//! A certificate comes from the connection, or from a header that the proxy sets which ended it. Everybody can send a
//! header, and a certificate is no secret. So one is only read if the server is configured for such a proxy, or if the
//! proxy proves itself with the secret of the step.

mod identity;
mod presented;

use crate::settings::{has, is_on, note};
use futures_util::future::BoxFuture;
use identity::{Finder, Source};
use ironkeep::{
    ik_core::{Realm, Result, mapper::attribute_values},
    ik_crypto::cert::{self, CertInfo},
    ik_login::{Button, Kind, Level, Move, Page, Turn, Weight, extend::Step},
    ik_store::{self, UserFilter, UserRow},
    ik_web::Params,
};
use presented::Chain;

pub(crate) struct Classifier;
pub(crate) struct Resolution;

/// Notes, and details of events with the same names: who issued the certificate, and why there will be no login. Flows
/// have conditions about them.
const CERT_TYPE: &str = "cert-type";
const DENY_TYPE: &str = "deny-type";
/// Details of events.
const SUBJECT: &str = "voter_cert_subject_dn";
const ISSUER: &str = "ca_cert_issuer_cn";
/// What stands there if there is no certificate, or no name in it.
const NONE: &str = "none";

const NOT_PROVIDED: &str = "cert-not-provided";
const NOT_FOUND: &str = "user-not-found";
const DENIED: &str = "access-denied";

impl Step for Classifier {
    fn id(&self) -> &'static str {
        "x509-cert-classifier"
    }

    fn is_silent(&self) -> bool {
        true
    }

    fn is_ready(&self, _: &Realm) -> bool {
        false
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let name = turn.setting("cert-header-name").map(str::trim).filter(|name| !name.is_empty());
            let certificate =
                presented::read(turn, name).and_then(|chain| cert::info(chain.certificates.first()?).ok());
            let Some(certificate) = certificate else {
                turn.set_note(DENY_TYPE, NOT_PROVIDED);
                for (name, value) in [(DENY_TYPE, NOT_PROVIDED), (SUBJECT, NONE), (ISSUER, NONE)] {
                    turn.detail(name, value);
                }
                return Ok(Move::Skip);
            };
            let issuer = common_name(&certificate.issuer).unwrap_or(NONE);
            turn.set_note(CERT_TYPE, issuer);
            turn.detail(SUBJECT, certificate.subject.as_str());
            turn.detail(ISSUER, issuer);
            Ok(Move::Pass)
        })
    }
}

/// The first `CN` of a name. It ends at the first comma, also at one that is a part of it: the flows of realms have the
/// names in this form.
fn common_name(name: &str) -> Option<&str> {
    name.split(',').find_map(|part| part.trim().strip_prefix("CN="))
}

/// What the check of a certificate came to.
enum Found {
    User(Box<UserRow>),
    /// There is no certificate, so there is nothing to say about it.
    Nothing,
    /// With the error for events.
    Nobody(&'static str),
}

impl Step for Resolution {
    fn id(&self) -> &'static str {
        "x509-user-resolution"
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let user = match resolve(turn).await? {
                Found::User(user) => user,
                Found::Nothing => return Ok(deny(turn, DENIED)),
                Found::Nobody(error) => {
                    turn.wrong(error).await;
                    let is_unknown = matches!(error, "user_not_found" | "user_disabled");
                    return Ok(deny(turn, if is_unknown { NOT_FOUND } else { DENIED }));
                }
            };
            if has(turn, "x509-cert-auth.confirmation-page-disallowed") {
                return Ok(enter(turn, *user));
            }
            Ok(confirmation(turn, &user))
        })
    }

    /// The certificate comes with this request too, so it is checked again, and the page has nothing to tell us.
    fn answer<'a>(&'a self, turn: &'a mut Turn, form: &'a Params) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            if form.given("cancel").is_some() {
                return Ok(Move::Skip);
            }
            match resolve(turn).await? {
                Found::User(user) if form.given("login").is_some() => Ok(enter(turn, *user)),
                _ => self.start(turn).await,
            }
        })
    }
}

/// Notes for the flow why nobody gets in this way, unless an earlier step knows it better.
fn deny(turn: &mut Turn, reason: &str) -> Move {
    if note(turn, DENY_TYPE).is_none() {
        turn.set_note(DENY_TYPE, reason);
        turn.detail(DENY_TYPE, reason);
    }
    Move::Skip
}

fn enter(turn: &mut Turn, user: UserRow) -> Move {
    turn.set_user(user);
    // Only those who have the key could show the certificate, wherever they keep it.
    turn.proven_by("swk");
    Move::Pass
}

fn confirmation(turn: &Turn, user: &UserRow) -> Move {
    let texts = &turn.texts;
    let page = Page::new(Kind::Info, texts.get("clientCertificate", &[])).message(Level::Info, &user.username);
    let buttons = vec![
        Button::primary(texts.get("doContinue", &[])).named("login", "true"),
        Button::new(Weight::Secondary, texts.get("doIgnore", &[])).named("cancel", "true"),
    ];
    page.form(Vec::new(), buttons).into()
}

async fn resolve(turn: &mut Turn) -> Result<Found> {
    let Some(chain) = presented::read(turn, None) else { return Ok(Found::Nothing) };
    let Some(leaf) = chain.certificates.first() else { return Ok(Found::Nothing) };
    let Ok(info) = cert::info(leaf) else { return Ok(Found::Nothing) };
    turn.detail("x509_cert_serial_number", info.serial.as_str());
    turn.detail("x509_cert_subject_distinguished_name", info.subject.as_str());
    turn.detail("x509_cert_issuer_distinguished_name", info.issuer.as_str());
    if let Err(problem) = check(turn, &chain, &info).await {
        tracing::warn!(realm = turn.realm.name, problem, "a certificate does not count");
        return Ok(Found::Nobody("invalid_user_credentials"));
    }
    let source = turn.setting("x509-cert-auth.mapping-source-selection");
    let pattern = turn.setting("x509-cert-auth.regular-expression").unwrap_or("(.*?)(?:$)");
    let name = source.map_or(Some(Source::Subject), Source::new).and_then(|source| source.read(&info, pattern));
    let Some(name) = name else { return Ok(Found::Nobody("invalid_user_credentials")) };
    turn.detail("username", name.as_str());

    let conn = turn.web.store.get().await?;
    let user = match Finder::new(turn.setting("x509-cert-auth.mapper-selection")) {
        Finder::Name => turn.web.find_user(&conn, &turn.realm, &name).await?,
        Finder::Attribute => {
            let attribute = turn.setting("x509-cert-auth.mapper-selection.user-attribute-name");
            let attribute = attribute.unwrap_or("usercertificate");
            let attributes = vec![(attribute.to_owned(), name.clone())];
            let filter = UserFilter { attributes, people: true, ..UserFilter::default() };
            let mut users = conn.users(&turn.realm.id, &filter, ik_store::Page::new(0, 10)).await?;
            // The search does not look at the case of letters, but a certificate means it.
            users.retain(|user| attribute_values(user, attribute).contains(&name));
            let user = users.pop();
            // If it could be somebody else as well, it is nobody.
            if !users.is_empty() {
                return Ok(Found::Nobody("invalid_user_credentials"));
            }
            user
        }
    };
    let Some(user) = user else { return Ok(Found::Nobody("user_not_found")) };
    let failure = turn.web.failures(&conn, &turn.realm, &user.id).await?;
    if failure.is_out || !user.enabled || user.service_client.is_some() {
        return Ok(Found::Nobody("user_disabled"));
    }
    if turn.realm.settings.brute_force.enabled && failure.locked_until > turn.web.clock.now() {
        return Ok(Found::Nobody("user_temporarily_disabled"));
    }
    Ok(Found::User(Box::new(user)))
}

/// Settings that demand something that nobody does here. A step that has one of them lets nobody in.
const UNKNOWN: [&str; 6] = [
    "x509-cert-auth.crl-checking-enabled",
    "x509-cert-auth.crldp-checking-enabled",
    "x509-cert-auth.ocsp-checking-enabled",
    "x509-cert-auth.certificate-policy",
    "x509-cert-auth.canonical-dn-enabled",
    "x509-cert-auth.serialnumber-hex-enabled",
];

/// Whether the certificate counts: an authority of the realm has signed it, it has not expired, and it is for this.
async fn check(turn: &Turn, chain: &Chain, info: &CertInfo) -> std::result::Result<(), &'static str> {
    if UNKNOWN.iter().any(|name| turn.setting(name).is_some_and(|value| !value.eq_ignore_ascii_case("false"))) {
        return Err("the step demands something that this server does not do");
    }
    check_usage(turn.setting("x509-cert-auth.keyusage"), turn.setting("x509-cert-auth.extendedkeyusage"), info)?;
    // The server itself has checked those that come with the connection, but against the authorities of all realms.
    if chain.is_checked && !is_on(turn.setting("x509-cert-auth.revalidate-certificate-enabled")) {
        return Ok(());
    }
    let roots = presented::roots(turn).await;
    if roots.is_empty() {
        return Err("the realm has no certificates of authorities");
    }
    cert::check_chain(&chain.certificates, &roots, turn.web.clock.now()).map_err(|_| "no authority vouches for it")
}

/// Whether the certificate says that it is for what the settings want. They are lists with commas.
fn check_usage(usage: Option<&str>, purposes: Option<&str>, info: &CertInfo) -> std::result::Result<(), &'static str> {
    let wanted = |list: Option<&str>| {
        let names = list.unwrap_or_default().split(',').map(|name| name.trim().to_owned());
        names.filter(|name| !name.is_empty()).collect::<Vec<_>>()
    };
    let has_usage = |name: &String| info.key_usage.iter().flatten().any(|usage| usage.eq_ignore_ascii_case(name));
    if info.key_usage.is_some() && !wanted(usage).iter().all(has_usage) {
        return Err("it is for another usage");
    }
    let has_purpose = |name: &String| {
        let id =
            PURPOSES.iter().find(|(known, _)| known.eq_ignore_ascii_case(name)).map_or(name.as_str(), |(_, id)| id);
        info.extended_key_usage.iter().flatten().any(|purpose| purpose == id)
    };
    if info.extended_key_usage.is_some() && !wanted(purposes).iter().all(has_purpose) {
        return Err("it is for another purpose");
    }
    Ok(())
}

const PURPOSES: [(&str, &str); 6] = [
    ("serverAuth", "1.3.6.1.5.5.7.3.1"),
    ("clientAuth", "1.3.6.1.5.5.7.3.2"),
    ("codeSigning", "1.3.6.1.5.5.7.3.3"),
    ("emailProtection", "1.3.6.1.5.5.7.3.4"),
    ("timeStamping", "1.3.6.1.5.5.7.3.8"),
    ("OCSPSigning", "1.3.6.1.5.5.7.3.9"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use ironkeep::ik_crypto::{SigAlg, SigningKey};

    #[test]
    fn issuers_are_known_by_their_common_name() {
        for (name, expected) in [
            ("CN=Some CA,OU=Offices,O=Org,C=ES", Some("Some CA")),
            ("O=Org, CN=Some CA, C=ES", Some("Some CA")),
            ("CN=One,CN=Two", Some("One")),
            ("CN=Some\\, CA,C=ES", Some("Some\\")),
            ("O=Org,C=ES", None),
            ("", None),
        ] {
            assert_eq!(common_name(name), expected, "{name}");
        }
    }

    #[test]
    fn certificates_have_to_be_for_this() {
        let key = SigningKey::generate(SigAlg::ES256, 0).unwrap();
        let info = cert::info(&cert::self_signed(&key, "ada", 0, 1000).unwrap()).unwrap();
        let info = CertInfo {
            key_usage: Some(vec!["digitalSignature", "keyAgreement"]),
            extended_key_usage: Some(vec!["1.3.6.1.5.5.7.3.2".to_owned(), "1.2.3".to_owned()]),
            ..info
        };
        for (usage, purposes, is_good) in [
            (None, None, true),
            (Some("digitalSignature"), None, true),
            (Some("digitalSignature, keyAgreement"), Some("clientAuth,1.2.3"), true),
            (Some("keyCertSign"), None, false),
            (Some("digitalSignature,keyCertSign"), None, false),
            (None, Some("serverAuth"), false),
            (Some(","), Some(" "), true),
        ] {
            assert_eq!(check_usage(usage, purposes, &info).is_ok(), is_good, "{usage:?} {purposes:?}");
        }
        // Those that say nothing are for everything.
        let info = CertInfo { key_usage: None, extended_key_usage: None, ..info };
        assert!(check_usage(Some("keyCertSign"), Some("serverAuth"), &info).is_ok());
    }
}
