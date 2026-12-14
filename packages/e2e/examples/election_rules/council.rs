// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{Context, Result};
use serde_json::{json, Value};

fn named(item: &mut Value, name: &str) -> Result<()> {
    item["annotations"] = json!({});
    for (key, field) in item.as_object_mut().context("Missing record")? {
        if key.ends_with("_document_id") {
            *field = Value::Null;
        }
    }
    for translation in item["presentation"]["i18n"]
        .as_object_mut()
        .context("Missing translations")?
        .values_mut()
    {
        translation["name"] = json!(name);
        if !translation["alias"].is_null() {
            translation["alias"] = json!(name);
        }
    }
    Ok(())
}

pub fn template() -> Result<Value> {
    const FIXTURE: &str = include_str!("../../../voting-load/fixtures/election.json");
    let mut template: Value = serde_json::from_str(FIXTURE)?;
    template
        .as_object_mut()
        .context("Missing election fixture")?
        .retain(|k, _| {
            matches!(
                k.as_str(),
                "election_event"
                    | "elections"
                    | "contests"
                    | "areas"
                    | "area_contests"
                    | "candidates"
            )
        });
    Ok(template)
}

pub fn document(template: &Value, names: &[&str]) -> Result<Value> {
    let mut doc = template.clone();
    named(&mut doc["election_event"], "Council election native")?;
    named(&mut doc["elections"][0], "City council")?;
    doc["elections"][0]["external_id"] = json!("council-native");
    doc["elections"][0]["presentation"]["grace_period_policy"] = json!("no-grace-period");
    doc["elections"][0]["presentation"]["grace_period_secs"] = json!(0);
    doc["areas"][0]["name"] = json!("Council district");
    let contest = &mut doc["contests"][0];
    named(contest, "Council seats")?;
    let contest_id = contest["id"]
        .as_str()
        .context("Missing contest ID")?
        .to_owned();
    let mut candidates = vec![];
    for (i, name) in names.iter().enumerate() {
        let mut candidate = doc["candidates"][0].clone();
        let id = format!("00000000-0000-4000-8000-{:012}", i + 1);
        candidate["id"] = json!(id);
        candidate["contest_id"] = json!(contest_id);
        named(&mut candidate, name)?;
        match *name {
            "Write-in" => candidate["presentation"]["is_write_in"] = json!(true),
            "Spoil" => candidate["presentation"]["is_explicit_invalid"] = json!(true),
            _ => {}
        }
        candidates.push(candidate);
    }
    doc["candidates"] = Value::Array(candidates);
    Ok(doc)
}
