// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Certificates for server-held keys (`services::signing::staff_ca`) and
//! the PAdES revisions those keys sign (`services::signing::server_keys`).
//! The keys are software keys behind the same interface.

use async_trait::async_trait;
use chrono::{DateTime, Duration, TimeZone, Utc};
use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document, Object, Stream};
use openssl::bn::BigNumContext;
use openssl::ec::{EcGroup, EcKey, PointConversionForm};
use openssl::hash::MessageDigest;
use openssl::nid::Nid;
use openssl::pkey::{PKey, Private};
use openssl::sign::Signer;
use openssl::x509::{X509Req, X509};
use std::sync::atomic::{AtomicUsize, Ordering};
use windmill::services::signing::certificates::verified_path;
use windmill::services::signing::operational_cms::OperationalCmsError;
use windmill::services::signing::pades::{
    append_signature_page, prepare_revision, signature_fields, verify_cms, CmsTrust, PadesError,
    SignatureAppearance, SignatureFieldSpec, SignaturePageTexts,
};
use windmill::services::signing::server_keys::{
    sign_revision, ServerKey, ServerSigningError, P256_POINT_BYTES,
};
use windmill::services::signing::staff_ca::{
    certificate_request, issuer_certificate, staff_certificate, CertificateSubject, IssuerProblem,
    NameAttribute, StaffCaError, ValidityPeriod, MAX_NAME_CHARS,
};
use x509_parser::extensions::ParsedExtension;
use x509_parser::prelude::{FromDer, X509Certificate};

const REPORT_TEXT: &[u8] = b"Election return";
const MEMBERS: [&str; 2] = ["MARIA SANTOS", "JOSÉ PEÑA"];

struct SoftwareKey {
    key: PKey<Private>,
    point: [u8; P256_POINT_BYTES],
    signatures: AtomicUsize,
}

impl SoftwareKey {
    fn generate() -> Self {
        let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
        let key = EcKey::generate(&group).unwrap();
        let mut context = BigNumContext::new().unwrap();
        let point = key
            .public_key()
            .to_bytes(&group, PointConversionForm::UNCOMPRESSED, &mut context)
            .unwrap();
        Self {
            key: PKey::from_ec_key(key).unwrap(),
            point: point.try_into().unwrap(),
            signatures: AtomicUsize::new(0),
        }
    }

    fn signatures(&self) -> usize {
        self.signatures.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl ServerKey for SoftwareKey {
    fn public_point(&self) -> [u8; P256_POINT_BYTES] {
        self.point
    }

    async fn sign(&self, message: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.signatures.fetch_add(1, Ordering::SeqCst);
        let mut signer = Signer::new(MessageDigest::sha256(), &self.key)?;
        signer.update(message)?;
        Ok(signer.sign_to_vec()?)
    }
}

/// Claims one key's point and signs with another.
struct MismatchedKey {
    claimed: SoftwareKey,
    signing: SoftwareKey,
}

#[async_trait]
impl ServerKey for MismatchedKey {
    fn public_point(&self) -> [u8; P256_POINT_BYTES] {
        self.claimed.point
    }

    async fn sign(&self, message: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.signing.sign(message).await
    }
}

struct Pki {
    issuer_key: SoftwareKey,
    issuer_der: Vec<u8>,
    members: Vec<(SoftwareKey, Vec<u8>)>,
}

impl Pki {
    async fn new() -> Self {
        let issuer_key = SoftwareKey::generate();
        let issuer_der = issuer_certificate(
            &issuer_key,
            &subject("Example Board Staff CA", None),
            validity(now(), 3650),
        )
        .await
        .unwrap();
        let mut members = Vec::new();
        for (index, name) in MEMBERS.iter().enumerate() {
            let key = SoftwareKey::generate();
            let certificate = staff_certificate(
                &issuer_key,
                &issuer_der,
                &key.point,
                &subject(name, Some(&format!("member-{index}"))),
                validity(now(), 365),
            )
            .await
            .unwrap();
            members.push((key, certificate));
        }
        Pki {
            issuer_key,
            issuer_der,
            members,
        }
    }

    fn issuer(&self) -> X509 {
        X509::from_der(&self.issuer_der).unwrap()
    }

    fn chain(&self, member: usize) -> Vec<Vec<u8>> {
        vec![self.members[member].1.clone(), self.issuer_der.clone()]
    }
}

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 29, 9, 0, 0).unwrap()
}

