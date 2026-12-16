// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Synthetic election events and censuses, ported from
//! `scripts/e2e/journeys/fixtures.py`.
//!
//! Every event starts from the exported fixture that `step-cli load` imports,
//! so it carries a real event realm; voters log in with username and password.
//!
//! [`council_event`] is the Robot lanes' council event: one election "City
//! council", one contest "Council seats" electing one of Alice, Bob and Carol,
//! one area "Council district". [`write_council_census`] writes its census.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use serde_json::{json, Value as Json};

use super::py;

/// The area every council voter belongs to.
pub const AREA_NAME: &str = "Council district";

/// The repository root, found from this crate's location.
pub fn repository_root() -> PathBuf {
    if let Some(root) = std::env::var_os("STEP_E2E_REPO_ROOT") {
        return PathBuf::from(root);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from("."))
}

/// The exported event the fixtures start from.
pub fn template_path() -> PathBuf {
    repository_root().join("packages/voting-load/fixtures/election.json")
}

fn template() -> Result<Json> {
    let path = template_path();
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

/// Sets the display name in every language; entities keep names in presentation.
pub fn set_name(item: &mut Json, name: &str) {
    let Some(object) = item.as_object_mut() else {
        return;
    };
    let mut presentation = match object.remove("presentation") {
        Some(Json::Object(map)) => Json::Object(map),
        _ => json!({}),
    };
    let presentation_map = presentation.as_object_mut().expect("an object");
    let i18n = presentation_map.entry("i18n").or_insert_with(|| json!({}));
    if let Some(languages) = i18n.as_object_mut() {
        for language in languages.values_mut() {
            if let Some(language) = language.as_object_mut() {
                language.insert("name".into(), json!(name));
                if language.get("alias").is_some_and(|alias| !alias.is_null()) {
                    language.insert("alias".into(), json!(name));
                }
            }
        }
        let english = languages.entry("en").or_insert_with(|| json!({}));
        if let Some(english) = english.as_object_mut() {
            english.insert("name".into(), json!(name));
        }
    }
    object.insert("presentation".into(), presentation);
}

/// [`set_name`] as Python runs it on a keyword's data: an item, presentation,
/// `i18n` or language of the wrong type fails as Python's does.
///
/// # Errors
/// `AttributeError` or `TypeError` where Python raises them.
pub fn set_name_checked(item: &mut Json, name: &str) -> Result<(), crate::library::Failure> {
    use crate::library::Failure;
    let no_attribute = |value: &Json, attribute: &str| {
        Failure::fail(format!(
            "AttributeError: '{}' object has no attribute '{attribute}'",
            py::type_name(value)
        ))
    };
    // presentation = item.get("presentation") or {}
    let object = item.as_object().ok_or_else(|| no_attribute(item, "get"))?;
    let mut presentation = object
        .get("presentation")
        .filter(|value| !super::settings::is_falsy(value))
        .cloned()
        .unwrap_or_else(|| json!({}));
    // i18n = presentation.setdefault("i18n", {})
    let map = match &mut presentation {
        Json::Object(map) => map,
        other => return Err(no_attribute(other, "setdefault")),
    };
    let i18n = map.entry("i18n").or_insert_with(|| json!({}));
    let languages = match i18n {
        Json::Object(languages) => languages,
        other => return Err(no_attribute(other, "values")),
    };
    for language in languages.values_mut() {
        py::set(language, "name", json!(name))?;
        let alias = language
            .as_object()
            .ok_or_else(|| no_attribute(language, "get"))?
            .get("alias");
        if alias.is_some_and(|alias| !alias.is_null()) {
            py::set(language, "alias", json!(name))?;
        }
    }
    let english = languages.entry("en").or_insert_with(|| json!({}));
    py::set(english, "name", json!(name))?;
    py::set(item, "presentation", presentation)
}

/// The English display name, as [`set_name`] wrote it.
pub fn display_name(item: &Json) -> Option<&str> {
    item.get("presentation")?
        .get("i18n")?
        .get("en")?
        .get("name")?
        .as_str()
}

/// The simplifications `step-cli load prepare` applies to the fixture: the
/// exported template references assets and authenticators of its source event.
fn prepare(
    document: &mut Json,
    items: &[(&str, Option<usize>)],
    voting_portal_url: &str,
) -> Result<()> {
    for (key, index) in items {
        let item = match index {
            Some(index) => document.get_mut(*key).and_then(|list| list.get_mut(*index)),
            None => document.get_mut(*key),
        }
        .ok_or_else(|| anyhow!("the fixture has no {key}"))?;
        let object = item
            .as_object_mut()
            .ok_or_else(|| anyhow!("{key} is not an object"))?;
        object.insert("annotations".into(), json!({}));
        let keys: Vec<String> = object
            .keys()
            .filter(|k| k.ends_with("_document_id"))
            .cloned()
            .collect();
        for document_key in keys {
            object.insert(document_key, Json::Null);
        }
    }
    let realm = document
        .get_mut("keycloak_event_realm")
        .ok_or_else(|| anyhow!("the fixture has no realm"))?;
    if let Some(configs) = realm
        .get_mut("authenticatorConfig")
        .and_then(Json::as_array_mut)
    {
        for config in configs {
            if let Some(config) = config.get_mut("config").and_then(Json::as_object_mut) {
                if config.contains_key("matchAttributes") {
                    config.insert("matchAttributes".into(), json!("username"));
                }
            }
        }
    }
    if let Some(texts) = realm
        .get_mut("localizationTexts")
        .and_then(Json::as_object_mut)
    {
        for messages in texts.values_mut() {
            if let Some(messages) = messages.as_object_mut() {
                messages.insert("loginCustomCss".into(), json!(""));
            }
        }
    }
    let origin = voting_portal_url.trim_end_matches('/');
    let clients = realm
        .get_mut("clients")
        .and_then(Json::as_array_mut)
        .ok_or_else(|| anyhow!("the realm has no clients"))?;
    let mut portals: Vec<&mut Json> = clients
        .iter_mut()
        .filter(|client| client.get("clientId") == Some(&json!("voting-portal")))
        .collect();
    if portals.len() != 1 {
        return Err(anyhow!(
            "expected one voting-portal client, found {}",
            portals.len()
        ));
    }
    let portal = portals
        .remove(0)
        .as_object_mut()
        .ok_or_else(|| anyhow!("the portal client is not an object"))?;
    portal.insert("rootUrl".into(), json!(origin));
    portal.insert("baseUrl".into(), json!(origin));
    portal.insert("redirectUris".into(), json!([format!("{origin}/*")]));
    portal.insert("webOrigins".into(), json!([origin]));
    Ok(())
}

fn expect_one(document: &Json, key: &str) -> Result<()> {
    let count = document
        .get(key)
        .and_then(Json::as_array)
        .map_or(0, Vec::len);
    if count == 1 {
        Ok(())
    } else {
        Err(anyhow!("the fixture should have one {key}, it has {count}"))
    }
}

/// The Robot lanes' one-contest council election; every other setting is the fixture's.
///
/// # Errors
/// When the fixture cannot be read or has an unexpected shape.
pub fn council_event(voting_portal_url: &str, tag: &str) -> Result<Json> {
    let mut document = template()?;
    for key in ["elections", "contests", "areas"] {
        expect_one(&document, key)?;
    }
    set_name(
        &mut document["election_event"],
        &format!("Council election {tag}"),
    );
    set_name(&mut document["elections"][0], "City council");
    set_name(&mut document["contests"][0], "Council seats");
    document["areas"][0]["name"] = json!(AREA_NAME);
    let election = &mut document["elections"][0];
    election["external_id"] = json!(format!("council-{tag}"));
    let presentation = election
        .get_mut("presentation")
        .and_then(Json::as_object_mut)
        .ok_or_else(|| anyhow!("the election has no presentation"))?;
    presentation.insert("grace_period_policy".into(), json!("no-grace-period"));
    presentation.insert("grace_period_secs".into(), json!(0));
    let contest_id = document["contests"][0]["id"].clone();
    let candidate_template = document
        .get("candidates")
        .and_then(|c| c.get(0))
        .cloned()
        .ok_or_else(|| anyhow!("the fixture has no candidates"))?;
    let mut candidates = Vec::new();
    for name in ["Alice", "Bob", "Carol"] {
        let mut candidate = candidate_template.clone();
        candidate["id"] = json!(py::uuid4());
        candidate["contest_id"] = contest_id.clone();
        set_name(&mut candidate, name);
        candidates.push(candidate);
    }
    document["candidates"] = Json::Array(candidates);
    prepare(
        &mut document,
        &[
            ("election_event", None),
            ("elections", Some(0)),
            ("contests", Some(0)),
            ("candidates", Some(0)),
            ("candidates", Some(1)),
            ("candidates", Some(2)),
        ],
        voting_portal_url,
    )?;
    Ok(document)
}

/// num_allowed_revotes counts every vote: a first vote and one revote.
pub const MAIN_ALLOWED_VOTES: i64 = 2;
/// The grace election's grace period.
pub const GRACE_PERIOD_SECONDS: i64 = 900;

/// One area of the journeys' event, with its own contest and candidates.
#[derive(Clone, Copy, Debug)]
pub struct Area {
    /// The census key, `A` to `C`.
    pub key: &'static str,
    /// The area's name.
    pub name: &'static str,
    /// `main` or `grace`.
    pub election: &'static str,
    /// The contest's name.
    pub contest: &'static str,
    /// The candidates' names.
    pub candidates: &'static [&'static str],
}

