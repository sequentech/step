// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Certificate authorities from an address, which count when this server calls another one: `--spi-truststore-provider=url`
//! with the options `--spi-truststore-url-..`.
//!
//! Without them at the start there is no server. Later on the last good ones count until there are better ones. Which
//! authorities vouch for the certificates of voters is another question: each election event has its own.

use futures_util::future::BoxFuture;
use ironkeep::ik_core::{App, Error, Result, extend::Roots};
use std::time::Duration;
use url::Url;

pub(crate) struct Bundle;

const PROVIDER: &str = "spi-truststore--provider";
const ADDRESS: &str = "spi-truststore--url--url";
/// Seconds. Zero means that the server asks only once.
const PAUSE: &str = "spi-truststore--url--refresh-interval-seconds";
const POLICY: &str = "spi-truststore--url--hostname-verification-policy";
pub(crate) const OPTIONS: &[&str] = &[PROVIDER, ADDRESS, PAUSE, POLICY];

/// For the whole answer.
const TIMEOUT: Duration = Duration::from_secs(15);
/// Bytes. All public authorities together have about a quarter of a million.
const LARGEST: usize = 4 << 20;

impl Roots for Bundle {
    fn id(&self) -> &'static str {
        "url"
    }

    fn load<'a>(&'a self, app: &'a App) -> BoxFuture<'a, Result<String>> {
        Box::pin(async {
            let settings = Settings::read(|name| app.option(name)).map_err(Error::invalid)?;
            match settings.address {
                Some(address) => fetch(app, address).await,
                None => Ok(String::new()),
            }
        })
    }

    fn every(&self, app: &App) -> Option<Duration> {
        Settings::read(|name| app.option(name)).ok()?.pause
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Settings {
    /// None if nobody wants more authorities than the server has already.
    address: Option<Url>,
    pause: Option<Duration>,
}

impl Settings {
    /// Or what is wrong with the options: then the server does not start.
    fn read<'a>(option: impl Fn(&str) -> Option<&'a str>) -> Result<Self, String> {
        if option(PROVIDER) != Some("url") {
            if option(ADDRESS).is_some() {
                tracing::warn!("--{ADDRESS} has no effect without --{PROVIDER}=url");
            }
            return Ok(Self::default());
        }
        match option(POLICY) {
            None | Some("DEFAULT") => {}
            Some("ANY" | "WILDCARD") => {
                tracing::warn!("--{POLICY} has no effect: the names of servers always have to be right");
            }
            Some(_) => return Err(format!("--{POLICY} is none of DEFAULT, ANY and WILDCARD")),
        }
        let pause = option(PAUSE).map_or(Ok(0), str::parse::<i64>);
        let pause = pause.map_err(|_| format!("--{PAUSE} is not a number"))?;
        let pause = u64::try_from(pause).ok().filter(|&seconds| seconds > 0).map(Duration::from_secs);
        let Some(address) = option(ADDRESS) else { return Ok(Self::default()) };
        let address = Url::parse(address).ok().filter(|url| matches!(url.scheme(), "http" | "https"));
        let address = address.ok_or_else(|| {
            format!(
                "--{ADDRESS} is not an address that starts with http:// or https://; files are for --truststore-paths"
            )
        })?;
        Ok(Self { address: Some(address), pause })
    }
}

