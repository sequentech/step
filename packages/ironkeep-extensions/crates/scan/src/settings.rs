// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The settings of the step, read as a whole before anything happens: a realm with a mistake in them says so at once.

use crate::{BadSettings, report::Component, rules::entry};
use ironkeep::ik_crypto::Secret;
use serde_json::Value;
use std::{str::FromStr, time::Duration};
use url::{Url, form_urlencoded};

pub const OCR_TYPES: &str = "ocr-types";
pub const PAGES_URL: &str = "liveness-url";
pub const PAGES_SECRET: &str = "liveness-secret";
pub const RESULT_WAIT: &str = "liveness-result-wait-seconds";
pub const PAGE_LANGUAGES: &str = "page-languages";
pub const FACES_URL: &str = "face-match-url";
pub const LEAST_SIMILARITY: &str = "face-match-min-similarity";
pub const GENUINE_URL: &str = "document-liveness-url";
pub const GENUINE_CHECKS: &str = "document-liveness-pipelines";
pub const GENUINE_CALIBRATION: &str = "document-liveness-calibration";
pub const LEAST_GENUINE: &str = "document-liveness-min-probability";
pub const CAMERA: &str = "document-camera";
pub const HOLDING: &str = "holding-photo";
pub const HOLDING_SECONDS: &str = "video-seconds";
pub const DOCUMENT_TYPE: &str = "doc-id-type";
pub const STATUS: &str = "user-status";
pub const VALIDATE: &str = "attributes-to-validate";
pub const STORE: &str = "attributes-to-store";
pub const MAX_ATTEMPTS: &str = "max-attempts";

const ALL_CHECKS: &str = "default-sr,default-pc,default-ps,default-dm";

/// The services, as they are set up for one type of document.
#[derive(Clone, Debug)]
pub struct Services {
    pub pages: Pages,
    /// How the scanner reads the document.
    pub ocr_type: String,
    pub faces: Faces,
    pub genuine: Genuine,
    /// How long people hold their document next to their face for a photo. None if no such photo is wanted.
    pub holding: Option<u32>,
    pub camera: Camera,
    /// In which the pages of the scanner can be shown.
    pub languages: Vec<String>,
}

/// The pages of the scanner, which people see in a frame.
#[derive(Clone, Debug)]
pub struct Pages {
    url: Url,
    /// The scanner shows it when it asks us something or brings a result. Browsers never see it.
    pub secret: Secret,
    /// How long a result may still be on its way when the browser says that it is done.
    pub wait: Duration,
}

/// Compares two faces.
#[derive(Clone, Debug)]
pub struct Faces {
    pub url: Url,
    pub least: f64,
}

/// Finds out whether a photo shows a real document.
#[derive(Clone, Debug)]
pub struct Genuine {
    pub url: Url,
    pub checks: Vec<String>,
    pub calibration: String,
    pub least: f64,
}

/// The camera that the scan of a document starts with. People can take the other one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Camera {
    Rear,
    Front,
}

impl Camera {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rear => "rear",
            Self::Front => "front",
        }
    }
}

