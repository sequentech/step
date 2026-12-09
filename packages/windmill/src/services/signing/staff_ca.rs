// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! X.509 for P-256 keys that a signing service holds: the self-signed
//! certificate of an issuer key, the staff certificates that key issues,
//! and PKCS#10 requests for a staff key to be certified by an external
//! certification authority. The structures are built here and signed
//! through [`ServerKey`]; each result is checked against the key that
//! signed it before it is returned.

use super::server_keys::{ServerKey, P256_POINT_BYTES};
use chrono::{DateTime, Datelike, Utc};
use der::asn1::{
    Any, BitString, GeneralizedTime, ObjectIdentifier, OctetString, PrintableStringRef, SetOfVec,
    UtcTime, Utf8StringRef,
};
use der::oid::AssociatedOid;
use der::{Decode, Encode};
use openssl::bn::BigNumContext;
use openssl::ec::{EcGroup, EcKey, EcPoint};
use openssl::nid::Nid;
use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_ASN1};
use sha2::{Digest, Sha256};
use spki::{AlgorithmIdentifierOwned, SubjectPublicKeyInfoOwned};
use std::time::Duration;
use x509_cert::attr::AttributeTypeAndValue;
use x509_cert::ext::pkix::{
    AuthorityKeyIdentifier, BasicConstraints, KeyUsage, KeyUsages, SubjectKeyIdentifier,
};
use x509_cert::ext::Extension;
use x509_cert::name::{Name, RdnSequence, RelativeDistinguishedName};
use x509_cert::request::{CertReq, CertReqInfo, Version as RequestVersion};
use x509_cert::serial_number::SerialNumber;
use x509_cert::time::{Time, Validity};
use x509_cert::{Certificate, TbsCertificate, Version};

const ID_EC_PUBLIC_KEY: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.2.1");
const ID_P256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.3.1.7");
const ID_ECDSA_WITH_SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.2");
const ID_AT_COMMON_NAME: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.5.4.3");
const ID_AT_SERIAL_NUMBER: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.5.4.5");
const ID_AT_ORGANIZATION_NAME: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.5.4.10");

/// X.520's upper bound for commonName, organizationName and serialNumber.
pub const MAX_NAME_CHARS: usize = 64;
/// The first year RFC 5280 encodes as GeneralizedTime rather than UTCTime.
const FIRST_GENERALIZED_TIME_YEAR: i32 = 2050;
const SERIAL_NUMBER_BYTES: usize = 16;
/// RFC 7093 method 1: the leftmost 160 bits of SHA-256 of the key.
const KEY_IDENTIFIER_BYTES: usize = 20;
const SEC1_UNCOMPRESSED: u8 = 0x04;

/// The subject of a certificate or request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertificateSubject {
    /// commonName: the holder's or the issuer's name.
    pub common_name: String,
    /// organizationName, if any.
    pub organization: Option<String>,
    /// serialNumber: the holder's stable identifier, if any.
    pub serial_number: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValidityPeriod {
    pub not_before: DateTime<Utc>,
    pub not_after: DateTime<Utc>,
}

