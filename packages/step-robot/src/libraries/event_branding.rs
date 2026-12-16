// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `EventBranding`: what the voting portal shows of an event's branding, read
//! from the voter's page. Ported from
//! `scripts/e2e/robot/battery/event/EventBranding.py`. Every keyword reads the
//! page `PortalVoter` opened.
//!
//! The logo is named by what it is: the event's own address, or the platform
//! or blank logo, recognised by their bytes against the files in
//! `ui-essentials/public`.

use std::path::PathBuf;

use base64::Engine;
use serde_json::{json, Value as Json};

use super::admin_portal::framing;
use super::browser::Page;
use super::fixtures::repository_root;
use super::observations::tuple_repr;
use super::portal_voter::PortalVoter;
use super::product::is_ovcs;
use super::py::{self, assertion, head, repr, repr_list, repr_str};
use crate::browser::session::{self, the_one, Shot};
use crate::browser::{Filter, Locator, RoleOptions, WaitFor, WaitState};
use crate::exec::Ctx;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

pub const HEADER_LOGO: &str = ".header-logo";
/// Release 10.1: ui-essentials components/Version/Version.tsx.
pub const APP_VERSION: &str = ".app-version";
/// Release 10.1: ui-core services/pageBranding.ts marks the tab icons it writes.
pub const BRANDING_ICON: &str = "link[rel=icon][data-page-branding]";
pub const HEADER: &str = "header.header-class";
pub const VOTER_DETAILS: &str = "header.header-class .header-actions";
pub const LANGUAGE_BUTTON: &str = "#lang-button";
/// Release 10.1's language menu items: plain menu items named in their own
/// language, with no `lang` attribute (ui-essentials LanguageMenu.tsx).
pub const LANGUAGE_OPTION: &str = ".language-option";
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

// ----- Page keywords ---------------------------------------------------------------------------

/// `PortalVoter`'s page.
///
/// # Errors
/// "No voter page is open".
fn page(ctx: &mut Ctx<'_>) -> Result<Page, Failure> {
    ctx.with_library::<PortalVoter, _>("PortalVoter", |voter, _| voter.page.clone())?
        .ok_or_else(|| assertion("No voter page is open"))
}

fn with_page(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&Page, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    let page = page(ctx)?;
    f(&page, ctx).map(|()| Value::None)
}

/// `urllib.parse.urljoin(base, address)`.
fn urljoin(base: &str, address: &str) -> String {
    url::Url::parse(base)
        .and_then(|base| base.join(address))
        .map_or_else(|_| address.to_string(), String::from)
}

fn kw_languages(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected: Vec<Json> = args
        .varargs
        .iter()
        .map(|value| json!(value.to_robot_string()))
        .collect();
    with_page(ctx, |page, _| {
        page.locator(LANGUAGE_BUTTON).click()?;
        let options = page.get_by_role("menuitemradio", &RoleOptions::default());
        options.first().wait_for()?;
        let mut codes = Vec::new();
        for option in options.all()? {
            codes.push(json!(option.get_attribute("lang")?));
        }
        page.keyboard().press("Escape")?;
        options
            .first()
            .wait_for_with(WaitFor::default().state(WaitState::Hidden))?;
        if codes != expected {
            return Err(assertion(format!(
                "Expected languages {}, found {}",
                tuple_repr(&expected),
                repr(&Json::Array(codes))
            )));
        }
        Ok(())
    })
}

/// "the language menu should list": the open menu's item names, in order.
fn kw_language_names(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected: Vec<String> = args
        .varargs
        .iter()
        .map(|value| value.to_robot_string())
        .collect();
    with_page(ctx, |page, _| {
        page.locator(LANGUAGE_BUTTON).click()?;
        let options = page.locator(LANGUAGE_OPTION);
        options.first().wait_for()?;
        let mut names = Vec::new();
        for option in options.all()? {
            names.push(option.inner_text()?.trim().to_string());
        }
        page.keyboard().press("Escape")?;
        options
            .first()
            .wait_for_with(WaitFor::default().state(WaitState::Hidden))?;
        if names != expected {
            return Err(assertion(format!(
                "Expected languages {expected:?}, found {names:?}"
            )));
        }
        Ok(())
    })
}

