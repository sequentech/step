// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Nine original P8 synthetic event-branding stories, through the real browser.
use super::*;
use std::io::Write;

#[derive(Clone, Copy)]
struct Case {
    id: &'static str,
    title: &'static str,
    fields: &'static str,
}

const CASES: [Case; 9] = [
    Case {id:"branding-event-logo", title:"The voting portal header shows the event's own logo", fields:r#"{"logo_url":"https://example.invalid/robot/event-logo.png","platform_branding_policy":"show"}"#},
    Case {id:"branding-platform-logo", title:"Without an event logo the voting portal header shows the platform logo and version", fields:r#"{"logo_url":null,"platform_branding_policy":"show"}"#},
    Case {id:"branding-blank-logo", title:"With platform branding hidden the voting portal header shows a blank logo and no version", fields:r#"{"logo_url":null,"platform_branding_policy":"hide"}"#},
    Case {id:"branding-page-title", title:"The voting portal browser tab shows the event's page title", fields:r#"{"page_title":"Robot Council Vote 2026"}"#},
    Case {id:"branding-event-icon", title:"The voting portal browser tab shows the event's icon", fields:r#"{"favicon_url":"https://example.invalid/robot/event-icon.png"}"#},
    Case {id:"branding-platform-icon", title:"Without an event icon the voting portal browser tab shows the platform icon", fields:r#"{"favicon_url":null,"platform_branding_policy":"show"}"#},
    Case {id:"branding-blank-icon", title:"With platform branding hidden and no event icon the voting portal browser tab shows no icon", fields:r#"{"favicon_url":null,"platform_branding_policy":"hide"}"#},
    Case {id:"branding-event-css", title:"The event's style sheet changes how the voting portal shows candidate names", fields:r#"{"css":".candidate-title { letter-spacing: 7px; }"}"#},
    Case {id:"branding-default-css", title:"Without a style sheet the voting portal shows candidate names with the portal's default spacing", fields:r#"{"css":""}"#},
];
const STEPS: [&str; 3] = [
    "Import and publish the synthetic council ballot",
    "Read the exact branding from the live Voting Portal and challenge Alice",
    "Verify the opened ballot still selects Alice and no vote was stored",
];

fn document(tag: &str, case: Case) -> Result<Value> {
    let mut doc = fixture::document(tag)?;
    let event = &mut doc["election_event"]["presentation"];
    let fields: serde_json::Map<String, Value> = serde_json::from_str(case.fields)?;
    event
        .as_object_mut()
        .context("Missing event presentation")?
        .extend(fields);
    doc["keycloak_event_realm"]["attributes"]["credential-input-policy"] = "standard".into();
    let contest = &mut doc["contests"][0];
    contest["min_votes"] = 0.into();
    contest["max_votes"] = 1.into();
    contest["winning_candidates_num"] = 1.into();
    contest["presentation"]["under_vote_policy"] = "allowed".into();
    doc["elections"][0]["presentation"]["audit_button_cfg"] = "show".into();
    Ok(doc)
}

fn browser(driver: &Driver, case: Case) -> Result<()> {
    let mut child = Command::new("/usr/local/bin/node")
        .arg("/opt/step-e2e/browser/branding-browser.mjs")
        .arg(driver.scratch.path())
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let write = child
        .stdin
        .take()
        .context("Missing private browser pipe")
        .and_then(|stdin| {
            Ok(serde_json::to_writer(
                stdin,
                &json!({
                    "case":case.id, "tenant":driver.tenant, "event":driver.event,
                    "user":fixture::voter(&driver.tag,1)
                }),
            )?)
        });
    if write.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    write?;
    ensure!(status.success());
    Ok(())
}

fn manifest(out: &Path, case: Case, completed: usize, state: &str) -> Result<()> {
    let steps = STEPS.iter().enumerate().map(|(i, title)| json!({
        "title":title,"status":if i < completed {"passed"} else if i == completed {state} else {"pending"}
    })).collect::<Vec<_>>();
    let row = json!({"schemaVersion":1,"caseId":case.id,"title":case.title,"status":state,
        "buildSha":env::var("STEP_E2E_BUILD_SHA").unwrap_or_default(),"steps":steps,"artifacts":[]});
    let mut file = tempfile::NamedTempFile::new_in(out)?;
    file.write_all(&serde_json::to_vec(&row)?)?;
    file.persist(out.join("run.json"))?;
    Ok(())
}

fn run_case(out: &Path, case: Case) -> Result<()> {
    let out = out.join(case.id);
    fs::create_dir(&out)?;
    let mut step = 0;
    let result = (|| -> Result<()> {
        let mut advance = |completed| {
            step = completed;
            manifest(&out, case, completed, "running")
        };
        advance(0)?;
        let mut driver = Driver::new(1)?;
        driver.import(&document(&driver.tag, case)?)?;
        driver.ceremony()?;
        driver.step(&["publish", "--election-event-id", &driver.event])?;
        driver.voting("OPEN")?;
        let style = revote::published_style(&driver)?;
        advance(1)?;
        browser(&driver, case)?;
        let path = driver.scratch.path();
        let response: Value =
            serde_json::from_slice(&pc08::read(&path.join("brand-result.json"), 1024)?)?;
        let ballot: Value = serde_json::from_slice(&pc08::read(
            &path.join("branding-challenge.json"),
            8 * 1024 * 1024,
        )?)?;
        advance(2)?;
        ensure!(ballot["config"]["public_key"] == style["public_key"]);
        let verdict = pc08::audit(
            &driver,
            "verify",
            json!({
                "auditable_ballot":ballot,"ballot_style":style,"expected_ballot_id":text(&response["challenged"])?
            }),
        )?;
        let alice = driver
            .names
            .iter()
            .find(|(_, name)| *name == "Alice")
            .context("Missing Alice")?
            .0;
        pc08::verify_opening(&verdict, &driver.contest, alice, false)?;
        ensure!(array(&pc08::rows(&driver)?)?.is_empty());
        driver.scratch.close()?;
        manifest(&out, case, 3, "passed")
    })();
    if result.is_err() {
        let _ = manifest(&out, case, step, "failed");
        bail!(
            "Native branding case {} failed at step {}",
            case.id,
            step + 1
        );
    }
    Ok(())
}

pub fn run(out: &Path, selected: Option<&str>) -> Result<()> {
    ensure!(
        env::var("STEP_E2E_NATIVE_BRANDING").as_deref() == Ok("true")
            && env::var("PORTAL_BROWSER_WS_ENDPOINT").as_deref() == Ok("ws://voting-portal:3333/")
            && env::var_os("CI").is_none()
            && env::var_os("GITHUB_ACTIONS").is_none()
    );
    ensure!(selected.is_none() || CASES.iter().any(|case| Some(case.id) == selected));
    fs::create_dir_all(out)?;
    let mut all_passed = true;
    for case in CASES
        .into_iter()
        .filter(|case| selected.is_none() || Some(case.id) == selected)
    {
        if let Err(error) = run_case(out, case) {
            eprintln!("{error}");
            all_passed = false;
        }
    }
    ensure!(all_passed, "Native browser branding pack did not pass");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_nine_exact_robot_cases_keep_the_same_vote() {
        let baseline = include_str!(
            "../../../../scripts/e2e/robot/battery/event/event-branding-in-portal.robot"
        )
        .split("*** Test Cases ***")
        .nth(1)
        .unwrap()
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with(char::is_whitespace))
        .collect::<Vec<_>>();
        assert_eq!(baseline, CASES.map(|case| case.title));
        assert_eq!(
            CASES
                .map(|case| case.id)
                .into_iter()
                .collect::<HashSet<_>>()
                .len(),
            9
        );
        for case in CASES {
            let doc = document("000000000000", case).unwrap();
            assert_eq!(doc["contests"][0]["max_votes"], 1);
            assert_eq!(doc["contests"][0]["min_votes"], 0);
            assert_eq!(
                doc["elections"][0]["presentation"]["audit_button_cfg"],
                "show"
            );
            assert_eq!(
                doc["keycloak_event_realm"]["attributes"]["credential-input-policy"],
                "standard"
            );
            let fields: serde_json::Map<String, Value> = serde_json::from_str(case.fields).unwrap();
            for (key, value) in fields {
                assert_eq!(doc["election_event"]["presentation"][key], value);
            }
        }
    }
}
