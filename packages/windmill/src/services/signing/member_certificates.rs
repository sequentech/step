// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Staff certificates for members' server-held keys (TOR 4.3.3). The
//! tenant's issuer key in the signing service certifies a member's key at
//! their first document signature, with their step-up token; the issuer's
//! own certificate is self-signed and kept once per tenant. The key's
//! status is the certificate's.

use super::member_keys::{raw_to_der, IssuerKey, MemberKeyService, StepUpToken};
use super::server_keys::{ServerKey, P256_POINT_BYTES};
use super::staff_ca::{
    issuer_certificate, staff_certificate, CertificateSubject, ValidityPeriod, MAX_NAME_CHARS,
};
use super::{SigningCaller, SigningError, SigningResult};
use crate::postgres::signing::{
    get_signing_member_key, get_signing_staff_ca, set_signing_member_key_certificate,
    upsert_signing_staff_ca, MemberKeyCertificate, SigningMemberKeyRow, SigningStaffCaRow,
};
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use deadpool_postgres::Transaction;
use openssl::x509::X509;
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// How long the issuer's certificate is valid.
pub const ISSUER_VALIDITY_DAYS: i64 = 3650;
/// How long a member key's certificate is valid, at most.
pub const MEMBER_VALIDITY_DAYS: i64 = 1825;
/// The issuer certificate's commonName; its serialNumber is the tenant id.
pub const ISSUER_COMMON_NAME: &str = "Staff certification authority";

/// The tenant's issuer key, signing through the signing service.
struct IssuerSigner<'a> {
    service: &'a dyn MemberKeyService,
    tenant_id: Uuid,
    issuer: IssuerKey,
    token: Option<&'a StepUpToken>,
}

#[async_trait]
impl ServerKey for IssuerSigner<'_> {
    fn public_point(&self) -> [u8; P256_POINT_BYTES] {
        self.issuer.point
    }

    async fn sign(&self, message: &[u8]) -> Result<Vec<u8>> {
        let raw = self
            .service
            .sign_certificate(self.tenant_id, &self.issuer, message, self.token)
            .await?;
        raw_to_der(&raw)
    }
}

fn validity(now: DateTime<Utc>, days: i64) -> ValidityPeriod {
    ValidityPeriod {
        not_before: now,
        not_after: now + Duration::days(days),
    }
}

fn pem_of(der: &[u8]) -> Result<String> {
    String::from_utf8(X509::from_der(der)?.to_pem()?).context("Error writing the certificate")
}

fn fingerprint(der: &[u8]) -> String {
    hex::encode(Sha256::digest(der))
}

