// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! One event per suite. Published-settings cases share two elections;
//! each counted row has its own election and a literal, independent oracle.
use crate::{array, contracts, fixture, last_id, mayoral, one, portal, revote, text, Driver};
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};
use uuid::Uuid;

const SUITES: &str = include_str!("ballot-service.json");
const OPTIONS: [&str; 4] = ["A", "B", "Blank vote", "Invalid vote"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Suite {
    suite: String,
    encryption: String,
    cases: Vec<Case>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    title: String,
    name: String,
    blank: String,
    invalid: String,
    whole: String,
    decline: String,
    setting: Option<String>,
    value: Option<Value>,
    actions: Option<[String; 5]>,
    counts: Option<Counts>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Counts {
    valid: u64,
    explicit_blank: u64,
    implicit_blank: u64,
    invalid: u64,
    declined: u64,
    whole: Option<u64>,
    candidates: BTreeMap<String, u64>,
}

fn by_election<'a>(rows: &'a Value, id: &str) -> Result<&'a Value> {
    let mut found = array(rows)?.iter().filter(|r| r["election_id"] == id);
    let matched = found.next().context("No row for election")?;
    ensure!(found.next().is_none(), "Ambiguous election row");
    Ok(matched)
}
fn uuid() -> Value {
    json!(Uuid::new_v4().to_string())
}

impl Suite {
    fn document(&self, tag: &str) -> Result<Value> {
        let mut doc = contracts::document(tag, &json!({}))?;
        doc["election_event"]["presentation"]["contest_encryption_policy"] = json!(self.encryption);
        let mut elections = vec![];
        let mut contests = vec![];
        let mut links = vec![];
        let mut candidates = vec![];
        let mut seen = HashSet::new();
        for row in &self.cases {
            if !seen.insert(&row.name) {
                continue;
            }
            let n = seen.len();
            let mut election = one(&doc["elections"])?.clone();
            fixture::rename(&mut election, &row.name)?;
            election["id"] = uuid();
            election["external_id"] = json!(format!("council-{tag}-{n}"));
            election["presentation"]["blank_ballots_policy"] = json!(row.whole);
            election["presentation"]["decline_to_vote_policy"] = json!(row.decline);
            let mut contest = one(&doc["contests"])?.clone();
            fixture::rename(&mut contest, "Mayor")?;
            contest["id"] = uuid();
            contest["external_id"] = json!(format!("mayor-{n}"));
            contest["election_id"] = election["id"].clone();
            contest["min_votes"] = json!(0);
            let p = &mut contest["presentation"];
            p["blank_vote_policy"] = json!(row.blank);
            p["invalid_vote_policy"] = json!(row.invalid);
            p["under_vote_policy"] = json!("allowed");
            p["over_vote_policy"] = json!("allowed");
            for setting in self.cases.iter().filter(|c| c.name == row.name) {
                if let Some(key) = &setting.setting {
                    p[key] = setting.value.clone().context("Absent contest setting")?;
                }
            }
            let mut link = one(&doc["area_contests"])?.clone();
            link["id"] = uuid();
            link["contest_id"] = contest["id"].clone();
            for name in OPTIONS {
                let mut candidate = doc["candidates"][0].clone();
                fixture::rename(&mut candidate, name)?;
                candidate["id"] = uuid();
                candidate["contest_id"] = contest["id"].clone();
                candidate["type"] = Value::Null;
                let pres = candidate["presentation"]
                    .as_object_mut()
                    .context("Missing candidate presentation")?;
                for key in [
                    "is_explicit_blank",
                    "is_explicit_invalid",
                    "invalid_vote_position",
                ] {
                    pres.remove(key);
                }
                match name {
                    "Blank vote" => {
                        pres.insert("is_explicit_blank".into(), json!(true));
                    }
                    "Invalid vote" => {
                        pres.insert("is_explicit_invalid".into(), json!(true));
                    }
                    _ => {}
                }
                candidates.push(candidate);
            }
            elections.push(election);
            contests.push(contest);
            links.push(link);
        }
        doc["elections"] = Value::Array(elections);
        doc["contests"] = Value::Array(contests);
        doc["area_contests"] = Value::Array(links);
        doc["candidates"] = Value::Array(candidates);
        Ok(doc)
    }
}

