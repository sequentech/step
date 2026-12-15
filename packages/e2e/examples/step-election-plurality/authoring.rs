// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Administration persistence contracts. Only run on the disposable synthetic stack.
use crate::{contracts, one, text, Driver, KEYCLOAK};
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{env, path::Path};

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Column {
    Settings,
    Annotations,
    Website,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    title: String,
    column: Column,
    key: String,
    value: Value,
}

fn tenant(driver: &Driver, token: &str) -> Result<Value> {
    let data = driver.query(
        Some(token),
        "query($id:uuid!){rows:sequent_backend_tenant(where:{id:{_eq:$id}}){settings annotations}}",
        json!({"id":driver.tenant}),
    )?;
    Ok(one(&data["rows"])?.clone())
}

fn save(driver: &Driver, token: &str, field: &str, value: &Value) -> Result<()> {
    let mutation=format!("mutation($id:uuid!, $value:jsonb){{result:update_sequent_backend_tenant(where:{{id:{{_eq:$id}}}},_set:{{{field}:$value}}){{affected_rows}}}}");
    let result = driver.query(
        Some(token),
        &mutation,
        json!({"id":driver.tenant,"value":value}),
    )?;
    ensure!(
        result["result"]["affected_rows"] == 1,
        "Expected one updated tenant"
    );
    Ok(())
}

pub(super) fn admin_token(driver: &Driver) -> Result<String> {
    // Never fall back to the Hasura admin secret for tenant reads or writes.
    let grant: Value = driver
        .http
        .post(format!(
            "{KEYCLOAK}/realms/tenant-{}/protocol/openid-connect/token",
            driver.tenant
        ))
        .form(&[
            ("grant_type", "password"),
            ("client_id", "api-key-client"),
            ("username", &env::var("ADMIN_USERNAME")?),
            ("password", &env::var("ADMIN_PASSWORD")?),
            ("client_secret", &env::var("API_KEY_CLIENT_SECRET")?),
        ])
        .send()?
        .error_for_status()?
        .json()?;
    Ok(text(&grant["access_token"])?.to_owned())
}

fn verify_index(data: &Value, event: &str, enabled: bool) -> Result<()> {
    let index = &data["refreshResultsPublicationIndex"];
    ensure!(
        index["election_event_id"] == event && index["results_enabled"] == enabled,
        "Unexpected public results index state"
    );
    Ok(())
}

impl Case {
    fn edit(&self, driver: &mut Driver, stage: &mut usize) -> Result<()> {
        let field = match self.column {
            Column::Settings => "settings",
            Column::Annotations => "annotations",
            Column::Website => return self.website(driver, stage),
        };
        let access = admin_token(driver)?;
        let token = access.as_str();
        let original = tenant(driver, token)?;
        let mut value = original
            .get(field)
            .context("Missing tenant column")?
            .clone();
        if value.is_null() {
            value = json!({});
        }
        value
            .as_object_mut()
            .context("Invalid tenant column")?
            .insert(self.key.clone(), self.value.clone());
        *stage = 1;
        let check = save(driver, token, field, &value).and_then(|_| {
            *stage = 2;
            ensure!(
                tenant(driver, token)?[field].get(&self.key) == Some(&self.value),
                "Stored setting differs"
            );
            Ok(())
        });
        // Restore even when the original request timed out or the readback failed.
        let restored = save(driver, token, field, &original[field]);
        if check.is_ok() || restored.is_err() {
            *stage = 3;
        }
        restored?;
        check
    }
    fn website(&self, event: &mut Driver, stage: &mut usize) -> Result<()> {
        // Each result configuration has its own fixture and event.
        let doc = contracts::document(
            &event.tag,
            &json!({"event":{"presentation.elections_order":"custom"}}),
        )?;
        event.import(&doc)?;
        *stage = 1;
        event.step(&[
            "configure-results-website",
            "--election-event-id",
            &event.event,
            "--status",
            text(&self.value["status"])?,
            "--access",
            text(&self.value["access"])?,
            "--visibility-scope",
            text(&self.value["visibility_scope"])?,
        ])?;
        *stage = 2;
        let token = admin_token(event)?;
        let index = event.query(
            Some(&token),
            "mutation ($event: uuid!) {
            refreshResultsPublicationIndex(election_event_id: $event) {
                election_event_id results_enabled
            }
        }",
            json!({"event":event.event}),
        )?;
        verify_index(&index, &event.event, self.value["status"] == "enabled")?;
        let data=event.query(None,"query($id:uuid!){rows:sequent_backend_election_event(where:{id:{_eq:$id}}){presentation}}",json!({"id":event.event}))?;
        let presentation = &one(&data["rows"])?["presentation"];
        let encoded = text(&presentation["results_website"])?;
        ensure!(
            serde_json::from_str::<Value>(encoded)? == self.value,
            "Website configuration differs"
        );
        if self.value["status"] == "enabled" {
            ensure!(
                encoded
                    == r#"{"status":"enabled","access":"public","visibility_scope":"full_event"}"#,
                "Configuration text differs"
            );
        }
        *stage = 3;
        ensure!(
            presentation["elections_order"] == "custom",
            "Election order lost"
        );
        Ok(())
    }
}

