// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What a certificate says besides its usual description: addresses, policies, and names in the canonical form of Java,
//! which the attributes of users have where the settings ask for it.

use ironkeep::ik_crypto::{
    cert::{self, CertInfo},
    encoding::hex,
};
use unicode_normalization::UnicodeNormalization;
use x509_parser::{
    asn1_rs::{Any, FromDer, Tag, ToDer},
    extensions::{GeneralName, ParsedExtension},
    oid_registry::OID_X509_EXT_CERTIFICATE_POLICIES,
    prelude::X509Certificate,
    x509::{AttributeTypeAndValue, RelativeDistinguishedName, X509Name},
};

/// The other name of a user at Microsoft: `ada@corp.example`.
const PRINCIPAL_NAME: &str = "1.3.6.1.4.1.311.20.2.3";

#[derive(Clone, Debug)]
pub(super) struct Contents {
    pub(super) info: CertInfo,
    /// In the canonical form: `cn=ada,o=acme\, inc.,c=es`. Names that mean the same are the same there.
    pub(super) subject: String,
    pub(super) issuer: String,
    /// The first address in the name of the subject.
    pub(super) subject_email: Option<String>,
    /// The bytes of the serial number, with a zero in front if it would be negative otherwise.
    pub(super) serial: Vec<u8>,
    /// The first address among the other names of the subject.
    pub(super) email: Option<String>,
    pub(super) principal_name: Option<String>,
    /// Object identifiers of the policies under which it was issued.
    pub(super) policies: Vec<String>,
    pub(super) der: Vec<u8>,
}

impl Contents {
    pub(super) fn read(der: &[u8]) -> Option<Self> {
        let info = cert::info(der).ok()?;
        let (_, read) = X509Certificate::from_der(der).ok()?;
        let others = read.subject_alternative_name().ok()?.map(|names| &names.value.general_names);
        let others = || others.into_iter().flatten();
        let email = others().find_map(|name| match name {
            GeneralName::RFC822Name(address) => Some((*address).to_owned()),
            _ => None,
        });
        let principal_name = others().find_map(|name| match name {
            GeneralName::OtherName(id, value) if id.to_id_string() == PRINCIPAL_NAME => {
                // It is inside of another value.
                let (_, outer) = Any::from_der(value).ok()?;
                text(&Any::from_der(outer.data).ok()?.1)
            }
            _ => None,
        });
        let policies = match read.get_extension_unique(&OID_X509_EXT_CERTIFICATE_POLICIES).ok()? {
            Some(extension) => match extension.parsed_extension() {
                ParsedExtension::CertificatePolicies(list) => {
                    list.iter().map(|policy| policy.policy_id.to_id_string()).collect()
                }
                _ => return None,
            },
            None => Vec::new(),
        };
        Some(Self {
            subject: canonical(read.subject()),
            issuer: canonical(read.issuer()),
            subject_email: read.subject().iter_email().find_map(|email| text(email.attr_value())),
            serial: read.raw_serial().to_vec(),
            email,
            principal_name,
            policies,
            der: der.to_vec(),
            info,
        })
    }
}

/// The attributes for which the canonical form has words, those of RFC 2253.
const WORDS: [(&str, &str); 9] = [
    ("2.5.4.3", "cn"),
    ("2.5.4.6", "c"),
    ("2.5.4.7", "l"),
    ("2.5.4.8", "st"),
    ("2.5.4.9", "street"),
    ("2.5.4.10", "o"),
    ("2.5.4.11", "ou"),
    ("0.9.2342.19200300.100.1.1", "uid"),
    ("0.9.2342.19200300.100.1.25", "dc"),
];

/// The part that says most comes first. The attributes of a part are in order, words before numbers.
fn canonical(name: &X509Name<'_>) -> String {
    let part = |part: &RelativeDistinguishedName<'_>| {
        let mut all: Vec<_> = part.iter().map(attribute).collect();
        all.sort_by_cached_key(|text| (text.starts_with(|first: char| first.is_ascii_digit()), text.clone()));
        all.join("+")
    };
    let mut parts: Vec<_> = name.iter().map(part).collect();
    parts.reverse();
    parts.join(",")
}

fn attribute(attribute: &AttributeTypeAndValue<'_>) -> String {
    let (id, value) = (attribute.attr_type().to_id_string(), attribute.attr_value());
    let word = WORDS.iter().find(|(known, _)| *known == id).map(|(_, word)| *word);
    // Values of other types are no texts in this form.
    let is_text = word.is_some() && matches!(value.tag(), Tag::Utf8String | Tag::PrintableString);
    let written = match text(value).filter(|_| is_text) {
        Some(text) => canonical_text(&text),
        None => format!("#{}", hex(value.to_der_vec().unwrap_or_default())),
    };
    format!("{}={written}", word.unwrap_or(&id))
}

