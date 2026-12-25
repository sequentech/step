// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the platform decides: whether a voter was verified, and whether this link is the one for that.

use super::address;
use ironkeep::ik_core::{App, Urls};
use sequent_common::{
    realm_name::EventRealm,
    remote::{Failure, exchange},
    service::{Account, NoToken, ServiceTokens},
};
use serde::{Deserialize, Serialize};
use std::{sync::OnceLock, time::Duration};

const TIMEOUT: Duration = Duration::from_secs(8);
/// Bytes of an answer. Nobody reads them.
const LARGEST: usize = 64 << 10;
/// The only status that says yes.
const ALLOWED: u16 = 204;

/// What a link is about to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Phase {
    Issue,
    Redeem,
}

/// The verification that a link belongs to, as the platform knows it. The link carries it.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Verification {
    #[serde(rename = "mv_intent", skip_serializing_if = "Option::is_none")]
    pub initiation: Option<String>,
    #[serde(rename = "mv_proof", skip_serializing_if = "Option::is_none")]
    pub proof: Option<String>,
}

/// The question to the platform.
#[derive(Serialize)]
struct Question<'a> {
    tenant_id: &'a str,
    election_event_id: &'a str,
    voter_id: &'a str,
    phase: Phase,
    initiation_id: Option<&'a str>,
    proof: Option<&'a str>,
}

impl<'a> Question<'a> {
    /// None if there is nothing to ask: this is no realm of an event, or the verification is incomplete.
    fn new(realm: &'a str, voter: &'a str, phase: Phase, verification: &'a Verification) -> Option<Self> {
        let EventRealm { tenant, event } = EventRealm::parse(realm)?;
        let (initiation, proof) = (verification.initiation.as_deref(), verification.proof.as_deref());
        let is_whole = match (initiation, proof) {
            (Some(initiation), Some(proof)) => is_uuid(initiation) && is_uuid(proof),
            // Elections without signatures of the staff know no such thing. The platform says whether this is one.
            (None, None) => true,
            _ => false,
        };
        let is_good = is_uuid(tenant) && is_uuid(event) && !voter.trim().is_empty() && is_whole;
        is_good.then_some(Self {
            tenant_id: tenant,
            election_event_id: event,
            voter_id: voter,
            phase,
            initiation_id: initiation,
            proof,
        })
    }
}

/// As the platform writes them: small letters, and nothing around it.
fn is_uuid(text: &str) -> bool {
    let is_right = |(at, byte)| match at {
        8 | 13 | 18 | 23 => byte == b'-',
        _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
    };
    text.len() == 36 && text.bytes().enumerate().all(is_right)
}

