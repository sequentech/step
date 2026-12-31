// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Signatures of AWS, version 4.

use super::credentials::Credentials;
use ironkeep::ik_crypto::{
    digest::{hmac_sha256, sha256},
    encoding::hex,
};
use sequent_common::moment::date;
use url::Url;

const ALGORITHM: &str = "AWS4-HMAC-SHA256";

/// Where and when a signature counts.
#[derive(Clone, Copy, Debug)]
pub struct Scope<'a> {
    pub region: &'a str,
    pub service: &'a str,
    /// Since 1970.
    pub seconds: i64,
}

/// The headers that a request needs besides `headers`, which are signed too. Their names are in lower case.
pub fn sign(
    credentials: &Credentials,
    scope: &Scope<'_>,
    method: &str,
    url: &Url,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Vec<(&'static str, String)> {
    let time = timestamp(scope.seconds);
    let day = time.get(..8).unwrap_or_default();
    let mut added = vec![("x-amz-date", time.clone())];
    if let Some(token) = &credentials.session {
        added.push(("x-amz-security-token", token.expose().to_owned()));
    }

    let host = host(url);
    let mut signed: Vec<(&str, &str)> = headers.to_vec();
    signed.push(("host", &host));
    signed.extend(added.iter().map(|(name, value)| (*name, value.as_str())));
    signed.sort_unstable();
    let names = signed.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(";");
    let lines: String = signed.iter().map(|(name, value)| format!("{name}:{}\n", squeeze(value))).collect();

    let (path, query) = (path(url), query(url));
    let request = format!("{method}\n{path}\n{query}\n{lines}\n{names}\n{}", hex(sha256(body)));
    let place = format!("{day}/{}/{}/aws4_request", scope.region, scope.service);
    let text = format!("{ALGORITHM}\n{time}\n{place}\n{}", hex(sha256(request.as_bytes())));

    let first = format!("AWS4{}", credentials.secret_key.expose());
    let key = [day, scope.region, scope.service, "aws4_request"]
        .into_iter()
        .fold(first.into_bytes(), |key, part| hmac_sha256(&key, part.as_bytes()).to_vec());
    let signature = hex(hmac_sha256(&key, text.as_bytes()));
    let id = &credentials.access_key;
    let header = format!("{ALGORITHM} Credential={id}/{place}, SignedHeaders={names}, Signature={signature}");
    added.push(("authorization", header));
    added
}

fn host(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    url.port().map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"))
}

/// Without space around it, and with only one between words.
fn squeeze(value: &str) -> String {
    value.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

/// Each part is encoded once more than in the address itself.
fn path(url: &Url) -> String {
    let path = url.path().split('/').map(encode).collect::<Vec<_>>().join("/");
    if path.is_empty() { "/".to_owned() } else { path }
}

fn query(url: &Url) -> String {
    let mut pairs: Vec<_> = url.query_pairs().map(|(name, value)| (encode(&name), encode(&value))).collect();
    pairs.sort_unstable();
    pairs.iter().map(|(name, value)| format!("{name}={value}")).collect::<Vec<_>>().join("&")
}

/// Everything but letters, digits and `-_.~` as `%` with two digits.
fn encode(text: &str) -> String {
    text.bytes().fold(String::new(), |mut all, byte| {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            all.push(char::from(byte));
        } else {
            all.push('%');
            all.push_str(&hex([byte]).to_uppercase());
        }
        all
    })
}

/// Such as `20150830T123600Z`.
fn timestamp(seconds: i64) -> String {
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let (year, month, day) = date(days);
    format!("{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z", rest / 3600, rest / 60 % 60, rest % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironkeep::ik_crypto::Secret;

    /// The credentials and the time of the examples that AWS publishes for this signature.
    fn credentials(session: Option<&str>) -> Credentials {
        Credentials {
            access_key: "AKIDEXAMPLE".to_owned(),
            secret_key: Secret::new("wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY"),
            session: session.map(Secret::new),
            until: None,
        }
    }
    const SCOPE: Scope<'_> = Scope { region: "us-east-1", service: "service", seconds: 1_440_938_160 };

    fn signature(method: &str, url: &str, headers: &[(&str, &str)], body: &str) -> String {
        let url = Url::parse(url).unwrap();
        let signed = sign(&credentials(None), &SCOPE, method, &url, headers, body.as_bytes());
        let (_, header) = signed.into_iter().find(|(name, _)| *name == "authorization").unwrap();
        header.rsplit_once("Signature=").unwrap().1.to_owned()
    }

    /// From the test suite of AWS: get-vanilla, post-vanilla, get-vanilla-query-order-key-case, get-header-value-trim is
    /// without its folded lines, and post-x-www-form-urlencoded.
    #[test]
    fn signatures_are_those_of_the_test_suite() {
        let home = "https://example.amazonaws.com/";
        let cases: [(&str, String, &[(&str, &str)], &str, &str); 5] = [
            ("GET", home.to_owned(), &[], "", "5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31"),
            ("POST", home.to_owned(), &[], "", "5da7c1a2acd57cee7505fc6676e4e544621c30862966e37dddb68e92efbe5d6b"),
            (
                "GET",
                format!("{home}?Param2=value2&Param1=value1"),
                &[],
                "",
                "b97d918cfa904a5beff61c982a1b6f458b799221646efd99d3219ec94cdf2500",
            ),
            (
                "GET",
                format!("{home}?Param1=value2&Param1=Value1"),
                &[],
                "",
                "eedbc4e291e521cf13422ffca22be7d2eb8146eecf653089df300a15b2382bd1",
            ),
            (
                "POST",
                home.to_owned(),
                &[("content-type", "application/x-www-form-urlencoded")],
                "Param1=value1",
                "ff11897932ad3f4e8b18135d722051e5ac45fc38421b1da7b9d196a0fe09473a",
            ),
        ];
        for (method, url, headers, body, expected) in cases {
            assert_eq!(signature(method, &url, headers, body), expected, "{method} {url}");
        }
    }

    #[test]
    fn a_session_is_signed_too() {
        let url = Url::parse("https://sns.eu-west-1.amazonaws.com").unwrap();
        let signed = sign(&credentials(Some("token")), &SCOPE, "POST", &url, &[], b"");
        let header = |wanted: &str| signed.iter().find(|(name, _)| *name == wanted).map(|(_, value)| value.as_str());
        assert_eq!(header("x-amz-security-token"), Some("token"));
        assert_eq!(header("x-amz-date"), Some("20150830T123600Z"));
        assert!(header("authorization").unwrap().contains("SignedHeaders=host;x-amz-date;x-amz-security-token,"));
    }
}
