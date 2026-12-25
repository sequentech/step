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
use std::env;

/// The crate for operations brings these into the server.
const PROVIDER: &str = "spi-truststore--provider";
const ADDRESS: &str = "spi-truststore--url--url";

/// The certificates of an election event, as Harvest tells them. The server keeps them for some minutes.
struct OfEvent(Vec<Vec<u8>>);

impl PublicKeys for OfEvent {
    fn read(document: &[u8]) -> std::result::Result<Self, String> {
        let text = std::str::from_utf8(document).map_err(|error| error.to_string())?;
        // Without the lines of PEM around it, any text could be taken for a certificate.
        Ok(Self(if text.contains("-----BEGIN") { cert::from_pem(text) } else { Vec::new() }))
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

/// Who can log in to one event must not get into another one. If nobody can say which authorities an event has, it has
/// none.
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
    match app.published::<OfEvent>(&address, |_| true).await {
        Ok(known) => known.0.clone(),
        Err(error) => {
            tracing::warn!(realm, "nobody says which authorities vouch for the people of an event: {error}");
            Vec::new()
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
