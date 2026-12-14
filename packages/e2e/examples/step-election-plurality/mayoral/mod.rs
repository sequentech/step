// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! North/South area controls, nine-voter elections and single-contest tallies.
//! Every case starts from a new synthetic event in the disposable Compose stack.
mod areas;
mod ceremony;
mod configuration;
mod counted;
mod sheets;
mod single;
use crate::{array, contracts, one, text, Driver};
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};
use uuid::Uuid;

const CASES: &str = include_str!("cases.json");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    title: String,
    suite: String,
    family: Option<counted::Family>,
}

struct Event<'a> {
    d: &'a Driver,
    areas: BTreeMap<String, Value>,
}
impl Event<'_> {
    fn area(&self, name: &str) -> Result<&Value> {
        self.areas.get(name).context("Missing imported area")
    }
    fn id(&self, name: &str) -> Result<&str> {
        text(&self.area(name)?["id"])
    }
    fn publish(&self) -> Result<()> {
        self.d.ceremony()?;
        self.d
            .step(&["publish", "--election-event-id", &self.d.event])?;
        Ok(())
    }
}
impl Driver {
    pub(super) fn rejection(&self, args: &[&str], reason: &str, plain: bool) -> Result<()> {
        self.configure()?;
        let out = self.cli_output("step", args)?;
        let message = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        ensure!(
            !out.status.success() || message.lines().any(|l| l.starts_with("Error!")),
            "Expected refusal"
        );
        ensure!(
            message.contains(reason)
                && (!plain || message.contains("not a valid json response from webhook")),
            "Wrong refusal"
        );
        Ok(())
    }
}

fn document(tag: &str, id: &str) -> Result<Value> {
    let mut doc = contracts::document(tag, &json!({}))?;
    let area = one(&doc["areas"])?.clone();
    let mut areas = vec![];
    let mut links = vec![];
    let nested = id == "mayoral-areas-nested";
    let region = Uuid::new_v4().to_string();
    for name in ["Region", "North", "South"] {
        if name == "Region" && !nested {
            continue;
        }
        let mut row = area.clone();
        row["name"] = json!(name);
        row["id"] = if name == "Region" {
            json!(region)
        } else {
            json!(Uuid::new_v4().to_string())
        };
        row["parent_id"] = if nested && name != "Region" {
            json!(region)
        } else {
            Value::Null
        };
        row["description"] = json!(format!("{name} ward"));
        links.push(json!({"id":Uuid::new_v4().to_string(),"contest_id":doc["contests"][0]["id"],"area_id":row["id"]}));
        areas.push(row);
    }
    doc["area_contests"] = json!(links);
    doc["areas"] = json!(areas);
    if let Some(key) = id.strip_prefix("mayoral-areas-") {
        areas::configure(&mut doc, key);
    }
    if let Some(key) = id.strip_prefix("mayoral-tally-") {
        configuration::configure(&mut doc, key);
    }
    Ok(doc)
}

impl Case {
    fn nested(&self) -> bool {
        self.id == "mayoral-areas-nested" || self.family.as_ref().is_some_and(|f| f.nested)
    }
    fn execute(&self, d: &mut Driver, stage: &mut usize, seed: &crate::seed::Seed) -> Result<()> {
        let mut doc = document(
            &d.tag,
            if self.nested() {
                "mayoral-areas-nested"
            } else {
                &self.id
            },
        )?;
        let background = (self.suite == "background_stack").then(|| counted::background(seed));
        if let Some(family) = &self.family {
            family.configure(&mut doc, background.as_ref());
        }
        d.import_configuration(&serde_json::to_vec(&doc)?)?;
        *stage = 1;
        let data=d.query(None,"query($event:uuid!){
       rows:sequent_backend_area(where:{election_event_id:{_eq:$event}}){id name description type labels parent_id annotations presentation}
    }",json!({"event":d.event}))?;
        let mut areas = BTreeMap::new();
        for row in array(&data["rows"])? {
            ensure!(
                areas
                    .insert(text(&row["name"])?.to_owned(), row.clone())
                    .is_none(),
                "Duplicate area"
            );
        }
        let event = Event { d, areas };
        event.id("North")?;
        event.id("South")?;
        ensure!(
            event.areas.len() == if self.nested() { 3 } else { 2 },
            "Wrong area count"
        );
        *stage = 2;
        if let Some(family) = &self.family {
            return family.check(&event, &self.suite, background.as_ref(), stage);
        }
        let key = self.id.rsplit('-').next().context("Missing case key")?;
        match self.suite.as_str() {
            "areas_stack" => areas::check(&event, key, stage),
            "ceremony_stack" => ceremony::check(&event, key, stage),
            "sheets_stack" => sheets::check(&event, key, stage),
            "tally_configuration_stack" => configuration::check(&event, key, stage),
            _ => bail!("Unknown service suite"),
        }
    }
    fn steps(&self) -> Result<Vec<String>> {
        if let Some(family) = &self.family {
            return Ok(family.steps());
        }
        let (action, check) = match self.suite.as_str() {
            "areas_stack" => (
                "Prepare the authored area configuration and any required publication",
                "Compare stored area links or the per-area ballot styles",
            ),
            "ceremony_stack" => (
                "Submit the named key ceremony and check its outcome",
                "Read back the ceremony record and expected state",
            ),
            "sheets_stack" => (
                "Submit the authored paper count and any supervisor decisions",
                "Check the stored sheet versions and review state",
            ),
            "tally_configuration_stack" => (
                "Publish, open and close the election with the requested settings",
                "Check the tally configuration or the exact refusal",
            ),
            _ => bail!("Unknown service suite"),
        };
        Ok([
            "Import an isolated mayoral event",
            "Check its North and South areas",
            action,
            check,
            "Archive only this synthetic event",
        ]
        .map(String::from)
        .to_vec())
    }
}