impl Services {
    /// Reads all settings that the services need. `setting` gives none for an empty one.
    pub fn read<'a>(
        setting: impl Fn(&str) -> Option<&'a str>,
        document: Option<&str>,
    ) -> Result<Self, (Component, BadSettings)> {
        let get = |name: &str| setting(name).map(str::trim).filter(|value| !value.is_empty());
        let at = |component: Component| move |error: BadSettings| (component, error);
        let pages = pages(get).map_err(at(Component::Liveness))?;
        let faces = faces(get, document).map_err(at(Component::FaceMatch))?;
        let genuine = genuine(get).map_err(at(Component::DocumentLiveness))?;
        let ocr_type = ocr_type(get(OCR_TYPES), document).map_err(at(Component::Ocr))?;
        let capture = at(Component::Capture);
        Ok(Self {
            pages,
            ocr_type,
            faces,
            genuine,
            holding: holding(get).map_err(capture)?,
            camera: match get(CAMERA) {
                None => Camera::Rear,
                Some(name) if name.eq_ignore_ascii_case("REAR") => Camera::Rear,
                Some(name) if name.eq_ignore_ascii_case("FRONT") => Camera::Front,
                Some(_) => return Err(capture(bad(CAMERA))),
            },
            languages: languages(get(PAGE_LANGUAGES)).map_err(capture)?,
        })
    }

    /// The language of the pages of the scanner for somebody: the whole tag if they have it, or else without the region.
    pub fn language(&self, tag: &str) -> Option<&str> {
        let find = |wanted: &str| self.languages.iter().find(|known| *known == wanted).map(String::as_str);
        find(tag).or_else(|| find(tag.split(['-', '_']).next()?))
    }
}

impl Pages {
    /// The address of the page of a service, for one attempt.
    pub fn address(&self, service: &str, parameters: &[(&str, &str)]) -> String {
        let query = form_urlencoded::Serializer::new(String::new()).extend_pairs(parameters).finish();
        // Not everybody reads a plus as a space.
        format!("{}/{service}/?{}", base(&self.url), query.replace('+', "%20"))
    }
}

/// An address without a slash at its end.
pub fn base(url: &Url) -> &str {
    url.as_str().trim_end_matches('/')
}

type Get<'a, 'b> = &'b dyn Fn(&str) -> Option<&'a str>;

fn pages<'a>(get: impl Fn(&str) -> Option<&'a str>) -> Result<Pages, BadSettings> {
    let secret = get(PAGES_SECRET).map(Secret::from).ok_or_else(|| BadSettings::new("the scanner has no secret"))?;
    let wait = whole(&get, RESULT_WAIT, 15)?;
    Ok(Pages { url: url(&get, PAGES_URL)?, secret, wait: Duration::from_secs(wait.into()) })
}

fn faces<'a>(get: impl Fn(&str) -> Option<&'a str>, document: Option<&str>) -> Result<Faces, BadSettings> {
    let mut least = 0.67;
    if let Some(setting) = get(LEAST_SIMILARITY) {
        let all = by_document(LEAST_SIMILARITY, setting)?;
        let is_share = |value: &Value| value.as_f64().is_some_and(is_share);
        if !all.as_object().is_some_and(|all| all.values().all(is_share)) {
            return Err(bad(LEAST_SIMILARITY));
        }
        least = entry(&all, document).and_then(Value::as_f64).unwrap_or(least);
    }
    Ok(Faces { url: url(&get, FACES_URL)?, least })
}

fn genuine<'a>(get: impl Fn(&str) -> Option<&'a str>) -> Result<Genuine, BadSettings> {
    let url = url(&get, GENUINE_URL)?;
    let mut checks: Vec<String> = Vec::new();
    for name in get(GENUINE_CHECKS).unwrap_or(ALL_CHECKS).split(',').map(str::trim).filter(|name| !name.is_empty()) {
        let is_plain = |letter: char| letter.is_ascii_lowercase() || letter.is_ascii_digit();
        let is_name = name.len() <= 64
            && name.starts_with(is_plain)
            && name.chars().all(|letter| is_plain(letter) || matches!(letter, '_' | '.' | '-'));
        if !is_name {
            return Err(bad(GENUINE_CHECKS));
        }
        if !checks.iter().any(|known| known == name) {
            checks.push(name.to_owned());
        }
    }
    let calibration = get(GENUINE_CALIBRATION).unwrap_or("REGULAR");
    if !matches!(calibration, "REGULAR" | "SOFT" | "HARD") {
        return Err(bad(GENUINE_CALIBRATION));
    }
    let least = get(LEAST_GENUINE).map_or(Ok(0.4), str::parse).map_err(|_| bad(LEAST_GENUINE))?;
    if checks.is_empty() || !is_share(least) {
        return Err(bad(if checks.is_empty() { GENUINE_CHECKS } else { LEAST_GENUINE }));
    }
    Ok(Genuine { url, checks, calibration: calibration.to_owned(), least })
}