/// The attribute of each element, `None` as Python prints it.
fn attributes(found: &Locator, name: &str) -> Result<Vec<String>, Failure> {
    let mut values = Vec::new();
    for element in found.all()? {
        values.push(
            element
                .get_attribute(name)?
                .unwrap_or_else(|| "None".into()),
        );
    }
    Ok(values)
}

fn kw_candidate(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    let link = args.string("link")?;
    let photo = args.string("photo")?;
    with_page(ctx, |page, _| {
        let title = page.locator_with(CANDIDATE_TITLE, Filter::default().has_text(name.as_str()));
        let row = page.locator_with(CANDIDATE_ITEM, Filter::default().has(title));
        row.wait_for()?;
        let links = attributes(&row.locator(CANDIDATE_LINK), "href")?;
        let photos = attributes(&row.locator(CANDIDATE_IMAGE), "src")?;
        check_links(&name, &links, &photos, &link, &photo)
    })
}

fn logo_src(page: &Page) -> Result<String, Failure> {
    let logo = page.locator(HEADER_LOGO).first();
    logo.wait_for_with(WaitFor::default().state(WaitState::Attached))?;
    Ok(logo.get_attribute("src")?.unwrap_or_default())
}

fn kw_logo_address(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let address = args.string("address")?;
    with_page(ctx, |page, ctx| {
        let actual = logo_src(page)?;
        if actual != address {
            return Err(assertion(format!(
                "The header logo is {}, not {}",
                repr_str(&head(&actual, 120)),
                repr_str(&address)
            )));
        }
        ctx.info(format!("The header logo is {address}."));
        Ok(())
    })
}

fn kw_logo_kind(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let which = args.string("which")?;
    with_page(ctx, |page, ctx| {
        let src = logo_src(page)?;
        let content = if src.starts_with("data:") {
            data_uri_bytes(&src)?
        } else {
            page.request().get(&urljoin(&page.url(), &src))?.body()?
        };
        let actual = logo_name(&content, &logos());
        if actual != which {
            return Err(assertion(format!(
                "The header logo is {actual}, not {which}"
            )));
        }
        ctx.info(format!("The header logo is {which}."));
        Ok(())
    })
}

/// The tab title must be `title`.
fn check_title(actual: &str, title: &str) -> Result<(), Failure> {
    if actual != title {
        return Err(assertion(format!(
            "The tab title is {}, not {}",
            repr_str(actual),
            repr_str(title)
        )));
    }
    Ok(())
}

fn kw_title(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let title = args.string("title")?;
    with_page(ctx, |page, ctx| {
        check_title(&page.title()?, &title)?;
        ctx.info(format!("The tab title is {}.", repr_str(&title)));
        Ok(())
    })
}

/// The first branding icon's address, `None` without one, must be `address`.
fn check_icon(actual: Option<&str>, address: &str) -> Result<(), Failure> {
    if actual != Some(address) {
        return Err(assertion(format!(
            "The tab icon is {}, not {}",
            actual.map_or_else(|| "None".into(), repr_str),
            repr_str(address)
        )));
    }
    Ok(())
}

fn kw_icon(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // The first icon link the portal wrote for the event (pageBranding.ts pageHeadLinks).
    let address = args.string("address")?;
    with_page(ctx, |page, ctx| {
        let icons = page.locator(BRANDING_ICON);
        let actual = if icons.count()? > 0 {
            icons.first().get_attribute("href")?
        } else {
            None
        };
        check_icon(actual.as_deref(), &address)?;
        ctx.info(format!("The tab icon is {}.", repr_str(&address)));
        Ok(())
    })
}

/// The application version shown with CSS `display` must be `state`: hidden or shown.
fn check_version(display: &str, state: &str) -> Result<(), Failure> {
    let actual = if display == "none" { "hidden" } else { "shown" };
    if actual != state {
        return Err(assertion(format!(
            "The application version is {actual} (display {display})"
        )));
    }
    Ok(())
}

fn kw_version(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let state = args.string("state")?;
    with_page(ctx, |page, ctx| {
        let display = py::str(
            &page
                .locator(APP_VERSION)
                .first()
                .evaluate("element => getComputedStyle(element).display")?,
        );
        check_version(&display, &state)?;
        ctx.info(format!("The application version is {state}."));
        Ok(())
    })
}

/// The computed letter spacing of candidate `name`'s title on the voting screen.
fn letter_spacing(page: &Page, name: &str) -> Result<Json, Failure> {
    let title = page
        .locator_with(voting_title()?, Filter::default().has_text(name))
        .first();
    Ok(title.evaluate("element => getComputedStyle(element).letterSpacing")?)
}

