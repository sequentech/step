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

pub(super) const EVENTS: &str =
    include_str!("../../../../scripts/e2e/robot/battery/event/configured-events.json");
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
    Contest,
    #[serde(rename = "self")]
    Remapped,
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
fn named<'a>(rows: &'a Value, name: &str) -> Result<&'a Value> {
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
    Ok(doc)
}

struct Snapshot {
    stored: Value,
    style: Value,
}
fn needs_ceremony(overlay: &Value) -> bool {
    overlay.pointer("/event/presentation/ceremonies_policy") == Some(&json!("manual-ceremonies"))
}
fn prepare(overlay: &Value, stage: &mut usize) -> Result<Snapshot> {
    let mut driver = Driver::new(1)?;
    let doc = document(&driver.tag, overlay)?;
    driver.import(&doc)?;
    *stage = 1;
    if needs_ceremony(overlay) {
        driver.ceremony()?;
    }
    *stage = 2;
    let style = {
        driver.step(&["publish", "--election-event-id", &driver.event])?;
        let style = revote::published_style(&driver)?;
        ensure!(
            style["election_id"] == driver.election,
            "Wrong published election"
        );
        style
    };
    *stage = 3;
    let stored=driver.query(None,"query ($event: uuid!) {
        events: sequent_backend_election_event(where:{id:{_eq:$event}}){
            id annotations audit_election_event_id description encryption_protocol external_id is_audit labels presentation voting_channels
        }
        candidates: sequent_backend_candidate(where:{election_event_id:{_eq:$event}}){
            id contest_id presentation annotations description external_id image_document_id is_public labels type
        }
        contests: sequent_backend_contest(where:{election_event_id:{_eq:$event}}){
            id presentation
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
        let row = match self.owner.as_str() {
            "contest" => one(&stored["contests"])?,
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
            Kind::Equal => ensure!(
                actual.as_ref() == Some(&self.value),
                "Value differs or is missing"
            ),
            Kind::Absent => ensure!(actual.is_none_or(|v| v.is_null()), "Expected no value"),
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
        "Complete the trustee ceremony if required",
        "Publish and read the ballot style",
        "Read stored event, contest and candidates",
    ]
    .map(String::from);
    let all_titles = titles.into_iter().chain(
        case.checks
            .iter()
            .map(|check| format!("Check {}: {}", check.owner, check.path)),
    );
    let suite = format!("scripts/e2e/robot/battery/event/{}.robot", case.suite);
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
    let events: Value = serde_json::from_str(EVENTS)?;
    let cases: Vec<Case> = serde_json::from_str(CASES)?;
    ensure!(
        !cases.is_empty()
            && cases
                .iter()
                .all(|c| !c.checks.is_empty() && events.get(&c.event).is_some()),
        "Incomplete contracts"
    );
    let mut passed = 0;
    for (key, overlay) in events.as_object().context("Invalid configured events")? {
        let group: Vec<_> = cases.iter().filter(|case| &case.event == key).collect();
        if group.is_empty() {
            continue;
        }
        for case in &group {
            report(root, case, 0, "running")?;
        }
        let mut stage = 0;
        let snapshot = prepare(overlay, &mut stage);
        for case in group {
            let status = match &snapshot {
                Err(_) => "failed",
                Ok(snapshot) => {
                    let ok = case.checks.iter().enumerate().all(|(index, assertion)| {
                        stage = 4 + index;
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
    if passed != cases.len() {
        bail!("Only {passed} of {} event contracts passed", cases.len())
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contracts_preserve_all_source_titles() {
        let events: Value = serde_json::from_str(EVENTS).unwrap();
        let cases: Vec<Case> = serde_json::from_str(CASES).unwrap();
        assert_eq!(cases.len(), 113);
        for suite in ["event-presentation-details", "event-record", "candidates"] {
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
            if !cases.iter().any(|c| &c.event == key) {
                continue;
            }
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
    fn ovcs_contracts_route_manual_events_and_publish_individual_failures() {
        let events: Value = serde_json::from_str(EVENTS).unwrap();
        let cases: Vec<Case> = serde_json::from_str(CASES).unwrap();
        let mut ids = std::collections::HashSet::new();
        let root = tempfile::tempdir().unwrap();
        for case in cases {
            assert!(ids.insert(case.id.clone()));
            assert_eq!(needs_ceremony(&events[&case.event]), case.event == "A");
            report(root.path(), &case, 4, "failed").unwrap();
            let run: Value = serde_json::from_slice(
                &fs::read(root.path().join(&case.id).join("run.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(run["steps"][4]["status"], "failed");
            assert_eq!(run["source"]["case"], case.title);
        }
    }
}