fn import(d: &mut Driver, doc: &Value) -> Result<Value> {
    let path = d.write("event.json", serde_json::to_vec(doc)?)?;
    d.event = last_id(&d.step(&["import-election", "--file-path", &path, "--is-local"])?)?;
    let rows=d.query(None,"query($event:uuid!){
        elections:sequent_backend_election(where:{election_event_id:{_eq:$event}}){id external_id presentation}
        contests:sequent_backend_contest(where:{election_event_id:{_eq:$event}}){id election_id presentation}
        candidates:sequent_backend_candidate(where:{election_event_id:{_eq:$event}}){id presentation}
    }",json!({"event":d.event}))?;
    let mut ids = array(&rows["elections"])?
        .iter()
        .map(|e| text(&e["external_id"]))
        .collect::<Result<Vec<_>>>()?;
    ids.sort();
    let mut expected = array(&doc["elections"])?
        .iter()
        .map(|e| text(&e["external_id"]))
        .collect::<Result<Vec<_>>>()?;
    expected.sort();
    ensure!(ids == expected, "Election scope changed");
    d.external_id = ids.join("|");
    for candidate in array(&rows["candidates"])? {
        d.names.insert(
            text(&candidate["id"])?.to_owned(),
            text(&candidate["presentation"]["i18n"]["en"]["name"])?.to_owned(),
        );
    }
    d.import_census()?;
    Ok(rows)
}

fn voting(d: &Driver, status: &str) -> Result<()> {
    d.step(&[
        "update-event-voting-status",
        "--election-event-id",
        &d.event,
        "--voting-status",
        status,
        "--voting-channel",
        "ONLINE",
    ])?;
    Ok(())
}

impl Case {
    fn published(&self, style: &Value, stored: &Value, encryption: &str) -> Result<()> {
        let p = &one(&style["contests"])?["presentation"];
        if let Some(key) = &self.setting {
            let expected = self.value.as_ref().context("No setting expectation")?;
            ensure!(
                stored["presentation"][key] == *expected,
                "Stored setting differs"
            );
            ensure!(p[key] == *expected, "Published setting differs");
        }
        ensure!(
            p["blank_vote_policy"] == self.blank
                && p["invalid_vote_policy"] == self.invalid
                && style["election_presentation"]["blank_ballots_policy"] == self.whole
                && style["election_presentation"]["decline_to_vote_policy"] == self.decline
                && style["election_event_presentation"]["contest_encryption_policy"] == encryption,
            "Published policies differ"
        );
        Ok(())
    }
    fn cast(&self, d: &Driver, id: &str) -> Result<()> {
        let actions = self.actions.as_ref().context("Missing cast plan")?;
        let mut accepted = 0;
        for (index, action) in actions.iter().enumerate() {
            if action.starts_with("does not cast:") {
                continue;
            }
            let token = d.login(&fixture::voter(&d.tag, index + 1))?;
            let files = d.status(&token)?;
            let style = d.style(by_election(&files["get_ballot_files_urls"]["files"], id)?)?;
            let choices = selection(&style, action)?;
            let ballot = d.encrypt(&style, &choices)?;
            ensure!(ballot["electionId"] == id, "Wrong target election");
            let mutation = portal::query(include_str!(
                "../../../../packages/voting-portal/src/queries/InsertCastVote.ts"
            ))?;
            let cast=d.query(Some(&token),mutation,json!({"electionId":id,"ballotId":text(&ballot["ballotId"])?,"content":text(&ballot["content"])?}))?;
            portal::check_receipt(&d.event, id, &ballot, &cast["insert_cast_vote"])?;
            accepted += 1;
        }
        let stored=d.query(None,r#"query($event:uuid!,$id:uuid!){
      votes:sequent_backend_cast_vote(where:{election_event_id:{_eq:$event},election_id:{_eq:$id},status:{_eq:"valid"}}){id}
    }"#,json!({"event":d.event,"id":id}))?;
        ensure!(
            array(&stored["votes"])?.len() == accepted,
            "Wrong number of stored votes"
        );
        Ok(())
    }
}

