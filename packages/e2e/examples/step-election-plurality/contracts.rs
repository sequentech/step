// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Import each synthetic event once. Compare stored and published values
//! independently against authored expectations; do not infer UI behavior.
use crate::{array, fixture, one, revote, text, Driver};
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{env, fs, path::Path};
use tempfile::NamedTempFile;

const CONTROLS: &str = include_str!("storage-controls.json");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Control {
    overlay: Value,
    case: Case,
}

pub(super) const EVENTS: &str =
    include_str!("../../../../scripts/e2e/robot/battery/event/configured-events.json");
const ELECTIONS: &str =
    include_str!("../../../../scripts/e2e/robot/battery/election/stack-events.json");
const ELECTION_CASES: &str = include_str!("election-contracts.json");
const CASES: &str = include_str!("contracts.json");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    suite: String,
    title: String,
    event: String,
    checks: Vec<Assertion>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Assertion {
    owner: String,
    path: String,
    value: Value,
    #[serde(default)]
    kind: Kind,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "lowercase")]
enum Kind {
    #[default]
    Equal,
    Absent,
    Missing,
    Members,
    Contest,
    #[serde(rename = "self")]
    Remapped,
    Reference,
}

pub(super) fn english(row: &Value) -> Option<&str> {
    [
        row.get("name"),
        row.pointer("/name_i18n/en"),
        row.pointer("/presentation/i18n/en/name"),
    ]
    .into_iter()
    .flatten()
    .filter_map(Value::as_str)
    .find(|v| !v.is_empty())
}
pub(super) fn named<'a>(rows: &'a Value, name: &str) -> Result<&'a Value> {
    let mut matches = array(rows)?.iter().filter(|r| english(r) == Some(name));
    let result = matches.next().context("Named item missing")?;
    ensure!(matches.next().is_none(), "Ambiguous name");
    Ok(result)
}

pub(super) fn document(tag: &str, overlay: &Value) -> Result<Value> {
    let mut doc = fixture::document(tag)?;
    doc["contests"][0]["max_votes"] = json!(1);
    doc["contests"][0]["winning_candidates_num"] = json!(1);
    for (owner, settings) in overlay.as_object().context("Missing event fixture")? {
        let row = match owner.as_str() {
            "publish" | "slates" => continue,
            "area" => &mut doc["areas"][0],
            "contest" => &mut doc["contests"][0],
            "event" => &mut doc["election_event"],
            "election" => &mut doc["elections"][0],
            _ => {
                let name = owner.strip_prefix("candidate ").context("Invalid owner")?;
                let index = array(&doc["candidates"])?
                    .iter()
                    .position(|c| english(c) == Some(name))
                    .context("Missing candidate")?;
                &mut doc["candidates"][index]
            }
        };
        // Each configured top-level value replaces its field, never deep merges.
        for (path, value) in settings.as_object().context("Missing assignments")? {
            let mut slot = &mut *row;
            for field in path.split('.') {
                slot = slot
                    .as_object_mut()
                    .context("Missing fixture object")?
                    .entry(field)
                    .or_insert(json!({}));
            }
            *slot = value.clone();
        }
    }
    if let Some(template) = overlay["slates"].as_str() {
        let mut slate = template.replace("{contest}", text(&doc["contests"][0]["id"])?);
        for name in fixture::CANDIDATES {
            slate = slate.replace(
                &format!("{{{name}}}"),
                text(&named(&doc["candidates"], name)?["id"])?,
            );
        }
        serde_json::from_str::<Value>(&slate)?;
        doc["elections"][0]["annotations"]["sequent.slates"] = json!(slate);
    }
    Ok(doc)
}