pub(super) fn archive(driver: &Driver) -> Result<()> {
    let data=driver.query(None,"mutation($event:uuid!){result:update_sequent_backend_election_event(where:{id:{_eq:$event}},_set:{is_archived:true}){affected_rows}}",json!({"event":driver.event}))?;
    ensure!(
        data["result"]["affected_rows"] == 1,
        "Could not archive fixture"
    );
    Ok(())
}

pub fn run(root: &Path, seed: &crate::seed::Seed) -> Result<()> {
    let mut failed = 0;
    for mut case in serde_json::from_str::<Vec<Case>>(CASES)? {
        let suite = format!("scripts/e2e/robot/battery/tally/{}.robot", case.suite);
        let mut steps = case.steps()?;
        if case.suite == "background_stack" {
            case.id = format!("mayoral-count-seed{}", seed.digits);
            steps[0] = format!(
                "Import the mayoral election with area background seed {}",
                seed.digits
            );
        }
        let report = |stage, state| {
            contracts::write_record(
                root,
                &case.id,
                &case.title,
                &suite,
                steps.iter().cloned(),
                stage,
                state,
            )
        };
        let mut stage = 0;
        report(stage, "running")?;
        let mut driver = Driver::new(0)?;
        let result = case.execute(&mut driver, &mut stage, seed);
        let cleanup = if !driver.event.is_empty() {
            archive(&driver)
        } else {
            Ok(())
        };
        if result.is_ok() || cleanup.is_err() {
            stage = steps.len() - 1;
        }
        let state = if result.is_ok() && cleanup.is_ok() {
            "passed"
        } else {
            failed += 1;
            eprintln!("{}: {} failed", case.id, steps[stage]);
            "failed"
        };
        report(stage, state)?;
        cleanup?;
        driver.scratch.close()?;
    }
    let single_result = single::run(root);
    ensure!(failed == 0, "{failed} mayoral checks failed");
    single_result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_original_title_and_area_link() {
        let cases: Vec<Case> = serde_json::from_str(CASES).unwrap();
        assert_eq!(cases.len(), 41);
        for suite in [
            "family_stack",
            "background_stack",
            "sheet_versions_stack",
            "areas_stack",
            "ceremony_stack",
            "sheets_stack",
            "tally_configuration_stack",
        ] {
            let path = format!(
                "{}/../../scripts/e2e/robot/battery/tally/{suite}.robot",
                env!("CARGO_MANIFEST_DIR")
            );
            let source = std::fs::read_to_string(path).unwrap();
            let titles = source
                .split_once("*** Test Cases ***")
                .unwrap()
                .1
                .split("*** Keywords ***")
                .next()
                .unwrap()
                .lines()
                .filter(|line| !line.is_empty() && !line.starts_with(char::is_whitespace))
                .map(|line| line.split("  ").next().unwrap());
            assert!(titles.eq(cases
                .iter()
                .filter(|c| c.suite == suite)
                .map(|c| c.title.as_str())));
        }
        for case in cases {
            let doc = document(
                "test",
                if case.nested() {
                    "mayoral-areas-nested"
                } else {
                    &case.id
                },
            )
            .unwrap();
            let areas = array(&doc["areas"]).unwrap();
            assert_eq!(areas.len(), if case.nested() { 3 } else { 2 });
            for (index, area) in areas.iter().enumerate() {
                assert_eq!(doc["area_contests"][index]["area_id"], area["id"]);
                assert_eq!(
                    doc["area_contests"][index]["contest_id"],
                    doc["contests"][0]["id"]
                );
            }
        }
    }
}
