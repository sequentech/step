// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Which part of a certificate names the user, and how the user is found with it.

use super::contents::Contents;
use ironkeep::ik_crypto::encoding::{b64, hex};
use regex::RegexBuilder;

/// The part that names the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    Subject,
    Issuer,
    /// One attribute of the name of the subject.
    SubjectPart(&'static str),
    IssuerPart(&'static str),
    /// An address in the name of the subject.
    SubjectEmail,
    /// One among its other names.
    OtherEmail,
    /// The name that Microsoft gives users.
    PrincipalName,
    Serial,
    /// Two values: a serial number is only unique for its issuer.
    SerialAndIssuer,
    Thumbprint,
    Whole,
}

/// How settings want parts of certificates to be written.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Forms {
    /// Names in the canonical form instead of the usual one.
    pub(super) is_canonical: bool,
    /// Serial numbers in hexadecimal digits.
    pub(super) is_hex: bool,
}

impl Source {
    /// None for those that nobody reads here: then no certificate names anybody.
    pub(super) fn new(text: &str) -> Option<Self> {
        Some(match text {
            "Match SubjectDN using regular expression" => Self::Subject,
            "Match IssuerDN using regular expression" => Self::Issuer,
            "Subject's Common Name" => Self::SubjectPart("CN"),
            "Issuer's Common Name" => Self::IssuerPart("CN"),
            "Subject's e-mail" => Self::SubjectEmail,
            "Subject's Alternative Name E-mail" => Self::OtherEmail,
            "Subject's Alternative Name otherName (UPN)" => Self::PrincipalName,
            "Certificate Serial Number" => Self::Serial,
            "Certificate Serial Number and IssuerDN" => Self::SerialAndIssuer,
            "SHA-256 Thumbprint" => Self::Thumbprint,
            "Full Certificate in PEM format" => Self::Whole,
            _ => {
                tracing::warn!(source = text, "a step for certificates reads a part of them that is not known here");
                return None;
            }
        })
    }

    /// What the certificate says there, and nothing if any of it is missing. The pattern has one group, and is only for the
    /// names as a whole.
    pub(super) fn read(self, contents: &Contents, pattern: &str, forms: Forms) -> Vec<String> {
        self.values(contents, pattern, forms)
            .filter(|values| values.iter().all(|value| !value.is_empty()))
            .unwrap_or_default()
    }

    fn values(self, contents: &Contents, pattern: &str, forms: Forms) -> Option<Vec<String>> {
        let info = &contents.info;
        let name = |usual: &str, canonical: &str| if forms.is_canonical { canonical.to_owned() } else { spaced(usual) };
        let issuer = || name(&info.issuer, &contents.issuer);
        let serial = || if forms.is_hex { hex(&contents.serial) } else { info.serial.clone() };
        let text = match self {
            Self::Subject => find(pattern, &name(&info.subject, &contents.subject))?,
            Self::Issuer => find(pattern, &issuer())?,
            Self::SubjectPart(name) => part(&info.subject, name)?,
            Self::IssuerPart(name) => part(&info.issuer, name)?,
            Self::SubjectEmail => contents.subject_email.clone()?,
            Self::OtherEmail => contents.email.clone()?,
            Self::PrincipalName => contents.principal_name.clone()?,
            Self::Serial => serial(),
            Self::SerialAndIssuer => return Some(vec![serial(), issuer()]),
            Self::Thumbprint => hex(info.sha256),
            // Without the lines around it.
            Self::Whole => b64(&contents.der),
        };
        Some(vec![text.trim().to_owned()])
    }
}

/// How the user is found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Finder {
    /// By the name, or by the address where the realm lets people log in with that.
    Name,
    /// By the value of an attribute.
    Attribute,
}

impl Finder {
    pub(super) fn new(setting: Option<&str>) -> Self {
        if setting.is_none_or(|name| name == "Username or Email") { Self::Name } else { Self::Attribute }
    }
}

/// Splits a name (RFC 4514) at the commas that are not a part of a value.
fn parts(name: &str) -> Vec<&str> {
    let (mut parts, mut start, mut is_escaped) = (Vec::new(), 0, false);
    for (at, letter) in name.char_indices() {
        if letter == ',' && !is_escaped {
            parts.extend(name.get(start..at));
            start = at + 1;
        }
        is_escaped = letter == '\\' && !is_escaped;
    }
    parts.extend(name.get(start..));
    parts
}

/// The name with a blank after each comma: the patterns of realms are for this form.
fn spaced(name: &str) -> String {
    parts(name).join(", ")
}

fn part(name: &str, attribute: &str) -> Option<String> {
    let value = parts(name).into_iter().find_map(|part| part.strip_prefix(attribute)?.strip_prefix('='))?;
    // What had to be escaped in the text is itself again.
    let (mut text, mut letters) = (String::new(), value.chars());
    while let Some(letter) = letters.next() {
        text.extend(if letter == '\\' { letters.next() } else { Some(letter) });
    }
    Some(text)
}

