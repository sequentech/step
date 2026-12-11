// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use p256::ecdsa::signature::Signer as _;
use sequent_core::voter_credential::VOTER_CREDENTIAL_ISSUER_KEY_ID;
use voting_crypto::signing::SigningKey;

const TENANT: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
const EVENT: &str = "11111111-2222-4333-8444-555555555555";
const NOW: i64 = 1_800_000_000;

/// Signs with a key of its own, as the HSM does with the issuer key.
struct SoftwareSigner {
    key: SigningKey,
    /// The key it says it signs with, which may not be `key`.
    published: SigningKey,
}

impl SoftwareSigner {
    fn new(seed: u8) -> Self {
        SoftwareSigner {
            key: SigningKey::from_bytes([seed; 32]).unwrap(),
            published: SigningKey::from_bytes([seed; 32]).unwrap(),
        }
    }
}

#[async_trait]
impl CredentialSigner for SoftwareSigner {
    async fn issuer(&self) -> Result<VoterCredentialIssuer> {
        Ok(VoterCredentialIssuer {
            key_id: VOTER_CREDENTIAL_ISSUER_KEY_ID.to_string(),
            key_version: 1,
            public_key: VerificationKey::from_sk(&self.published)?.to_b64_string()?,
        })
    }

    async fn sign(&self, _issuer: &VoterCredentialIssuer, message: &[u8]) -> Result<Vec<u8>> {
        Ok(self.key.sign(message)?.to_bytes().to_vec())
    }
}

fn p256_key(seed: u8) -> p256::ecdsa::SigningKey {
    p256::ecdsa::SigningKey::from_slice(&[seed; 32]).unwrap()
}

fn public_key(key: &p256::ecdsa::SigningKey) -> String {
    STANDARD.encode(key.verifying_key().to_sec1_bytes())
}

fn request<'a>(identity: &'a str, voter_signing_pk: &'a str) -> CredentialRequest<'a> {
    CredentialRequest {
        tenant_id: TENANT,
        election_event_id: EVENT,
        ballot_identity: identity,
        voter_signing_pk,
        now: NOW,
    }
}

fn scope(identity: &str) -> BallotCredentialScope<'_> {
    BallotCredentialScope {
        tenant_id: TENANT,
        election_event_id: EVENT,
        ballot_identity: identity,
        now: NOW + 60,
    }
}

/// A ballot's fields as the ballot box reads them: the voter's key and
/// signature, and the credential.
fn ballot(key: &p256::ecdsa::SigningKey, credential: Option<&VoterCredential>) -> String {
    let signature: p256::ecdsa::Signature = key.sign(b"ballot");
    let mut content = serde_json::json!({
        "config": "ballot-style",
        "voter_signing_pk": public_key(key),
        "voter_ballot_signature": STANDARD.encode(signature.to_bytes()),
    });
    if let Some(credential) = credential {
        content["voter_credential"] = serde_json::to_value(credential).unwrap();
    }
    content.to_string()
}

async fn issued(signer: &SoftwareSigner, identity: &str, voter: &str) -> VoterCredential {
    issue_credential(signer, &request(identity, voter))
        .await
        .unwrap()
}

#[tokio::test]
async fn a_credential_names_the_voter_the_event_and_the_browser_key() {
    let signer = SoftwareSigner::new(9);
    let voter = public_key(&p256_key(1));
    let credential = issued(&signer, "pseudonym-1", &voter).await;
    let statement = &credential.statement;
    assert_eq!(statement.tenant_id, TENANT);
    assert_eq!(statement.election_event_id, EVENT);
    assert_eq!(
        statement.voter_subject,
        voter_subject(TENANT, EVENT, "pseudonym-1").unwrap()
    );
    assert_eq!(statement.voter_signing_pk, voter);
    assert_eq!(statement.issued_at, NOW);
    assert_eq!(
        statement.expires_at,
        NOW + VOTER_CREDENTIAL_LIFETIME_SECONDS
    );
    assert_eq!(statement.issuer_key_id, VOTER_CREDENTIAL_ISSUER_KEY_ID);
    assert_eq!(statement.issuer_key_version, 1);
    verify_voter_credential(
        &credential,
        &signer.issuer().await.unwrap(),
        &VoterCredentialCheck {
            tenant_id: TENANT,
            election_event_id: EVENT,
            voter_subject: Some(&statement.voter_subject),
            voter_signing_pk: &voter,
            at: Some(NOW),
        },
    )
    .unwrap();
}

