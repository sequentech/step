// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use base64::{engine::general_purpose::STANDARD, Engine as _};
use sequent_core::voter_credential::{
    signing_message, verify_voter_credential, voter_subject, VoterCredential,
    VoterCredentialCheck, VoterCredentialError, VoterCredentialIssuer,
    VoterCredentialStatement, VOTER_CREDENTIAL_DOMAIN,
    VOTER_CREDENTIAL_ISSUER_KEY_ID, VOTER_CREDENTIAL_MAX_SKEW_SECONDS,
};
use voting_crypto::signing::{SigningKey, VerificationKey};

const TENANT: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
const EVENT: &str = "11111111-2222-4333-8444-555555555555";
const ISSUED_AT: i64 = 1_800_000_000;
const EXPIRES_AT: i64 = ISSUED_AT + 1_800;

fn issuer_key() -> SigningKey {
    SigningKey::from_bytes([9; 32]).unwrap()
}

fn issuer(key: &SigningKey) -> VoterCredentialIssuer {
    VoterCredentialIssuer {
        key_id: VOTER_CREDENTIAL_ISSUER_KEY_ID.to_string(),
        key_version: 1,
        public_key: VerificationKey::from_sk(key)
            .unwrap()
            .to_b64_string()
            .unwrap(),
    }
}

fn p256_point(seed: u8) -> Vec<u8> {
    p256::ecdsa::SigningKey::from_slice(&[seed; 32])
        .unwrap()
        .verifying_key()
        .to_sec1_bytes()
        .to_vec()
}

fn voter_key(seed: u8) -> String {
    STANDARD.encode(p256_point(seed))
}

fn statement() -> VoterCredentialStatement {
    VoterCredentialStatement {
        tenant_id: TENANT.to_string(),
        election_event_id: EVENT.to_string(),
        voter_subject: voter_subject(TENANT, EVENT, "pseudonym-1").unwrap(),
        voter_signing_pk: voter_key(1),
        issued_at: ISSUED_AT,
        expires_at: EXPIRES_AT,
        issuer_key_id: VOTER_CREDENTIAL_ISSUER_KEY_ID.to_string(),
        issuer_key_version: 1,
    }
}

fn sign(
    key: &SigningKey,
    statement: VoterCredentialStatement,
) -> VoterCredential {
    let signature = key
        .sign(&signing_message(&statement).unwrap())
        .unwrap()
        .to_b64_string()
        .unwrap();
    VoterCredential {
        statement,
        signature,
    }
}

fn check<'a>(subject: &'a str, key: &'a str) -> VoterCredentialCheck<'a> {
    VoterCredentialCheck {
        tenant_id: TENANT,
        election_event_id: EVENT,
        voter_subject: Some(subject),
        voter_signing_pk: key,
        at: Some(ISSUED_AT + 60),
    }
}

#[test]
fn a_credential_verifies_for_its_voter_event_and_key() {
    let key = issuer_key();
    let credential = sign(&key, statement());
    let subject = voter_subject(TENANT, EVENT, "pseudonym-1").unwrap();
    let voter = voter_key(1);
    verify_voter_credential(
        &credential,
        &issuer(&key),
        &check(&subject, &voter),
    )
    .unwrap();
}

#[test]
fn the_same_key_matches_in_either_encoding() {
    let key = issuer_key();
    let credential = sign(&key, statement());
    let subject = voter_subject(TENANT, EVENT, "pseudonym-1").unwrap();
    let der = [
        hex::decode("3059301306072a8648ce3d020106082a8648ce3d030107034200")
            .unwrap(),
        p256_point(1),
    ]
    .concat();
    let voter = STANDARD.encode(der);
    verify_voter_credential(
        &credential,
        &issuer(&key),
        &check(&subject, &voter),
    )
    .unwrap();
}

#[test]
fn a_credential_for_another_event_tenant_voter_or_key_is_refused() {
    let key = issuer_key();
    let credential = sign(&key, statement());
    let subject = voter_subject(TENANT, EVENT, "pseudonym-1").unwrap();
    let other_subject = voter_subject(TENANT, EVENT, "pseudonym-2").unwrap();
    let voter = voter_key(1);
    let other_voter = voter_key(2);
    let issuer = issuer(&key);
    let refused = |check: VoterCredentialCheck| {
        verify_voter_credential(&credential, &issuer, &check).unwrap_err()
    };
    assert_eq!(
        refused(VoterCredentialCheck {
            election_event_id: "22222222-2222-4333-8444-555555555555",
            ..check(&subject, &voter)
        }),
        VoterCredentialError::OtherElectionEvent
    );
    assert_eq!(
        refused(VoterCredentialCheck {
            tenant_id: "00000000-23a9-4cdf-a26b-4e19f6a097d5",
            ..check(&subject, &voter)
        }),
        VoterCredentialError::OtherElectionEvent
    );
    assert_eq!(
        refused(check(&other_subject, &voter)),
        VoterCredentialError::OtherVoter
    );
    assert_eq!(
        refused(check(&subject, &other_voter)),
        VoterCredentialError::OtherKey
    );
}