fn subject(common_name: &str, serial_number: Option<&str>) -> CertificateSubject {
    CertificateSubject {
        common_name: common_name.to_string(),
        organization: Some("Example Board".to_string()),
        serial_number: serial_number.map(str::to_string),
    }
}

fn validity(from: DateTime<Utc>, days: i64) -> ValidityPeriod {
    ValidityPeriod {
        not_before: from,
        not_after: from + Duration::days(days),
    }
}

fn report_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Courier",
    });
    let content = Content {
        operations: vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 24.into()]),
            Operation::new("Td", vec![72.into(), 700.into()]),
            Operation::new("Tj", vec![Object::string_literal(REPORT_TEXT)]),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "Contents" => content_id,
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => font_id } },
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

fn base_pdf() -> Vec<u8> {
    let fields: Vec<SignatureFieldSpec> = MEMBERS
        .iter()
        .map(|name| SignatureFieldSpec {
            label: name.to_string(),
            tooltip: format!("Signature of {name}"),
        })
        .collect();
    append_signature_page(
        &report_pdf(),
        &fields,
        &SignaturePageTexts {
            title: "Certification".to_string(),
            certification: "We certify that these election returns are true and correct."
                .to_string(),
        },
    )
    .unwrap()
}

fn appearance(index: usize) -> SignatureAppearance {
    let signing_time = now() + Duration::minutes(index as i64);
    SignatureAppearance {
        signer_name: MEMBERS[index].to_string(),
        signing_time,
        reason: None,
        lines: vec![
            format!("Digitally signed by {}", MEMBERS[index]),
            format!("Date: {}", signing_time.format("%Y-%m-%d %H:%M:%S UTC")),
        ],
    }
}

/// Signs every field in turn with its member's server-held key.
async fn signed_pdf(pki: &Pki) -> Vec<u8> {
    let anchors = [pki.issuer()];
    let trust = CmsTrust::Chain {
        anchors: &anchors,
        intermediates: &[],
    };
    let mut latest = base_pdf();
    for index in 0..MEMBERS.len() {
        let prepared = prepare_revision(&latest, index, &appearance(index)).unwrap();
        latest = sign_revision(
            &prepared,
            &latest,
            &pki.members[index].0,
            &pki.chain(index),
            &trust,
        )
        .await
        .unwrap();
    }
    latest
}

struct EmbeddedSignature {
    byte_range: [usize; 4],
    cms: Vec<u8>,
}

fn der_object_len(bytes: &[u8]) -> usize {
    let first = bytes[1] as usize;
    if first < 0x80 {
        return 2 + first;
    }
    let count = first & 0x7f;
    let len = bytes[2..2 + count]
        .iter()
        .fold(0usize, |acc, byte| (acc << 8) | *byte as usize);
    2 + count + len
}

/// The signature dictionaries of `pdf`, in field order.
fn embedded_signatures(pdf: &[u8]) -> Vec<EmbeddedSignature> {
    let doc = Document::load_mem(pdf).unwrap();
    let catalog = doc.catalog().unwrap();
    let form_id = catalog.get(b"AcroForm").unwrap().as_reference().unwrap();
    let form = doc.get_dictionary(form_id).unwrap();
    form.get(b"Fields")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|field| {
            let field = doc.get_dictionary(field.as_reference().unwrap()).unwrap();
            let signature = doc
                .get_dictionary(field.get(b"V").ok()?.as_reference().unwrap())
                .unwrap();
            let range: Vec<usize> = signature
                .get(b"ByteRange")
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .map(|value| value.as_i64().unwrap() as usize)
                .collect();
            let contents = signature.get(b"Contents").unwrap().as_str().unwrap();
            Some(EmbeddedSignature {
                byte_range: [range[0], range[1], range[2], range[3]],
                cms: contents[..der_object_len(contents)].to_vec(),
            })
        })
        .collect()
}

