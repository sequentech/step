// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Where voters reach this server, if that is not where the staff does.

use url::Url;

/// Reads the address that stands in the environment. It becomes the issuer of the links and their beginning, so nothing in
/// it may be odd. It has no slash at the end then, and no port that goes without saying.
pub(super) fn parse(text: &str) -> Option<String> {
    let text = text.trim();
    let rest = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://"))?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let is_odd = |c: char| "?#@;\\".contains(c) || c.is_whitespace() || c.is_control();
    if host.is_empty() || rest.contains(is_odd) {
        return None;
    }
    let url = Url::parse(text).ok()?;
    // Parts such as `..` are gone from what was read, so it says something else then.
    let is_plain = url.path() == path || path.is_empty();
    is_plain.then(|| url.as_str().trim_end_matches('/').to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_addresses_count() {
        let table = [
            ("https://id.example/auth/", Some("https://id.example/auth")),
            ("https://id.example/auth", Some("https://id.example/auth")),
            ("  https://id.example  ", Some("https://id.example")),
            ("https://id.example/", Some("https://id.example")),
            ("https://id.example:443/auth", Some("https://id.example/auth")),
            ("http://id.example:80", Some("http://id.example")),
            ("https://id.example:8443/auth", Some("https://id.example:8443/auth")),
            ("http://id.example:443", Some("http://id.example:443")),
            ("https://id.example:80", Some("https://id.example:80")),
            ("id.example/auth", None),
            ("/auth", None),
            ("ftp://id.example/", None),
            ("https://user:secret@id.example/", None),
            ("https://@id.example/", None),
            ("https://id.example/?next=x", None),
            ("https://id.example/#x", None),
            ("https://id.example/auth/../admin", None),
            ("https://id.example/auth/%2e%2e/admin", None),
            ("https://id.example\\@evil.example/", None),
            ("https:///auth", None),
            ("https://", None),
            ("https://id.example/a b", None),
            ("https://id.example/a;b", None),
            ("", None),
        ];
        for (text, expected) in table {
            assert_eq!(parse(text).as_deref(), expected, "{text}");
        }
    }
}