#[derive(Debug, thiserror::Error)]
pub enum StaffCaError {
    #[error("invalid {0}")]
    InvalidName(NameAttribute),
    #[error("the validity period is empty or out of range")]
    InvalidValidity,
    #[error("not an uncompressed P-256 public key")]
    InvalidPublicKey,
    #[error("the issuer certificate can't issue: {0}")]
    InvalidIssuer(IssuerProblem),
    #[error("the staff key is the issuer's key")]
    IssuerKeyReused,
    #[error("the key did not sign: {0}")]
    Key(anyhow::Error),
    #[error("the signature does not verify with the key that made it")]
    UnverifiedSignature,
    #[error("DER encoding failed: {0}")]
    Der(#[from] der::Error),
    #[error("cryptography error: {0}")]
    Crypto(#[from] openssl::error::ErrorStack),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, strum_macros::Display)]
pub enum NameAttribute {
    #[strum(serialize = "common name")]
    CommonName,
    #[strum(serialize = "organization")]
    Organization,
    #[strum(serialize = "serial number")]
    SerialNumber,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, strum_macros::Display)]
pub enum IssuerProblem {
    #[strum(serialize = "unreadable certificate")]
    Unreadable,
    #[strum(serialize = "the certificate is not the issuer key's")]
    OtherKey,
    #[strum(serialize = "not a certificate authority")]
    NotAuthority,
}

/// Which certificate a TBS structure is built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Profile {
    /// Self-signed, issues staff certificates only (path length 0).
    Issuer,
    /// Signs documents; issues nothing.
    Staff,
}

/// The self-signed certificate of `issuer_key`.
pub async fn issuer_certificate(
    issuer_key: &dyn ServerKey,
    subject: &CertificateSubject,
    validity: ValidityPeriod,
) -> Result<Vec<u8>, StaffCaError> {
    let point = issuer_key.public_point();
    check_point(&point)?;
    let name = name(subject)?;
    let tbs = tbs(Profile::Issuer, name.clone(), name, &point, validity, None)?;
    sign_certificate(issuer_key, &point, tbs).await
}

/// A staff certificate for `staff_point`, issued by `issuer_key` under its
/// certificate `issuer_der`. The validity is cut to the issuer's.
pub async fn staff_certificate(
    issuer_key: &dyn ServerKey,
    issuer_der: &[u8],
    staff_point: &[u8],
    subject: &CertificateSubject,
    validity: ValidityPeriod,
) -> Result<Vec<u8>, StaffCaError> {
    let issuer_point = issuer_key.public_point();
    let issuer = Certificate::from_der(issuer_der)
        .map_err(|_| StaffCaError::InvalidIssuer(IssuerProblem::Unreadable))?;
    let issuer_tbs = &issuer.tbs_certificate;
    if issuer_tbs
        .subject_public_key_info
        .subject_public_key
        .as_bytes()
        != Some(issuer_point.as_slice())
    {
        return Err(StaffCaError::InvalidIssuer(IssuerProblem::OtherKey));
    }
    let constraints = issuer_tbs
        .get::<BasicConstraints>()
        .map_err(|_| StaffCaError::InvalidIssuer(IssuerProblem::Unreadable))?;
    let usage = issuer_tbs
        .get::<KeyUsage>()
        .map_err(|_| StaffCaError::InvalidIssuer(IssuerProblem::Unreadable))?;
    let issues = matches!(constraints, Some((_, constraints)) if constraints.ca)
        && matches!(usage, Some((_, usage)) if usage.key_cert_sign());
    if !issues {
        return Err(StaffCaError::InvalidIssuer(IssuerProblem::NotAuthority));
    }
    check_point(staff_point)?;
    if staff_point == issuer_point.as_slice() {
        return Err(StaffCaError::IssuerKeyReused);
    }
    let authority_key_id = match issuer_tbs
        .get::<SubjectKeyIdentifier>()
        .map_err(|_| StaffCaError::InvalidIssuer(IssuerProblem::Unreadable))?
    {
        Some((_, SubjectKeyIdentifier(id))) => id,
        None => key_identifier(&issuer_point)?,
    };
    let validity = ValidityPeriod {
        not_before: validity
            .not_before
            .max(from_x509_time(issuer_tbs.validity.not_before)?),
        not_after: validity
            .not_after
            .min(from_x509_time(issuer_tbs.validity.not_after)?),
    };
    let tbs = tbs(
        Profile::Staff,
        issuer_tbs.subject.clone(),
        name(subject)?,
        staff_point,
        validity,
        Some(authority_key_id),
    )?;
    sign_certificate(issuer_key, &issuer_point, tbs).await
}

/// A PKCS#10 request for `staff_key`, signed by it, without attributes: the
/// certification authority sets the certificate's extensions.
pub async fn certificate_request(
    staff_key: &dyn ServerKey,
    subject: &CertificateSubject,
) -> Result<Vec<u8>, StaffCaError> {
    let point = staff_key.public_point();
    check_point(&point)?;
    let info = CertReqInfo {
        version: RequestVersion::V1,
        subject: name(subject)?,
        public_key: p256_public_key(&point)?,
        attributes: SetOfVec::new(),
    };
    let signature = sign_checked(staff_key, &point, &info.to_der()?).await?;
    Ok(CertReq {
        info,
        algorithm: ecdsa_with_sha256(),
        signature: BitString::from_bytes(&signature)?,
    }
    .to_der()?)
}

fn tbs(
    profile: Profile,
    issuer: Name,
    subject: Name,
    subject_point: &[u8],
    validity: ValidityPeriod,
    authority_key_id: Option<OctetString>,
) -> Result<TbsCertificate, StaffCaError> {
    let (constraints, usage) = match profile {
        Profile::Issuer => (
            BasicConstraints {
                ca: true,
                path_len_constraint: Some(0),
            },
            KeyUsage(KeyUsages::KeyCertSign | KeyUsages::CRLSign),
        ),
        Profile::Staff => (
            BasicConstraints {
                ca: false,
                path_len_constraint: None,
            },
            KeyUsage(KeyUsages::DigitalSignature | KeyUsages::NonRepudiation),
        ),
    };
    let mut extensions = vec![
        extension(&constraints, true)?,
        extension(&usage, true)?,
        extension(&SubjectKeyIdentifier(key_identifier(subject_point)?), false)?,
    ];
    if let Some(key_identifier) = authority_key_id {
        extensions.push(extension(
            &AuthorityKeyIdentifier {
                key_identifier: Some(key_identifier),
                authority_cert_issuer: None,
                authority_cert_serial_number: None,
            },
            false,
        )?);
    }
    Ok(TbsCertificate {
        version: Version::V3,
        serial_number: serial_number()?,
        signature: ecdsa_with_sha256(),
        issuer,
        validity: x509_validity(validity)?,
        subject,
        subject_public_key_info: p256_public_key(subject_point)?,
        issuer_unique_id: None,
        subject_unique_id: None,
        extensions: Some(extensions),
    })
}

async fn sign_certificate(
    key: &dyn ServerKey,
    point: &[u8],
    tbs: TbsCertificate,
) -> Result<Vec<u8>, StaffCaError> {
    let signature = sign_checked(key, point, &tbs.to_der()?).await?;
    Ok(Certificate {
        tbs_certificate: tbs,
        signature_algorithm: ecdsa_with_sha256(),
        signature: BitString::from_bytes(&signature)?,
    }
    .to_der()?)
}

async fn sign_checked(
    key: &dyn ServerKey,
    point: &[u8],
    message: &[u8],
) -> Result<Vec<u8>, StaffCaError> {
    let signature = key.sign(message).await.map_err(StaffCaError::Key)?;
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, point)
        .verify(message, &signature)
        .map_err(|_| StaffCaError::UnverifiedSignature)?;
    Ok(signature)
}