fn covered(pdf: &[u8], range: [usize; 4]) -> Vec<u8> {
    [
        &pdf[range[0]..range[0] + range[1]],
        &pdf[range[2]..range[2] + range[3]],
    ]
    .concat()
}

/// `pdf` with one byte of the report's text changed: still a readable PDF.
fn changed(pdf: &[u8]) -> Vec<u8> {
    let at = pdf
        .windows(REPORT_TEXT.len())
        .position(|window| window == REPORT_TEXT)
        .unwrap();
    let mut changed = pdf.to_vec();
    changed[at] ^= 0x01;
    changed
}

fn subject_key_id(certificate: &X509Certificate<'_>) -> Option<Vec<u8>> {
    certificate
        .extensions()
        .iter()
        .find_map(|extension| match extension.parsed_extension() {
            ParsedExtension::SubjectKeyIdentifier(id) => Some(id.0.to_vec()),
            _ => None,
        })
}

fn authority_key_id(certificate: &X509Certificate<'_>) -> Option<Vec<u8>> {
    certificate
        .extensions()
        .iter()
        .find_map(|extension| match extension.parsed_extension() {
            ParsedExtension::AuthorityKeyIdentifier(aki) => {
                aki.key_identifier.as_ref().map(|id| id.0.to_vec())
            }
            _ => None,
        })
}

fn invalid_point() -> [u8; P256_POINT_BYTES] {
    let mut point = [0x11u8; P256_POINT_BYTES];
    point[0] = 0x04;
    point
}

// ---------------------------------------------------------------- certificates

#[tokio::test]
async fn the_issuer_certificate_is_a_self_signed_authority_that_issues_only_leaves() {
    let pki = Pki::new().await;
    let issuer = pki.issuer();
    assert!(issuer.verify(&issuer.public_key().unwrap()).unwrap());
    let (_, parsed) = X509Certificate::from_der(&pki.issuer_der).unwrap();
    assert_eq!(parsed.subject(), parsed.issuer());
    let constraints = parsed.basic_constraints().unwrap().unwrap();
    assert!(constraints.critical);
    assert!(constraints.value.ca);
    assert_eq!(constraints.value.path_len_constraint, Some(0));
    let usage = parsed.key_usage().unwrap().unwrap();
    assert!(usage.critical);
    assert!(usage.value.key_cert_sign() && usage.value.crl_sign());
    assert!(!usage.value.digital_signature());
    assert!(subject_key_id(&parsed).is_some());
    assert!(authority_key_id(&parsed).is_none());
    assert_eq!(pki.issuer_key.signatures(), 1 + MEMBERS.len());
}

#[tokio::test]
async fn a_staff_certificate_chains_to_the_issuer_and_is_made_for_signing() {
    let pki = Pki::new().await;
    let (key, certificate) = &pki.members[1];
    let leaf = X509::from_der(certificate).unwrap();
    let path = verified_path(&leaf, &[], &[pki.issuer()]).unwrap().unwrap();
    assert_eq!(path.len(), 2);

    let (_, parsed) = X509Certificate::from_der(certificate).unwrap();
    assert_eq!(
        parsed.public_key().subject_public_key.data.as_ref(),
        key.point.as_slice()
    );
    let constraints = parsed.basic_constraints().unwrap().unwrap();
    assert!(!constraints.value.ca);
    let usage = parsed.key_usage().unwrap().unwrap();
    assert!(usage.critical);
    assert!(usage.value.digital_signature() && usage.value.non_repudiation());
    assert!(!usage.value.key_cert_sign());
    assert!(parsed.extended_key_usage().unwrap().is_none());
    let subject = parsed.subject().to_string();
    assert!(subject.contains("CN=JOSÉ PEÑA"), "{subject}");
    assert!(subject.contains("serialNumber=member-1"), "{subject}");
    let (_, issuer) = X509Certificate::from_der(&pki.issuer_der).unwrap();
    assert_eq!(parsed.issuer(), issuer.subject());
    assert!(authority_key_id(&parsed).is_some());
    assert_eq!(authority_key_id(&parsed), subject_key_id(&issuer));
    assert_ne!(subject_key_id(&parsed), subject_key_id(&issuer));
}

