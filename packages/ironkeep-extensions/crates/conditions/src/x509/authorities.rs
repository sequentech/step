// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Which authorities vouch for the people of a realm: those of an election event for its own realm and for nothing else,
//! and those of the server for all other realms.

use ironkeep::{
    ik_core::{App, PublicKeys},
    ik_crypto::cert,
};
use sequent_common::realm_name::EventRealm;
use std::{
    collections::HashMap,
    env,
    sync::{Arc, LazyLock, Mutex, PoisonError},
};

/// The crate for operations brings these into the server.
const PROVIDER: &str = "spi-truststore--provider";
const ADDRESS: &str = "spi-truststore--url--url";

/// The certificates of an election event, as Harvest tells them. The server keeps them for some minutes.
struct OfEvent(Vec<Vec<u8>>);

impl PublicKeys for OfEvent {
    fn read(document: &[u8]) -> std::result::Result<Self, String> {
        let text = std::str::from_utf8(document).map_err(|error| error.to_string())?;
        // Without the lines of PEM around it, any text could be taken for a certificate.
        let certificates = if text.contains("-----BEGIN") { cert::from_pem(text) } else { Vec::new() };
        // An event without authorities has an empty document. Any other one is a mistake.
        let is_mistake = !text.trim().is_empty() && !certificates.iter().any(|der| cert::info(der).is_ok());
        if is_mistake {
            return Err("there are no certificates in it".to_owned());
        }
        Ok(Self(certificates))
    }

    fn weight(&self) -> usize {
        self.0.iter().map(Vec::capacity).sum()
    }
}

/// The certificates (DER) of the authorities that vouch for the people of a realm.
pub(super) async fn authorities(app: &App, realm: &str) -> Vec<Vec<u8>> {
    let harvest = env::var("HARVEST_DOMAIN").ok();
    of_people(app, realm, harvest.as_deref().map(str::trim).filter(|domain| !domain.is_empty())).await
}

/// The last answer about each event, by its address. It counts until there is another one, however long Harvest needs for
/// that: otherwise nobody with a certificate could log in meanwhile.
static LAST: LazyLock<Mutex<HashMap<String, Arc<OfEvent>>>> = LazyLock::new(Mutex::default);

