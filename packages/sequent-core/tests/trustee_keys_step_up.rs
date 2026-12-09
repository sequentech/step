// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The step-up check for sealed trustee keys: the token of a trustee's member
//! who has just signed in again with password and OTP in the Admin Portal, for
//! the trustee keys audience. Each refusal starts from an accepted token and
//! changes one claim. Claims are parsed, not verified: signature checks belong
//! to the request guards.

#![cfg(feature = "jwt")]

use chrono::{DateTime, Local};
use sequent_core::services::date::ISO8601;
use sequent_core::services::jwt::{
    trustee_keys_step_up_at, JwtClaims, TrusteeKeysStepUpError,
};
use serde_json::{json, Value};

const NOW: i64 = 1_900_000_000;

fn now() -> DateTime<Local> {
    ISO8601::timestamp_secs_utc_to_date_opt(NOW).unwrap()
}

/// A member of trustee `alice` who signed in again with password and OTP ten
/// seconds ago, in the Admin Portal, for the trustee keys audience.
fn step_up() -> Value {
    json!({
        "exp": NOW + 290, "iat": NOW - 10, "auth_time": NOW - 10,
        "jti": "synthetic", "iss": "https://identity.invalid/realms/tenant-north",
        "aud": ["sequent-trustee-keys", "account"], "sub": "member",
        "typ": "Bearer", "azp": "admin-portal", "acr": "gold-mfa",
        "scope": "openid trustee-keys", "email_verified": false,
        "trustee": "alice",
        "https://hasura.io/jwt/claims": {
            "x-hasura-default-role": "admin-user", "x-hasura-tenant-id": "north",
            "x-hasura-user-id": "member", "x-hasura-allowed-roles": ["admin-user"]
        }
    })
}

fn with(claim: &str, value: Value) -> Value {
    let mut claims = step_up();
    claims[claim] = value;
    claims
}

fn without(claim: &str) -> Value {
    let mut claims = step_up();
    claims.as_object_mut().unwrap().remove(claim);
    claims
}

fn check(claims: Value) -> Result<(), TrusteeKeysStepUpError> {
    let claims: JwtClaims =
        serde_json::from_value(claims).expect("the claims parse");
    trustee_keys_step_up_at(&claims, now())
}

#[test]
fn a_fresh_gold_mfa_sign_in_of_a_trustee_member_is_a_step_up() {
    assert_eq!(check(step_up()), Ok(()));
}

/// Gold asks for the password only; the step-up also asks for an OTP. ACR
/// values are compared exactly.
#[test]
fn a_sign_in_other_than_gold_mfa_is_not_a_step_up() {
    for acr in ["gold", "silver", "1", "", "GOLD-MFA", "gold-mfa "] {
        assert_eq!(
            check(with("acr", json!(acr))),
            Err(TrusteeKeysStepUpError::NotStepUp),
            "{acr:?}"
        );
    }
}

/// The sign-in may be up to 300 seconds old, and up to 30 seconds ahead of
/// the server's clock for drift. A negative age is a sign-in ahead of the
/// clock. The token's `iat` stays ten seconds old throughout, so only
/// `auth_time` decides.
#[test]
fn a_step_up_is_fresh_for_300_seconds_and_up_to_30_seconds_ahead() {
    for (age, expected) in [
        (301, Err(TrusteeKeysStepUpError::Stale)),
        (300, Ok(())),
        (0, Ok(())),
        (-30, Ok(())),
        (-31, Err(TrusteeKeysStepUpError::Stale)),
    ] {
        assert_eq!(
            check(with("auth_time", json!(NOW - age))),
            expected,
            "{age} s"
        );
    }
}

/// `iat` says when the token was issued, which a refresh renews without a
/// new sign-in; it never stands in for a missing `auth_time`.
#[test]
fn a_step_up_without_auth_time_is_stale_even_when_just_issued() {
    let mut claims = without("auth_time");
    claims["iat"] = json!(NOW);
    assert_eq!(check(claims), Err(TrusteeKeysStepUpError::Stale));
    assert_eq!(
        check(with("auth_time", Value::Null)),
        Err(TrusteeKeysStepUpError::Stale)
    );
}

#[test]
fn a_step_up_with_an_unrepresentable_auth_time_is_stale() {
    for auth_time in [i64::MIN, i64::MAX] {
        assert_eq!(
            check(with("auth_time", json!(auth_time))),
            Err(TrusteeKeysStepUpError::Stale),
            "{auth_time}"
        );
    }
}

/// Keycloak writes a single audience as a string and several as a list.
#[test]
fn the_audience_may_be_a_string_or_a_list_that_names_trustee_keys() {
    for aud in [
        json!("sequent-trustee-keys"),
        json!(["sequent-trustee-keys"]),
        json!(["account", "sequent-trustee-keys"]),
    ] {
        assert_eq!(check(with("aud", aud.clone())), Ok(()), "{aud}");
    }
}

#[test]
fn a_step_up_for_another_audience_or_none_is_refused() {
    for aud in [
        json!("account"),
        json!(["account"]),
        json!([]),
        json!(""),
        json!("sequent-trustee-keys-other"),
        json!("Sequent-Trustee-Keys"),
        Value::Null,
    ] {
        assert_eq!(
            check(with("aud", aud.clone())),
            Err(TrusteeKeysStepUpError::MissingAudience),
            "{aud}"
        );
    }
    assert_eq!(
        check(without("aud")),
        Err(TrusteeKeysStepUpError::MissingAudience)
    );
}

#[test]
fn a_step_up_issued_to_another_client_is_refused() {
    for azp in ["voting-portal", "api-key-client", "admin-portal-other", ""] {
        assert_eq!(
            check(with("azp", json!(azp))),
            Err(TrusteeKeysStepUpError::WrongClient),
            "{azp:?}"
        );
    }
}

/// Only a member of a trustee opens its keys; an empty claim names no one.
#[test]
fn a_step_up_without_a_trustee_is_refused() {
    for claims in [
        without("trustee"),
        with("trustee", Value::Null),
        with("trustee", json!("")),
    ] {
        assert_eq!(check(claims), Err(TrusteeKeysStepUpError::NotATrustee));
    }
}