/// Why there is no permission. It names no voter and no link.
#[derive(Debug, thiserror::Error)]
enum Denial {
    #[error("the realm, the voter or the verification is not complete")]
    Incomplete,
    #[error("the environment has no HARVEST_DOMAIN")]
    NoAddress,
    #[error(transparent)]
    NoToken(#[from] NoToken),
    #[error(transparent)]
    NoAnswer(#[from] Failure),
    #[error("the platform answers with status {0}")]
    Refused(u16),
}

/// Where the platform is, and where voters find this server.
#[derive(Debug)]
pub struct Platform {
    /// Host and port of the platform.
    address: Option<String>,
    tokens: ServiceTokens,
    /// As it stands in the environment.
    public: Option<String>,
}

static PLATFORM: OnceLock<Platform> = OnceLock::new();

/// The address for voters cannot be read. Nobody gets to know what it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("MANUAL_VERIFICATION_KEYCLOAK_PUBLIC_URL is not an address that links can begin with")]
pub(super) struct BadAddress;

impl Platform {
    /// `read` gives a variable of the environment.
    pub fn from_environment(read: impl Fn(&str) -> Option<String>) -> Self {
        let filled = |name: &str| read(name).filter(|value| !value.trim().is_empty());
        Self {
            address: filled("HARVEST_DOMAIN"),
            public: filled("MANUAL_VERIFICATION_KEYCLOAK_PUBLIC_URL"),
            tokens: ServiceTokens::new(Account::from_environment(read)),
        }
    }

    /// Takes this one instead of that of the environment, for tests. This works once, before the first question.
    pub fn install(self) -> bool {
        PLATFORM.set(self).is_ok()
    }

    pub(super) fn get() -> &'static Self {
        PLATFORM.get_or_init(|| Self::from_environment(|name| std::env::var(name).ok()))
    }

    /// The addresses for links to voters. `own` are those of the realm.
    pub(super) fn urls(&self, own: &Urls) -> Result<Urls, BadAddress> {
        let Some(public) = &self.public else { return Ok(own.clone()) };
        address::parse(public).map(Urls::single).ok_or(BadAddress)
    }

    /// Whether the platform says yes. Whatever goes wrong is a no.
    pub(super) async fn allows(
        &self,
        app: &App,
        realm: &str,
        voter: &str,
        phase: Phase,
        verification: &Verification,
    ) -> bool {
        match self.ask(app, realm, voter, phase, verification).await {
            Ok(()) => true,
            Err(denial) => {
                tracing::warn!(realm, ?phase, "a manual verification is not allowed: {denial}");
                false
            }
        }
    }

    async fn ask(
        &self,
        app: &App,
        realm: &str,
        voter: &str,
        phase: Phase,
        verification: &Verification,
    ) -> Result<(), Denial> {
        let question = Question::new(realm, voter, phase, verification).ok_or(Denial::Incomplete)?;
        let address = self.address.as_deref().ok_or(Denial::NoAddress)?;
        let token = self.tokens.token(app, &format!("tenant-{}", question.tenant_id)).await?;
        let request = app
            .http
            .post(format!("http://{address}/manual-verification-authority"))
            .timeout(TIMEOUT)
            .bearer_auth(token.expose())
            .json(&question);
        match exchange(request, LARGEST).await?.status {
            ALLOWED => Ok(()),
            status => Err(Denial::Refused(status)),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    const TENANT: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
    const EVENT: &str = "33f18502-a67c-4853-8333-a58630663559";
    const INITIATION: &str = "11111111-0000-4000-8000-000000000001";
    const PROOF: &str = "22222222-0000-4000-8000-000000000002";

    fn verification(initiation: Option<&str>, proof: Option<&str>) -> Verification {
        Verification { initiation: initiation.map(str::to_owned), proof: proof.map(str::to_owned) }
    }

    #[test]
    fn both_phases_name_the_realm_the_voter_and_the_verification() {
        let realm = format!("tenant-{TENANT}-event-{EVENT}");
        for (phase, name) in [(Phase::Issue, "issue"), (Phase::Redeem, "redeem")] {
            for (initiation, proof) in [(Some(INITIATION), Some(PROOF)), (None, None)] {
                let verification = verification(initiation, proof);
                let question = Question::new(&realm, "voter", phase, &verification).unwrap();
                let expected = json!({
                    "tenant_id": TENANT, "election_event_id": EVENT, "voter_id": "voter", "phase": name,
                    "initiation_id": initiation, "proof": proof,
                });
                assert_eq!(json!(question), expected);
            }
        }
    }

    #[test]
    fn nobody_asks_about_what_cannot_be_right() {
        let realm = format!("tenant-{TENANT}-event-{EVENT}");
        let (whole, none) = ((Some(INITIATION), Some(PROOF)), (None, None));
        let loud = INITIATION.replace("1111", "ABCD");
        let table = [
            ("master", "voter", whole),
            (&format!("tenant-{TENANT}"), "voter", whole),
            ("tenant-acme-event-spring", "voter", whole),
            (&format!("{realm}-event-{EVENT}"), "voter", whole),
            (&format!("{realm}\n"), "voter", none),
            (&format!("x{realm}"), "voter", none),
            (&realm.to_uppercase(), "voter", none),
            (&realm, "", whole),
            (&realm, "  ", none),
            (&realm, "voter", (Some(INITIATION), None)),
            (&realm, "voter", (None, Some(PROOF))),
            (&realm, "voter", (Some("invalid"), Some(PROOF))),
            (&realm, "voter", (Some(INITIATION), Some("invalid"))),
            (&realm, "voter", (Some(""), Some(""))),
            (&realm, "voter", (Some(&loud), Some(PROOF))),
        ];
        for (realm, voter, (initiation, proof)) in table {
            let verification = verification(initiation, proof);
            let question = Question::new(realm, voter, Phase::Issue, &verification);
            assert!(question.is_none(), "{realm:?} {voter:?} {initiation:?} {proof:?}");
        }
    }

    #[test]
    fn voters_find_the_server_where_the_environment_says() {
        let own = Urls::single("http://own.test");
        let table = [
            (None, Ok("http://own.test")),
            (Some(" "), Ok("http://own.test")),
            (Some("https://id.example/auth/"), Ok("https://id.example/auth")),
            (Some("id.example"), Err(BadAddress)),
        ];
        for (value, expected) in table {
            let platform = Platform::from_environment(|name| {
                value.filter(|_| name == "MANUAL_VERIFICATION_KEYCLOAK_PUBLIC_URL").map(str::to_owned)
            });
            let found = platform.urls(&own).map(|urls| urls.frontend);
            assert_eq!(found, expected.map(str::to_owned), "{value:?}");
        }
    }
}