/// Who can log in to one event must not get into another one. If nobody has ever said which authorities an event has, it
/// has none.
async fn of_people(app: &App, realm: &str, harvest: Option<&str>) -> Vec<Vec<u8>> {
    let event = match EventRealm::parse(realm) {
        Some(realm) => realm.event,
        // Nobody takes the realm of an event for another one because its name is not quite right.
        None if realm.contains("-event-") => return Vec::new(),
        None => return app.trust.named(),
    };
    let Some(harvest) = harvest else {
        // Only those whom whoever runs the server has named by an address can stand in for them.
        let is_named = app.option(PROVIDER) == Some("url") && app.option(ADDRESS).is_some();
        return if is_named { app.trust.named() } else { Vec::new() };
    };
    if !event.chars().all(|letter| letter.is_ascii_alphanumeric() || "-_".contains(letter)) {
        return Vec::new();
    }
    let origin = if harvest.contains("://") { harvest.to_owned() } else { format!("http://{harvest}") };
    let address = format!("{}/election-event/{event}/certificate-authorities/pem", origin.trim_end_matches('/'));
    let answer = app.published::<OfEvent>(&address, |_| true).await;
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    match answer {
        Ok(known) => {
            last.insert(address, Arc::clone(&known));
            known.0.clone()
        }
        Err(error) => {
            let known = last.get(&address);
            let has_last = known.is_some();
            tracing::warn!(realm, has_last, "nobody says which authorities vouch for the people of an event: {error}");
            known.map(|known| known.0.clone()).unwrap_or_default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, extract::Path, http::StatusCode, routing::get};
    use ik_testkit::{TestApp, set_options};
    use ironkeep::ik_crypto::{SigAlg, SigningKey};

    fn certificate(name: &str) -> Vec<u8> {
        let key = SigningKey::generate(SigAlg::ES256, 0).unwrap();
        cert::self_signed(&key, name, 0, 4_000_000_000).unwrap()
    }

    /// Harvest, which knows the authority of the event `one`. The event `two` has none.
    async fn harvest(of_one: String) -> String {
        let answer = move |Path(event): Path<String>| async move {
            match event.as_str() {
                "one" => (StatusCode::OK, of_one),
                "two" => (StatusCode::OK, String::new()),
                _ => (StatusCode::NOT_FOUND, String::new()),
            }
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let router = Router::new().route("/election-event/{event}/certificate-authorities/pem", get(answer));
        tokio::spawn(async move { axum::serve(listener, router).await });
        address
    }

    #[tokio::test]
    async fn the_authorities_of_an_event_count_only_there() {
        let app = TestApp::new().await;
        let (all, one) = (certificate("all"), certificate("one"));
        app.trust.bring("test", cert::pem(&all).as_bytes()).unwrap();
        let harvest = harvest(cert::pem(&one)).await;
        for (realm, harvest, expected) in [
            ("master", Some(harvest.as_str()), vec![&all]),
            ("tenant-a", Some(&harvest), vec![&all]),
            ("tenant-a-event-one", Some(&harvest), vec![&one]),
            ("tenant-a-event-two", Some(&harvest), vec![]),
            ("tenant-a-event-three", Some(&harvest), vec![]),
            ("tenant-a-event-../one", Some(&harvest), vec![]),
            ("tenant-a-event-one", Some("127.0.0.1:1"), vec![]),
            ("tenant-a-event-one", None, vec![]),
            ("a-event-one", Some(&harvest), vec![]),
        ] {
            let found = of_people(&app, realm, harvest).await;
            assert_eq!(found.iter().collect::<Vec<_>>(), expected, "{realm} {harvest:?}");
        }
    }

    /// The keys that other servers publish are fetched again after ten minutes.
    #[tokio::test]
    async fn the_last_answer_counts_until_there_is_another_one() {
        let (one, two) = (certificate("one"), certificate("two"));
        let answer = Arc::new(Mutex::new((StatusCode::INTERNAL_SERVER_ERROR, String::new())));
        let answers = Arc::clone(&answer);
        let serve = move || async move { answers.lock().unwrap().clone() };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let harvest = listener.local_addr().unwrap().to_string();
        let router = Router::new().route("/election-event/one/certificate-authorities/pem", get(serve));
        tokio::spawn(async move { axum::serve(listener, router).await });

        let app = TestApp::new().await;
        let (ok, broken) = (StatusCode::OK, StatusCode::INTERNAL_SERVER_ERROR);
        let nonsense = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----";
        for (status, text, expected) in [
            (broken, String::new(), vec![]),
            (ok, cert::pem(&one), vec![&one]),
            (broken, String::new(), vec![&one]),
            (StatusCode::NOT_FOUND, String::new(), vec![&one]),
            (ok, "<html>Please log in</html>".to_owned(), vec![&one]),
            (ok, nonsense.to_owned(), vec![&one]),
            (ok, cert::pem(&two), vec![&two]),
            // Whoever takes one away wants that it does not count anymore.
            (ok, "\n".to_owned(), vec![]),
            (broken, String::new(), vec![]),
        ] {
            *answer.lock().unwrap() = (status, text.clone());
            app.clock.advance(11 * 60);
            let found = of_people(&app, "tenant-a-event-one", Some(&harvest)).await;
            assert_eq!(found.iter().collect::<Vec<_>>(), expected, "{status} {text}");
        }
    }

    #[tokio::test]
    async fn only_an_address_can_stand_in_for_those_of_events() {
        set_options(&[(PROVIDER, "url"), (ADDRESS, "http://authorities.test/all.pem")]);
        let (app, all, one) = (TestApp::new().await, certificate("all"), certificate("one"));
        app.trust.bring("test", cert::pem(&all).as_bytes()).unwrap();
        assert_eq!(of_people(&app, "tenant-a-event-one", None).await, [all]);
        // An event that says which they are has only these.
        let harvest = harvest(cert::pem(&one)).await;
        assert_eq!(of_people(&app, "tenant-a-event-one", Some(&harvest)).await, [one]);
        assert!(of_people(&app, "tenant-a-event-two", Some(&harvest)).await.is_empty());
    }
}
