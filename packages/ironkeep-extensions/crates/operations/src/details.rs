// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the log is told about an event of a user: how somebody logged in, and never a secret, nor from where.

use crate::diagnostics;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, sync::LazyLock};

/// The kind of a message that was sent to somebody, in the detail `type`.
const COMMUNICATIONS: &str = "communications";
/// The detail with the text of such a message.
const MESSAGE: &str = "msgBody";

/// These have a place of their own.
const NAMED: [&str; 3] = ["auth_method", "auth_type", "credential_type"];
const PROVIDER: &str = "identity_provider";
/// A detail with one of these in its name may be a secret.
const SECRET: [&str; 4] = ["password", "secret", "token", "code"];
/// What somebody typed in a form. If there is no such account, it may be anything, even a password.
const TYPED: [&str; 3] = ["username", "email", "identity_provider_identity"];
/// Names of what says from where somebody comes, without signs in between.
const NETWORK: [&str; 15] = [
    "ip",
    "ipaddress",
    "remoteip",
    "clientip",
    "remoteaddress",
    "forwardedfor",
    "xforwardedfor",
    "country",
    "countrycode",
    "useragent",
    "browser",
    "device",
    "deviceid",
    "gps",
    "geolocation",
];
const HIDDEN: &str = "[redacted]";

#[expect(clippy::expect_used, reason = "the tests compile it")]
static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:[0-9]{1,3}\.){3}[0-9]{1,3}|[0-9a-f]*:[0-9a-f:]*:[0-9a-f:]+").expect("a pattern")
});

/// Whether the realm has the account that an event is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Account {
    Known,
    Unknown,
}

pub fn is_communication(details: &BTreeMap<String, String>) -> bool {
    details.get("type").is_some_and(|kind| kind == COMMUNICATIONS)
}

/// The body of such a message in the log: the reader knows it by the first word.
pub fn communication(details: &BTreeMap<String, String>, with_text: bool) -> String {
    let text = details.get(MESSAGE).filter(|_| with_text).map(String::as_str);
    format!("{COMMUNICATIONS} {}", text.unwrap_or_default())
}

/// The object `details` of a message to the log.
pub fn of(
    client: Option<&str>,
    error: Option<&str>,
    details: &BTreeMap<String, String>,
    time: i64,
    account: Account,
) -> Value {
    if error == Some(diagnostics::ERROR) {
        return json!({ "error": error, "details": diagnostics::filter(details, time) });
    }
    let mut shown = Map::new();
    shown.insert("client_id".to_owned(), json!(client));
    shown.insert("error".to_owned(), json!(error.map(safe_error)));
    for name in NAMED {
        shown.insert(name.to_owned(), json!(details.get(name).map(|value| safe_value(value))));
    }
    if let Some(provider) = details.get(PROVIDER) {
        shown.insert(PROVIDER.to_owned(), json!(safe_value(provider)));
    }
    if account == Account::Unknown {
        shown.insert("unknown_account".to_owned(), json!(true));
    }
    let is_wanted = |name: &str| {
        let has_place = NAMED.contains(&name) || name == PROVIDER || name == MESSAGE;
        let is_typed = account == Account::Unknown && TYPED.contains(&name);
        !has_place && !is_typed && !may_be_secret(name) && !is_network(name)
    };
    let rest = details.iter().filter(|(name, _)| is_wanted(name));
    let rest: Map<_, _> = rest.map(|(name, value)| (name.clone(), json!(safe_value(value)))).collect();
    shown.insert("details".to_owned(), Value::Object(rest));
    Value::Object(shown)
}

/// The short name of an error. Whatever else somebody has written there may tell too much.
pub fn safe_error(error: &str) -> &str {
    let is_name = |byte: u8| byte.is_ascii_lowercase() || byte == b'_';
    if (1..=128).contains(&error.len()) && error.bytes().all(is_name) { error } else { "authentication_error" }
}

/// The value, if there is no address of a network in it.
pub fn safe_value(value: &str) -> &str {
    if ADDRESS.is_match(value) { HIDDEN } else { value }
}

/// Whether something with this name says from where somebody comes.
pub fn is_network(name: &str) -> bool {
    let name: String = name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect();
    NETWORK.contains(&name.as_str())
}

fn may_be_secret(name: &str) -> bool {
    let name = name.to_lowercase();
    SECRET.iter().any(|part| name.contains(part))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn details(list: &[(&str, &str)]) -> BTreeMap<String, String> {
        list.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect()
    }

    #[test]
    fn nothing_says_from_where_somebody_comes() {
        let given = details(&[
            ("auth_method", "openid-connect"),
            ("userAgent", "private browser"),
            ("country", "TR"),
            ("ip-address", "198.51.100.9"),
            ("reason", "from 2001:db8::1"),
        ]);
        let shown = of(None, Some("invalid_user_credentials"), &given, 0, Account::Known);
        let wanted = json!({
            "client_id": null, "error": "invalid_user_credentials", "auth_method": "openid-connect", "auth_type": null,
            "credential_type": null, "details": { "reason": "[redacted]" }
        });
        assert_eq!(shown, wanted);
    }

    #[test]
    fn secrets_are_left_out() {
        let given = details(&[
            ("new_password", "hunter2"),
            ("client_secret", "s3cret"),
            ("refresh_token_id", "token-id"),
            ("Token", "eyJ"),
            ("code", "123456"),
            ("code_id", "f3a1c0de"),
            ("otp_code", "654321"),
            ("credential_type", "password"),
            ("custom_required_action", "UPDATE_PASSWORD"),
        ]);
        let shown = of(Some("admin-portal"), None, &given, 0, Account::Known);
        assert_eq!(shown["details"], json!({ "custom_required_action": "UPDATE_PASSWORD" }));
        assert_eq!(shown["credential_type"], "password");
    }

    #[test]
    fn errors_are_names() {
        assert_eq!(safe_error("Login from 198.51.100.7 failed"), "authentication_error");
        assert_eq!(safe_error("user_not_found"), "user_not_found");
        assert_eq!(safe_error(""), "authentication_error");
        assert_eq!(safe_error(&"a".repeat(129)), "authentication_error");
    }

    #[test]
    fn a_failed_scan_tells_only_what_is_on_its_list() {
        for value in ["true", "false", "missing", "invalid"] {
            let shown = of(
                None,
                Some(diagnostics::ERROR),
                &details(&[("scanovate_check_barcode_valid", value)]),
                0,
                Account::Known,
            );
            assert_eq!(
                shown,
                json!({ "error": diagnostics::ERROR, "details": { "scanovate_check_barcode_valid": value } })
            );
        }
        let hidden = details(&[("scanovate_check_barcode_valid", "synthetic-secret")]);
        assert_eq!(of(None, Some(diagnostics::ERROR), &hidden, 0, Account::Known)["details"], json!({}));
        let other = details(&[("scanovate_check_barcode_valid", "true")]);
        assert_eq!(of(None, Some("invalid_user_credentials"), &other, 0, Account::Known)["details"], json!({}));
    }
}