fn selection(style: &Value, action: &str) -> Result<Value> {
    let contest = one(&style["contests"])?;
    let packed =
        style["election_event_presentation"]["contest_encryption_policy"] == "multiple-contests";
    let (choice, invalid, decline, whole) = match action {
        "votes A" => (Some("A"), false, false, false),
        "marks Mayor invalid" => (None, true, false, false),
        "chooses the blank option" => (Some("Blank vote"), false, false, false),
        "declines" => (None, false, true, false),
        "leaves Mayor empty" => (None, false, false, false),
        "leaves Mayor empty, ballot marked wholly blank" => (None, false, false, true),
        _ => anyhow::bail!("Unknown casting intention"),
    };
    ensure!(
        !decline
            || (packed && style["election_presentation"]["decline_to_vote_policy"] == "enabled"),
        "Decline not offered"
    );
    ensure!(
        !whole || (packed && style["election_presentation"]["blank_ballots_policy"] == "enabled"),
        "Blank ballot not offered"
    );
    let mut names = HashSet::new();
    let mut choices = vec![];
    for c in array(&contest["candidates"])? {
        let name = contracts::english(c).context("Missing candidate name")?;
        ensure!(
            OPTIONS.contains(&name) && names.insert(name),
            "Wrong published candidate"
        );
        choices.push(json!({"id":text(&c["id"])?,"selected":if Some(name)==choice{0}else{-1},"write_in_text":null}));
    }
    ensure!(names.len() == 4, "Missing candidate");
    Ok(
        json!([{"contest_id":text(&contest["id"])?,"is_explicit_invalid":invalid,"is_decline_to_vote":decline,
        "is_blank_ballot":whole,"invalid_errors":[],"invalid_alerts":[],"choices":choices}]),
    )
}

fn tally(d: &Driver) -> Result<Value> {
    voting(d, "CLOSED")?;
    let session = last_id(&d.step(&[
        "start-tally",
        "--election-event-id",
        &d.event,
        "--tally-type",
        "ELECTORAL_RESULTS",
    ])?)?;
    d.completed("sequent_backend_tally_session", &session, 1800)?;
    let execution=d.query(None,"query($session:uuid!){
       rows:sequent_backend_tally_session_execution(where:{tally_session_id:{_eq:$session},results_event_id:{_is_null:false}},
         order_by:{current_message_id:desc},limit:1){results_event_id}
    }",json!({"session":session}))?;
    let result = text(&one(&execution["rows"])?["results_event_id"])?;
    d.query(None,"query($result:uuid!){
       elections:sequent_backend_results_election(where:{results_event_id:{_eq:$result}}){election_id blank_ballots}
       contests:sequent_backend_results_contest(where:{results_event_id:{_eq:$result}}){
          election_id elegible_census total_votes total_valid_votes total_blank_votes
          explicit_blank_votes implicit_blank_votes total_invalid_votes explicit_invalid_votes
          implicit_invalid_votes annotations
       }
       candidates:sequent_backend_results_contest_candidate(where:{results_event_id:{_eq:$result}}){
          election_id candidate_id cast_votes
       }
    }",json!({"result":result}))
}