#[tokio::test]
async fn a_staff_certificate_ends_when_the_issuer_does() {
    let issuer_key = SoftwareKey::generate();
    let issuer_der = issuer_certificate(
        &issuer_key,
        &subject("Short-lived CA", None),
        validity(now(), 30),
    )
    .await
    .unwrap();
    let staff = SoftwareKey::generate();
    let certificate = staff_certificate(
        &issuer_key,
        &issuer_der,
        &staff.point,
        &subject(MEMBERS[0], None),
        validity(now() - Duration::days(10), 365),
    )
    .await
    .unwrap();
    let (_, parsed) = X509Certificate::from_der(&certificate).unwrap();
    let (_, issuer) = X509Certificate::from_der(&issuer_der).unwrap();
    assert_eq!(parsed.validity().not_before, issuer.validity().not_before);
    assert_eq!(parsed.validity().not_after, issuer.validity().not_after);
}

#[tokio::test]
async fn a_certificate_request_is_signed_by_the_staff_key() {
    let staff = SoftwareKey::generate();
    let request = certificate_request(&staff, &subject(MEMBERS[0], Some("member-0")))
        .await
        .unwrap();
    let parsed = X509Req::from_der(&request).unwrap();
    let public_key = parsed.public_key().unwrap();
    assert!(parsed.verify(&public_key).unwrap());
    let ec = public_key.ec_key().unwrap();
    let mut context = BigNumContext::new().unwrap();
    let point = ec
        .public_key()
        .to_bytes(ec.group(), PointConversionForm::UNCOMPRESSED, &mut context)
        .unwrap();
    assert_eq!(point, staff.point);
    let common_name = parsed
        .subject_name()
        .entries_by_nid(Nid::COMMONNAME)
        .next()
        .unwrap()
        .data()
        .as_utf8()
        .unwrap()
        .to_string();
    assert_eq!(common_name, MEMBERS[0]);
}

#[tokio::test]
async fn another_keys_issuer_certificate_is_refused() {
    let pki = Pki::new().await;
    let other = SoftwareKey::generate();
    let staff = SoftwareKey::generate();
    let err = staff_certificate(
        &other,
        &pki.issuer_der,
        &staff.point,
        &subject(MEMBERS[0], None),
        validity(now(), 365),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(err, StaffCaError::InvalidIssuer(IssuerProblem::OtherKey)),
        "{err}"
    );
    assert_eq!(other.signatures(), 0);
}

#[tokio::test]
async fn a_staff_certificate_does_not_issue() {
    let pki = Pki::new().await;
    let (member_key, member_certificate) = &pki.members[0];
    let staff = SoftwareKey::generate();
    let err = staff_certificate(
        member_key,
        member_certificate,
        &staff.point,
        &subject(MEMBERS[1], None),
        validity(now(), 365),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            err,
            StaffCaError::InvalidIssuer(IssuerProblem::NotAuthority)
        ),
        "{err}"
    );
}

#[tokio::test]
async fn the_issuer_key_is_not_certified_as_staff() {
    let pki = Pki::new().await;
    let err = staff_certificate(
        &pki.issuer_key,
        &pki.issuer_der,
        &pki.issuer_key.point,
        &subject(MEMBERS[0], None),
        validity(now(), 365),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, StaffCaError::IssuerKeyReused), "{err}");
}

#[tokio::test]
async fn points_off_the_curve_or_compressed_are_refused() {
    let pki = Pki::new().await;
    let staff = SoftwareKey::generate();
    let compressed = [&[0x02], &staff.point[1..33]].concat();
    for point in [invalid_point().to_vec(), compressed, Vec::new()] {
        let err = staff_certificate(
            &pki.issuer_key,
            &pki.issuer_der,
            &point,
            &subject(MEMBERS[0], None),
            validity(now(), 365),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, StaffCaError::InvalidPublicKey), "{err}");
    }
}