/// The holder's name in their certificate: their display name, or their
/// username, as much of it as a commonName takes.
fn holder_name(caller: &SigningCaller) -> String {
    [&caller.display_name, &caller.username]
        .into_iter()
        .map(|name| {
            name.chars()
                .filter(|c| !c.is_control())
                .collect::<String>()
                .trim()
                .chars()
                .take(MAX_NAME_CHARS)
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .find(|name| !name.is_empty())
        .unwrap_or_else(|| caller.user_id.clone())
}

/// The tenant's issuer key and its certificate: the one kept for the key's
/// active version, or a new one, self-signed and kept.
async fn tenant_issuer(
    transaction: &Transaction<'_>,
    service: &dyn MemberKeyService,
    tenant_id: Uuid,
    now: DateTime<Utc>,
) -> SigningResult<(IssuerKey, SigningStaffCaRow)> {
    let issuer = service.issuer_key(tenant_id).await?;
    let version = i32::try_from(issuer.version).context("The issuer key's version")?;
    let kept = get_signing_staff_ca(transaction, tenant_id).await?;
    if let Some(row) = kept.filter(|row| {
        row.key_version == version && row.public_point.as_slice() == issuer.point.as_slice()
    }) {
        return Ok((issuer, row));
    }
    let signer = IssuerSigner {
        service,
        tenant_id,
        issuer,
        token: None,
    };
    let subject = CertificateSubject {
        common_name: ISSUER_COMMON_NAME.to_owned(),
        organization: None,
        serial_number: Some(tenant_id.to_string()),
    };
    let der = issuer_certificate(&signer, &subject, validity(now, ISSUER_VALIDITY_DAYS))
        .await
        .map_err(|error| anyhow!("Error making the issuer's certificate: {error}"))?;
    let stored = upsert_signing_staff_ca(
        transaction,
        tenant_id,
        version,
        &issuer.point,
        &pem_of(&der)?,
        &fingerprint(&der),
    )
    .await?;
    let row = match stored {
        Some(row) => row,
        // Another signature kept it first.
        None => get_signing_staff_ca(transaction, tenant_id)
            .await?
            .ok_or_else(|| SigningError::Conflict("The issuer certificate changed.".into()))?,
    };
    Ok((issuer, row))
}

/// `key` with its staff certificate: the one it has, or one the tenant's
/// issuer key makes now with the member's step-up token, which is kept
/// with the key. Its serialNumber is the member's user id. A key that is
/// disabled meanwhile comes back as it is, without one.
pub async fn certify_member_key(
    transaction: &Transaction<'_>,
    service: &dyn MemberKeyService,
    tenant_id: Uuid,
    caller: &SigningCaller,
    key: SigningMemberKeyRow,
    token: &StepUpToken,
    now: DateTime<Utc>,
) -> SigningResult<SigningMemberKeyRow> {
    if key.certificate.is_some() {
        return Ok(key);
    }
    let (issuer, ca) = tenant_issuer(transaction, service, tenant_id, now).await?;
    let issuer_der = X509::from_pem(ca.certificate_pem.as_bytes())
        .and_then(|certificate| certificate.to_der())
        .context("Error reading the issuer's certificate")?;
    let signer = IssuerSigner {
        service,
        tenant_id,
        issuer,
        token: Some(token),
    };
    let subject = CertificateSubject {
        common_name: holder_name(caller),
        organization: None,
        serial_number: Some(caller.user_id.clone()),
    };
    let der = staff_certificate(
        &signer,
        &issuer_der,
        &key.public_point,
        &subject,
        validity(now, MEMBER_VALIDITY_DAYS),
    )
    .await
    .map_err(|error| anyhow!("Error certifying the member's key: {error}"))?;
    let pem = pem_of(&der)?;
    let certificate = MemberKeyCertificate {
        chain_pem: format!("{pem}{}", ca.certificate_pem),
        pem,
        fingerprint_sha256: fingerprint(&der),
    };
    match set_signing_member_key_certificate(transaction, tenant_id, key.id, &certificate).await? {
        Some(certified) => Ok(certified),
        // Certified by another signature, or disabled, meanwhile.
        None => get_signing_member_key(transaction, tenant_id, &key.user_id)
            .await?
            .filter(|current| current.id == key.id)
            .ok_or_else(|| {
                SigningError::Conflict("The member's key changed while signing.".into())
            }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn caller(display_name: &str, username: &str) -> SigningCaller {
        SigningCaller {
            user_id: "7c1f6c3e-0b4e-4f7e-9a59-1d2f3a4b5c6d".into(),
            username: username.into(),
            display_name: display_name.into(),
            roles: HashSet::new(),
            labels: vec![],
            auth_time: None,
            trustee: None,
            reach: Default::default(),
        }
    }

    #[test]
    fn a_holder_is_named_as_a_common_name_takes_it() {
        assert_eq!(
            holder_name(&caller("María Santos", "maria")),
            "María Santos"
        );
        assert_eq!(holder_name(&caller("  María\u{7}  ", "maria")), "María");
        assert_eq!(holder_name(&caller(" \t ", "maria")), "maria");
        let long = "x".repeat(MAX_NAME_CHARS + 10);
        assert_eq!(
            holder_name(&caller(&long, "maria")).chars().count(),
            MAX_NAME_CHARS
        );
        assert_eq!(
            holder_name(&caller("", "")),
            "7c1f6c3e-0b4e-4f7e-9a59-1d2f3a4b5c6d"
        );
    }
}
