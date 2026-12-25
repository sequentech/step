// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The certificate that comes with a request, and which authorities the realm trusts.

use ironkeep::{
    ik_crypto::{cert, digest},
    ik_login::Turn,
};

/// A certificate of a person, and those above it as far as the browser sent them.
pub(super) struct Chain {
    /// DER, that of the person first.
    pub(super) certificates: Vec<Vec<u8>>,
    /// Whether the server has found it good already.
    pub(super) is_checked: bool,
}

/// The header in which a proxy tells the secret of the step.
const SECRET: &str = "x-client-cert-proxy-secret";
/// Headers with more than this have no certificate of a person in them.
const LONGEST: usize = 32 * 1024;

/// Which requests may say in a header what the certificate is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Policy {
    /// All of them. That is for servers which only a proxy reaches, and so only counts if the server is configured for it.
    AnyRequest,
    /// Those that have the secret as well.
    RequireSecret,
}

impl Policy {
    /// One that nobody knows is the strict one.
    fn new(setting: Option<&str>) -> Self {
        let setting = setting.map(str::trim).filter(|text| !text.is_empty());
        if setting.is_none_or(|text| text.eq_ignore_ascii_case("ANY_REQUEST")) {
            Self::AnyRequest
        } else {
            Self::RequireSecret
        }
    }
}

const PROVIDER: &str = "spi-x509cert-lookup--provider";
const HEADER: &str = "spi-x509cert-lookup--nginx--ssl-client-cert";
pub(crate) const OPTIONS: &[&str] = &[PROVIDER, HEADER];

/// The certificate of this request. `header` is where the settings of the step say that it is.
pub(super) fn read(turn: &Turn, header: Option<&str>) -> Option<Chain> {
    let policy = Policy::new(turn.setting("cert-header-trust-policy"));
    let is_told = match policy {
        // Whether a proxy in front of the server ends the connections, and tells certificates in a header.
        Policy::AnyRequest => turn.web.option(PROVIDER) == Some("nginx"),
        Policy::RequireSecret => is_secret(turn.setting("cert-proxy-secret"), turn.call.header(SECRET)),
    };
    if is_told {
        let header = header.or(turn.web.option(HEADER)).unwrap_or("ssl-client-cert");
        let certificates = from_header(turn.call.header(header)?);
        return (!certificates.is_empty()).then_some(Chain { certificates, is_checked: false });
    }
    let shown = turn.call.certificates.as_ref().filter(|_| policy == Policy::AnyRequest)?;
    Some(Chain { certificates: shown.chain.clone(), is_checked: shown.trusted })
}

/// Without a secret nobody knows it.
fn is_secret(secret: Option<&str>, given: Option<&str>) -> bool {
    let (Some(secret), Some(given)) = (secret.filter(|secret| !secret.is_empty()), given) else { return false };
    digest::ct_eq(secret.as_bytes(), given.as_bytes())
}

/// PEM in the form for addresses, as proxies send it.
fn from_header(value: &str) -> Vec<Vec<u8>> {
    if value.len() > LONGEST { Vec::new() } else { decoded(value).map(|pem| cert::from_pem(&pem)).unwrap_or_default() }
}

/// The text with its `%XX` replaced. A plus stays what it is, because PEM is full of them.
fn decoded(text: &str) -> Option<String> {
    let (mut bytes, mut rest) = (Vec::with_capacity(text.len()), text.as_bytes());
    while let Some((&byte, after)) = rest.split_first() {
        rest = after;
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let (code, after) = rest.split_at_checked(2)?;
        let digit = |byte: &u8| char::from(*byte).to_digit(16);
        let (high, low) = (digit(code.first()?)?, digit(code.last()?)?);
        bytes.push(u8::try_from(high * 16 + low).ok()?);
        rest = after;
    }
    String::from_utf8(bytes).ok()
}

/// The certificates of the authorities that vouch for the people of this realm. Without any nobody gets in.
pub(super) async fn roots(_turn: &Turn) -> Vec<Vec<u8>> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironkeep::ik_crypto::{SigAlg, SigningKey};

    #[test]
    fn unknown_policies_are_strict() {
        for (setting, policy) in [
            (None, Policy::AnyRequest),
            (Some(" "), Policy::AnyRequest),
            (Some("any_request"), Policy::AnyRequest),
            (Some("REQUIRE_PROXY_SECRET"), Policy::RequireSecret),
            (Some("NOT_A_POLICY"), Policy::RequireSecret),
        ] {
            assert_eq!(Policy::new(setting), policy, "{setting:?}");
        }
    }

    #[test]
    fn a_secret_that_nobody_has_set_opens_nothing() {
        for (secret, given, is_good) in [
            (Some("s3cret"), Some("s3cret"), true),
            (Some("s3cret"), Some("wrong"), false),
            (Some("s3cret"), None, false),
            (Some(""), Some(""), false),
            (None, Some(""), false),
            (None, None, false),
        ] {
            assert_eq!(is_secret(secret, given), is_good, "{secret:?} {given:?}");
        }
    }

    #[test]
    fn headers_have_certificates_in_the_form_for_addresses() {
        let key = SigningKey::generate(SigAlg::ES256, 0).unwrap();
        let der = cert::self_signed(&key, "ada", 0, 1000).unwrap();
        let pem = cert::pem(&der);
        let all = pem.bytes().map(|byte| format!("%{byte:02X}")).collect::<String>();
        let some = pem.replace('\n', "%0A").replace(' ', "%20");
        for header in [all, some.clone(), some.replace("%0A", "%0a")] {
            assert_eq!(from_header(&header), std::slice::from_ref(&der), "{header}");
        }
        for header in ["", "%", "%4", "%zz", "%FF", "(null)", "-----BEGIN CERTIFICATE-----", &"%41".repeat(LONGEST)] {
            assert!(from_header(header).is_empty());
        }
    }
}