fn ocr_type(setting: Option<&str>, document: Option<&str>) -> Result<String, BadSettings> {
    let Some(setting) = setting else { return Ok("passport".to_owned()) };
    let all = by_document(OCR_TYPES, setting)?;
    let is_name = |value: &Value| value.as_str().is_some_and(|name| !name.trim().is_empty());
    if !all.as_object().is_some_and(|all| all.values().all(is_name)) {
        return Err(bad(OCR_TYPES));
    }
    let name = entry(&all, document).and_then(Value::as_str);
    name.map(|name| name.trim().to_owned()).ok_or_else(|| BadSettings::new("nothing says how to read this document"))
}

fn holding<'a>(get: impl Fn(&str) -> Option<&'a str>) -> Result<Option<u32>, BadSettings> {
    let seconds = whole(&get, HOLDING_SECONDS, 5)?;
    match get(HOLDING) {
        None => Ok(Some(seconds)),
        Some(name) if name.eq_ignore_ascii_case("REQUIRED") => Ok(Some(seconds)),
        Some(name) if name.eq_ignore_ascii_case("NONE") => Ok(None),
        Some(_) => Err(bad(HOLDING)),
    }
}

fn languages(setting: Option<&str>) -> Result<Vec<String>, BadSettings> {
    let is_word = |word: &str| !word.is_empty() && word.bytes().all(|letter| letter.is_ascii_alphanumeric());
    let read = |tag: &str| {
        let tag = tag.trim();
        tag.split(['-', '_']).all(is_word).then(|| tag.to_owned()).ok_or_else(|| bad(PAGE_LANGUAGES))
    };
    setting.map_or(Ok(Vec::new()), |setting| setting.split(',').map(read).collect())
}

fn by_document(name: &str, setting: &str) -> Result<Value, BadSettings> {
    serde_json::from_str(setting).map_err(|_| bad(name))
}

fn url(get: Get<'_, '_>, name: &str) -> Result<Url, BadSettings> {
    let url = get(name).and_then(|text| Url::parse(text).ok());
    let is_good = |url: &Url| matches!(url.scheme(), "http" | "https") && url.has_host();
    url.filter(is_good).ok_or_else(|| bad(name))
}

/// A number above zero. Nonsense is a mistake and not the usual value.
fn whole(get: Get<'_, '_>, name: &str, usual: u32) -> Result<u32, BadSettings> {
    let number = get(name).map_or(Ok(usual), u32::from_str);
    number.ok().filter(|number| *number > 0).ok_or_else(|| bad(name))
}

fn is_share(number: f64) -> bool {
    number > 0.0 && number <= 1.0
}

