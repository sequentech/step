// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Which part of a certificate names the user, and how the user is found with it.

use super::contents::Contents;
use ironkeep::ik_crypto::encoding::{b64, from_hex, hex};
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
        let name =
            |usual: &str, canonical: &str| if forms.is_canonical { canonical.to_owned() } else { written(usual) };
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

/// Splits a name (RFC 4514) where this letter is not a part of a value: `,` between its parts, `+` between the attributes
/// of a part.
fn split(name: &str, separator: char) -> Vec<&str> {
    let (mut parts, mut start, mut is_escaped) = (Vec::new(), 0, false);
    for (at, letter) in name.char_indices() {
        if letter == separator && !is_escaped {
            parts.extend(name.get(start..at));
            start = at + 1;
        }
        is_escaped = letter == '\\' && !is_escaped;
    }
    parts.extend(name.get(start..));
    parts
}

/// What Java calls the attributes that names have. Our names have the id and the value in DER if RFC 4514 has no word for
/// the attribute, and also if the value is a T61String or a BMPString.
const WORDS: [(&str, &str); 17] = [
    ("2.5.4.3", "CN"),
    ("2.5.4.6", "C"),
    ("2.5.4.7", "L"),
    ("2.5.4.8", "ST"),
    ("2.5.4.9", "STREET"),
    ("2.5.4.10", "O"),
    ("2.5.4.11", "OU"),
    ("0.9.2342.19200300.100.1.1", "UID"),
    ("0.9.2342.19200300.100.1.25", "DC"),
    ("1.2.840.113549.1.9.1", "EMAILADDRESS"),
    ("2.5.4.4", "SURNAME"),
    ("2.5.4.5", "SERIALNUMBER"),
    ("2.5.4.12", "T"),
    ("2.5.4.42", "GIVENNAME"),
    ("2.5.4.43", "INITIALS"),
    ("2.5.4.44", "GENERATION"),
    ("2.5.4.46", "DNQ"),
];

/// The name in the form of `X500Name.toString` in Java: the patterns of realms are for this one.
fn written(name: &str) -> String {
    let part = |part| split(part, '+').into_iter().map(attribute).collect::<Vec<_>>().join(" + ");
    split(name, ',').into_iter().map(part).collect::<Vec<_>>().join(", ")
}

fn attribute(text: &str) -> String {
    let Some((kind, value)) = text.split_once('=') else { return text.to_owned() };
    let word = word(kind);
    let prefix = if word.starts_with(|letter: char| letter.is_ascii_digit()) { "OID." } else { "" };
    format!("{prefix}{word}={}", text_in(value).map_or_else(|| value.to_owned(), |text| quoted(&text)))
}

/// The word for an attribute, or its id if there is none.
fn word(kind: &str) -> &str {
    WORDS.iter().find(|(id, _)| *id == kind).map_or(kind, |(_, word)| word)
}

/// What the value of an attribute says, unless it is no text.
pub(super) fn text_in(value: &str) -> Option<String> {
    match value.strip_prefix('#') {
        Some(digits) => from_hex(digits).as_deref().and_then(text_of),
        None => Some(unescaped(value)),
    }
}

/// The text in a value in DER, unless it is something else.
fn text_of(der: &[u8]) -> Option<String> {
    let (&[kind, length], rest) = der.split_first_chunk::<2>()?;
    // A long value has the length of its length here, and then its length.
    let text = if length < 0x80 { rest } else { rest.get(usize::from(length & 0x7f)..)? };
    match kind {
        // UTF8String, PrintableString and IA5String.
        0x0c | 0x13 | 0x16 => std::str::from_utf8(text).ok().map(str::to_owned),
        // T61String, for which everybody writes Latin 1.
        0x14 => Some(text.iter().map(|byte| char::from(*byte)).collect()),
        // BMPString.
        0x1e => {
            let units = text.chunks(2).map(|pair| pair.iter().fold(0, |unit, byte| unit << 8 | u16::from(*byte)));
            String::from_utf16(&units.collect::<Vec<_>>()).ok()
        }
        _ => None,
    }
}

/// A value that has letters with a meaning in names, or blanks that somebody could overlook, stands in quotes.
fn quoted(value: &str) -> String {
    let text = value.replace('\\', "\\\\").replace('"', "\\\"");
    if value.trim().is_empty() {
        // It says nothing, and quotes would look like something.
        return value.to_owned();
    }
    let needs_quotes = value.contains([',', '+', '=', '<', '>', '#', ';', '\\', '"', '\n'])
        || value.contains("  ")
        || value.starts_with(' ')
        || value.ends_with(' ');
    if needs_quotes { format!("\"{text}\"") } else { text }
}

/// What had to be escaped in the text is itself again.
fn unescaped(value: &str) -> String {
    let (mut text, mut letters) = (String::new(), value.chars());
    while let Some(letter) = letters.next() {
        text.extend(if letter == '\\' { letters.next() } else { Some(letter) });
    }
    text
}

