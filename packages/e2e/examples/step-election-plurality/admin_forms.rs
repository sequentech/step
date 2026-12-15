// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Disposable local authoring checks. Never mutate the retained read-only replay.
use super::*;
use serde::Deserialize;
use std::io::Write;

#[derive(Deserialize)]
struct Case {
    id: String,
    title: String,
    scope: String,
    field: String,
    from: Value,
    to: Value,
}

impl Case {
    fn source<'a>(&self, doc: &'a mut Value) -> Result<&'a mut Value> {
        let parent = match self.scope.as_str() {
            "event" => &mut doc["election_event"],
            "election" => &mut doc["elections"][0],
            "contest" => &mut doc["contests"][0],
            _ => bail!("Unknown authoring scope"),
        };
        Ok(&mut parent["presentation"][&self.field])
    }
    fn published<'a>(&self, style: &'a Value) -> Result<&'a Value> {
        let presentation = match self.scope.as_str() {
            "event" => &style["election_event_presentation"],
            "election" => &style["election_presentation"],
            "contest" => &one(&style["contests"])?["presentation"],
            _ => bail!("Unknown authoring scope"),
        };
        presentation
            .get(&self.field)
            .context("Missing published setting")
    }
    fn check_store(&self, driver: &Driver, expected: &Value) -> Result<()> {
        let (table, id) = match self.scope.as_str() {
            "event" => ("election_event", &driver.event),
            "election" => ("election", &driver.election),
            "contest" => ("contest", &driver.contest),
            _ => bail!("Unknown authoring scope"),
        };
        let query=format!("query ($id:uuid!) {{rows:sequent_backend_{table}(where:{{id:{{_eq:$id}}}}){{presentation}}}}");
        let data = driver.query(None, &query, json!({"id":id}))?;
        ensure!(one(&data["rows"])?["presentation"].get(&self.field) == Some(expected));
        Ok(())
    }

    fn record(&self, dir: &Path, n: usize, state: &str) -> Result<()> {
        let steps = [
            "Import the initial setting and verify the stored record",
            "Edit through the Admin Portal, save and reopen the form",
            "Verify the changed setting in storage",
            "Publish and verify the exact setting in the ballot style",
        ];
        let steps=steps.iter().enumerate().map(|(i,title)|json!({"title":title,"status":if i<n{"passed"}else if i==n{state}else{"pending"}})).collect::<Vec<_>>();
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(&serde_json::to_vec(&json!({"schemaVersion":1,"buildSha":env::var("STEP_E2E_BUILD_SHA")?,"caseId":self.id,"title":self.title,"status":state,"steps":steps,"artifacts":[]}))?)?;
        file.persist(dir.join("run.json"))?;
        Ok(())
    }
    fn execute(&self) -> Result<()> {
        let dir = Path::new(OUT).join(&self.id);
        fs::create_dir(&dir)?;
        let mut stage = 0;
        let result = (|| -> Result<()> {
            let mut advance = |n| {
                stage = n;
                self.record(&dir, n, "running")
            };
            advance(0)?;
            let mut driver = Driver::new(1)?;
            let mut doc = fixture::document(&driver.tag)?;
            *self.source(&mut doc)? = self.from.clone();
            driver.import(&doc)?;
            self.check_store(&driver, &self.from)?;
            advance(1)?;
            admin_replay::inspect_with(
                &driver,
                Some(
                    json!({"scope":self.scope,"field":self.field,"from":self.from,"to":self.to,"election":driver.election,"contest":driver.contest}),
                ),
            )?;
            advance(2)?;
            self.check_store(&driver, &self.to)?;
            advance(3)?;
            driver.ceremony()?;
            driver.step(&["publish", "--election-event-id", &driver.event])?;
            ensure!(self.published(&revote::published_style(&driver)?)? == &self.to);
            driver.scratch.close()?;
            self.record(&dir, 4, "passed")
        })();
        if result.is_err() {
            self.record(&dir, stage, "failed")?;
            bail!("Admin form {} failed at checkpoint {}", self.id, stage + 1);
        }
        Ok(())
    }
}
fn cases() -> Result<Vec<Case>> {
    let cases: Vec<Case> = serde_json::from_str(include_str!("admin-forms.json"))?;
    let mut seen = HashSet::new();
    ensure!(cases.len() == 21);
    for case in &cases {
        ensure!(
            case.id.starts_with("admin-")
                && case
                    .id
                    .bytes()
                    .all(|x| x.is_ascii_alphanumeric() || x == b'-')
                && seen.insert(case.id.as_str())
                && case.from != case.to
        );
    }
    Ok(cases)
}
pub(super) fn run(selected: Option<&str>) -> Result<()> {
    ensure!(
        env::var("STEP_E2E_NATIVE_ADMIN_FORMS").as_deref() == Ok("true")
            && env::var_os("CI").is_none()
            && env::var_os("GITHUB_ACTIONS").is_none()
    );
    fs::create_dir_all(OUT)?;
    let cases = cases()?;
    ensure!(selected.is_none() || cases.iter().any(|c| Some(c.id.as_str()) == selected));
    for case in cases
        .iter()
        .filter(|c| selected.is_none() || Some(c.id.as_str()) == selected)
    {
        case.execute()?;
    }
    Ok(())
}

#[test]
fn exact_authoring_titles_and_distinct_initial_values() {
    for case in cases().unwrap() {
        let source = match case.scope.as_str() {
            "event" => include_str!("../../../../scripts/e2e/robot/battery/admin/event-form.robot"),
            "contest" => {
                include_str!("../../../../scripts/e2e/robot/battery/admin/contest-form.robot")
            }
            "election" => {
                include_str!("../../../../scripts/e2e/robot/battery/admin/election-form.robot")
            }
            _ => panic!(),
        };
        assert_eq!(source.lines().filter(|l| *l == case.title).count(), 1);
        let mut doc = fixture::document("0123456789ab").unwrap();
        *case.source(&mut doc).unwrap() = case.from.clone();
        assert_ne!(*case.source(&mut doc).unwrap(), case.to);
        assert!(case.published(&json!({})).is_err());
    }
}
