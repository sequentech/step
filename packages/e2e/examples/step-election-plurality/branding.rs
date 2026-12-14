// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Optional original P8 branding and P3–P5 layout stories, through the real browser.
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
const LAYOUT_CASES: [Case; 6] = [
    Case {
        id: "P3a",
        title: "P3a The start screen is titled with the election's name",
        fields: r#"{"start_screen_title_policy":"election"}"#,
    },
    Case {
        id: "P3b",
        title: "P3b The start screen is titled with the event's name",
        fields: r#"{"start_screen_title_policy":"election-event"}"#,
    },
    Case {
        id: "P4a",
        title: "P4a A mandatory declaration holds Start Voting until it is ticked",
        fields: r#"{"security_confirmation_policy":"mandatory"}"#,
    },
    Case {
        id: "P4b",
        title: "P4b Without a declaration Start Voting is available at once",
        fields: r#"{"security_confirmation_policy":"none"}"#,
    },
    Case {
        id: "P5a",
        title: "P5a Back on the voting screen returns to the start screen",
        fields: r#"{"voting_screen_back_policy":"start-screen"}"#,
    },
    Case {
        id: "P5b",
        title: "P5b Back on the voting screen returns to the election list",
        fields: r#"{"voting_screen_back_policy":"election-selection-screen"}"#,
    },
];

#[derive(Clone, Copy)]
pub(super) enum Pack {
    Branding,
    Layout,
}

impl Pack {
    fn cases(self) -> &'static [Case] {
        match self {
            Self::Branding => &CASES,
            Self::Layout => &LAYOUT_CASES,
        }
    }

    fn guard(self) -> &'static str {
        match self {
            Self::Branding => "STEP_E2E_NATIVE_BRANDING",
            Self::Layout => "STEP_E2E_NATIVE_LAYOUT",
        }
    }

    fn observation(self) -> &'static str {
        match self {
            Self::Branding => "Read the exact branding from the live Voting Portal and challenge Alice",
            Self::Layout => "Verify the configured title, declaration or Back behavior in the live Voting Portal and challenge Alice",
        }
    }
}

const STEPS: [&str; 3] = [
    "Import and publish the synthetic council ballot",
    "Read the live Voting Portal",
    "Verify the opened ballot still selects Alice and no vote was stored",
];

fn document(tag: &str, case: Case, pack: Pack) -> Result<Value> {
    let mut doc = fixture::document(tag)?;
    let fields: serde_json::Map<String, Value> = serde_json::from_str(case.fields)?;
    let presentation = match pack {
        Pack::Branding => &mut doc["election_event"]["presentation"],
        Pack::Layout => &mut doc["elections"][0]["presentation"],
    };
    presentation
        .as_object_mut()
        .context("Missing presentation")?
        .extend(fields);
    if case.id == "P3b" {
        doc["election_event"]["presentation"]["i18n"]["en"]["name"] = "Spring council vote".into();
    }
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

fn manifest(out: &Path, case: Case, pack: Pack, completed: usize, state: &str) -> Result<()> {
    let steps = STEPS.iter().enumerate().map(|(i, title)| json!({
        "title":if i == 1 {pack.observation()} else {*title},"status":if i < completed {"passed"} else if i == completed {state} else {"pending"}
    })).collect::<Vec<_>>();
    let row = json!({"schemaVersion":1,"caseId":case.id,"title":case.title,"status":state,
        "buildSha":env::var("STEP_E2E_BUILD_SHA").unwrap_or_default(),"steps":steps,"artifacts":[]});
    let mut file = tempfile::NamedTempFile::new_in(out)?;
    file.write_all(&serde_json::to_vec(&row)?)?;
    file.persist(out.join("run.json"))?;
    Ok(())
}

fn run_case(out: &Path, case: Case, pack: Pack) -> Result<()> {
    let out = out.join(case.id);
    fs::create_dir(&out)?;
    let mut step = 0;
    let result = (|| -> Result<()> {
        let mut advance = |completed| {
            step = completed;
            manifest(&out, case, pack, completed, "running")
        };
        advance(0)?;
        let mut driver = Driver::new(1)?;
        driver.import(&document(&driver.tag, case, pack)?)?;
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
        manifest(&out, case, pack, 3, "passed")
    })();
    if result.is_err() {
        let _ = manifest(&out, case, pack, step, "failed");
        bail!(
            "Native voting portal case {} failed at step {}",
            case.id,
            step + 1
        );
    }
    Ok(())
}

pub(super) fn run(out: &Path, selected: Option<&str>, pack: Pack) -> Result<()> {
    ensure!(
        env::var(pack.guard()).as_deref() == Ok("true")
            && env::var("PORTAL_BROWSER_WS_ENDPOINT").as_deref() == Ok("ws://voting-portal:3333/")
            && env::var_os("CI").is_none()
            && env::var_os("GITHUB_ACTIONS").is_none()
    );
    ensure!(selected.is_none() || pack.cases().iter().any(|case| Some(case.id) == selected));
    fs::create_dir_all(out)?;
    let mut all_passed = true;
    for case in pack
        .cases()
        .iter()
        .copied()
        .filter(|case| selected.is_none() || Some(case.id) == selected)
    {
        if let Err(error) = run_case(out, case, pack) {
            eprintln!("{error}");
            all_passed = false;
        }
    }
    ensure!(all_passed, "Native voting portal pack did not pass");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layout_controls_map_only_the_exact_six_original_cases() {
        let source =
            include_str!("../../../../scripts/e2e/robot/battery/portal/ballot-layout.robot");
        for case in LAYOUT_CASES {
            assert!(source.lines().any(|line| line == case.title));
            let document = document("000000000000", case, Pack::Layout).unwrap();
            let fields: serde_json::Map<String, Value> = serde_json::from_str(case.fields).unwrap();
            for (key, expected) in fields {
                assert_eq!(document["elections"][0]["presentation"][key], expected);
            }
            if case.id == "P3b" {
                assert_eq!(
                    document["election_event"]["presentation"]["i18n"]["en"]["name"],
                    "Spring council vote"
                );
            }
        }
    }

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
            let doc = document("000000000000", case, Pack::Branding).unwrap();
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