struct Snapshot {
    stored: Value,
    style: Value,
}
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Store,
    Publish,
    Ceremony,
}
fn mode(key: &str) -> Mode {
    if key.len() == 1 {
        Mode::Publish
    } else if key.starts_with("published-") || key == "contest-south" {
        Mode::Ceremony
    } else {
        Mode::Store
    }
}
fn prepare(key: &str, overlay: &Value, stage: &mut usize) -> Result<Snapshot> {
    let mut driver = Driver::new(1)?;
    let mut doc = document(&driver.tag, overlay)?;
    if key == "stored-omitted-label" {
        doc["election_event"]
            .as_object_mut()
            .context("Missing event")?
            .remove("permission_label");
    }
    driver.import(&doc)?;
    *stage = 1;
    let style = if mode(key) == Mode::Store {
        Value::Null
    } else {
        if mode(key) == Mode::Ceremony {
            driver.ceremony()?;
        }
        driver.step(&["publish", "--election-event-id", &driver.event])?;
        let style = revote::published_style(&driver)?;
        ensure!(
            style["election_id"] == driver.election,
            "Wrong published election"
        );
        style
    };
    *stage = 2;
    let stored=driver.query(None,"query ($event: uuid!) {
        events: sequent_backend_election_event(where:{id:{_eq:$event}}){
            id permission_label annotations audit_election_event_id description encryption_protocol external_id is_audit labels presentation voting_channels
        }
        candidates: sequent_backend_candidate(where:{election_event_id:{_eq:$event}}){
            id contest_id presentation annotations description external_id image_document_id is_public labels type
        }
        contests: sequent_backend_contest(where:{election_event_id:{_eq:$event}}){
            id presentation labels conditions image_document_id is_active tally_configuration voting_type is_encrypted annotations
        }
        elections: sequent_backend_election(where:{election_event_id:{_eq:$event}}){
            id keys_ceremony_id presentation labels annotations eml permission_label description image_document_id external_id
            is_consolidated_ballot_encoding spoil_ballot_option is_kiosk receipts voting_channels status
        }
    }",json!({"event":driver.event}))?;
    ensure!(
        one(&stored["events"])?["id"] == driver.event,
        "Wrong stored event"
    );
    driver.scratch.close()?;
    Ok(Snapshot { stored, style })
}

// Walk dotted fields, array indices and explicit candidate names. Decode a
// string only when traversing into it; an asserted JSON string stays a string.
fn read(row: &Value, path: &str) -> Result<Option<Value>> {
    let mut value = row.clone();
    for part in path.split('.') {
        if let Some(encoded) = value.as_str() {
            value = serde_json::from_str(encoded)?;
        }
        if let Some(name) = part
            .strip_prefix("candidates[")
            .and_then(|s| s.strip_suffix(']'))
        {
            value = named(&value["candidates"], name)?.clone();
            continue;
        }
        let child = if value.is_array() {
            value.get(part.parse::<usize>()?)
        } else {
            value.get(part)
        };
        let Some(next) = child else {
            return Ok(None);
        };
        value = next.clone();
    }
    Ok(Some(value))
}

