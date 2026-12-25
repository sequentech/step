// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The part of the platform that keeps the applications and decides about them.

use ik_core::{App, Realm};
use ik_model::Map;
use ironkeep::{ik_core, ik_model};
use sequent_common::{
    realm_name::{EventRealm, tenant_of},
    remote::{Answer, Failure, exchange},
    service::{Account, NoToken, ServiceTokens},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{sync::OnceLock, time::Duration};

const TIMEOUT: Duration = Duration::from_secs(10);
/// Bytes of an answer.
const LARGEST: usize = 256 << 10;
/// What the platform expects in place of something that nobody knows, in fields that have to be a text.
const NOTHING: &str = "null";

/// Why there is no decision.
#[derive(Debug, thiserror::Error)]
pub(super) enum Trouble {
    #[error("the realm does not belong to a tenant")]
    NoTenant,
    #[error("the environment has no HARVEST_DOMAIN")]
    NoAddress,
    #[error(transparent)]
    NoToken(#[from] NoToken),
    #[error(transparent)]
    NoAnswer(#[from] Failure),
    /// With the status, and what the platform says about it.
    #[error("the platform answers with status {0}")]
    Refused(u16, Option<String>),
    #[error("the decision cannot be read")]
    Unreadable,
}

/// What the platform makes of an application.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(super) enum Status {
    Accepted,
    /// Somebody looks at it.
    Pending,
    Rejected,
}

impl Status {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "ACCEPTED",
            Self::Pending => "PENDING",
            Self::Rejected => "REJECTED",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Decision {
    /// The voter in the census.
    pub user_id: Option<String>,
    #[serde(rename = "application_status")]
    pub status: Status,
    #[serde(rename = "application_type")]
    pub kind: Option<String>,
    /// How many of the fields do not match.
    pub mismatches: Option<Value>,
    /// Which of the fields match.
    pub fields_match: Option<Map<bool>>,
    pub attributes_unset: Option<Map<bool>>,
    #[serde(rename = "rejection_reason")]
    pub reason: Option<String>,
    /// Old versions of the platform do not say it.
    pub application_id: Option<String>,
}

/// An application for the platform.
pub(super) struct Application<'a> {
    /// What the voter has typed, by attribute.
    pub applicant: &'a serde_json::Map<String, Value>,
    pub annotations: &'a Value,
}

/// An application that was accepted, but has an address that somebody else has got in the meantime.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct LateRejection {
    pub application: Option<String>,
    pub user: String,
}

/// Whether the platform has written down such a rejection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Recorded {
    Yes,
    /// Never: asking again does not help.
    Refused,
    /// Nobody knows. It is worth another try.
    Failed,
}

impl Recorded {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Yes => "RECORDED",
            Self::Refused => "REFUSED",
            Self::Failed => "FAILED",
        }
    }
}

pub(super) struct Platform {
    /// Host and port.
    address: Option<String>,
    tokens: ServiceTokens,
}

static PLATFORM: OnceLock<Platform> = OnceLock::new();

/// The one that was installed, else the one of the environment.
pub(super) fn platform() -> &'static Platform {
    PLATFORM.get_or_init(|| {
        let read = |name: &str| std::env::var(name).ok().filter(|value| !value.trim().is_empty());
        Platform { address: read("HARVEST_DOMAIN"), tokens: ServiceTokens::new(Account::from_environment(read)) }
    })
}

/// Hands applications in at this host and port instead of that of the environment, as this account. False if there was an
/// application before, or if somebody has said it already.
pub fn install_platform(address: String, account: Account) -> bool {
    PLATFORM.set(Platform { address: Some(address), tokens: ServiceTokens::new(Some(account)) }).is_ok()
}