fn bad(name: &str) -> BadSettings {
    BadSettings::new(format!("the setting {name} is missing or has a value that it cannot have"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: [(&str, &str); 4] = [
        (PAGES_URL, " https://id.example/biometric/ "),
        (PAGES_SECRET, "s3cret"),
        (FACES_URL, "http://faces:3000"),
        (GENUINE_URL, "http://genuine:8080/"),
    ];

    fn read(changes: &[(&'static str, &'static str)], document: Option<&str>) -> Result<Services, Component> {
        let find = |name: &str| changes.iter().chain(&GOOD).find(|(known, _)| *known == name).map(|(_, value)| *value);
        Services::read(find, document).map_err(|(component, _)| component)
    }

    #[test]
    fn little_has_to_be_set() {
        let services = read(&[], None).unwrap();
        assert_eq!(services.ocr_type, "passport");
        assert_eq!((services.pages.wait.as_secs(), services.holding, services.camera), (15, Some(5), Camera::Rear));
        assert_eq!((services.faces.least, services.genuine.least), (0.67, 0.4));
        assert_eq!(services.genuine.checks, ["default-sr", "default-pc", "default-ps", "default-dm"]);
        assert_eq!(services.genuine.calibration, "REGULAR");
        assert_eq!(base(&services.genuine.url), "http://genuine:8080");
        assert_eq!(
            services.pages.address("ocr", &[("ocr_type", "a b"), ("case_id", "1"), ("token", "x-_")]),
            "https://id.example/biometric/ocr/?ocr_type=a%20b&case_id=1&token=x-_",
        );
    }

    #[test]
    fn mistakes_are_named_by_their_part() {
        for (name, value, component) in [
            (PAGES_URL, "0", Component::Liveness),
            (PAGES_URL, "", Component::Liveness),
            (PAGES_URL, "ftp://a", Component::Liveness),
            (PAGES_SECRET, " ", Component::Liveness),
            (RESULT_WAIT, "0", Component::Liveness),
            (RESULT_WAIT, "soon", Component::Liveness),
            (FACES_URL, "faces", Component::FaceMatch),
            (LEAST_SIMILARITY, "0.5", Component::FaceMatch),
            (LEAST_SIMILARITY, r#"{"default": 0}"#, Component::FaceMatch),
            (LEAST_SIMILARITY, r#"{"default": 0.5, "other": 1.1}"#, Component::FaceMatch),
            (LEAST_SIMILARITY, r#"{"default": "0.5"}"#, Component::FaceMatch),
            (GENUINE_URL, "", Component::DocumentLiveness),
            (GENUINE_CHECKS, "default-sr,Bad Name", Component::DocumentLiveness),
            (GENUINE_CHECKS, " , ", Component::DocumentLiveness),
            (GENUINE_CALIBRATION, "regular", Component::DocumentLiveness),
            (LEAST_GENUINE, "0", Component::DocumentLiveness),
            (LEAST_GENUINE, "NaN", Component::DocumentLiveness),
            (OCR_TYPES, "[]", Component::Ocr),
            (OCR_TYPES, r#"{"default": ""}"#, Component::Ocr),
            (OCR_TYPES, r#"{"passport": "mrz"}"#, Component::Ocr),
            (HOLDING, "maybe", Component::Capture),
            (HOLDING_SECONDS, "-1", Component::Capture),
            (CAMERA, "side", Component::Capture),
            (PAGE_LANGUAGES, "en,", Component::Capture),
            (PAGE_LANGUAGES, "en;tl", Component::Capture),
        ] {
            assert_eq!(read(&[(name, value)], Some("licence")).unwrap_err(), component, "{name}={value}");
        }
    }

    #[test]
    fn the_type_of_the_document_has_its_own_values() {
        let changes = [
            (OCR_TYPES, r#"{"licence": " id ", "default": "passport"}"#),
            (LEAST_SIMILARITY, r#"{"licence": 0.8}"#),
            (HOLDING, "none"),
            (CAMERA, "front"),
        ];
        let licence = read(&changes, Some("licence")).unwrap();
        assert_eq!((licence.ocr_type.as_str(), licence.faces.least), ("id", 0.8));
        assert_eq!((licence.holding, licence.camera), (None, Camera::Front));
        let other = read(&changes, Some("other")).unwrap();
        assert_eq!((other.ocr_type.as_str(), other.faces.least), ("passport", 0.67));
    }

    #[test]
    fn pages_are_shown_in_a_language_that_they_have() {
        let services = read(&[(PAGE_LANGUAGES, "en, pt-BR,tl")], None).unwrap();
        for (tag, expected) in
            [("en", Some("en")), ("en-GB", Some("en")), ("pt-BR", Some("pt-BR")), ("pt", None), ("es", None)]
        {
            assert_eq!(services.language(tag), expected, "{tag}");
        }
    }
}