#[test]
fn a_credential_is_valid_only_for_its_period() {
    let key = issuer_key();
    let credential = sign(&key, statement());
    let subject = voter_subject(TENANT, EVENT, "pseudonym-1").unwrap();
    let voter = voter_key(1);
    let issuer = issuer(&key);
    let at = |at: i64| {
        verify_voter_credential(
            &credential,
            &issuer,
            &VoterCredentialCheck {
                at: Some(at),
                ..check(&subject, &voter)
            },
        )
    };
    assert!(at(ISSUED_AT).is_ok());
    assert!(at(EXPIRES_AT).is_ok());
    assert!(at(ISSUED_AT - VOTER_CREDENTIAL_MAX_SKEW_SECONDS).is_ok());
    assert_eq!(at(EXPIRES_AT + 1), Err(VoterCredentialError::Expired));
    assert_eq!(
        at(ISSUED_AT - VOTER_CREDENTIAL_MAX_SKEW_SECONDS - 1),
        Err(VoterCredentialError::NotYetValid)
    );
    let unchecked = VoterCredentialCheck {
        at: None,
        ..check(&subject, &voter)
    };
    assert!(verify_voter_credential(&credential, &issuer, &unchecked).is_ok());
}

#[test]
fn only_the_published_issuer_key_signs_credentials() {
    let key = issuer_key();
    let other = SigningKey::from_bytes([10; 32]).unwrap();
    let subject = voter_subject(TENANT, EVENT, "pseudonym-1").unwrap();
    let voter = voter_key(1);
    let forged = sign(&other, statement());
    assert_eq!(
        verify_voter_credential(
            &forged,
            &issuer(&key),
            &check(&subject, &voter)
        ),
        Err(VoterCredentialError::BadSignature)
    );
    let credential = sign(&key, statement());
    let rotated = VoterCredentialIssuer {
        key_version: 2,
        ..issuer(&key)
    };
    assert_eq!(
        verify_voter_credential(
            &credential,
            &rotated,
            &check(&subject, &voter)
        ),
        Err(VoterCredentialError::OtherIssuer)
    );
    let renamed = VoterCredentialIssuer {
        key_id: "another-key".to_string(),
        ..issuer(&key)
    };
    assert_eq!(
        verify_voter_credential(
            &credential,
            &renamed,
            &check(&subject, &voter)
        ),
        Err(VoterCredentialError::OtherIssuer)
    );
}

#[test]
fn a_changed_statement_no_longer_verifies() {
    let key = issuer_key();
    let subject = voter_subject(TENANT, EVENT, "pseudonym-1").unwrap();
    let voter = voter_key(1);
    let mut longer = sign(&key, statement());
    longer.statement.expires_at += 3_600;
    assert_eq!(
        verify_voter_credential(
            &longer,
            &issuer(&key),
            &check(&subject, &voter)
        ),
        Err(VoterCredentialError::BadSignature)
    );
}

#[test]
fn malformed_credentials_are_refused() {
    let key = issuer_key();
    let subject = voter_subject(TENANT, EVENT, "pseudonym-1").unwrap();
    let voter = voter_key(1);
    let mut bad_signature = sign(&key, statement());
    bad_signature.signature = "not base64!".to_string();
    assert!(matches!(
        verify_voter_credential(
            &bad_signature,
            &issuer(&key),
            &check(&subject, &voter)
        ),
        Err(VoterCredentialError::Malformed(_))
    ));
    let mut bad_key = sign(&key, statement());
    bad_key.statement.voter_signing_pk = STANDARD.encode([4u8; 65]);
    assert!(matches!(
        verify_voter_credential(
            &bad_key,
            &issuer(&key),
            &check(&subject, &voter)
        ),
        Err(VoterCredentialError::Malformed(_))
    ));
    let mut bad_issuer = issuer(&key);
    bad_issuer.public_key = "AAAA".to_string();
    assert!(matches!(
        verify_voter_credential(
            &sign(&key, statement()),
            &bad_issuer,
            &check(&subject, &voter)
        ),
        Err(VoterCredentialError::Malformed(_))
    ));
    let mut backwards = statement();
    backwards.expires_at = backwards.issued_at - 1;
    assert!(matches!(
        verify_voter_credential(
            &sign(&key, backwards),
            &issuer(&key),
            &check(&subject, &voter)
        ),
        Err(VoterCredentialError::Malformed(_))
    ));
}

#[test]
fn the_signed_message_is_a_domain_and_a_digest() {
    let message = signing_message(&statement()).unwrap();
    let domain = VOTER_CREDENTIAL_DOMAIN.as_bytes();
    assert_eq!(message.len(), domain.len() + 1 + 32);
    assert!(message.starts_with(domain));
    assert_eq!(message[domain.len()], 0);
}

#[test]
fn subjects_name_one_identity_in_one_event() {
    let subject = voter_subject(TENANT, EVENT, "pseudonym-1").unwrap();
    assert_eq!(subject.len(), 64);
    assert_eq!(
        subject,
        voter_subject(TENANT, EVENT, "pseudonym-1").unwrap()
    );
    assert_ne!(
        subject,
        voter_subject(TENANT, EVENT, "pseudonym-2").unwrap()
    );
    assert_ne!(
        subject,
        voter_subject(
            TENANT,
            "22222222-2222-4333-8444-555555555555",
            "pseudonym-1"
        )
        .unwrap()
    );
    assert_ne!(
        voter_subject("ab", "c", "d").unwrap(),
        voter_subject("a", "bc", "d").unwrap(),
        "fields are delimited"
    );
}

#[test]
fn a_subject_is_the_documented_digest() {
    // The voting portal's credential journeys pin the same vector.
    assert_eq!(
        voter_subject(TENANT, EVENT, "pseudonym-1").unwrap(),
        "5f3b3e9d978fc5b3f3219b574272dce23c5574a8bea615c2e79e228a826e87b6"
    );
}

#[test]
fn credentials_round_trip_through_json() {
    let credential = sign(&issuer_key(), statement());
    let json = serde_json::to_string(&credential).unwrap();
    assert_eq!(
        serde_json::from_str::<VoterCredential>(&json).unwrap(),
        credential
    );
}
