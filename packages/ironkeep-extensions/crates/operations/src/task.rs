// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The messages for the workers of the platform: a task of Celery, as their broker reads it from the queue.

use crate::{
    details::{self, Account},
    diagnostics,
    log::Log,
    representation,
};
use ironkeep::ik_crypto::encoding::b64;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The type of a message about what an administrator changed.
const ADMIN: &str = "KEYCLOAK_ADMIN_EVENT";
/// What readers of the log expect where there is nothing.
const NOTHING: &str = "null";

/// Details that a login with a certificate leaves.
const SUBJECT: &str = "voter_cert_subject_dn";
const ISSUER: &str = "ca_cert_issuer_cn";
const DENIED: &str = "deny-type";

/// Successes that the log of a tenant keeps: what somebody does with an account, and not what programs do all the time.
/// Every failure is kept.
const KEPT: [&str; 23] = [
    "LOGIN",
    "LOGOUT",
    "REGISTER",
    "IDENTITY_PROVIDER_LOGIN",
    "IDENTITY_PROVIDER_FIRST_LOGIN",
    "IMPERSONATE",
    "UPDATE_PASSWORD",
    "RESET_PASSWORD",
    "SEND_RESET_PASSWORD",
    "UPDATE_TOTP",
    "REMOVE_TOTP",
    "UPDATE_CREDENTIAL",
    "REMOVE_CREDENTIAL",
    "FEDERATED_IDENTITY_LINK",
    "REMOVE_FEDERATED_IDENTITY",
    "USER_DISABLED_BY_TEMPORARY_LOCKOUT",
    "USER_DISABLED_BY_PERMANENT_LOCKOUT",
    "VERIFY_EMAIL",
    "UPDATE_EMAIL",
    "UPDATE_PROFILE",
    "EXECUTE_ACTIONS",
    "CUSTOM_REQUIRED_ACTION",
    "DELETE_ACCOUNT",
];

/// Something that a user did.
#[derive(Clone, Copy, Debug)]
pub struct UserEvent<'a> {
    /// The name in the API, with `_ERROR` at the end for a failure.
    pub kind: &'a str,
    pub error: Option<&'a str>,
    pub client: Option<&'a str>,
    pub user: Option<&'a str>,
    /// The name of the account, if the realm has one with that id.
    pub username: Option<&'a str>,
    /// Milliseconds since 1970.
    pub time: i64,
    pub details: &'a BTreeMap<String, String>,
}

impl UserEvent<'_> {
    /// Whether the log wants to hear of it.
    pub fn is_for(&self, log: Log<'_>) -> bool {
        match log {
            Log::Election { .. } => true,
            Log::Tenant(_) => {
                let failed = self.error.is_some() || self.kind.ends_with("_ERROR");
                failed || KEPT.contains(&self.kind) || details::is_communication(self.details)
            }
            Log::Nobody => false,
        }
    }

    pub fn task(&self, log: Log<'_>) -> Value {
        // The log of a tenant never has what somebody typed who has no account. That of an election has the name.
        let account = if log.is_election() || self.username.is_some() { Account::Known } else { Account::Unknown };
        let is_scan = self.error == Some(diagnostics::ERROR);
        let typed = self.details.get("username").filter(|_| !is_scan).map(String::as_str);
        let username = match account {
            Account::Known => self.username.or(typed).or(Some("unknown")),
            Account::Unknown => None,
        };
        let shown = details::of(self.client, self.error, self.details, self.time, account);
        // Of a failed scan some readers keep the body, and others the details.
        let body = if is_scan { Some(shown.to_string()) } else { self.body(log) };
        let mut input = input(log, self.kind, body.as_deref(), self.user, username, self.time);
        put(&mut input, "details", shown);
        task(input)
    }

    fn body(&self, log: Log<'_>) -> Option<String> {
        let detail = |name: &str| self.details.get(name).map(String::as_str);
        let error = self.error.map(details::safe_error);
        if details::is_communication(self.details) {
            // That a message was sent to an administrator is enough. The texts for voters have no secrets.
            return Some(details::communication(self.details, log.is_election()));
        }
        let text = match (self.kind, detail(SUBJECT), detail(ISSUER)) {
            ("LOGIN", Some(subject), Some(issuer)) => format!("{SUBJECT}={subject} {ISSUER}={issuer}"),
            ("LOGIN_ERROR", Some(subject), Some(issuer)) => {
                let (error, denied) = (error.unwrap_or(NOTHING), detail(DENIED).unwrap_or("none"));
                format!("{error} {DENIED}={denied} {SUBJECT}={subject} {ISSUER}={issuer}")
            }
            _ => error?.to_owned(),
        };
        Some(details::safe_value(&text).to_owned())
    }
}