/// The journeys' areas.
pub const AREAS: [Area; 3] = [
    Area {
        key: "A",
        name: "E2E area A",
        election: "main",
        contest: "Contest A",
        candidates: &["Alice", "Bob", "Carol"],
    },
    Area {
        key: "B",
        name: "E2E area B",
        election: "main",
        contest: "Contest B",
        candidates: &["Dave", "Erin"],
    },
    Area {
        key: "C",
        name: "E2E area C",
        election: "grace",
        contest: "Contest C",
        candidates: &["Frank", "Grace"],
    },
];

/// The journeys' area with this key.
pub fn area(key: &str) -> Option<Area> {
    AREAS.iter().copied().find(|area| area.key == key)
}

/// The import document for a fresh journeys event with these areas, with
/// the fixture's translations.
///
/// # Errors
/// When the fixture cannot be read or has an unexpected shape.
pub fn election_event(voting_portal_url: &str, tag: &str, area_specs: &[Area]) -> Result<Json> {
    let mut event = template()?;
    let mut main = event["elections"][0].clone();
    let template_contest = event["contests"][0].clone();
    let template_area = event["areas"][0].clone();
    let template_candidate = event["candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["contest_id"] == template_contest["id"])
        .cloned()
        .ok_or_else(|| anyhow!("the fixture's contest has no candidate"))?;
    set_name(&mut event["election_event"], &format!("Backend E2E {tag}"));
    // These journeys test the tally, not the seal, so the event says it doesn't seal.
    // Release 10.1 has no ballot box seals, so its event carries no seal policy.
    if super::product::is_ovcs().map_err(|failure| anyhow!(failure.message))? {
        event["election_event"]["presentation"]["ballot_box_seal_policy"] = json!("do-not-seal");
    }
    let mut grace = main.clone();
    grace["id"] = json!(py::uuid4());
    set_name(&mut main, "E2E main election");
    main["external_id"] = json!(format!("e2e-main-{tag}"));
    main["num_allowed_revotes"] = json!(MAIN_ALLOWED_VOTES);
    main["presentation"]["grace_period_policy"] = json!("no-grace-period");
    main["presentation"]["grace_period_secs"] = json!(0);
    set_name(&mut grace, "E2E grace election");
    grace["external_id"] = Json::Null;
    grace["num_allowed_revotes"] = json!(MAIN_ALLOWED_VOTES);
    grace["presentation"]["grace_period_policy"] = json!("grace-period-without-alert");
    grace["presentation"]["grace_period_secs"] = json!(GRACE_PERIOD_SECONDS);
    let election = |key: &str| if key == "main" { &main } else { &grace };
    let (mut areas, mut contests, mut candidates, mut links) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for spec in area_specs {
        let mut area = template_area.clone();
        area["id"] = json!(py::uuid4());
        area["name"] = json!(spec.name);
        let mut contest = template_contest.clone();
        contest["id"] = json!(py::uuid4());
        contest["election_id"] = election(spec.election)["id"].clone();
        contest["min_votes"] = json!(1);
        contest["max_votes"] = json!(1);
        contest["winning_candidates_num"] = json!(1);
        set_name(&mut contest, spec.contest);
        for name in spec.candidates {
            let mut candidate = template_candidate.clone();
            candidate["id"] = json!(py::uuid4());
            candidate["contest_id"] = contest["id"].clone();
            set_name(&mut candidate, name);
            candidates.push(candidate);
        }
        links.push(json!({"id": py::uuid4(), "area_id": area["id"], "contest_id": contest["id"]}));
        areas.push(area);
        contests.push(contest);
    }
    let mut used: Vec<&str> = Vec::new();
    for spec in area_specs {
        if !used.contains(&spec.election) {
            used.push(spec.election);
        }
    }
    let elections: Vec<Json> = used.iter().map(|key| election(key).clone()).collect();
    let (election_count, contest_count, candidate_count) =
        (elections.len(), contests.len(), candidates.len());
    event["elections"] = Json::Array(elections);
    event["areas"] = Json::Array(areas);
    event["contests"] = Json::Array(contests);
    event["candidates"] = Json::Array(candidates);
    event["area_contests"] = Json::Array(links);
    let mut items: Vec<(&str, Option<usize>)> = vec![("election_event", None)];
    items.extend((0..election_count).map(|i| ("elections", Some(i))));
    items.extend((0..contest_count).map(|i| ("contests", Some(i))));
    items.extend((0..candidate_count).map(|i| ("candidates", Some(i))));
    prepare(&mut event, &items, voting_portal_url)?;
    Ok(event)
}

/// Voters per area key, e.g. `[("A", 4)]` -> `(e2e-<tag>-a1, A)` .. `(e2e-<tag>-a4, A)`.
pub fn census(tag: &str, counts: &[(&str, usize)]) -> Vec<(String, String)> {
    counts
        .iter()
        .flat_map(|(key, count)| {
            (1..=*count).map(move |index| {
                (
                    format!("e2e-{tag}-{}{index}", key.to_lowercase()),
                    (*key).to_string(),
                )
            })
        })
        .collect()
}

/// Writes the journeys census: each voter's area and that area's
/// `authorized-election-ids` value.
///
/// # Errors
/// When an area is unknown or the file cannot be written.
pub fn write_census(
    path: &Path,
    voters: &[(String, String)],
    authorization: &[(&str, String)],
) -> Result<()> {
    let rows = voters
        .iter()
        .map(|(username, key)| {
            let area = area(key).ok_or_else(|| anyhow!("KeyError: '{key}'"))?;
            let authorized = authorization
                .iter()
                .find(|(known, _)| known == key)
                .map(|(_, value)| value.clone())
                .ok_or_else(|| anyhow!("KeyError: '{key}'"))?;
            Ok((username.clone(), area.name.to_string(), authorized))
        })
        .collect::<Result<Vec<_>>>()?;
    write_rows(path, &rows, None)
}

/// Writes the council census `step-cli step import-voters` takes: `count`
/// voters of the council district authorized for `election_external_id`
/// (several ids joined by `|`). Returns their usernames.
///
/// # Errors
/// When the file cannot be written.
pub fn write_council_census(
    path: &Path,
    tag: &str,
    count: usize,
    election_external_id: &str,
) -> Result<Vec<String>> {
    let usernames: Vec<String> = (1..=count)
        .map(|index| format!("e2e-{tag}-a{index}"))
        .collect();
    let rows: Vec<(String, String, String)> = usernames
        .iter()
        .map(|name| {
            (
                name.clone(),
                AREA_NAME.to_string(),
                election_external_id.to_string(),
            )
        })
        .collect();
    write_rows(path, &rows, None)?;
    Ok(usernames)
}

/// Writes census rows of `(username, area name, authorized election ids)`.
///
/// # Errors
/// When the file cannot be written.
pub fn write_rows(
    path: &Path,
    rows: &[(String, String, String)],
    weights: Option<&[String]>,
) -> Result<()> {
    let mut writer = csv::WriterBuilder::new()
        .terminator(csv::Terminator::CRLF)
        .from_path(path)?;
    let mut header = vec![
        "username",
        "area_name",
        "email",
        "email_verified",
        "password",
        "authorized-election-ids",
    ];
    if weights.is_some() {
        header.push("vote-weight");
    }
    writer.write_record(&header)?;
    for (index, (username, area, authorized)) in rows.iter().enumerate() {
        let email = format!("{username}@example.invalid");
        let mut record = vec![
            username.as_str(),
            area.as_str(),
            email.as_str(),
            "true",
            username.as_str(),
            authorized.as_str(),
        ];
        if let Some(weights) = weights {
            record.push(weights.get(index).map_or("", String::as_str));
        }
        writer.write_record(&record)?;
    }
    writer.flush()?;
    Ok(())
}

/// PBKDF2 rounds of [`write_prehashed_rows`]' passwords. One, so a census of 100,000
/// voters hashes in about a second, where the import's own 27,500 rounds per voter take
/// hours in a debug build. Keycloak checks a password with the rounds stored beside it.
pub const PREHASHED_ITERATIONS: u32 = 1;

/// [`write_rows`] with each voter's password, their username, already hashed as
/// Keycloak stores it: PBKDF2-SHA256 over a random salt, both base64.
///
/// # Errors
/// When the file cannot be written.
pub fn write_prehashed_rows(path: &Path, rows: &[(String, String, String)]) -> Result<()> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use rand::RngCore as _;
    let rounds = std::num::NonZeroU32::new(PREHASHED_ITERATIONS)
        .ok_or_else(|| anyhow!("PBKDF2 needs at least one round"))?;
    let rounds_text = PREHASHED_ITERATIONS.to_string();
    let mut writer = csv::WriterBuilder::new()
        .terminator(csv::Terminator::CRLF)
        .from_path(path)?;
    writer.write_record([
        "username",
        "area_name",
        "email",
        "email_verified",
        "password_salt",
        "hashed_password",
        "num_of_iterations",
        "authorized-election-ids",
    ])?;
    let mut random = rand::thread_rng();
    for (username, area, authorized) in rows {
        let mut salt = [0u8; 32];
        random.fill_bytes(&mut salt);
        let mut hash = [0u8; 32];
        ring::pbkdf2::derive(
            ring::pbkdf2::PBKDF2_HMAC_SHA256,
            rounds,
            &salt,
            username.as_bytes(),
            &mut hash,
        );
        let email = format!("{username}@example.invalid");
        writer.write_record([
            username.as_str(),
            area.as_str(),
            email.as_str(),
            "true",
            STANDARD.encode(salt).as_str(),
            STANDARD.encode(hash).as_str(),
            rounds_text.as_str(),
            authorized.as_str(),
        ])?;
    }
    writer.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prehashed_rows_hold_each_username_as_its_password() {
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("census.csv");
        let rows = vec![
            (
                "e2e-t-a0".to_string(),
                "E2E area A".to_string(),
                "e1".to_string(),
            ),
            (
                "e2e-t-b0".to_string(),
                "E2E area B".to_string(),
                "e1".to_string(),
            ),
        ];
        write_prehashed_rows(&path, &rows).expect("written");
        let mut reader = csv::Reader::from_path(&path).expect("readable");
        let header: Vec<String> = reader
            .headers()
            .expect("header")
            .iter()
            .map(str::to_string)
            .collect();
        assert!(!header.contains(&"password".to_string()));
        let column = |name: &str| header.iter().position(|h| h == name).expect(name);
        let records: Vec<csv::StringRecord> = reader.records().map(|r| r.expect("row")).collect();
        assert_eq!(records.len(), 2);
        let mut salts = Vec::new();
        for (record, (username, area, _)) in records.iter().zip(&rows) {
            assert_eq!(&record[column("username")], username);
            assert_eq!(&record[column("area_name")], area);
            assert_eq!(&record[column("num_of_iterations")], "1");
            let salt = STANDARD
                .decode(&record[column("password_salt")])
                .expect("salt");
            let hash = STANDARD
                .decode(&record[column("hashed_password")])
                .expect("hash");
            let rounds = std::num::NonZeroU32::new(PREHASHED_ITERATIONS).expect("rounds");
            let verify = |password: &str| {
                ring::pbkdf2::verify(
                    ring::pbkdf2::PBKDF2_HMAC_SHA256,
                    rounds,
                    &salt,
                    password.as_bytes(),
                    &hash,
                )
            };
            assert!(verify(username).is_ok());
            assert!(verify("not-the-username").is_err());
            salts.push(salt);
        }
        assert_ne!(salts[0], salts[1], "every voter gets its own salt");
    }

    #[test]
    fn council_event_has_three_named_candidates_in_the_contest() {
        let document = council_event("http://voting-portal.invalid/", "abc").expect("fixture");
        let names: Vec<_> = document["candidates"]
            .as_array()
            .expect("list")
            .iter()
            .filter_map(display_name)
            .collect();
        assert_eq!(names, ["Alice", "Bob", "Carol"]);
        assert_eq!(
            document["candidates"][1]["contest_id"],
            document["contests"][0]["id"]
        );
        assert_eq!(
            display_name(&document["contests"][0]),
            Some("Council seats")
        );
        assert_eq!(document["elections"][0]["external_id"], "council-abc");
        assert_eq!(document["contests"][0]["annotations"], json!({}));
        let portal = document["keycloak_event_realm"]["clients"]
            .as_array()
            .expect("clients")
            .iter()
            .find(|c| c["clientId"] == "voting-portal")
            .expect("portal");
        assert_eq!(
            portal["redirectUris"],
            json!(["http://voting-portal.invalid/*"])
        );
    }

    #[test]
    fn census_rows_match_the_python_csv() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("census.csv");
        let names = write_council_census(&path, "t", 2, "council-t").expect("census");
        assert_eq!(names, ["e2e-t-a1", "e2e-t-a2"]);
        let text = std::fs::read_to_string(&path).expect("read");
        assert_eq!(
            text,
            "username,area_name,email,email_verified,password,authorized-election-ids\r\n\
             e2e-t-a1,Council district,e2e-t-a1@example.invalid,true,e2e-t-a1,council-t\r\n\
             e2e-t-a2,Council district,e2e-t-a2@example.invalid,true,e2e-t-a2,council-t\r\n"
        );
    }

    // Ported from CouncilFixtureTests and SeveralElectionsTests in scripts/e2e/test_robot.py.

    /// The census as `csv.DictReader` reads it: one map per row.
    fn census_records(path: &Path) -> Vec<std::collections::BTreeMap<String, String>> {
        let mut reader = csv::Reader::from_path(path).expect("census");
        let header = reader.headers().expect("header").clone();
        reader
            .records()
            .map(|record| {
                let record = record.expect("record");
                header
                    .iter()
                    .zip(record.iter())
                    .map(|(key, value)| (key.to_string(), value.to_string()))
                    .collect()
            })
            .collect()
    }

    fn only(document: &Json, key: &str) -> Json {
        let items = document[key].as_array().expect("list");
        assert_eq!(items.len(), 1, "{key}");
        items[0].clone()
    }

    #[test]
    fn candidate_area_and_contest_links() {
        let document = council_event("http://localhost:3000", "sample").expect("fixture");
        let election = only(&document, "elections");
        let contest = only(&document, "contests");
        let area = only(&document, "areas");
        let link = only(&document, "area_contests");
        assert_eq!(contest["election_id"], election["id"]);
        assert_eq!(
            (&link["area_id"], &link["contest_id"]),
            (&area["id"], &contest["id"])
        );
        assert_eq!(area["name"], AREA_NAME);
        let candidates = document["candidates"].as_array().expect("candidates");
        let names: Vec<_> = candidates.iter().map(display_name).collect();
        assert_eq!(names, [Some("Alice"), Some("Bob"), Some("Carol")]);
        let ids: std::collections::BTreeSet<String> = candidates
            .iter()
            .map(|candidate| candidate["id"].to_string())
            .collect();
        assert_eq!(ids.len(), 3);
        let contests: std::collections::BTreeSet<String> = candidates
            .iter()
            .map(|candidate| candidate["contest_id"].to_string())
            .collect();
        assert_eq!(contests, [contest["id"].to_string()].into());
    }

    #[test]
    fn census_enrolls_each_identity_once() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("voters.csv");
        let users = write_council_census(&path, "sample", 1000, "council-sample").expect("census");
        let records = census_records(&path);
        assert_eq!(
            users
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            1000
        );
        assert_eq!(
            records
                .iter()
                .map(|record| record["username"].clone())
                .collect::<Vec<_>>(),
            users
        );
        for record in &records {
            assert_eq!(record["area_name"], AREA_NAME);
            assert_eq!(record["authorized-election-ids"], "council-sample");
        }
    }

    #[test]
    fn the_census_authorizes_every_election() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("census.csv");
        write_council_census(&path, "pair", 1, "council-a|council-b").expect("census");
        let records = census_records(&path);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["authorized-election-ids"], "council-a|council-b");
    }

    // Ported from FixtureFormsTests in test_battery_election.py.

    /// The checkout's own product, as Python read `scripts/e2e/product` by absolute path.
    fn checkout_product() -> std::ffi::OsString {
        std::env::var_os(super::super::product::VARIABLE).unwrap_or_else(|| {
            std::fs::read_to_string(repository_root().join("scripts/e2e/product"))
                .expect("scripts/e2e/product")
                .trim()
                .into()
        })
    }

    #[test]
    fn robot_uses_one_council_and_journeys_keep_their_elections() {
        let product = checkout_product();
        let env = [("STEP_E2E_PRODUCT", product.as_os_str())];
        if !crate::test_support::in_child(
            module_path!(),
            "robot_uses_one_council_and_journeys_keep_their_elections",
            &env,
        ) {
            return;
        }
        let names = |document: &Json, key: &str| -> Vec<String> {
            document[key]
                .as_array()
                .expect("list")
                .iter()
                .map(|item| item["name"].as_str().expect("name").to_string())
                .collect()
        };
        let council = council_event("http://localhost:3000", "t").expect("fixture");
        let elections: Vec<_> = council["elections"]
            .as_array()
            .expect("elections")
            .iter()
            .map(display_name)
            .collect();
        assert_eq!(elections, [Some("City council")]);
        assert_eq!(names(&council, "areas"), [AREA_NAME]);
        let journeys =
            election_event("http://localhost:3000", "t", &[area("A").expect("A")]).expect("event");
        assert_eq!(names(&journeys, "areas"), ["E2E area A"]);
        let standard = election_event("http://localhost:3000", "t", &AREAS).expect("event");
        assert_eq!(
            standard["elections"].as_array().expect("elections").len(),
            2
        );
        assert_eq!(
            standard["areas"].as_array().expect("areas").len(),
            AREAS.len()
        );
    }

    /// The journeys event's seal policy on the product `STEP_E2E_PRODUCT` names.
    fn seal_policy() -> Json {
        let event = election_event("http://localhost:3000", "t", &AREAS).expect("event");
        event["election_event"]["presentation"]
            .get("ballot_box_seal_policy")
            .cloned()
            .unwrap_or(Json::Null)
    }

    /// test_only_the_ovcs_journeys_event_says_it_does_not_seal, on OVCS.
    #[test]
    fn only_the_ovcs_journeys_event_says_it_does_not_seal() {
        let env = [("STEP_E2E_PRODUCT", std::ffi::OsStr::new("ovcs"))];
        if !crate::test_support::in_child(
            module_path!(),
            "only_the_ovcs_journeys_event_says_it_does_not_seal",
            &env,
        ) {
            return;
        }
        assert_eq!(seal_policy(), json!("do-not-seal"));
    }

    /// test_only_the_ovcs_journeys_event_says_it_does_not_seal, on release 10.1, which
    /// has no ballot box seals.
    #[test]
    fn the_release_journeys_event_carries_no_seal_policy() {
        let env = [("STEP_E2E_PRODUCT", std::ffi::OsStr::new("release-10.1"))];
        if !crate::test_support::in_child(
            module_path!(),
            "the_release_journeys_event_carries_no_seal_policy",
            &env,
        ) {
            return;
        }
        assert_eq!(seal_policy(), Json::Null);
    }

    #[test]
    fn both_census_forms_write_the_platform_columns() {
        let directory = tempfile::tempdir().expect("tempdir");
        let council = directory.path().join("council.csv");
        let names = write_council_census(&council, "t", 2, "council-t").expect("census");
        let journeys = directory.path().join("journeys.csv");
        let voters = census("t", &[("B", 1)]);
        write_census(&journeys, &voters, &[("B", "main".to_string())]).expect("census");
        assert_eq!(names, ["e2e-t-a1", "e2e-t-a2"]);
        let areas: std::collections::BTreeSet<String> = census_records(&council)
            .into_iter()
            .map(|record| record["area_name"].clone())
            .collect();
        assert_eq!(areas, [AREA_NAME.to_string()].into());
        let rows: Vec<(String, String, String)> = census_records(&journeys)
            .into_iter()
            .map(|record| {
                (
                    record["username"].clone(),
                    record["area_name"].clone(),
                    record["authorized-election-ids"].clone(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [(
                "e2e-t-b1".to_string(),
                "E2E area B".to_string(),
                "main".to_string()
            )]
        );
    }
}
