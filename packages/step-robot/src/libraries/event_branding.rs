// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `EventBranding`: what the voting portal shows of an event's branding, read
//! from the voter's page. Ported from
//! `scripts/e2e/robot/battery/event/EventBranding.py`. Every keyword reads the
//! page `PortalVoter` opened, so all of them stay pending until the browser
//! driver adds them to [`page_keywords`] (see [`super::browser`]); this module
//! holds the selectors and the readings they compare with.
//!
//! The logo is named by what it is: the event's own address, or the platform
//! or blank logo, recognised by their bytes against the files in
//! `ui-essentials/public`.

use std::path::PathBuf;

use base64::Engine;

use super::fixtures::repository_root;
use super::product::is_ovcs;
use super::py::{assertion, repr_list};
use crate::library::{Failure, KeywordDef, Library, LibraryDef, Scope};

pub const HEADER_LOGO: &str = ".header-logo";
/// Release 10.1: ui-essentials components/Version/Version.tsx.
pub const APP_VERSION: &str = ".app-version";
/// Release 10.1: ui-core services/pageBranding.ts marks the tab icons it writes.
pub const BRANDING_ICON: &str = "link[rel=icon][data-page-branding]";
pub const HEADER: &str = "header.header-class";
pub const VOTER_DETAILS: &str = "header.header-class .header-actions";
pub const LANGUAGE_BUTTON: &str = "#lang-button";
pub const CANDIDATE_TITLE: &str = ".candidate-title";
pub const CANDIDATE_ITEM: &str = ".candidate-item";
pub const CANDIDATE_LINK: &str = "a.candidate-link";
pub const CANDIDATE_IMAGE: &str = "img.candidate-image";

/// The known logos by name, with their files.
pub fn logos() -> [(&'static str, PathBuf); 2] {
    let public = repository_root().join("packages/ui-essentials/public");
    [
        ("the platform logo", public.join("Sequent_logo.svg")),
        ("the blank logo", public.join("blank_logo.svg")),
    ]
}

/// The selector of a candidate title on the voting screen of this product's
/// portal. OVCS: ui-essentials Candidate.tsx:220,225; release 10.1 names the
/// voting screen's own contest (VotingScreen.tsx:654, Question.tsx:361).
///
/// # Errors
/// When the product is unknown.
pub fn voting_title() -> Result<&'static str, Failure> {
    Ok(if is_ovcs()? {
        ".candidate-item .candidate-title"
    } else {
        ".voting-screen .contest .candidate-item .candidate-title"
    })
}

/// The bytes of a `data:` address: base64 or percent-encoded.
///
/// # Errors
/// Invalid base64.
pub fn data_uri_bytes(src: &str) -> Result<Vec<u8>, Failure> {
    let (header, payload) = src.split_once(',').unwrap_or((src, ""));
    if header.ends_with(";base64") {
        return base64::engine::general_purpose::STANDARD
            .decode(payload)
            .map_err(|error| Failure::fail(format!("binascii.Error: {error}")));
    }
    Ok(unquote(payload))
}

fn unquote(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let pair = &bytes[index + 1..index + 3];
            if let Some(byte) = std::str::from_utf8(pair)
                .ok()
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
            {
                out.push(byte);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    out
}

fn strip(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(start, |at| at + 1);
    &bytes[start..end]
}

/// The known logo whose file holds `content`, or "an unknown image".
pub fn logo_name(content: &[u8], known: &[(&'static str, PathBuf)]) -> &'static str {
    for (name, path) in known {
        if std::fs::read(path).is_ok_and(|file| strip(content) == strip(&file)) {
            return name;
        }
    }
    "an unknown image"
}

fn url_path(src: &str) -> String {
    let rest = src.split(['?', '#']).next().unwrap_or_default();
    match rest.split_once("://") {
        Some((_, after)) => after
            .find('/')
            .map_or_else(String::new, |at| after[at..].to_string()),
        None => rest.to_string(),
    }
}

/// A candidate's information link and picture. Only the image path is
/// compared, because publication may add the document origin.
///
/// # Errors
/// When either differs.
pub fn check_links(
    name: &str,
    links: &[String],
    photos: &[String],
    link: &str,
    photo: &str,
) -> Result<(), Failure> {
    let wanted = |value: &str| {
        if value == "none" {
            Vec::new()
        } else {
            vec![value.to_string()]
        }
    };
    if links != wanted(link) {
        return Err(assertion(format!(
            "{name} should offer {link} as a link, found {}",
            repr_list(links)
        )));
    }
    let paths: Vec<String> = photos.iter().map(|src| url_path(src)).collect();
    if paths != wanted(photo) {
        return Err(assertion(format!(
            "{name} should show {photo} as an image, found {}",
            repr_list(&paths)
        )));
    }
    Ok(())
}

/// No state of its own: the page is `PortalVoter`'s.
#[derive(Default)]
pub struct EventBranding;

impl Library for EventBranding {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// The keywords that read the voter's page: the browser driver adds them here
/// (see [`super::browser`]). Until then they stay pending.
fn page_keywords() -> Vec<KeywordDef> {
    Vec::new()
}

/// The library definition.
pub fn library() -> LibraryDef {
    LibraryDef {
        name: "EventBranding".into(),
        scope: Scope::Test,
        create: || Box::new(EventBranding),
        keywords: page_keywords(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    #[test]
    fn the_published_image_must_be_on_the_correct_row() {
        assert!(check_links(
            "Alice",
            &[],
            &strings(&["https://portal/portrait.png"]),
            "none",
            "/portrait.png"
        )
        .is_ok());
        for (links, photos) in [
            (strings(&["/profile"]), vec![]),
            (vec![], vec![]),
            (vec![], strings(&["/wrong.png"])),
            (vec![], strings(&["/portrait.png", "/x"])),
        ] {
            assert!(check_links("Alice", &links, &photos, "none", "/portrait.png").is_err());
        }
        assert!(check_links("Carol", &[], &[], "none", "none").is_ok());
        assert!(check_links(
            "Carol",
            &strings(&["https://example.invalid"]),
            &[],
            "none",
            "none"
        )
        .is_err());
    }

    #[test]
    fn the_release_logos_are_recognised_inlined() {
        let known = logos();
        let platform = std::fs::read(&known[0].1).expect("platform logo");
        let blank = std::fs::read(&known[1].1).expect("blank logo");
        assert_ne!(platform, blank);
        let src = format!(
            "data:image/svg+xml;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&blank)
        );
        assert_eq!(
            logo_name(&data_uri_bytes(&src).expect("bytes"), &known),
            "the blank logo"
        );
        let quoted: String = platform
            .iter()
            .map(|byte| {
                if byte.is_ascii_alphanumeric() || b"_.-~/".contains(byte) {
                    char::from(*byte).to_string()
                } else {
                    format!("%{byte:02X}")
                }
            })
            .collect();
        let src = format!("data:image/svg+xml,{quoted}");
        assert_eq!(
            logo_name(&data_uri_bytes(&src).expect("bytes"), &known),
            "the platform logo"
        );
        assert_eq!(logo_name(b"<svg/>", &known), "an unknown image");
    }
}