/// What the address has. The server looks itself whether these are certificates.
async fn fetch(app: &App, address: Url) -> Result<String> {
    // What follows the question mark may be a signature that opens the document.
    let place = format!("{}{}", address.origin().ascii_serialization(), address.path());
    let (status, body) = app.fetch(app.http.get(address).timeout(TIMEOUT), LARGEST).await?;
    if !(200..300).contains(&status) {
        return Err(Error::invalid(format!("{place} answers with the status {status}")));
    }
    if body.trim_ascii().is_empty() {
        tracing::warn!("there are no certificates at {place}");
    }
    // There may be names in any alphabet between the certificates.
    Ok(String::from_utf8_lossy(&body).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, extract::State, http::StatusCode, routing::get};
    use ik_testkit::{TestApp, set_options};
    use ironkeep::ik_crypto::{SigAlg, SigningKey, cert};
    use std::sync::{Arc, Mutex};

    fn read(options: &[(&str, &'static str)]) -> Result<Settings, String> {
        Settings::read(|name| options.iter().find(|(known, _)| *known == name).map(|(_, value)| *value))
    }

    #[test]
    fn options_say_where_and_how_often() {
        let (url, place) = ((PROVIDER, "url"), (ADDRESS, "https://ca.example.org/all.pem?signature=s"));
        let settings =
            |pause: Option<u64>| Settings { address: Url::parse(place.1).ok(), pause: pause.map(Duration::from_secs) };
        for (options, wanted) in [
            (vec![], Settings::default()),
            (vec![(PROVIDER, "file"), place, (PAUSE, "60")], Settings::default()),
            (vec![place], Settings::default()),
            // The same provider brings the authorities of election events, which need no address.
            (vec![url, (PAUSE, "60")], Settings::default()),
            (vec![url, place], settings(None)),
            (vec![url, place, (PAUSE, "0")], settings(None)),
            (vec![url, place, (PAUSE, "-5")], settings(None)),
            (vec![url, place, (PAUSE, "3600"), (POLICY, "DEFAULT")], settings(Some(3600))),
            (vec![url, place, (POLICY, "ANY")], settings(None)),
        ] {
            assert_eq!(read(&options), Ok(wanted), "{options:?}");
        }
        for (name, value) in [
            (PAUSE, "often"),
            (POLICY, "invalid-policy"),
            (ADDRESS, "file:///etc/ca.pem"),
            (ADDRESS, "ca.example.org/all.pem"),
        ] {
            let error = read(&[url, (name, value)]).unwrap_err();
            assert!(error.contains(name), "{error}");
        }
    }

    type Answer = Arc<Mutex<(StatusCode, Vec<u8>)>>;

    /// Something that serves whatever is in the variable, and its address.
    async fn authorities() -> (Answer, String) {
        let answer: Answer = Arc::default();
        let serve = async |State(answer): State<Answer>| answer.lock().unwrap().clone();
        let router = Router::new().route("/all.pem", get(serve)).with_state(Arc::clone(&answer));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/all.pem?signature=hidden", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await });
        (answer, address)
    }

    #[tokio::test]
    async fn the_last_good_authorities_count() {
        let (answer, address) = authorities().await;
        set_options(&[("spi-truststore-provider", "url"), ("spi-truststore-url-url", &address), (PAUSE, "60")]);
        ironkeep::install(vec![crate::EXTENSION]);
        let app = TestApp::new().await;
        assert_eq!(Bundle.every(&app), Some(Duration::from_secs(60)));

        let make = |name: &str| {
            let key = SigningKey::generate(SigAlg::ES256, 0).unwrap();
            cert::self_signed(&key, name, 0, 4_000_000_000).unwrap()
        };
        let (one, two) = (make("one"), make("two"));
        let both = format!("# Autorità\n{}\n{}", cert::pem(&one), cert::pem(&two));
        let is = |status: u16, body: &[u8]| {
            *answer.lock().unwrap() = (StatusCode::from_u16(status).unwrap(), body.to_vec());
        };

        // Without an answer that has them the server does not start.
        is(503, both.as_bytes());
        let error = app.load_roots().await.unwrap_err().to_string();
        assert!(error.contains("503") && !error.contains("hidden"), "{error}");
        assert!(app.trust.named().is_empty());

        is(200, both.as_bytes());
        app.load_roots().await.unwrap();
        assert_eq!(app.trust.named(), [one.clone(), two]);
        for (status, body) in [
            (500, Vec::new()),
            (404, both.clone().into_bytes()),
            (302, Vec::new()),
            (200, b"<html>Please log in</html>".to_vec()),
            (200, b"-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----".to_vec()),
            (200, vec![b'#'; LARGEST + 1]),
        ] {
            is(status, &body);
            assert!(app.load_roots().await.is_err(), "{status}");
            assert_eq!(app.trust.named().len(), 2, "{status}");
        }
        // Whoever takes one away wants that it does not count anymore.
        is(200, cert::pem(&one).as_bytes());
        app.load_roots().await.unwrap();
        assert_eq!(app.trust.named(), [one]);
        is(200, b"");
        app.load_roots().await.unwrap();
        assert!(app.trust.named().is_empty());
    }
}