impl Assertion {
    fn verify(&self, snapshot: &Snapshot) -> Result<()> {
        let Snapshot { stored, style } = snapshot;
        let config;
        let row = match self.owner.as_str() {
            "contest" => one(&stored["contests"])?,
            "election" => one(&stored["elections"])?,
            "stored-slates" => {
                let stored_config: Value = serde_json::from_str(text(
                    &one(&stored["elections"])?["annotations"]["sequent.slates"],
                )?)?;
                let ids = array(&stored_config["slates"])?
                    .iter()
                    .map(|r| text(&r["id"]))
                    .collect::<Result<Vec<_>>>()?;
                ensure!(json!(ids) == self.value, "Wrong stored slate order");
                return Ok(());
            }
            owner if owner.starts_with("slate ") => {
                config = serde_json::from_str::<Value>(text(
                    &style["election_annotations"]["sequent.slates"],
                )?)?;
                if owner == "slate configuration" {
                    &config
                } else {
                    let id = owner.strip_prefix("slate ").unwrap();
                    let mut selected = array(&config["slates"])?
                        .iter()
                        .filter(|row| row["id"] == id);
                    let item = selected.next().context("Missing published slate")?;
                    ensure!(selected.next().is_none(), "Duplicate published slate");
                    item
                }
            }
            "event" => one(&stored["events"])?,
            "style" => style,
            owner => named(
                &stored["candidates"],
                owner
                    .strip_prefix("candidate ")
                    .context("Invalid assertion owner")?,
            )?,
        };
        let actual = read(row, &self.path)?;
        match self.kind {
            Kind::Missing => ensure!(actual.is_none(), "Expected omitted field, not null"),
            Kind::Members => {
                let contest = text(&one(&stored["contests"])?["id"])?;
                let ids = array(&self.value)?
                    .iter()
                    .map(|name| text(&named(&stored["candidates"], text(name)?)?["id"]))
                    .collect::<Result<Vec<_>>>()?;
                ensure!(
                    actual == Some(json!({(contest):ids})),
                    "Incorrect imported slate members or order"
                );
            }
            Kind::Equal => ensure!(
                actual.as_ref() == Some(&self.value),
                "Value differs or is missing"
            ),
            Kind::Absent => ensure!(actual.is_none_or(|v| v.is_null()), "Expected no value"),
            Kind::Reference => {
                let reference = actual.context("Missing ceremony reference")?;
                ensure!(
                    reference != self.value
                        && reference == row["annotations"]["ceremony-reference"]
                        && uuid::Uuid::parse_str(text(&reference)?)?.get_version_num() == 4,
                    "Expected one fresh v4 ceremony reference"
                );
            }
            Kind::Remapped => {
                let id = text(&row["id"])?;
                ensure!(
                    id != "bdb79900-a46f-4539-8eb6-09c428b5e9c9" && actual == Some(json!(id)),
                    "Audit link not remapped"
                );
            }
            Kind::Contest => {
                let contest = named(&stored["contests"], text(&self.value)?)?;
                let id = text(&contest["id"])?;
                ensure!(actual == Some(json!(id)), "Wrong stored contest");
                let published = one(&style["contests"])?;
                ensure!(published["id"] == id, "Wrong published contest");
                named(
                    &published["candidates"],
                    english(row).context("Missing candidate")?,
                )?;
            }
        }
        Ok(())
    }
}

fn report(root: &Path, case: &Case, stage: usize, state: &str) -> Result<()> {
    let titles = [
        "Import the event and its synthetic census",
        match mode(&case.event) {
            Mode::Publish => "Publish and read the ballot style",
            Mode::Ceremony => "Complete the automatic ceremony and publish",
            Mode::Store => "Check the imported election and contest roster",
        },
        "Read stored event, election, contests and candidates",
    ]
    .map(String::from);
    let all_titles = titles.into_iter().chain(
        case.checks
            .iter()
            .map(|check| format!("Check {}: {}", check.owner, check.path)),
    );
    let suite = format!(
        "scripts/e2e/robot/battery/{}/{}.robot",
        if case.event.len() == 1 || case.suite == "event-policies-in-service" {
            "event"
        } else {
            "election"
        },
        case.suite
    );
    write_record(
        root,
        &case.id,
        &case.title,
        &suite,
        all_titles,
        stage,
        state,
    )
}

pub(super) fn write_record(
    root: &Path,
    id: &str,
    title: &str,
    suite: &str,
    titles: impl IntoIterator<Item = String>,
    stage: usize,
    state: &str,
) -> Result<()> {
    ensure!(
        id.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !id.is_empty(),
        "Invalid case id"
    );
    let dir = root.join(id);
    fs::create_dir_all(&dir)?;
    let steps: Vec<_> = titles
        .into_iter()
        .enumerate()
        .map(|(index, title)| {
            let status = if index < stage {
                "passed"
            } else if index == stage {
                state
            } else {
                "pending"
            };
            json!({"title":title,"status":status})
        })
        .collect();
    let mut run = json!({"schemaVersion":1,"caseId":id,"title":title,"status":state,"source":{"suite":suite,"case":title},"steps":steps,"artifacts":[]});
    if let Ok(sha) = env::var("STEP_E2E_BUILD_SHA") {
        if sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            run["buildSha"] = json!(sha);
        }
    }
    let output = NamedTempFile::new_in(&dir)?;
    serde_json::to_writer(&output, &run)?;
    output.persist(dir.join("run.json"))?;
    Ok(())
}