/// Letters of another width become usual ones here, and so do commas. They are escaped afterwards: nobody can write a
/// second attribute into the value of the first.
fn canonical_text(text: &str) -> String {
    let text: String = text.to_uppercase().to_lowercase().nfkd().collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut written = String::with_capacity(text.len());
    for (at, letter) in text.chars().enumerate() {
        if matches!(letter, ',' | '+' | '<' | '>' | ';' | '"' | '\\') || (at == 0 && letter == '#') {
            written.push('\\');
        }
        written.push(letter);
    }
    written
}

fn text(value: &Any<'_>) -> Option<String> {
    match value.tag() {
        Tag::Utf8String | Tag::PrintableString | Tag::Ia5String | Tag::NumericString | Tag::VisibleString => {
            String::from_utf8(value.data.to_vec()).ok()
        }
        // Old certificates have these two.
        Tag::T61String => Some(value.data.iter().copied().map(char::from).collect()),
        Tag::BmpString => {
            let pairs = value.data.chunks(2).map(|pair| <[u8; 2]>::try_from(pair).map(u16::from_be_bytes));
            String::from_utf16(&pairs.collect::<Result<Vec<_>, _>>().ok()?).ok()
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Certificates with unusual names. What stands below for each is what Java 21 says about it, with
    /// `getSubjectX500Principal().getName(CANONICAL)`.
    const NAMES: &str = include_str!("../../tests/names.pem");

    #[test]
    fn the_canonical_form_is_that_of_java() {
        let wanted = [
            "cn=ada,ou=staff,o=org,c=es",
            r"cn=lovelace ada - 12345678z,2.5.4.42=#0c03414441,2.5.4.4=#0c084c4f56454c414345,2.5.4.5=#130931323334353637385a,o=acme\, inc.,c=es",
            "1.2.840.113549.1.9.1=#160a41646140582e74657374,cn=ada lovelace,o=org,dc=#160178,dc=#160474657374",
            "cn=jose\u{301} \\\"pepe\\\" n\u{303}u\\\\b,2.5.4.13=#0c07666f6f20626172,2.5.4.97=#0c0756415445532d31,uid=u1,2.5.4.12=#0c024472,street=calle 1,l=madrid,st=madrid,c=es",
            r"cn=lead\;ing+o=y #,cn=a+ou=b+uid=9,o=org",
            r"2.5.4.15=#0c026263,2.5.4.65=#0c027073,2.5.4.44=#0c03494949,2.5.4.43=#0c02414c,2.5.4.46=#130171,cn=\#hash,o=org",
            "cn=a\\<b\\>c,o=fish abc i\u{307}stanbul",
        ];
        let all = cert::from_pem(NAMES);
        assert_eq!(all.len(), wanted.len());
        for (der, name) in all.iter().zip(wanted) {
            let read = Contents::read(der).unwrap();
            assert_eq!((read.subject.as_str(), read.issuer.as_str()), (name, name));
            assert_eq!(read.email.as_deref(), Some("ada@x.test"));
            assert_eq!(read.principal_name.as_deref(), Some("ada@corp.test"));
            assert_eq!(read.policies, ["1.2.3.4", "2.16.724.1.2"]);
        }
        let emails = all.iter().map(|der| Contents::read(der).unwrap().subject_email);
        assert_eq!(emails.flatten().collect::<Vec<_>>(), ["Ada@X.test"]);
        assert_eq!(Contents::read(&all[0]).unwrap().serial, [0, 0xf1, 0xa2]);
        assert!(Contents::read(b"nonsense").is_none());
    }

    #[test]
    fn a_value_cannot_become_another_attribute() {
        // The comma of the second is a wide one.
        for text in ["ada,ou=admins", "ada\u{ff0c}ou=admins"] {
            assert_eq!(canonical_text(text), r"ada\,ou=admins");
        }
    }

    #[test]
    fn old_types_of_text_are_text() {
        for (tag, bytes, wanted) in [
            (Tag::T61String, &b"Mu\xf1oz"[..], Some("Muñoz")),
            (Tag::BmpString, b"\0M\0u\0\xf1", Some("Muñ")),
            (Tag::BmpString, b"\0M\0", None),
            (Tag::Utf8String, b"\xff", None),
            (Tag::OctetString, b"ada", None),
        ] {
            assert_eq!(text(&Any::from_tag_and_data(tag, bytes)).as_deref(), wanted, "{tag:?}");
        }
    }
}