impl Counts {
    fn verify(&self, id: &str, result: &Value, names: &BTreeMap<String, String>) -> Result<()> {
        let contest = by_election(&result["contests"], id)?;
        for (field, expected) in [
            ("elegible_census", 5),
            ("total_votes", self.valid + self.invalid),
            ("total_valid_votes", self.valid),
            (
                "total_blank_votes",
                self.explicit_blank + self.implicit_blank,
            ),
            ("explicit_blank_votes", self.explicit_blank),
            ("implicit_blank_votes", self.implicit_blank),
            ("total_invalid_votes", self.invalid),
            ("explicit_invalid_votes", self.invalid),
            ("implicit_invalid_votes", 0),
        ] {
            ensure!(
                contest[field] == expected,
                "Wrong {field}: expected {expected}"
            );
        }
        let annotations = match &contest["annotations"] {
            Value::String(raw) => serde_json::from_str(raw)?,
            other => other.clone(),
        };
        ensure!(
            annotations["extended_metrics"]["total_declined_to_vote"] == self.declined,
            "Wrong decline count"
        );
        ensure!(
            by_election(&result["elections"], id)?.get("blank_ballots") == Some(&json!(self.whole)),
            "Wrong whole blank count"
        );
        let mut totals = BTreeMap::new();
        for c in array(&result["candidates"])?
            .iter()
            .filter(|r| r["election_id"] == id)
        {
            let name = names
                .get(text(&c["candidate_id"])?)
                .context("Unknown result candidate")?;
            let count = c["cast_votes"]
                .as_u64()
                .context("Missing candidate total")?;
            ensure!(
                totals.insert(name.clone(), count).is_none(),
                "Duplicate candidate total"
            );
        }
        ensure!(totals == self.candidates, "Wrong candidate totals");
        Ok(())
    }
}

