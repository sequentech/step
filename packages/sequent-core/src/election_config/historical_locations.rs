// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! How the registration profile and the historical census name the same area.
use super::problem::{Code, Problem};
use super::sheet::Origin;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

pub const PROFILE: &str = "legacy-seat-v1";

/// Title-case one word the way Python's `str.title()` does: the first letter after
/// any non-letter is upper-cased, the rest lower-cased.
fn title_word(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    let mut prev_alpha = false;
    for c in word.chars() {
        if c.is_alphabetic() {
            if prev_alpha {
                out.extend(c.to_lowercase());
            } else {
                out.extend(c.to_uppercase());
            }
            prev_alpha = true;
        } else {
            out.push(c);
            prev_alpha = false;
        }
    }
    out
}

/// Format a country/embassy label exactly as the janitor's `get_embassy` does, so a
/// derived voter attribute matches the registration option list built from the same
/// areas: drop parenthetical segments, title-case every word, upper-case the last
/// word when it is at most three characters, and keep `D.C./DC/SAR/ROC` upper-cased.
pub(super) fn format_embassy(value: &str) -> String {
    let mut without_parens = String::with_capacity(value.len());
    let mut depth = 0u32;
    for c in value.chars() {
        match c {
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            _ if depth == 0 => without_parens.push(c),
            _ => {}
        }
    }
    let words: Vec<&str> = without_parens.split_whitespace().collect();
    let Some((last, head)) = words.split_last() else {
        return String::new();
    };
    let mut out: Vec<String> = head.iter().map(|w| place_word(w)).collect();
    out.push(if last.chars().count() <= 3 {
        last.to_uppercase()
    } else {
        title_word(last)
    });
    out.join(" ")
}

/// Words a place name keeps in capitals.
const SPECIAL: [&str; 4] = ["D.C.", "DC", "SAR", "ROC"];

fn place_word(word: &str) -> String {
    if SPECIAL.contains(&word.to_uppercase().as_str()) {
        word.to_uppercase()
    } else {
        title_word(word)
    }
}

/// A place as a voter reads it: `ABU DHABI` is `Abu Dhabi`, every word title-cased
/// the way [`format_embassy`] does all but a post's last one.
#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
pub(super) fn format_place(value: &str) -> String {
    value
        .split_whitespace()
        .map(place_word)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Same spelling used in census rows and by the Keycloak options validator.
pub(super) fn location(name: &str, post: &str) -> (String, String) {
    let embassy = format_embassy(post);
    let full = format_embassy(name);
    // A hyphen inside a jurisdiction is not the country/Post separator.
    // The older compact form (COUNTRY-POST) is recognized only if the
    // suffix really is the assigned post.
    let country = full
        .split_once(" - ")
        .map(|(country, _)| country)
        .or_else(|| {
            let (country, last) = full.rsplit_once('-')?;
            (format_embassy(last) == embassy).then_some(country)
        })
        .unwrap_or(&full)
        .trim();
    (format!("{country}/{embassy}"), embassy)
}

/// Only the resolved areas in a historical PostQualification import own these
/// two selectors. Ordinary workbooks and unrelated realms keep their settings.
/// Do not invent an authoritative realm when there is none to patch.
pub(super) fn sync(
    realm: &mut Map<String, Value>,
    event: &Value,
    areas: &Value,
) -> Result<(), Problem> {
    let Some(source) = event
        .pointer("/annotations/import:provenance")
        .and_then(Value::as_str)
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
    else {
        return Ok(());
    };
    if source["profile"] != PROFILE
        || source["sourceSchema"] != "post-qualification"
    {
        return Ok(());
    }
    let invalid = |message: &str| {
        let origin = Origin::sheet("keycloak_event_realm");
        Problem::error(Code::InvalidValue, origin.to_string(), message)
            .at(&origin)
    };
    let Some(providers) = realm.get_mut("components").and_then(|v| {
        v.get_mut("org.keycloak.userprofile.UserProfileProvider")
    }) else {
        return Ok(());
    };
    let components = providers
        .as_array_mut()
        .ok_or_else(|| invalid("user profile components must be an array"))?;
    if components.is_empty() {
        return Ok(());
    }
    if components.len() != 1 {
        return Err(invalid("the event realm contains multiple user profiles; cannot choose one for the historical area options"));
    }
    let Some(container) =
        components[0].pointer_mut("/config/kc.user.profile.config")
    else {
        return Ok(());
    };
    let slot =
        match container {
            Value::String(_) => container,
            Value::Array(v) if v.len() == 1 => &mut v[0],
            _ => return Err(invalid(
                "the user profile configuration must contain one JSON string",
            )),
        };
    let mut profile: Value = serde_json::from_str(
        slot.as_str()
            .ok_or_else(|| invalid("user profile is not JSON text"))?,
    )
    .map_err(|_| {
        invalid("the event realm user profile is not readable JSON")
    })?;
    let attributes = profile
        .get_mut("attributes")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| {
            invalid("the event realm user profile has no attributes array")
        })?;
    if !attributes
        .iter()
        .any(|a| matches!(a["name"].as_str(), Some("country" | "embassy")))
    {
        return Ok(());
    }
    let mut countries = BTreeSet::new();
    let mut posts = BTreeSet::new();
    for area in areas.as_array().into_iter().flatten() {
        let (country, embassy) = location(
            area["name"].as_str().unwrap_or(""),
            area["description"].as_str().unwrap_or(""),
        );
        if embassy.is_empty() || country.starts_with('/') {
            return Err(invalid(
                "a selected historical area has a blank country or post",
            ));
        }
        countries.insert(country);
        posts.insert(embassy);
    }
    let mut edited = false;
    for (key, values) in [("country", countries), ("embassy", posts)] {
        let mut matches = attributes.iter_mut().filter(|a| a["name"] == key);
        let Some(attr) = matches.next() else { continue };
        if matches.next().is_some() {
            return Err(invalid("the event realm contains duplicate country or embassy attributes"));
        }
        // No change to attribute permissions, required roles, filtering,
        // other validators, validators' own flags or unrelated fields.
        let map = attr
            .as_object_mut()
            .ok_or_else(|| invalid("invalid geography attribute"))?;
        let validations = map
            .entry("validations")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| invalid("invalid geography validations"))?;
        let options = validations
            .entry("options")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| invalid("invalid geography options validator"))?;
        options.insert("options".into(), json!(values));
        edited = true;
    }
    if edited {
        *slot = Value::String(profile.to_string());
    }
    Ok(())
}