fn part(name: &str, wanted: &str) -> Option<String> {
    let mut all =
        split(name, ',').into_iter().flat_map(|part| split(part, '+')).filter_map(|part| part.split_once('='));
    all.find(|(kind, _)| word(kind) == wanted).and_then(|(_, value)| text_in(value))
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
            ("Subject's Common Name", "", "UID=7+CN=ada,O=Org", Some("ada")),
            ("Subject's Common Name", "", "CN=ada+UID=7", Some("ada")),
            ("Subject's Common Name", "", "UID=7+2.5.4.3=#1e08004a006f007300e9,O=Org", Some("Jos\u{e9}")),
            (subject, usual, "2.5.4.3=#14044a6f73e9,O=Org", Some("Jos\u{e9}")),
            (subject, "SERIALNUMBER=(?:IDCES-)?([^,]*)", "CN=ada,2.5.4.5=#130a49444345532d31323334", Some("1234")),
            (subject, "GIVENNAME=([^,]*)", "2.5.4.42=#0c03416461,CN=x", Some("Ada")),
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
            assert_eq!(split(name, ','), expected);
        }
    }

    #[test]
    fn names_are_written_as_the_patterns_of_realms_expect() {
        for (name, expected) in [
            ("CN=ada,O=Org,C=ES", "CN=ada, O=Org, C=ES"),
            ("UID=7+CN=ada,O=Org", "UID=7 + CN=ada, O=Org"),
            ("CN=Lovelace\\, Ada,C=UK", r#"CN="Lovelace, Ada", C=UK"#),
            (r#"CN=The \"Ada\" \\ Co"#, r#"CN="The \"Ada\" \\ Co""#),
            ("O=A \\+ B,OU=a=b,L=\\#1", r##"O="A + B", OU="a=b", L="#1""##),
            ("O=a  b,OU=\\ x,L=x\\ ", r#"O="a  b", OU=" x", L="x ""#),
            ("O=B\u{fc}cher & S\u{f6}hne", "O=B\u{fc}cher & S\u{f6}hne"),
            ("2.5.4.5=#1303313233", "SERIALNUMBER=123"),
            ("2.5.4.4=#0c0a4c6f76656c6163652c4a", r#"SURNAME="Lovelace,J""#),
            ("2.5.4.42=#1e060041006400e1", "GIVENNAME=Ad\u{e1}"),
            ("2.5.4.12=#1403c16461", "T=\u{c1}da"),
            ("2.5.4.46=#130131,2.5.4.43=#130141,2.5.4.44=#13024a72", "DNQ=1, INITIALS=A, GENERATION=Jr"),
            ("1.2.840.113549.1.9.1=#16056140622e63", "EMAILADDRESS=a@b.c"),
            ("2.5.4.97=#0c0378787a", "OID.2.5.4.97=xxz"),
            ("2.5.4.3=#1e08004a006f007300e9,2.5.4.10=#14044f2c2042", r#"CN=José, O="O, B""#),
            // Neither is a text.
            ("2.5.4.5=#0201ff,2.5.4.4=#zz", "SERIALNUMBER=#0201ff, SURNAME=#zz"),
            ("", ""),
        ] {
            assert_eq!(written(name), expected, "{name}");
        }
        let long = "a".repeat(200);
        assert_eq!(written(&format!("2.5.4.5=#1381c8{}", "61".repeat(200))), format!("SERIALNUMBER={long}"));
    }

    /// Certificates with unusual names, and what Java 21 says about each with `getSubjectDN().getName()`.
    #[test]
    fn names_are_written_as_java_writes_them() {
        let wanted = [
            "CN=ada, OU=Staff, O=Org, C=ES",
            r#"CN=LOVELACE ADA - 12345678Z, GIVENNAME=ADA, SURNAME=LOVELACE, SERIALNUMBER=12345678Z, O="Acme, Inc.", C=ES"#,
            r#"EMAILADDRESS=Ada@X.test, CN="Ada  Lovelace", O=Org, DC=x, DC=test"#,
            r#"CN="José \"Pepe\" Ñu\\b", OID.2.5.4.13=foo bar, OID.2.5.4.97=VATES-1, UID=u1, T=Dr, STREET=Calle 1, L=Madrid, ST=Madrid, C=ES"#,
            r#"O="y #" + CN=" lead;ing", CN=a + OU=b + UID=9, O=Org"#,
            r##"OID.2.5.4.15=bc, OID.2.5.4.65=ps, GENERATION=III, INITIALS=AL, DNQ=q, CN="#hash", O=Org"##,
            r#"CN="a<b>c", O=ﬁsh ＡＢＣ İstanbul"#,
        ];
        let all = cert::from_pem(include_str!("../../tests/names.pem"));
        assert_eq!(all.len(), wanted.len());
        for (der, wanted) in all.iter().zip(wanted) {
            assert_eq!(written(&cert::info(der).unwrap().subject), wanted);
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