fn check_point(point: &[u8]) -> Result<(), StaffCaError> {
    if point.len() != P256_POINT_BYTES || point[0] != SEC1_UNCOMPRESSED {
        return Err(StaffCaError::InvalidPublicKey);
    }
    let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1)?;
    let mut context = BigNumContext::new()?;
    EcPoint::from_bytes(&group, point, &mut context)
        .and_then(|point| EcKey::from_public_key(&group, &point))
        .and_then(|key| key.check_key())
        .map_err(|_| StaffCaError::InvalidPublicKey)
}

fn p256_public_key(point: &[u8]) -> Result<SubjectPublicKeyInfoOwned, der::Error> {
    Ok(SubjectPublicKeyInfoOwned {
        algorithm: AlgorithmIdentifierOwned {
            oid: ID_EC_PUBLIC_KEY,
            parameters: Some(Any::encode_from(&ID_P256)?),
        },
        subject_public_key: BitString::from_bytes(point)?,
    })
}

fn ecdsa_with_sha256() -> AlgorithmIdentifierOwned {
    AlgorithmIdentifierOwned {
        oid: ID_ECDSA_WITH_SHA256,
        parameters: None,
    }
}

fn key_identifier(point: &[u8]) -> der::Result<OctetString> {
    OctetString::new(&Sha256::digest(point)[..KEY_IDENTIFIER_BYTES])
}