/// Candidate `name`'s title must show letter spacing `value`.
fn check_spacing(name: &str, actual: &Json, value: &str) -> Result<(), Failure> {
    if *actual != json!(value) {
        return Err(assertion(format!(
            "{name}'s title has letter spacing {}, not {}",
            repr(actual),
            repr_str(value)
        )));
    }
    Ok(())
}

/// Candidate `name`'s title must not show letter spacing `value`.
fn check_not_spacing(name: &str, actual: &Json, value: &str) -> Result<(), Failure> {
    if *actual == json!(value) {
        return Err(assertion(format!(
            "{name}'s title has letter spacing {}, which it must not have",
            repr_str(value)
        )));
    }
    Ok(())
}

fn kw_spacing(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    let value = args.string("value")?;
    with_page(ctx, |page, ctx| {
        check_spacing(&name, &letter_spacing(page, &name)?, &value)?;
        ctx.info(format!("{name}'s title has letter spacing {value}."));
        Ok(())
    })
}

fn kw_not_spacing(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    let value = args.string("value")?;
    with_page(ctx, |page, ctx| {
        let actual = letter_spacing(page, &name)?;
        check_not_spacing(&name, &actual, &value)?;
        ctx.info(format!(
            "{name}'s title has letter spacing {}, not {value}.",
            py::str(&actual)
        ));
        Ok(())
    })
}

/// How a branding screenshot is framed: the region its element is kept clear of,
/// and the regions masked.
struct Framing {
    clear_of: &'static str,
    what: &'static str,
    mask: &'static [&'static str],
}

/// The header logo, clear of the header's voter details, which are masked.
const LOGO_SHOT: Framing = Framing {
    clear_of: VOTER_DETAILS,
    what: "header's voter details",
    mask: &[VOTER_DETAILS],
};

/// A candidate's title, clear of the page header, whose voter details are masked.
const TITLE_SHOT: Framing = Framing {
    clear_of: HEADER,
    what: "page header",
    mask: &[VOTER_DETAILS],
};

/// Saves a screenshot of `element` alone, framed as `framing` says.
fn shoot(page: &Page, element: &Locator, framing: &Framing, shot: &str) -> Result<(), Failure> {
    framing::clear_of(page, element, framing.clear_of, framing.what)?;
    session::screenshot(
        page,
        &format!("browser/{shot}"),
        Shot {
            element: Some(element),
            mask: framing.mask,
            ..Shot::default()
        },
    )
}

fn kw_screenshot_logo(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let shot = args.string("shot")?;
    with_page(ctx, |page, _| {
        let logo = the_one(&page.locator(HEADER_LOGO), "The header logo")?;
        shoot(page, &logo, &LOGO_SHOT, &shot)
    })
}

fn kw_screenshot_title(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    let shot = args.string("shot")?;
    with_page(ctx, |page, _| {
        let title = the_one(
            &page.locator_with(voting_title()?, Filter::default().has_text(name.as_str())),
            &format!("{name}'s title"),
        )?;
        shoot(page, &title, &TITLE_SHOT, &shot)
    })
}