#[tokio::test]
async fn credentials_are_issued_only_for_p256_keys() {
    let signer = SoftwareSigner::new(9);
    let ed25519 = VerificationKey::from_sk(&SigningKey::from_bytes([3; 32]).unwrap())
        .unwrap()
        .to_b64_string()
        .unwrap();
    for voter_signing_pk in [ed25519, "not base64!".to_string(), String::new()] {
        assert!(matches!(
            issue_credential(&signer, &request("pseudonym-1", &voter_signing_pk)).await,
            Err(IssueError::Refused(_))
        ));
    }
}

#[tokio::test]
async fn a_signature_by_another_key_than_the_published_one_is_not_handed_out() {
    let mut signer = SoftwareSigner::new(9);
    signer.published = SigningKey::from_bytes([10; 32]).unwrap();
    let voter = public_key(&p256_key(1));
    assert!(matches!(
        issue_credential(&signer, &request("pseudonym-1", &voter)).await,
        Err(IssueError::Failed(_))
    ));
}

#[tokio::test]
async fn the_ballot_box_takes_a_ballot_with_its_voters_credential() {
    let signer = SoftwareSigner::new(9);
    let issuer = signer.issuer().await.unwrap();
    let key = p256_key(1);
    let credential = issued(&signer, "pseudonym-1", &public_key(&key)).await;
    check_ballot_credential(
        Some(&issuer),
        &scope("pseudonym-1"),
        &ballot(&key, Some(&credential)),
    )
    .unwrap();
}

#[tokio::test]
async fn the_ballot_box_refuses_ballots_without_a_matching_credential() {
    let signer = SoftwareSigner::new(9);
    let issuer = signer.issuer().await.unwrap();
    let key = p256_key(1);
    let other_key = p256_key(2);
    let credential = issued(&signer, "pseudonym-1", &public_key(&key)).await;
    let refused =
        |issuer: Option<&VoterCredentialIssuer>, scope: BallotCredentialScope, content: String| {
            match check_ballot_credential(issuer, &scope, &content) {
                Err(CastVoteError::BallotVoterCredentialFailed(reason)) => reason,
                other => panic!("expected a refused credential, got {other:?}"),
            }
        };

    assert_eq!(
        refused(Some(&issuer), scope("pseudonym-1"), ballot(&key, None)),
        VoterCredentialError::Missing.to_string()
    );
    assert_eq!(
        refused(
            Some(&issuer),
            scope("pseudonym-2"),
            ballot(&key, Some(&credential))
        ),
        VoterCredentialError::OtherVoter.to_string()
    );
    assert_eq!(
        refused(
            Some(&issuer),
            BallotCredentialScope {
                election_event_id: "22222222-2222-4333-8444-555555555555",
                ..scope("pseudonym-1")
            },
            ballot(&key, Some(&credential))
        ),
        VoterCredentialError::OtherElectionEvent.to_string()
    );
    assert_eq!(
        refused(
            Some(&issuer),
            scope("pseudonym-1"),
            ballot(&other_key, Some(&credential))
        ),
        VoterCredentialError::OtherKey.to_string()
    );
    assert_eq!(
        refused(
            Some(&issuer),
            BallotCredentialScope {
                now: NOW + VOTER_CREDENTIAL_LIFETIME_SECONDS + 1,
                ..scope("pseudonym-1")
            },
            ballot(&key, Some(&credential))
        ),
        VoterCredentialError::Expired.to_string()
    );
    let other_issuer = SoftwareSigner::new(10).issuer().await.unwrap();
    assert_eq!(
        refused(
            Some(&other_issuer),
            scope("pseudonym-1"),
            ballot(&key, Some(&credential))
        ),
        VoterCredentialError::BadSignature.to_string()
    );
    assert!(!refused(None, scope("pseudonym-1"), ballot(&key, Some(&credential))).is_empty());
}

#[tokio::test]
async fn an_unsigned_ballot_is_refused_before_its_credential_is_read() {
    let signer = SoftwareSigner::new(9);
    let issuer = signer.issuer().await.unwrap();
    let key = p256_key(1);
    let credential = issued(&signer, "pseudonym-1", &public_key(&key)).await;
    let unsigned = serde_json::json!({
        "config": "ballot-style",
        "voter_credential": credential,
    })
    .to_string();
    assert!(matches!(
        check_ballot_credential(Some(&issuer), &scope("pseudonym-1"), &unsigned),
        Err(CastVoteError::BallotVoterSignatureRequired)
    ));
    assert!(matches!(
        check_ballot_credential(Some(&issuer), &scope("pseudonym-1"), "not json"),
        Err(CastVoteError::DeserializeBallotFailed(_))
    ));
}

