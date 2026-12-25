// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What an administrator sent, as the log keeps it: without secrets, and not endless.

use crate::details::{is_network, safe_value};
use ironkeep::ik_crypto::{digest::sha256, encoding::hex};
use serde_json::{Value, json};

pub const HIDDEN: &str = "**redacted**";
/// Bytes. Of anything longer only the hash is kept.
const LONGEST: usize = 64 << 10;

/// For the log of a tenant.
pub fn for_tenant(mut sent: Value) -> Value {
    hide_secrets(&mut sent, false);
    let text = sent.to_string();
    if text.len() <= LONGEST { sent } else { json!({ "sha256": hex(sha256(text)), "truncated": true }) }
}

/// For everything that is kept about a realm of voters: nothing may say from where they come either, and what has no
/// names cannot be told apart.
pub fn for_election(mut sent: Value) -> Value {
    if !sent.is_object() && !sent.is_array() {
        return json!(HIDDEN);
    }
    hide_network(&mut sent);
    for_tenant(sent)
}

fn hide_network(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for (name, value) in fields {
                if is_network(name) {
                    *value = json!(HIDDEN);
                } else {
                    hide_network(value);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(hide_network),
        Value::String(text) if safe_value(text) != text => *text = safe_value(text).to_owned(),
        _ => {}
    }
}

/// `in_credential` says whether one of the names above has the word `credential` in it: what is called `value` below that
/// is a secret.
fn hide_secrets(value: &mut Value, in_credential: bool) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|item| hide_secrets(item, in_credential)),
        Value::Object(fields) => {
            for (name, value) in fields {
                let name = name.to_ascii_lowercase();
                let is_secret =
                    is_secret(&name) || in_credential && name.contains("value") || is_credential_value(&name);
                // Numbers and switches with such names, for example `accessTokenLifespan`, are settings.
                if is_secret && matches!(value, Value::String(_) | Value::Array(_) | Value::Object(_)) {
                    *value = json!(HIDDEN);
                } else {
                    hide_secrets(value, in_credential || name.contains("credential"));
                }
            }
        }
        _ => {}
    }
}

fn is_secret(name: &str) -> bool {
    let parts = ["password", "secret", "privatekey", "private_key", "token", "bindcredential"];
    // As the last word, `countryCode` is something else.
    let last = name.rsplit(['-', '_', '.']).next().unwrap_or_default();
    parts.iter().any(|part| name.contains(part)) || matches!(last, "code" | "otp")
}

fn is_credential_value(name: &str) -> bool {
    name.split_once("credential").is_some_and(|(_, rest)| rest.contains("value"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_hidden_at_any_depth() {
        let sent = json!({
            "username": "auditor",
            "credentials": [{ "type": "password", "value": "hunter2", "temporary": true }],
            "smtpServer": { "host": "smtp.example.com", "Password": "smtp-pass" },
            "config": {
                "clientSecret": "idp-secret", "bindCredential": ["ldap-pass"], "privateKey": "-----BEGIN PRIVATE KEY-----",
                "clientId": "step"
            },
            "attributes": {
                "registrationToken": ["abc"], "area": ["north"], "test-mode-code": "123456", "countryCode": "PH"
            },
            "value": "kept"
        });
        let wanted = json!({
            "username": "auditor",
            "credentials": [{ "type": "password", "value": HIDDEN, "temporary": true }],
            "smtpServer": { "host": "smtp.example.com", "Password": HIDDEN },
            "config": { "clientSecret": HIDDEN, "bindCredential": HIDDEN, "privateKey": HIDDEN, "clientId": "step" },
            "attributes": {
                "registrationToken": HIDDEN, "area": ["north"], "test-mode-code": HIDDEN, "countryCode": "PH"
            },
            "value": "kept"
        });
        assert_eq!(for_tenant(sent), wanted);
    }

    #[test]
    fn numbers_and_switches_are_settings() {
        let settings = json!({ "accessTokenLifespan": 300, "resetPasswordAllowed": true, "revokeRefreshToken": false });
        assert_eq!(for_tenant(settings.clone()), settings);
    }

    #[test]
    fn of_long_ones_the_hash_is_kept_without_secrets() {
        let of_length = |length: usize| json!({ "description": "a".repeat(length - r#"{"description":""}"#.len()) });
        assert_eq!(for_tenant(of_length(LONGEST)), of_length(LONGEST));
        let long = of_length(LONGEST + 1);
        assert_eq!(for_tenant(long.clone()), json!({ "sha256": hex(sha256(long.to_string())), "truncated": true }));

        let with = |password: &str| json!({ "password": password, "description": "a".repeat(70_000) });
        assert_eq!(for_tenant(with("hunter2"))["sha256"], hex(sha256(with(HIDDEN).to_string())));
    }

    #[test]
    fn voters_come_from_nowhere() {
        let sent = json!({
            "enabled": true, "note": "seen at 198.51.100.8",
            "attributes": {
                "area": ["north"], "ip": ["198.51.100.7"], "user_agent": ["private-browser"], "country": ["PH"],
                "last": ["2001:db8::1"]
            }
        });
        let wanted = json!({
            "enabled": true, "note": "[redacted]",
            "attributes": {
                "area": ["north"], "ip": HIDDEN, "user_agent": HIDDEN, "country": HIDDEN, "last": ["[redacted]"]
            }
        });
        assert_eq!(for_election(sent), wanted);
        assert_eq!(for_election(json!("plain text")), json!(HIDDEN));
    }
}