const CASES: &str = include_str!("authoring.json");
pub fn run(root: &Path) -> Result<()> {
    let mut failed = 0;
    for case in serde_json::from_str::<Vec<Case>>(CASES)? {
        let (file, steps) = if case.column == Column::Website {
            (
                "results-website",
                [
                    "Import an event with custom ordering",
                    "Configure the results website",
                    "Refresh the results index and verify its owner, enabled flag and stored policy",
                    "Check the ordering did not change",
                ],
            )
        } else {
            (
                "tenant",
                [
                    "Read settings as the tenant administrator",
                    "Update one tenant setting",
                    "Read back the saved setting",
                    "Restore the original column",
                ],
            )
        };
        let suite = format!("scripts/e2e/robot/battery/event/{file}.robot");
        let report = |stage, state| {
            contracts::write_record(
                root,
                &case.id,
                &case.title,
                &suite,
                steps.map(String::from),
                stage,
                state,
            )
        };
        let mut stage = 0;
        report(stage, "running")?;
        let status = if Driver::new(1)
            .and_then(|mut driver| case.edit(&mut driver, &mut stage))
            .is_ok()
        {
            "passed"
        } else {
            failed += 1;
            eprintln!("{}: step {} failed", case.id, stage + 1);
            "failed"
        };
        report(stage, status)?;
        ensure!(
            case.column == Column::Website || stage != 3 || status == "passed",
            "Cannot continue after failed tenant restoration"
        );
    }
    ensure!(failed == 0, "{failed} authoring checks failed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn results_index_must_belong_to_the_fixture_and_match_its_policy() {
        let data = json!({"refreshResultsPublicationIndex":{"election_event_id":"event","results_enabled":false}});
        verify_index(&data, "event", false).unwrap();
        assert!(verify_index(&data, "other", false).is_err());
        assert!(verify_index(&data, "event", true).is_err());
        assert!(verify_index(&Value::Null, "event", false).is_err());
    }
    #[test]
    fn exact_authoring_stories() {
        let cases: Vec<Case> = serde_json::from_str(CASES).unwrap();
        assert_eq!(cases.len(), 18);
        let tenant = include_str!("../../../../scripts/e2e/robot/battery/event/tenant.robot");
        let website =
            include_str!("../../../../scripts/e2e/robot/battery/event/results-website.robot");
        assert!(tenant
            .lines()
            .chain(website.lines())
            .filter(|s| s.starts_with("The stored "))
            .eq(cases.iter().map(|c| c.title.as_str())));
        for c in cases.iter().take(16) {
            let row = tenant
                .split_once(&c.title)
                .unwrap()
                .1
                .lines()
                .nth(2)
                .unwrap()
                .trim();
            let (column, rest) = row.split_once("    ").unwrap();
            let (key, value) = rest.split_once("    ").unwrap();
            assert_eq!(key, c.key);
            assert_eq!(
                column,
                if c.column == Column::Settings {
                    "settings"
                } else {
                    "annotations"
                }
            );
            assert_eq!(serde_json::from_str::<Value>(value).unwrap(), c.value);
        }
    }
}