/// Something that an administrator changed.
#[derive(Clone, Debug)]
pub struct AdminChange<'a> {
    pub operation: &'a str,
    pub resource: &'a str,
    pub path: &'a str,
    pub representation: Option<Value>,
    pub error: Option<&'a str>,
    /// Who did it: the id and the name of the account, the client and the realm, by name if there still is one.
    pub user: Option<&'a str>,
    pub username: Option<&'a str>,
    pub client: Option<&'a str>,
    pub realm: Option<&'a str>,
    pub time: i64,
}

impl AdminChange<'_> {
    pub fn task(self, log: Log<'_>) -> Value {
        let clean = if log.is_election() { representation::for_election } else { representation::for_tenant };
        let mut input = input(log, ADMIN, None, self.user, self.username, self.time);
        let change = json!({
            "operation": self.operation,
            "resource_type": self.resource,
            "resource_path": self.path,
            "representation": self.representation.map(clean),
            "error": self.error.map(details::safe_error),
            "actor": { "user_id": self.user, "username": self.username, "client_id": self.client, "realm": self.realm },
        });
        put(&mut input, "admin_event", change);
        task(input)
    }
}

fn input(log: Log<'_>, kind: &str, body: Option<&str>, user: Option<&str>, username: Option<&str>, time: i64) -> Value {
    json!({
        "election_event_id": log.event(),
        "message_type": kind,
        "body": body.unwrap_or(NOTHING),
        "user_id": user.unwrap_or(NOTHING),
        "tenant_id": log.tenant(),
        "username": username.unwrap_or(NOTHING),
        "event_time_ms": time,
    })
}

fn put(input: &mut Value, name: &str, value: Value) {
    if let Some(input) = input.as_object_mut() {
        input.insert(name.to_owned(), value);
    }
}

/// The arguments of the task: none by position, one by name, and what Celery itself wants to know.
fn task(input: Value) -> Value {
    json!([[], { "input": input }, { "callbacks": null, "errbacks": null, "chain": null, "chord": null }])
}