fn extension<T: AssociatedOid + Encode>(value: &T, critical: bool) -> der::Result<Extension> {
    Ok(Extension {
        extn_id: T::OID,
        critical,
        extn_value: OctetString::new(value.to_der()?)?,
    })
}

fn serial_number() -> Result<SerialNumber, StaffCaError> {
    let mut bytes = [0u8; SERIAL_NUMBER_BYTES];
    openssl::rand::rand_bytes(&mut bytes)?;
    // Positive, and always SERIAL_NUMBER_BYTES long.
    bytes[0] = (bytes[0] & 0x7f) | 0x40;
    Ok(SerialNumber::new(&bytes)?)
}

fn name(subject: &CertificateSubject) -> Result<Name, StaffCaError> {
    let mut rdns = Vec::new();
    if let Some(organization) = &subject.organization {
        let value = Utf8StringRef::new(checked(organization, NameAttribute::Organization)?)
            .map_err(|_| StaffCaError::InvalidName(NameAttribute::Organization))?;
        rdns.push(rdn(ID_AT_ORGANIZATION_NAME, Any::encode_from(&value)?)?);
    }
    let value = Utf8StringRef::new(checked(&subject.common_name, NameAttribute::CommonName)?)
        .map_err(|_| StaffCaError::InvalidName(NameAttribute::CommonName))?;
    rdns.push(rdn(ID_AT_COMMON_NAME, Any::encode_from(&value)?)?);
    if let Some(serial) = &subject.serial_number {
        let value = PrintableStringRef::new(checked(serial, NameAttribute::SerialNumber)?)
            .map_err(|_| StaffCaError::InvalidName(NameAttribute::SerialNumber))?;
        rdns.push(rdn(ID_AT_SERIAL_NUMBER, Any::encode_from(&value)?)?);
    }
    Ok(RdnSequence(rdns))
}

fn checked(value: &str, attribute: NameAttribute) -> Result<&str, StaffCaError> {
    let chars = value.chars().count();
    if chars == 0
        || chars > MAX_NAME_CHARS
        || value.trim() != value
        || value.chars().any(char::is_control)
    {
        return Err(StaffCaError::InvalidName(attribute));
    }
    Ok(value)
}

fn rdn(oid: ObjectIdentifier, value: Any) -> der::Result<RelativeDistinguishedName> {
    Ok(RelativeDistinguishedName(SetOfVec::try_from(vec![
        AttributeTypeAndValue { oid, value },
    ])?))
}

fn x509_validity(validity: ValidityPeriod) -> Result<Validity, StaffCaError> {
    if validity.not_before.timestamp() >= validity.not_after.timestamp() {
        return Err(StaffCaError::InvalidValidity);
    }
    Ok(Validity {
        not_before: x509_time(validity.not_before)?,
        not_after: x509_time(validity.not_after)?,
    })
}

fn x509_time(at: DateTime<Utc>) -> Result<Time, StaffCaError> {
    let since_epoch = u64::try_from(at.timestamp())
        .map(Duration::from_secs)
        .map_err(|_| StaffCaError::InvalidValidity)?;
    let time = if at.year() < FIRST_GENERALIZED_TIME_YEAR {
        UtcTime::from_unix_duration(since_epoch).map(Time::UtcTime)
    } else {
        GeneralizedTime::from_unix_duration(since_epoch).map(Time::GeneralTime)
    };
    time.map_err(|_| StaffCaError::InvalidValidity)
}

fn from_x509_time(time: Time) -> Result<DateTime<Utc>, StaffCaError> {
    i64::try_from(time.to_unix_duration().as_secs())
        .ok()
        .and_then(|seconds| DateTime::from_timestamp(seconds, 0))
        .ok_or(StaffCaError::InvalidIssuer(IssuerProblem::Unreadable))
}
