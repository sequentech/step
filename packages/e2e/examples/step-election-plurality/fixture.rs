// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use crate::{array, one, text, PORTAL};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use uuid::Uuid;

pub const CANDIDATES: [&str; 3] = ["Alice", "Bob", "Carol"];
pub const BALLOTS: [&[&str]; 5] = [
    &["Alice", "Bob"],
    &["Alice", "Bob"],
    &["Alice", "Carol"],
    &["Bob"],
    &["Alice"],
];

pub fn channels() -> Value {
    json!({"online":true, "kiosk":false, "telephone":false, "early_voting":false})
}

pub fn rules() -> Value {
    json!({"counting_algorithm":"plurality-at-large","min_votes":1,
           "max_votes":2,"winning_candidates_num":2})
}

fn rename(row: &mut Value, name: &str) -> Result<()> {
    let translations = row["presentation"]["i18n"]
        .as_object_mut()
        .context("Expected translations")?;
    translations.entry("en").or_insert(json!({}));
    for language in translations.values_mut() {
        language["name"] = json!(name);
        if !language["alias"].is_null() {
            language["alias"] = json!(name);
        }
    }
    // The template's document links belong to a different event.
    row["annotations"] = json!({});
    for (key, value) in row.as_object_mut().context("Expected object")? {
        if key.ends_with("_document_id") {
            *value = Value::Null;
        }
    }
    Ok(())
}

pub fn document(tag: &str) -> Result<Value> {
    let mut doc: Value = serde_json::from_str(include_str!(
        "../../../../packages/voting-load/fixtures/election.json"
    ))?;
    for key in ["elections", "contests", "areas"] {
        one(&doc[key])?;
    }
    rename(
        &mut doc["election_event"],
        &format!("Council election {tag}"),
    )?;
    doc["election_event"]["voting_channels"] = channels();
    doc["areas"][0]["name"] = json!("Council district");
    let election = &mut doc["elections"][0];
    rename(election, "City council")?;
    election["external_id"] = json!(format!("council-{tag}"));
    election["presentation"]["grace_period_policy"] = json!("no-grace-period");
    election["presentation"]["grace_period_secs"] = json!(0);
    election["voting_channels"] = channels();
    election["num_allowed_revotes"] = json!(1);

    let contest = &mut doc["contests"][0];
    rename(contest, "Council seats")?;
    contest
        .as_object_mut()
        .context("Expected contest")?
        .extend(rules().as_object().unwrap().clone());
    let template = &doc["candidates"][0];
    ensure!(template.is_object(), "Missing candidate template");
    let mut roster = vec![];
    for name in CANDIDATES {
        let mut candidate = template.clone();
        candidate["id"] = json!(Uuid::new_v4().to_string());
        candidate["contest_id"] = doc["contests"][0]["id"].clone();
        rename(&mut candidate, name)?;
        roster.push(candidate);
    }
    doc["candidates"] = Value::Array(roster);

    let realm = &mut doc["keycloak_event_realm"];
    if let Some(configs) = realm["authenticatorConfig"].as_array_mut() {
        for auth in configs {
            if auth["config"].get("matchAttributes").is_some() {
                auth["config"]["matchAttributes"] = json!("username");
            }
        }
    }
    if let Some(texts) = realm["localizationTexts"].as_object_mut() {
        for lang in texts.values_mut() {
            lang["loginCustomCss"] = json!("");
        }
    }
    let mut clients = realm["clients"]
        .as_array_mut()
        .context("Expected realm clients")?
        .iter_mut()
        .filter(|c| c["clientId"] == "voting-portal");
    let portal = clients.next().context("Missing voting client")?;
    ensure!(clients.next().is_none(), "Duplicate voting client");
    portal["rootUrl"] = json!(PORTAL);
    portal["baseUrl"] = json!(PORTAL);
    portal["redirectUris"] = json!([format!("{PORTAL}/*")]);
    portal["webOrigins"] = json!([PORTAL]);
    Ok(doc)
}

pub fn voter(tag: &str, index: usize) -> String {
    format!("e2e-{tag}-a{index}")
}

pub fn census(tag: &str, size: usize, external_id: &str) -> Result<String> {
    ensure!(
        !external_id.is_empty()
            && external_id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-'),
        "Invalid fixture election code"
    );
    let mut csv = String::from(
        "username,area_name,email,email_verified,password,authorized-election-ids\r\n",
    );
    for i in 1..=size {
        let user = voter(tag, i);
        csv.push_str(&format!(
            "{user},Council district,{user}@example.invalid,true,{user},{external_id}\r\n"
        ));
    }
    Ok(csv)
}

pub fn choices(style: &Value, contest_id: &str, selected: &[&str]) -> Result<Value> {
    let contest = one(&style["contests"])?;
    ensure!(contest["id"] == contest_id, "Unexpected ballot contest");
    let mut names = vec![];
    let mut answers = vec![];
    for candidate in array(&contest["candidates"])? {
        let name = [
            &candidate["name"],
            &candidate["name_i18n"]["en"],
            &candidate["presentation"]["i18n"]["en"]["name"],
        ]
        .into_iter()
        .find_map(|n| n.as_str().filter(|s| !s.is_empty()))
        .context("Missing name")?;
        names.push(name);
        answers.push(json!({"id":text(&candidate["id"])?,
            "selected":if selected.contains(&name) {0} else {-1}, "write_in_text":null}));
    }
    names.sort();
    ensure!(names == CANDIDATES, "Wrong published roster");
    ensure!(
        (1..=2).contains(&selected.len())
            && selected.iter().all(|n| names.contains(n))
            && (selected.len() == 1 || selected[0] != selected[1]),
        "Invalid selections"
    );
    Ok(
        json!([{"contest_id":contest_id, "is_explicit_invalid":false, "is_decline_to_vote":false,
        "is_blank_ballot":false, "invalid_errors":[], "invalid_alerts":[], "choices":answers}]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn council_fixture_matches_story() {
        let doc = document("test").unwrap();
        assert_eq!(doc["elections"][0]["external_id"], "council-test");
        assert_eq!(doc["contests"][0]["max_votes"], 2);
        assert_eq!(
            census("test", 1000, "council-test")
                .unwrap()
                .lines()
                .count(),
            1001
        );
        let mut style = doc.clone();
        style["contests"][0]["candidates"] = doc["candidates"].clone();
        let id = text(&doc["contests"][0]["id"]).unwrap();
        assert!(census("test", 1, "north-council-2026")
            .unwrap()
            .ends_with(",north-council-2026\r\n"));
        assert!(census("test", 1, "north,other").is_err());
        let mut totals = [0; 3];
        for ballot in BALLOTS {
            let enc = choices(&style, id, ballot).unwrap();
            for (i, answer) in enc[0]["choices"].as_array().unwrap().iter().enumerate() {
                totals[i] += usize::from(answer["selected"] == 0);
            }
        }
        assert_eq!(totals, [4, 3, 1]);
        assert!(choices(&style, id, &["Alice", "Alice"]).is_err());
        assert!(choices(&style, id, &["Dan"]).is_err());
        assert!(choices(&style, "wrong", BALLOTS[0]).is_err());
    }
}