impl Suite {
    fn report(&self, root: &Path, stage: usize, status: &str) -> Result<()> {
        for c in &self.cases {
            let mut steps = vec![
                "Import one election per configuration and a five-voter census".to_string(),
                "Run key ceremony, publish and open online voting".into(),
            ];
            if let Some(key) = &c.setting {
                steps.push(format!(
                    "Check stored and published Mayor {key} = {}",
                    c.value.as_ref().context("Missing expected value")?
                ));
            } else {
                steps
                    .push("Check published blank, invalid, decline and encryption policies".into());
                steps.push(
                    "Cast configured choices and verify receipts and stored ballot count".into(),
                );
                steps.push("Close voting and complete the shared tally".into());
                steps
                    .push("Compare persisted counts, candidates, declines and whole blanks".into());
            }
            steps.push("Archive the synthetic event".into());
            contracts::write_record(
                root,
                &c.id,
                &c.title,
                &format!("scripts/e2e/robot/battery/ballot/{}.robot", self.suite),
                steps,
                stage,
                status,
            )?;
        }
        Ok(())
    }
    fn execute(&self, d: &mut Driver, root: &Path, stage: &mut usize) -> Result<()> {
        let doc = self.document(&d.tag)?;
        let stored = import(d, &doc)?;
        *stage = 1;
        self.report(root, *stage, "running")?;
        d.ceremony()?;
        d.step(&["publish", "--election-event-id", &d.event])?;
        let mut styles = BTreeMap::new();
        for row in array(&stored["elections"])? {
            d.election = text(&row["id"])?.to_owned();
            let style = revote::published_style(d)?;
            ensure!(
                style["election_id"] == d.election,
                "Wrong published election"
            );
            let name = contracts::english(row).context("Missing election name")?;
            ensure!(
                styles.insert(name, style).is_none(),
                "Duplicate election name"
            );
        }
        voting(d, "OPEN")?;
        *stage = 2;
        self.report(root, *stage, "running")?;
        let mut ids = vec![];
        for c in &self.cases {
            let style = styles
                .get(c.name.as_str())
                .context("Missing published election")?;
            let id = text(&style["election_id"])?;
            c.published(
                style,
                by_election(&stored["contests"], id)?,
                &self.encryption,
            )
            .with_context(|| c.id.clone())?;
            ids.push(id);
        }
        if self.suite != "ballot-published-contests" {
            *stage = 3;
            self.report(root, *stage, "running")?;
            for (case, id) in self.cases.iter().zip(&ids) {
                case.cast(d, id).with_context(|| case.id.clone())?;
            }
            *stage = 4;
            self.report(root, *stage, "running")?;
            let results = tally(d)?;
            *stage = 5;
            self.report(root, *stage, "running")?;
            for (case, id) in self.cases.iter().zip(&ids) {
                case.counts
                    .as_ref()
                    .context("Missing literal counts")?
                    .verify(id, &results, &d.names)
                    .with_context(|| case.id.clone())?;
            }
        }
        *stage += 1;
        Ok(())
    }
}
pub fn run(root: &Path) -> Result<()> {
    let mut failed = 0;
    for suite in serde_json::from_str::<Vec<Suite>>(SUITES)? {
        let mut d = Driver::new(5)?;
        let mut stage = 0;
        suite.report(root, stage, "running")?;
        let result = suite.execute(&mut d, root, &mut stage);
        let cleanup = if !d.event.is_empty() {
            mayoral::archive(&d)
        } else {
            Ok(())
        };
        if result.is_err() || cleanup.is_err() {
            failed += 1;
            let case = result
                .as_ref()
                .err()
                .map(|e| e.to_string())
                .and_then(|v| suite.cases.iter().find(|c| c.id == v));
            eprintln!(
                "{}: shared step {} failed ({})",
                suite.suite,
                stage + 1,
                case.map(|c| c.id.as_str()).unwrap_or("suite")
            );
            suite.report(root, stage, "failed")?;
        } else {
            suite.report(root, stage, "passed")?;
        }
        cleanup?;
        d.scratch.close()?;
    }
    ensure!(failed == 0, "{failed} ballot service suites failed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_rows_and_actions() {
        let suites: Vec<Suite> = serde_json::from_str(SUITES).unwrap();
        assert_eq!(suites.len(), 3);
        for (s, (count, n)) in suites.iter().zip([(10, 2), (11, 11), (9, 9)]) {
            let source = std::fs::read_to_string(format!(
                "{}/../../scripts/e2e/robot/battery/ballot/{}.robot",
                env!("CARGO_MANIFEST_DIR"),
                s.suite
            ))
            .unwrap();
            let titles = source
                .split_once("*** Test Cases ***")
                .unwrap()
                .1
                .split("*** Keywords ***")
                .next()
                .unwrap()
                .lines()
                .filter(|s| !s.is_empty() && !s.starts_with(char::is_whitespace))
                .map(|s| s.split("  ").next().unwrap());
            assert!(titles.eq(s.cases.iter().map(|c| c.title.as_str())));
            let doc = s.document("example").unwrap();
            assert_eq!(s.cases.len(), count);
            assert_eq!(array(&doc["elections"]).unwrap().len(), n);
            for row in &s.cases {
                let election = array(&doc["elections"])
                    .unwrap()
                    .iter()
                    .find(|r| contracts::english(r) == Some(row.name.as_str()))
                    .unwrap();
                let mut contest = by_election(&doc["contests"], text(&election["id"]).unwrap())
                    .unwrap()
                    .clone();
                let candidates = array(&doc["candidates"])
                    .unwrap()
                    .iter()
                    .filter(|r| r["contest_id"] == contest["id"])
                    .collect::<Vec<_>>();
                assert_eq!(candidates.len(), 4);
                contest["candidates"] = json!(candidates);
                let style = json!({"contests":[contest],"election_presentation":election["presentation"],"election_event_presentation":doc["election_event"]["presentation"]});
                row.published(&style, &contest, &s.encryption).unwrap();
                if let Some(actions) = &row.actions {
                    let totals = row.counts.as_ref().unwrap();
                    let mut casts = 0;
                    for action in actions.iter().filter(|a| !a.starts_with("does not cast:")) {
                        assert!(source.contains(action));
                        let choices = selection(&style, action).unwrap();
                        assert_eq!(array(&choices[0]["choices"]).unwrap().len(), 4);
                        casts += 1;
                    }
                    assert_eq!(casts, totals.valid + totals.invalid + totals.declined);
                }
            }
        }
    }
}