/// The keywords that read the voter's page.
fn page_keywords() -> Vec<KeywordDef> {
    vec![
        KeywordDef::native(
            "the language menu should offer",
            &["*expected"],
            kw_languages,
        ),
        KeywordDef::native(
            "the language menu should list",
            &["*expected"],
            kw_language_names,
        ),
        KeywordDef::native(
            "the information link and picture for ${name} should be",
            &["link", "photo"],
            kw_candidate,
        ),
        KeywordDef::native(
            "the header logo should be the address \"${address}\"",
            &[],
            kw_logo_address,
        ),
        KeywordDef::native(
            "the header logo should be ${which:the platform logo|the blank logo}",
            &[],
            kw_logo_kind,
        ),
        KeywordDef::native(
            "the browser tab title should be \"${title}\"",
            &[],
            kw_title,
        ),
        KeywordDef::native(
            "the browser tab icon should be \"${address}\"",
            &[],
            kw_icon,
        ),
        KeywordDef::native(
            "the application version should be ${state:shown|hidden} by the event's styles",
            &[],
            kw_version,
        ),
        KeywordDef::native(
            "the letter spacing of candidate ${name} should be \"${value}\"",
            &[],
            kw_spacing,
        ),
        KeywordDef::native(
            "the letter spacing of candidate ${name} should not be \"${value}\"",
            &[],
            kw_not_spacing,
        ),
        KeywordDef::native(
            "a screenshot of the header logo named ${shot} is saved",
            &[],
            kw_screenshot_logo,
        ),
        KeywordDef::native(
            "a screenshot of candidate ${name}'s title named ${shot} is saved",
            &[],
            kw_screenshot_title,
        ),
    ]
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

    /// From `BrandingScreenshotTests.test_the_logo_is_kept_clear_of_the_voter_details_which_are_masked`.
    #[test]
    fn the_logo_is_kept_clear_of_the_voter_details_which_are_masked() {
        assert_eq!(LOGO_SHOT.clear_of, VOTER_DETAILS);
        assert_eq!(LOGO_SHOT.mask, [VOTER_DETAILS]);
    }

    /// From `BrandingScreenshotTests.test_a_title_is_kept_clear_of_the_page_header`; the
    /// element framed is the element shot, as `shoot` takes one for both.
    #[test]
    fn a_title_is_kept_clear_of_the_page_header() {
        assert_eq!(TITLE_SHOT.clear_of, HEADER);
        assert_eq!(TITLE_SHOT.mask, [VOTER_DETAILS]);
    }

    /// From `SpacingTests.test_the_spacing_shown_must_equal_the_expected_value`.
    #[test]
    fn the_spacing_shown_must_equal_the_expected_value() {
        check_spacing("Alice", &json!("0.15008px"), "0.15008px").unwrap();
        assert!(check_spacing("Alice", &json!("0.15008px"), "normal").is_err());
    }

    /// From `SpacingTests.test_a_spacing_that_must_not_be_shown_fails_when_it_is`.
    #[test]
    fn a_spacing_that_must_not_be_shown_fails_when_it_is() {
        check_not_spacing("Alice", &json!("0.15008px"), "7px").unwrap();
        let failure = check_not_spacing("Alice", &json!("7px"), "7px").unwrap_err();
        assert!(failure.message.contains("7px"), "{}", failure.message);
    }

    /// From `ReleaseTabTests.test_the_tab_title_must_be_the_event_title`.
    #[test]
    fn the_tab_title_must_be_the_event_title() {
        check_title("Robot Council Vote 2026", "Robot Council Vote 2026").unwrap();
        assert!(check_title("Voting portal", "Robot Council Vote 2026").is_err());
    }

    /// From `ReleaseTabTests.test_the_tab_icon_is_the_first_branding_icon_and_none_without_one`;
    /// the keyword reads the first icon's address, or none without one.
    #[test]
    fn the_tab_icon_is_the_first_branding_icon_and_none_without_one() {
        check_icon(Some("/favicon-96x96.png"), "/favicon-96x96.png").unwrap();
        assert!(check_icon(None, "data:,").is_err());
    }

    /// From `ReleaseTabTests.test_a_version_without_display_is_hidden`.
    #[test]
    fn a_version_without_display_is_hidden() {
        check_version("none", "hidden").unwrap();
        check_version("block", "shown").unwrap();
        assert!(check_version("none", "shown").is_err());
    }

    /// VotingTitleTests.test_each_product_reads_its_own_voting_screen (test_event_branding.py), on OVCS.
    #[test]
    fn ovcs_reads_its_own_voting_screen() {
        let env = [("STEP_E2E_PRODUCT", std::ffi::OsStr::new("ovcs"))];
        if !crate::test_support::in_child(module_path!(), "ovcs_reads_its_own_voting_screen", &env)
        {
            return;
        }
        assert_eq!(voting_title().unwrap(), ".candidate-item .candidate-title");
    }

    /// VotingTitleTests.test_each_product_reads_its_own_voting_screen, on release 10.1.
    #[test]
    fn release_reads_its_own_voting_screen() {
        let env = [("STEP_E2E_PRODUCT", std::ffi::OsStr::new("release-10.1"))];
        if !crate::test_support::in_child(
            module_path!(),
            "release_reads_its_own_voting_screen",
            &env,
        ) {
            return;
        }
        assert_eq!(
            voting_title().unwrap(),
            ".voting-screen .contest .candidate-item .candidate-title"
        );
    }
}