#[tokio::test]
async fn invalid_names_are_refused() {
    let key = SoftwareKey::generate();
    let long = "A".repeat(MAX_NAME_CHARS + 1);
    let cases = [
        (subject("", None), NameAttribute::CommonName),
        (subject(&long, None), NameAttribute::CommonName),
        (subject(" MARIA", None), NameAttribute::CommonName),
        (subject("MARIA\nSANTOS", None), NameAttribute::CommonName),
        (
            subject(MEMBERS[0], Some("member@example")),
            NameAttribute::SerialNumber,
        ),
        (
            CertificateSubject {
                organization: Some(String::new()),
                ..subject(MEMBERS[0], None)
            },
            NameAttribute::Organization,
        ),
    ];
    for (subject, attribute) in cases {
        let err = certificate_request(&key, &subject).await.unwrap_err();
        assert!(
            matches!(err, StaffCaError::InvalidName(found) if found == attribute),
            "{subject:?}: {err}"
        );
    }
    assert_eq!(key.signatures(), 0);
}

#[tokio::test]
async fn an_empty_validity_is_refused() {
    let key = SoftwareKey::generate();
    let err = issuer_certificate(
        &key,
        &subject("Example Board Staff CA", None),
        ValidityPeriod {
            not_before: now(),
            not_after: now(),
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(err, StaffCaError::InvalidValidity), "{err}");
}

#[tokio::test]
async fn a_signature_by_another_key_is_refused() {
    let key = MismatchedKey {
        claimed: SoftwareKey::generate(),
        signing: SoftwareKey::generate(),
    };
    let err = issuer_certificate(&key, &subject("CA", None), validity(now(), 30))
        .await
        .unwrap_err();
    assert!(matches!(err, StaffCaError::UnverifiedSignature), "{err}");
    let err = certificate_request(&key, &subject(MEMBERS[0], None))
        .await
        .unwrap_err();
    assert!(matches!(err, StaffCaError::UnverifiedSignature), "{err}");
}

// ---------------------------------------------------------------------- PAdES

#[tokio::test]
async fn server_held_keys_sign_every_field_and_each_signature_verifies() {
    let pki = Pki::new().await;
    let signed = signed_pdf(&pki).await;
    assert!(signature_fields(&signed)
        .unwrap()
        .iter()
        .all(|field| field.signed));
    let signatures = embedded_signatures(&signed);
    assert_eq!(signatures.len(), MEMBERS.len());
    let anchors = [pki.issuer()];
    for (index, signature) in signatures.iter().enumerate() {
        let leaf = X509::from_der(&pki.members[index].1).unwrap();
        verify_cms(
            &signature.cms,
            &covered(&signed, signature.byte_range),
            &leaf,
            &CmsTrust::Chain {
                anchors: &anchors,
                intermediates: &[],
            },
        )
        .unwrap();
        assert_eq!(pki.members[index].0.signatures(), 1);
    }
    let last = signatures.last().unwrap().byte_range;
    assert_eq!(last[2] + last[3], signed.len());
}

#[tokio::test]
async fn a_changed_pdf_fails_verification() {
    let pki = Pki::new().await;
    let signed = signed_pdf(&pki).await;
    let changed = changed(&signed);
    for (index, signature) in embedded_signatures(&signed).iter().enumerate() {
        let leaf = X509::from_der(&pki.members[index].1).unwrap();
        let err = verify_cms(
            &signature.cms,
            &covered(&changed, signature.byte_range),
            &leaf,
            &CmsTrust::SignerOnly,
        )
        .unwrap_err();
        assert!(matches!(err, PadesError::CmsVerification(_)), "{err}");
    }
}

#[tokio::test]
async fn a_certificate_of_another_key_is_refused_before_signing() {
    let pki = Pki::new().await;
    let latest = base_pdf();
    let prepared = prepare_revision(&latest, 0, &appearance(0)).unwrap();
    let anchors = [pki.issuer()];
    let err = sign_revision(
        &prepared,
        &latest,
        &pki.members[1].0,
        &pki.chain(0),
        &CmsTrust::Chain {
            anchors: &anchors,
            intermediates: &[],
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ServerSigningError::KeyMismatch), "{err}");
    assert_eq!(pki.members[1].0.signatures(), 0);
}

#[tokio::test]
async fn a_stale_revision_is_refused_before_signing() {
    let pki = Pki::new().await;
    let base = base_pdf();
    let prepared = prepare_revision(&base, 1, &appearance(1)).unwrap();
    let anchors = [pki.issuer()];
    let trust = CmsTrust::Chain {
        anchors: &anchors,
        intermediates: &[],
    };
    let first = prepare_revision(&base, 0, &appearance(0)).unwrap();
    let latest = sign_revision(&first, &base, &pki.members[0].0, &pki.chain(0), &trust)
        .await
        .unwrap();
    let err = sign_revision(&prepared, &latest, &pki.members[1].0, &pki.chain(1), &trust)
        .await
        .unwrap_err();
    assert!(
        matches!(err, ServerSigningError::Pades(PadesError::StaleRevision)),
        "{err}"
    );
    assert_eq!(pki.members[1].0.signatures(), 0);
}

#[tokio::test]
async fn a_signature_that_does_not_verify_is_not_embedded() {
    let pki = Pki::new().await;
    let latest = base_pdf();
    let prepared = prepare_revision(&latest, 0, &appearance(0)).unwrap();
    let key = MismatchedKey {
        claimed: SoftwareKey {
            key: pki.members[0].0.key.clone(),
            point: pki.members[0].0.point,
            signatures: AtomicUsize::new(0),
        },
        signing: SoftwareKey::generate(),
    };
    let err = sign_revision(
        &prepared,
        &latest,
        &key,
        &pki.chain(0),
        &CmsTrust::SignerOnly,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            err,
            ServerSigningError::Cms(OperationalCmsError::UnverifiedSignature)
        ),
        "{err}"
    );
}