/// The first group of a pattern where it fits first in the text. A pattern without a group, or with several, is a mistake,
/// and names nobody.
fn find(pattern: &str, text: &str) -> Option<String> {
    let made = RegexBuilder::new(pattern).case_insensitive(true).size_limit(1 << 20).build();
    let pattern = made.inspect_err(|_| tracing::warn!("the pattern of a step for certificates does not work")).ok()?;
    let groups = pattern.captures(text)?;
    if groups.len() != 2 {
        return None;
    }
    Some(groups.get(1)?.as_str().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironkeep::ik_crypto::{
        SigAlg, SigningKey,
        cert::{self, CertInfo},
    };

    fn contents(subject: &str) -> Contents {
        let key = SigningKey::generate(SigAlg::ES256, 0).unwrap();
        let read = Contents::read(&cert::self_signed(&key, "x", 0, 1000).unwrap()).unwrap();
        let (subject, issuer) = (subject.to_owned(), "CN=Some CA,O=Org".to_owned());
        Contents { info: CertInfo { subject, issuer, serial: "17".to_owned(), ..read.info }, ..read }
    }

    #[test]
    fn a_part_of_the_certificate_names_the_user() {
        let usual = "(?:CN=)([^,]*)";
        let subject = "Match SubjectDN using regular expression";
        for (source, pattern, name, expected) in [
            (subject, usual, "CN=ada,O=Org,C=ES", Some("ada")),
            (subject, usual, "O=Org,cn=ada", Some("ada")),
            (subject, usual, "O=Org,C=ES", None),
            (subject, usual, "CN= ,O=Org", None),
            (subject, "OU=(.*?), O=", "CN=ada,OU=staff,O=Org", Some("staff")),
            (subject, "(.*?)(?:$)", "CN=ada,O=Org", Some("CN=ada, O=Org")),
            (subject, "CN=.*", "CN=ada", None),
            (subject, "(CN)=(.*)", "CN=ada", None),
            (subject, "(", "CN=ada", None),
            ("Match IssuerDN using regular expression", usual, "CN=ada", Some("Some CA")),
            ("Subject's Common Name", "", "O=Org,CN=Lovelace\\, Ada", Some("Lovelace, Ada")),
            ("Issuer's Common Name", "", "CN=ada", Some("Some CA")),
            ("Certificate Serial Number", "", "CN=ada", Some("17")),
            ("Something new", usual, "CN=ada", None),
        ] {
            let source = Source::new(source);
            let found = source.map(|source| source.read(&contents(name), pattern, Forms::default()));
            let expected: Vec<_> = expected.into_iter().collect();
            assert_eq!(found.unwrap_or_default(), expected, "{source:?} {pattern} {name}");
        }
    }

    #[test]
    fn names_are_split_where_values_end() {
        for (name, expected) in [
            ("CN=a,O=b", vec!["CN=a", "O=b"]),
            ("CN=a\\,O=b,C=c", vec!["CN=a\\,O=b", "C=c"]),
            ("CN=a\\\\,O=b", vec!["CN=a\\\\", "O=b"]),
            ("", vec![""]),
        ] {
            assert_eq!(parts(name), expected);
        }
    }

    #[test]
    fn settings_say_how_parts_are_written() {
        let all = cert::from_pem(include_str!("../../tests/names.pem"));
        let (ada, email) = (Contents::read(&all[0]).unwrap(), Contents::read(&all[2]).unwrap());
        let (usual, other) = (Forms::default(), Forms { is_canonical: true, is_hex: true });
        let whole = "(.*?)(?:$)";
        for (source, contents, forms, expected) in [
            ("Match SubjectDN using regular expression", &ada, usual, vec!["CN=ada, OU=Staff, O=Org, C=ES"]),
            ("Match SubjectDN using regular expression", &ada, other, vec!["cn=ada,ou=staff,o=org,c=es"]),
            ("Match IssuerDN using regular expression", &ada, other, vec!["cn=ada,ou=staff,o=org,c=es"]),
            ("Certificate Serial Number", &ada, usual, vec!["61858"]),
            ("Certificate Serial Number", &ada, other, vec!["00f1a2"]),
            ("Certificate Serial Number and IssuerDN", &ada, usual, vec!["61858", "CN=ada, OU=Staff, O=Org, C=ES"]),
            ("Certificate Serial Number and IssuerDN", &ada, other, vec!["00f1a2", "cn=ada,ou=staff,o=org,c=es"]),
            ("Subject's e-mail", &email, usual, vec!["Ada@X.test"]),
            ("Subject's e-mail", &ada, usual, vec![]),
            ("Subject's Alternative Name E-mail", &ada, usual, vec!["ada@x.test"]),
            ("Subject's Alternative Name otherName (UPN)", &ada, usual, vec!["ada@corp.test"]),
        ] {
            let found = Source::new(source).unwrap().read(contents, whole, forms);
            assert_eq!(found, expected, "{source} {forms:?}");
        }
        let found = Source::new("Full Certificate in PEM format").unwrap().read(&ada, whole, usual).concat();
        assert!(cert::pem(&all[0]).replace('\n', "").contains(&found) && !found.contains('-'));
        assert!(
            Contents::read(&cert::self_signed(&SigningKey::generate(SigAlg::ES256, 0).unwrap(), "x", 0, 1).unwrap())
                .is_some_and(|none| Source::OtherEmail.read(&none, whole, usual).is_empty())
        );
    }

    /// The table offers exactly what is read here.
    #[test]
    fn all_choices_are_known() {
        let table = include_str!("../kinds.tsv").lines().map(|line| line.split('\t').collect::<Vec<_>>());
        let row = table.into_iter().find(|cells| cells.get(2) == Some(&"x509-cert-auth.mapping-source-selection"));
        let row = row.unwrap();
        assert!(row[6].split('|').count() == 11 && row[6].split('|').all(|choice| Source::new(choice).is_some()));
    }
}