impl Platform {
    /// Hands an application in. The answer is the decision.
    pub async fn verify(&self, app: &App, realm: &Realm, application: Application<'_>) -> Result<Decision, Trouble> {
        let (tenant, event) = ids(&realm.name).ok_or(Trouble::NoTenant)?;
        let body = json!({
            "tenant_id": tenant,
            "election_event_id": event,
            "area_id": NOTHING,
            "applicant_id": NOTHING,
            "applicant_data": application.applicant,
            "annotations": application.annotations,
            "labels": NOTHING,
        });
        let answer = self.post(app, tenant, "/verify-application", &body).await?;
        if answer.status != 200 {
            let text = answer.json::<Value>().and_then(|answer| Some(answer.get("message")?.as_str()?.to_owned()));
            return Err(Trouble::Refused(answer.status, text));
        }
        answer.json().ok_or(Trouble::Unreadable)
    }

    /// Says that an application that was accepted is rejected after all, since somebody else has the address.
    pub async fn reject_email_in_use(&self, app: &App, realm: &Realm, session: &str, late: &LateRejection) -> Recorded {
        let application = late.application.as_deref().filter(|id| !id.trim().is_empty());
        let Some((application, (tenant, event))) = application.zip(ids(&realm.name)) else {
            return Recorded::Failed;
        };
        let body = json!({
            "tenant_id": tenant,
            "election_event_id": event,
            "application_id": application,
            "session_id": session,
            "user_id": late.user,
        });
        match self.post(app, tenant, "/reject-application-email-in-use", &body).await {
            Ok(answer) => recorded(answer.status),
            Err(error) => {
                tracing::error!(%error, application, "a late rejection is not written down");
                Recorded::Failed
            }
        }
    }

    async fn post(&self, app: &App, tenant: &str, path: &str, body: &Value) -> Result<Answer, Trouble> {
        let address = self.address.as_deref().ok_or(Trouble::NoAddress)?;
        let token = self.tokens.token(app, &format!("tenant-{tenant}")).await?;
        let request = app
            .http
            .post(format!("http://{address}{path}"))
            .timeout(TIMEOUT)
            .bearer_auth(token.expose())
            .header("content-type", "application/json")
            .body(body.to_string());
        Ok(exchange(request, LARGEST).await?)
    }
}

/// The tenant of a realm, and its election event if it is the realm of one.
fn ids(realm: &str) -> Option<(&str, Option<&str>)> {
    match EventRealm::parse(realm) {
        Some(EventRealm { tenant, event }) => Some((tenant, Some(event))),
        None => Some((tenant_of(realm)?, None)),
    }
}

const fn recorded(status: u16) -> Recorded {
    match status {
        200 => Recorded::Yes,
        409 => Recorded::Refused,
        _ => Recorded::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decisions_are_read_as_the_platform_writes_them() {
        let decision: Decision = serde_json::from_value(json!({
            "user_id": "voter-1", "application_status": "PENDING", "application_type": "AUTOMATIC", "mismatches": 1,
            "fields_match": {"embassy": false, "lastName": true}, "attributes_unset": {"email": true},
            "rejection_reason": "INSUFFICIENT_INFORMATION", "rejection_message": null, "application_id": "a",
        }))
        .unwrap();
        assert_eq!((decision.status, decision.user_id.as_deref()), (Status::Pending, Some("voter-1")));
        assert_eq!(decision.fields_match.unwrap().get("embassy"), Some(&false));

        // Old versions do not name the application.
        let old: Decision = serde_json::from_value(json!({
            "user_id": null, "application_status": "REJECTED", "application_type": "AUTOMATIC", "mismatches": null,
            "fields_match": null, "attributes_unset": null, "rejection_reason": "NO_VOTER", "rejection_message": null,
        }))
        .unwrap();
        assert_eq!((old.status, old.application_id, old.reason.as_deref()), (Status::Rejected, None, Some("NO_VOTER")));

        // Whatever is not known is no decision.
        assert!(serde_json::from_value::<Decision>(json!({"application_status": "MAYBE"})).is_err());
    }

    #[test]
    fn only_a_clear_answer_records_a_late_rejection() {
        for (status, outcome) in [
            (200, Recorded::Yes),
            (409, Recorded::Refused),
            (201, Recorded::Failed),
            (401, Recorded::Failed),
            (404, Recorded::Failed),
            (500, Recorded::Failed),
        ] {
            assert_eq!(recorded(status), outcome, "{status}");
        }
    }
}