pub fn run(root: &Path) -> Result<()> {
    let mut events: Value = serde_json::from_str(EVENTS)?;
    events
        .as_object_mut()
        .context("Missing events")?
        .extend(serde_json::from_str::<serde_json::Map<String, Value>>(
            ELECTIONS,
        )?);
    let mut cases: Vec<Case> = serde_json::from_str(CASES)?;
    cases.extend(serde_json::from_str::<Vec<Case>>(ELECTION_CASES)?);
    for control in serde_json::from_str::<Vec<Control>>(CONTROLS)? {
        ensure!(
            events.get(&control.case.event).is_none(),
            "Duplicate fixture name"
        );
        events[&control.case.event] = control.overlay;
        cases.push(control.case);
    }
    let mut passed = 0;
    for (key, overlay) in events.as_object().context("Invalid configured events")? {
        let group: Vec<_> = cases.iter().filter(|case| &case.event == key).collect();
        for case in &group {
            report(root, case, 0, "running")?;
        }
        let mut stage = 0;
        let snapshot = prepare(key, overlay, &mut stage);
        for case in group {
            let status = match &snapshot {
                Err(_) => "failed",
                Ok(snapshot) => {
                    let ok = case.checks.iter().enumerate().all(|(index, assertion)| {
                        stage = 3 + index;
                        assertion.verify(snapshot).is_ok()
                    });
                    if ok {
                        passed += 1;
                        "passed"
                    } else {
                        "failed"
                    }
                }
            };
            report(root, case, stage, status)?;
            if status == "failed" {
                eprintln!("{}: step {} failed", case.id, stage + 1);
            }
        }
    }
    let channels = crate::channels::run(root);
    let authoring = crate::authoring::run(root);
    if passed != cases.len() {
        bail!("Only {passed} of {} event contracts passed", cases.len())
    }
    channels?;
    authoring
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contracts_preserve_all_source_titles() {
        let events: Value = serde_json::from_str(EVENTS).unwrap();
        let cases: Vec<Case> = serde_json::from_str(CASES).unwrap();
        assert_eq!(cases.len(), 160);
        for suite in [
            "event-settings-from-newer-versions",
            "event-presentation-policies",
            "event-presentation-details",
            "event-record",
            "candidates",
        ] {
            let source = fs::read_to_string(format!(
                "{}/../../scripts/e2e/robot/battery/event/{suite}.robot",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap();
            let titles = source
                .split_once("*** Test Cases ***")
                .unwrap()
                .1
                .lines()
                .filter(|s| !s.is_empty() && !s.starts_with(char::is_whitespace))
                .map(|s| s.split("    ").next().unwrap());
            assert!(
                titles.eq(cases
                    .iter()
                    .filter(|c| c.suite == suite)
                    .map(|c| c.title.as_str())),
                "{suite}"
            );
        }
        for case in cases {
            assert!(!case.checks.is_empty());
            assert!(case
                .id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'));
            assert!(events.get(case.event).is_some());
        }
    }
    #[test]
    fn stored_expectations_match_authored_top_level_overlays() {
        let events: Value = serde_json::from_str(EVENTS).unwrap();
        let cases: Vec<Case> = serde_json::from_str(CASES).unwrap();
        for (key, overlay) in events.as_object().unwrap() {
            let doc = document("contract", overlay).unwrap();
            let fixture = Snapshot {
                stored: json!({"events":[doc["election_event"]],"candidates":doc["candidates"],"elections":doc["elections"]}),
                style: Value::Null,
            };
            for case in cases.iter().filter(|case| &case.event == key) {
                for check in &case.checks {
                    // This field is intentionally dropped or remapped only at import.
                    if check.path == "audit_election_event_id" {
                        assert!(check.verify(&fixture).is_err());
                        continue;
                    }
                    if check.owner != "style" && matches!(check.kind, Kind::Equal | Kind::Absent) {
                        assert!(check.verify(&fixture).is_ok(), "{} {}", case.id, check.path);
                    }
                }
            }
        }
    }
    #[test]
    fn persistence_controls_use_original_titles_and_require_a_new_uuid() {
        let controls: Vec<Control> = serde_json::from_str(CONTROLS).unwrap();
        assert_eq!(controls.len(), 5);
        for control in controls {
            let case = control.case;
            let folder = if case.suite == "event-policies-in-service" {
                "event"
            } else {
                "election"
            };
            let path = format!(
                "{}/../../scripts/e2e/robot/battery/{folder}/{}.robot",
                env!("CARGO_MANIFEST_DIR"),
                case.suite
            );
            assert!(fs::read_to_string(path)
                .unwrap()
                .lines()
                .any(|line| line == case.title));
            let doc = document("stored", &control.overlay).unwrap();
            let mut snapshot = Snapshot {
                stored: json!({"events":[doc["election_event"]],"contests":doc["contests"],"elections":doc["elections"]}),
                style: Value::Null,
            };
            let check = &case.checks[0];
            if matches!(check.kind, Kind::Reference) {
                assert!(check.verify(&snapshot).is_err());
                let id = uuid::Uuid::new_v4().to_string();
                snapshot.stored["elections"][0]["keys_ceremony_id"] = json!(id);
                assert!(check.verify(&snapshot).is_err());
                snapshot.stored["elections"][0]["annotations"]["ceremony-reference"] = json!(id);
            }
            if case.id == "stored-empty-label" {
                assert!(check.verify(&snapshot).is_err());
                snapshot.stored["events"][0]["permission_label"] = Value::Null;
            }
            check.verify(&snapshot).unwrap();
        }
    }
    #[test]
    fn named_item_preserves_missing_versus_null() {
        let row = json!({"candidates":[{"name":"Bob","urls":[{"kind":null}]}]});
        assert_eq!(
            read(&row, "candidates[Bob].urls.0.kind").unwrap(),
            Some(Value::Null)
        );
        assert_eq!(read(&row, "candidates[Bob].urls.0.title").unwrap(), None);
        assert!(read(&row, "candidates[Alice].urls.0.title").is_err());
    }

    #[test]
    fn configured_election_fixtures_and_stored_expectations() {
        let events: Value = serde_json::from_str(ELECTIONS).unwrap();
        let cases: Vec<Case> = serde_json::from_str(ELECTION_CASES).unwrap();
        assert_eq!(cases.len(), 55);
        for case in cases {
            let source = fs::read_to_string(format!(
                "{}/../../scripts/e2e/robot/battery/election/{}.robot",
                env!("CARGO_MANIFEST_DIR"),
                case.suite
            ))
            .unwrap();
            assert!(source.lines().any(|line| line == case.title));
            let doc = document("test", &events[&case.event]).unwrap();
            let fixture = Snapshot {
                stored: json!({"candidates":doc["candidates"],"contests":doc["contests"],"elections":doc["elections"]}),
                style: Value::Null,
            };
            for check in case.checks {
                if matches!(
                    check.owner.as_str(),
                    "contest" | "election" | "stored-slates"
                ) {
                    assert!(
                        check.verify(&fixture).is_ok(),
                        "{}: {}",
                        case.id,
                        check.path
                    );
                }
                if matches!(check.kind, Kind::Members) {
                    let fake = Snapshot {
                        stored: fixture.stored.clone(),
                        style: json!({"election_annotations":doc["elections"][0]["annotations"]}),
                    };
                    check.verify(&fake).unwrap();
                }
            }
        }
    }
}