#[tokio::test]
async fn an_issuer_that_is_not_trusted_is_refused() {
    let pki = Pki::new().await;
    let other = Pki::new().await;
    let latest = base_pdf();
    let prepared = prepare_revision(&latest, 0, &appearance(0)).unwrap();
    let anchors = [other.issuer()];
    let err = sign_revision(
        &prepared,
        &latest,
        &pki.members[0].0,
        &pki.chain(0),
        &CmsTrust::Chain {
            anchors: &anchors,
            intermediates: &[],
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            err,
            ServerSigningError::Pades(PadesError::CmsVerification(_))
        ),
        "{err}"
    );
}

// ------------------------------------------------------------------- pdfsig

fn pdfsig(pdf: &[u8]) -> String {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("signed.pdf");
    std::fs::write(&path, pdf).unwrap();
    let output = std::process::Command::new("pdfsig")
        .arg(&path)
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap()
}

/// Poppler checks the signatures on its own:
/// `cargo test -p windmill --test signing_server_keys -- --ignored`.
#[tokio::test]
#[ignore = "needs poppler's pdfsig"]
async fn pdfsig_validates_the_signatures_and_detects_a_change() {
    let pki = Pki::new().await;
    let signed = signed_pdf(&pki).await;
    let report = pdfsig(&signed);
    assert_eq!(
        report
            .matches("Signature Validation: Signature is Valid.")
            .count(),
        MEMBERS.len(),
        "{report}"
    );
    assert!(
        report.contains("Signature Type: ETSI.CAdES.detached"),
        "{report}"
    );
    assert!(report.contains("Total document signed"), "{report}");

    let report = pdfsig(&changed(&signed));
    assert_eq!(
        report
            .matches("Signature Validation: Digest Mismatch.")
            .count(),
        MEMBERS.len(),
        "{report}"
    );
}