/// The message that stands in the queue. Readers know by the id if they have seen it before.
pub fn envelope(id: &str, name: &str, task: &Value) -> Value {
    json!({
        "body": b64(task.to_string()),
        "content-encoding": "utf-8",
        "content-type": "application/json",
        "headers": { "id": id, "task": name, "timelimit": [null, null] },
        "properties": { "correlation_id": id, "delivery_tag": id, "body_encoding": "base64" },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironkeep::ik_crypto::encoding::from_b64;

    const TENANT: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
    const ELECTION: &str = "6f1c3a6e-2a61-4d6b-9a52-3f0f8a3c2b10";
    const USER: &str = "0b9f6c5e-7d3a-4a1e-8c2f-5e4d3c2b1a09";
    const TIME: i64 = 1_778_511_600_123;
    const OF_TENANT: Log<'static> = Log::Tenant(TENANT);
    const OF_ELECTION: Log<'static> = Log::Election { tenant: TENANT, event: ELECTION };

    fn details(list: &[(&str, &str)]) -> BTreeMap<String, String> {
        list.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect()
    }

    fn event<'a>(kind: &'a str, error: Option<&'a str>, details: &'a BTreeMap<String, String>) -> UserEvent<'a> {
        let (client, user) = (Some("admin-portal"), Some(USER));
        UserEvent { kind, error, client, user, username: Some("admin"), time: TIME, details }
    }

    fn sent(event: UserEvent<'_>, log: Log<'_>) -> Value {
        assert!(event.is_for(log));
        event.task(log)[1]["input"].clone()
    }

    #[test]
    fn the_message_that_the_workers_know() {
        let known: Value = serde_json::from_str(include_str!("../tests/electoral-log-event-envelope.json")).unwrap();
        let id = known["headers"]["id"].as_str().unwrap();
        let body = |message: &Value| -> Value {
            serde_json::from_slice(&from_b64(message["body"].as_str().unwrap()).unwrap()).unwrap()
        };
        let nothing = details(&[]);
        let event = UserEvent { username: Some("voter@example.com"), ..event("LOGIN", None, &nothing) };
        let mut task = event.task(OF_ELECTION);
        task[1]["input"].as_object_mut().unwrap().remove("details");
        let message = envelope(id, "enqueue_electoral_log_event", &task);
        assert_eq!(body(&message), body(&known));
        assert_eq!(message["headers"], known["headers"]);
        assert_eq!(message["properties"], known["properties"]);
        assert_eq!(message.as_object().unwrap().len(), known.as_object().unwrap().len());
    }

    #[test]
    fn a_failed_scan() {
        let known: Value = serde_json::from_str(include_str!("../tests/scanovate-failure-contract.json")).unwrap();
        let mut given: BTreeMap<String, String> = serde_json::from_value(known["producer_details"].clone()).unwrap();
        given.extend(details(&[
            ("email", "person@example.invalid"),
            ("passport", "P123456789"),
            ("scanovate_raw_response", "synthetic secret"),
            ("code_id", "synthetic-session"),
            ("scanovate_http_status", "999"),
            ("username", "typed"),
        ]));
        let mut wanted = known["queue_input"].clone();
        let text = |value: &Value, name: &str| value[name].as_str().unwrap().to_owned();
        let (user, tenant, election) =
            (text(&wanted, "user_id"), text(&wanted, "tenant_id"), text(&wanted, "election_event_id"));
        let event = UserEvent {
            user: Some(&user),
            username: Some("synthetic-voter"),
            ..event("REGISTER_ERROR", Some(diagnostics::ERROR), &given)
        };
        let mut message = sent(event, Log::Election { tenant: &tenant, event: &election });
        for message in [&mut message, &mut wanted] {
            message["body"] = serde_json::from_str(message["body"].as_str().unwrap()).unwrap();
        }
        assert_eq!(message, wanted);
        let nameless = sent(UserEvent { username: None, ..event }, OF_ELECTION);
        assert_eq!(nameless["username"], "unknown");
    }

    #[test]
    fn an_administrator_logs_in() {
        let given = details(&[
            ("auth_method", "openid-connect"),
            ("auth_type", "code"),
            ("credential_type", "otp"),
            ("identity_provider", "corporate-sso"),
            ("redirect_uri", "https://admin.example.com/"),
            ("consent", "no_consent_required"),
            ("code_id", "f3a1c0de"),
            ("username", "admin"),
        ]);
        let wanted = json!({
            "election_event_id": "", "message_type": "LOGIN", "body": "null", "user_id": USER, "tenant_id": TENANT,
            "username": "admin", "event_time_ms": TIME,
            "details": {
                "client_id": "admin-portal", "error": null, "auth_method": "openid-connect", "auth_type": "code",
                "credential_type": "otp", "identity_provider": "corporate-sso",
                "details": {
                    "consent": "no_consent_required", "redirect_uri": "https://admin.example.com/", "username": "admin"
                }
            }
        });
        assert_eq!(sent(event("LOGIN", None, &given), OF_TENANT), wanted);
    }

    #[test]
    fn what_strangers_type_stays_out_of_the_log_of_a_tenant() {
        let given = details(&[
            ("auth_method", "openid-connect"),
            ("redirect_uri", "https://admin.example.com/"),
            ("username", "hunter2-typed-in-the-wrong-box"),
            ("email", "typed@example.com"),
        ]);
        let stranger = UserEvent { user: None, username: None, ..event("LOGIN_ERROR", Some("user_not_found"), &given) };
        let message = sent(stranger, OF_TENANT);
        assert_eq!((&message["username"], &message["user_id"]), (&json!("null"), &json!("null")));
        assert_eq!(message["body"], "user_not_found");
        assert_eq!(message["details"]["unknown_account"], true);
        assert_eq!(message["details"]["details"], json!({ "redirect_uri": "https://admin.example.com/" }));
        assert!(!message.to_string().contains("typed"));

        // That of an election has the name, as always.
        let message = sent(stranger, OF_ELECTION);
        assert_eq!(message["username"], "hunter2-typed-in-the-wrong-box");
        assert!(message["details"].get("unknown_account").is_none());
        let nothing = details(&[]);
        assert_eq!(sent(UserEvent { details: &nothing, ..stranger }, OF_ELECTION)["username"], "unknown");
    }

    #[test]
    fn which_events_a_log_wants() {
        let nothing = details(&[]);
        let message = details(&[("type", "communications")]);
        let known = |kind: &str| ironkeep::ik_core::event::EventKind::ALL.iter().any(|known| known.name(false) == kind);
        for kind in KEPT {
            assert!(event(kind, None, &nothing).is_for(OF_TENANT) && known(kind), "{kind}");
        }
        for kind in ["REFRESH_TOKEN", "CODE_TO_TOKEN", "CLIENT_LOGIN", "INTROSPECT_TOKEN", "USER_INFO_REQUEST"] {
            assert!(!event(kind, None, &nothing).is_for(OF_TENANT), "{kind}");
            assert!(event(kind, None, &message).is_for(OF_TENANT), "{kind} with a message");
            assert!(event(kind, None, &nothing).is_for(OF_ELECTION), "{kind} of voters");
            assert!(event(&format!("{kind}_ERROR"), Some("expired"), &nothing).is_for(OF_TENANT), "failed {kind}");
        }
        assert!(!event("LOGIN", None, &nothing).is_for(Log::Nobody));
    }

    #[test]
    fn messages_to_people() {
        let given = details(&[("type", "communications"), ("msgBody", "Your code is ******"), ("auth_method", "x")]);
        let to_admin = sent(event("CODE_TO_TOKEN", None, &given), OF_TENANT);
        assert_eq!(to_admin["body"], "communications ");
        assert!(!to_admin.to_string().contains("Your code"));
        let to_voter = sent(event("LOGIN", None, &given), OF_ELECTION);
        assert_eq!(to_voter["body"], "communications Your code is ******");
        assert_eq!(to_voter["details"]["details"], json!({ "type": "communications" }));
    }

    #[test]
    fn logins_with_a_certificate() {
        let given = details(&[(SUBJECT, "CN=Voter"), (ISSUER, "Root"), (DENIED, "expired")]);
        let body = |kind, error| sent(event(kind, error, &given), OF_ELECTION)["body"].clone();
        assert_eq!(body("LOGIN", None), "voter_cert_subject_dn=CN=Voter ca_cert_issuer_cn=Root");
        assert_eq!(
            body("LOGIN_ERROR", Some("access_denied")),
            "access_denied deny-type=expired voter_cert_subject_dn=CN=Voter ca_cert_issuer_cn=Root"
        );
        assert_eq!(body("LOGOUT", None), "null");
    }

    #[test]
    fn what_administrators_change() {
        let sent = json!({ "username": "auditor", "credentials": [{ "type": "password", "value": "hunter2" }] });
        let change = AdminChange {
            operation: "CREATE",
            resource: "USER",
            path: "users/3d2c1b0a-9f8e-4d7c-b6a5-0f1e2d3c4b5a",
            representation: Some(sent),
            error: None,
            user: Some(USER),
            username: Some("admin"),
            client: Some("admin-portal"),
            realm: Some("tenant-x"),
            time: TIME,
        };
        let wanted = json!({
            "election_event_id": "", "message_type": "KEYCLOAK_ADMIN_EVENT", "body": "null", "user_id": USER,
            "tenant_id": TENANT, "username": "admin", "event_time_ms": TIME,
            "admin_event": {
                "operation": "CREATE", "resource_type": "USER",
                "resource_path": "users/3d2c1b0a-9f8e-4d7c-b6a5-0f1e2d3c4b5a",
                "representation": {
                    "username": "auditor", "credentials": [{ "type": "password", "value": representation::HIDDEN }]
                },
                "error": null,
                "actor": { "user_id": USER, "username": "admin", "client_id": "admin-portal", "realm": "tenant-x" }
            }
        });
        assert_eq!(change.clone().task(OF_TENANT)[1]["input"], wanted);
        let of_voters = AdminChange { representation: Some(json!("plain")), error: Some("Not ok"), ..change };
        let message = &of_voters.task(OF_ELECTION)[1]["input"];
        assert_eq!(message["election_event_id"], ELECTION);
        assert_eq!(message["admin_event"]["representation"], representation::HIDDEN);
        assert_eq!(message["admin_event"]["error"], "authentication_error");
    }
}
