// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Which part of a certificate names the user, and how the user is found with it.

use ironkeep::ik_crypto::cert::CertInfo;
use regex::RegexBuilder;

/// The part that names the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    Subject,
    Issuer,
    /// One attribute of the name of the subject.
    SubjectPart(&'static str),
    IssuerPart(&'static str),
    Serial,
    Thumbprint,
}

impl Source {
    /// None for those that nobody reads here: then no certificate names anybody.
    pub(super) fn new(text: &str) -> Option<Self> {
        Some(match text {
            "Match SubjectDN using regular expression" => Self::Subject,
            "Match IssuerDN using regular expression" => Self::Issuer,
            "Subject's Common Name" => Self::SubjectPart("CN"),
            "Issuer's Common Name" => Self::IssuerPart("CN"),
            "Certificate Serial Number" => Self::Serial,
            "SHA-256 Thumbprint" => Self::Thumbprint,
            _ => {
                tracing::warn!(source = text, "a step for certificates reads a part of them that is not known here");
                return None;
            }
        })
    }

    /// What the certificate says there. The pattern has one group, and is only for the names as a whole.
    pub(super) fn read(self, info: &CertInfo, pattern: &str) -> Option<String> {
        let text = match self {
            Self::Subject => find(pattern, &spaced(&info.subject))?,
            Self::Issuer => find(pattern, &spaced(&info.issuer))?,
            Self::SubjectPart(name) => part(&info.subject, name)?,
            Self::IssuerPart(name) => part(&info.issuer, name)?,
            Self::Serial => info.serial.clone(),
            Self::Thumbprint => info.sha256.iter().map(|byte| format!("{byte:02x}")).collect(),
        };
        Some(text.trim().to_owned()).filter(|text| !text.is_empty())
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
    use ironkeep::ik_crypto::{SigAlg, SigningKey, cert};

    fn info(subject: &str) -> CertInfo {
        let key = SigningKey::generate(SigAlg::ES256, 0).unwrap();
        let info = cert::info(&cert::self_signed(&key, "x", 0, 1000).unwrap()).unwrap();
        CertInfo { subject: subject.to_owned(), issuer: "CN=Some CA,O=Org".to_owned(), serial: "17".to_owned(), ..info }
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
            let found = Source::new(source).and_then(|source| source.read(&info(name), pattern));
            assert_eq!(found.as_deref(), expected, "{source} {pattern} {name}");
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
}