#[tokio::test]
async fn casting_checks_credentials_where_the_policy_requires_them() {
    use VotingStatusChannel::*;
    let signer = SoftwareSigner::new(9);
    let issuer = signer.issuer().await.unwrap();
    let key = p256_key(1);
    let without_credential = ballot(&key, None);
    let cast = |policy: VoterSigningPolicy, channel, content: &str| {
        check_cast_credential(
            &policy,
            channel,
            Some(&issuer),
            &scope("pseudonym-1"),
            content,
        )
    };

    assert!(matches!(
        cast(
            VoterSigningPolicy::WITH_CREDENTIAL,
            ONLINE,
            &without_credential
        ),
        Err(CastVoteError::BallotVoterCredentialFailed(_))
    ));
    for policy in [
        VoterSigningPolicy::WITH_SIGNATURE,
        VoterSigningPolicy::NO_SIGNATURE,
    ] {
        cast(policy, ONLINE, &without_credential).unwrap();
    }
    cast(
        VoterSigningPolicy::WITH_CREDENTIAL,
        TELEPHONE,
        &without_credential,
    )
    .unwrap();

    let credential = issued(&signer, "pseudonym-1", &public_key(&key)).await;
    cast(
        VoterSigningPolicy::WITH_CREDENTIAL,
        ONLINE,
        &ballot(&key, Some(&credential)),
    )
    .unwrap();
    // Issued for the voter's id, but the ballot is stored under their
    // pseudonym.
    let for_voter_id = issued(&signer, "voter-1", &public_key(&key)).await;
    assert!(matches!(
        cast(
            VoterSigningPolicy::WITH_CREDENTIAL,
            ONLINE,
            &ballot(&key, Some(&for_voter_id))
        ),
        Err(CastVoteError::BallotVoterCredentialFailed(_))
    ));
}

#[test]
fn only_events_that_require_credentials_check_them_and_never_by_telephone() {
    use VotingStatusChannel::*;
    for channel in [ONLINE, KIOSK, EARLY_VOTING] {
        assert!(credential_required(
            &VoterSigningPolicy::WITH_CREDENTIAL,
            channel
        ));
        assert!(!credential_required(
            &VoterSigningPolicy::WITH_SIGNATURE,
            channel
        ));
        assert!(!credential_required(
            &VoterSigningPolicy::NO_SIGNATURE,
            channel
        ));
    }
    assert!(!credential_required(
        &VoterSigningPolicy::WITH_CREDENTIAL,
        TELEPHONE
    ));
}

#[test]
fn the_issuer_is_the_active_version_of_the_hsm_key() {
    let key = VerificationKey::from_sk(&SigningKey::from_bytes([9; 32]).unwrap()).unwrap();
    let record = |versions: serde_json::Value| -> KeyRecord {
        serde_json::from_value(serde_json::json!({
            "key_id": VOTER_CREDENTIAL_ISSUER_KEY_ID,
            "algorithm": "ed25519",
            "versions": versions,
        }))
        .unwrap()
    };
    let hex_key = hex::encode(key.to_bytes());
    let issuer = issuer_of(&record(serde_json::json!([
        {"version": 1, "state": "retired", "public_key": hex::encode([1u8; 32]), "created_at": "", "retired_at": null, "destroyed_at": null},
        {"version": 2, "state": "active", "public_key": hex_key, "created_at": "", "retired_at": null, "destroyed_at": null},
    ])))
    .unwrap();
    assert_eq!(
        issuer,
        VoterCredentialIssuer {
            key_id: VOTER_CREDENTIAL_ISSUER_KEY_ID.to_string(),
            key_version: 2,
            public_key: key.to_b64_string().unwrap(),
        }
    );
    assert!(issuer_of(&record(serde_json::json!([]))).is_err());
    assert!(issuer_of(&record(serde_json::json!([
        {"version": 1, "state": "active", "public_key": "zz", "created_at": ""},
    ])))
    .is_err());
    assert!(issuer_of(&record(serde_json::json!([
        {"version": 1, "state": "active", "public_key": hex::encode([4u8; 65]), "created_at": ""},
    ])))
    .is_err());
}
