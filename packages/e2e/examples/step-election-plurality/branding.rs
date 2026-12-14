// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Optional original P8 branding and ordinary layout stories, through the real browser.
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
const LAYOUT_CASES: [Case; 34] = [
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
    Case {
        id: "P6a",
        title: "P6a Lists that cannot collapse show their candidates without a toggle",
        fields: r#"{"collapsible_lists":"disabled"}"#,
    },
    Case {
        id: "P6b",
        title: "P6b Collapsible lists that start expanded show their candidates",
        fields: r#"{"collapsible_lists":"enabled-expanded"}"#,
    },
    Case {
        id: "P6c",
        title: "P6c Collapsible lists that start collapsed hide their candidates until expanded",
        fields: r#"{"collapsible_lists":"enabled-collapsed"}"#,
    },
    Case {
        id: "P7a",
        title: "P7a Lists and candidates both checkable: the list has a checkbox of its own",
        fields: r#"{"enable_checkable_lists":"allow-selecting-candidates-and-lists"}"#,
    },
    Case {
        id: "P7b",
        title: "P7b Only candidates checkable: the list has no checkbox of its own",
        fields: r#"{"enable_checkable_lists":"allow-selecting-candidates"}"#,
    },
    Case {
        id: "P9a",
        title: "P9a Descriptions in English come from the election's and contest's English texts",
        fields: r#"{}"#,
    },
    Case {
        id: "P9b",
        title: "P9b Descriptions in French come from the election's and contest's French texts",
        fields: r#"{}"#,
    },
    Case {
        id: "P9c",
        title:
            "P9c Without translated text the start screen shows the election's plain description",
        fields: r#"{}"#,
    },
    Case {
        id: "P10a",
        title:
            "P10a Candidate lists and subtypes are headed and ordered as the contest presents them",
        fields: r#"{}"#,
    },
    Case {
        id: "P10b",
        title: "P10b Reversing the lists' sort order reverses their headings and nothing else",
        fields: r#"{}"#,
    },
    Case {
        id: "P12a",
        title: "P12a Without an English translation the contest shows its plain description",
        fields: r#"{}"#,
    },
    Case {
        id: "P12b",
        title: "P12b Without any description the contest shows none",
        fields: r#"{}"#,
    },
    Case {
        id: "P13a",
        title: "P13a Round checkbox icons mark every candidate with a circle",
        fields: r#"{"candidates_icon_checkbox_policy":"round-checkbox"}"#,
    },
    Case {
        id: "P13b",
        title: "P13b Square checkbox icons mark every candidate with a box",
        fields: r#"{"candidates_icon_checkbox_policy":"square-checkbox"}"#,
    },
    Case {
        id: "P14a",
        title: "P14a Two columns lay the candidates out in two columns on a wide screen",
        fields: r#"{"columns":2}"#,
    },
    Case {
        id: "P14b",
        title: "P14b One column lays the candidates out in one column",
        fields: r#"{"columns":1}"#,
    },
    Case { id: "P15a", title: "P15a Subtypes are headed in their configured order", fields: r#"{}"# },
    Case { id: "P15b", title: "P15b Swapping the subtypes' sort order swaps their headings", fields: r#"{}"# },
    Case { id: "P16a", title: "P16a Unshuffled lists keep their configured order on every visit", fields: r#"{"shuffle_categories":false}"# },
    Case { id: "P16b", title: "P16b Shuffled lists keep their set but not their order across visits", fields: r#"{"shuffle_categories":true}"# },
    Case { id: "P17a", title: "P17a An election defaulting to French describes itself in French to an English reader", fields: r#"{}"# },
    Case { id: "P17b", title: "P17b An election defaulting to English falls back to its plain description", fields: r#"{}"# },
    Case { id: "P19a", title: "P19a Radio selection: marking Bob after Alice replaces her", fields: r#"{"over_vote_policy":"allowed-with-msg","candidates_selection_policy":"radio"}"# },
    Case { id: "P19b", title: "P19b Cumulative selection: marking Bob after Alice keeps both", fields: r#"{"over_vote_policy":"allowed-with-msg","candidates_selection_policy":"cumulative"}"# },
    Case { id: "P21a", title: "P21a A list named for shuffling shows its candidates in changing orders", fields: r#"{"candidates_order":"custom","shuffle_categories":false,"shuffle_category_list":["north"]}"# },
    Case { id: "P21b", title: "P21b A list not named for shuffling keeps one candidate order", fields: r#"{"candidates_order":"custom","shuffle_categories":false,"shuffle_category_list":[]}"# },
    Case { id: "P22a", title: "P22a The ballot heads a candidate list and a subtype with their keys, not their configured names", fields: r#"{}"# },
    Case { id: "P22b", title: "P22b Lists and subtypes configured without names are headed with the same keys", fields: r#"{}"# },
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
            Self::Layout => "Verify this case’s exact layout behavior in the live Voting Portal and challenge the selection",
        }
    }
}

const STEPS: [&str; 3] = [
    "Import and publish the synthetic council ballot",
    "Read the live Voting Portal",
    "Verify the opened ballot selects the intended candidate and no vote was stored",
];

fn is_contest_control(id: &str) -> bool {
    ["P6", "P7", "P10", "P13", "P14", "P16", "P19", "P21"]
        .iter()
        .any(|prefix| id.starts_with(*prefix))
}

fn configure_layout(doc: &mut Value, id: &str) -> Result<()> {
    if id == "P3b" {
        doc["election_event"]["presentation"]["i18n"]["en"]["name"] = "Spring council vote".into();
    }
    if id.starts_with("P6") || id.starts_with("P7") {
        for candidate in doc["candidates"]
            .as_array_mut()
            .context("Missing list candidates")?
        {
            candidate["type"] = "council-list".into();
        }
    }
    if matches!(id, "P9a" | "P9b") {
        let election = &mut doc["elections"][0]["presentation"]["i18n"];
        election["en"]["description"] = "Choose the city council.".into();
        election["fr"]["description"] = "Choisissez le conseil municipal.".into();
        let contest = &mut doc["contests"][0]["presentation"]["i18n"];
        contest["en"]["description"] = "Choose one councillor.".into();
        contest["fr"]["description"] = "Choisissez un conseiller.".into();
    } else if id == "P9c" {
        doc["elections"][0]["description"] = "The council meets monthly.".into();
        doc["elections"][0]["presentation"]["i18n"]["en"]["description"] = "".into();
    }
    if matches!(id, "P10a" | "P10b") {
        let candidates = doc["candidates"]
            .as_array_mut()
            .context("Missing list candidates")?;
        ensure!(candidates.len() == 3);
        candidates[0]["type"] = "north".into();
        candidates[0]["presentation"]["subtype"] = "incumbent".into();
        candidates[1]["type"] = "north".into();
        candidates[2]["type"] = "south".into();
        let north = u8::from(id == "P10b");
        doc["contests"][0]["presentation"]["types_presentation"] = json!({
            "north":{"name_i18n":{"en":"North ward"},"sort_order":north,
                "subtypes_presentation":{"incumbent":{"name_i18n":{"en":"Incumbents"},"sort_order":0}}},
            "south":{"name_i18n":{"en":"South ward"},"sort_order":1-north}
        });
    }
    if matches!(id, "P15a" | "P15b" | "P22a" | "P22b") {
        let candidates = doc["candidates"]
            .as_array_mut()
            .context("Missing subtype candidates")?;
        ensure!(candidates.len() == 3);
        candidates[0]["type"] = "north".into();
        candidates[0]["presentation"]["subtype"] = "incumbent".into();
        candidates[1]["type"] = "north".into();
        candidates[1]["presentation"]["subtype"] = "newcomer".into();
        candidates[2]["type"] = "south".into();
        let types = match id {
            "P15a" | "P15b" => {
                let incumbent = u8::from(id == "P15b");
                json!({"north":{"name_i18n":{"en":"North ward"},"sort_order":0,
                    "subtypes_presentation":{
                        "incumbent":{"name_i18n":{"en":"Incumbents"},"sort_order":incumbent},
                        "newcomer":{"name_i18n":{"en":"Newcomers"},"sort_order":1-incumbent}}}})
            }
            "P22a" => json!({"north":{"name":"North ward","sort_order":0,"subtypes_presentation":{
                "incumbent":{"name":"Incumbents","sort_order":0}}},
                "south":{"name":"South ward","sort_order":1}}),
            _ => {
                json!({"north":{"sort_order":0,"subtypes_presentation":{"incumbent":{"sort_order":0}}},
                "south":{"sort_order":1}})
            }
        };
        doc["contests"][0]["presentation"]["types_presentation"] = types;
    }
    if id.starts_with("P16") || id.starts_with("P21") {
        doc["elections"][0]["presentation"]["voting_screen_back_policy"] = "start-screen".into();
        let candidates = doc["candidates"]
            .as_array_mut()
            .context("Missing shuffle candidates")?;
        ensure!(candidates.len() == 3);
        if id.starts_with("P16") {
            for (candidate, kind) in candidates.iter_mut().zip(["north", "south", "east"]) {
                candidate["type"] = kind.into();
            }
            doc["contests"][0]["presentation"]["types_presentation"] = json!({
                "south":{"name_i18n":{"en":"South ward"},"sort_order":0},
                "east":{"name_i18n":{"en":"East ward"},"sort_order":1},
                "north":{"name_i18n":{"en":"North ward"},"sort_order":2}
            });
        } else {
            for candidate in candidates {
                candidate["type"] = "north".into();
            }
        }
    }
    if matches!(id, "P17a" | "P17b") {
        let election = &mut doc["elections"][0];
        election["description"] = "The council meets monthly.".into();
        election["presentation"]["i18n"]["en"]["description"] = "".into();
        election["presentation"]["i18n"]["fr"]["description"] =
            "Choisissez le conseil municipal.".into();
        election["presentation"]["language_conf"]["default_language_code"] =
            if id == "P17a" { "fr" } else { "en" }.into();
        election["presentation"]["start_screen_title_policy"] = "election".into();
    }
    let named_election = match id {
        "P12a" => Some("Plain contest description"),
        "P12b" => Some("No contest description"),
        "P13a" => Some("Round icons"),
        "P13b" => Some("Square icons"),
        "P14a" => Some("Two columns"),
        "P14b" => Some("One column"),
        "P15a" => Some("Subtypes in order"),
        "P15b" => Some("Subtypes swapped"),
        "P16a" => Some("Lists unshuffled"),
        "P16b" => Some("Lists shuffled"),
        "P17a" => Some("Default French"),
        "P17b" => Some("Default English"),
        "P19a" => Some("Radio marks"),
        "P19b" => Some("Cumulative marks"),
        "P21a" => Some("North list shuffled"),
        "P21b" => Some("North list in place"),
        "P22a" => Some("Lists with configured names"),
        "P22b" => Some("Lists without names"),
        _ => None,
    };
    if let Some(title) = named_election {
        doc["elections"][0]["presentation"]["i18n"]["en"]["name"] = title.into();
    }
    if matches!(id, "P12a" | "P12b") {
        doc["contests"][0]["description"] = if id == "P12a" {
            "Choose one councillor."
        } else {
            ""
        }
        .into();
        doc["contests"][0]["presentation"]["i18n"]["en"]
            .as_object_mut()
            .context("Missing English contest presentation")?
            .remove("description");
    }
    Ok(())
}

fn document(tag: &str, case: Case, pack: Pack) -> Result<Value> {
    let mut doc = fixture::document(tag)?;
    let fields: serde_json::Map<String, Value> = serde_json::from_str(case.fields)?;
    let presentation = match pack {
        Pack::Branding => &mut doc["election_event"]["presentation"],
        Pack::Layout if is_contest_control(case.id) => &mut doc["contests"][0]["presentation"],
        Pack::Layout => &mut doc["elections"][0]["presentation"],
    };
    presentation
        .as_object_mut()
        .context("Missing presentation")?
        .extend(fields);
    doc["keycloak_event_realm"]["attributes"]["credential-input-policy"] = "standard".into();
    // Match the original fixture's voting rules. The P8 reference overrides its
    // minimum and audit location, whereas P3-P14 leave these values unchanged.
    let contest = &mut doc["contests"][0];
    contest["max_votes"] = 1.into();
    contest["winning_candidates_num"] = 1.into();
    match pack {
        Pack::Branding => {
            contest["min_votes"] = 0.into();
            contest["presentation"]["under_vote_policy"] = "allowed".into();
            doc["elections"][0]["presentation"]["audit_button_cfg"] = "show".into();
        }
        Pack::Layout => {
            contest["min_votes"] = 1.into();
            configure_layout(&mut doc, case.id)?;
        }
    }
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

fn expected_candidate(case: &str) -> &'static str {
    if matches!(case, "P19a" | "P19b") {
        "Bob"
    } else {
        "Alice"
    }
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
        let wanted = expected_candidate(case.id);
        let candidate = driver
            .names
            .iter()
            .find(|(_, name)| name.as_str() == wanted)
            .context("Missing expected synthetic candidate")?
            .0;
        pc08::verify_opening(&verdict, &driver.contest, candidate, false)?;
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
    fn layout_controls_map_only_the_exact_thirty_four_original_cases() {
        let source =
            include_str!("../../../../scripts/e2e/robot/battery/portal/ballot-layout.robot");
        for case in LAYOUT_CASES {
            assert!(source.lines().any(|line| line == case.title));
            let document = document("000000000000", case, Pack::Layout).unwrap();
            let fields: serde_json::Map<String, Value> = serde_json::from_str(case.fields).unwrap();
            for (key, expected) in fields {
                let scoped = if is_contest_control(case.id) {
                    &document["contests"][0]["presentation"]
                } else {
                    &document["elections"][0]["presentation"]
                };
                assert_eq!(scoped[key], expected);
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
    fn layout_fixture_preserves_fallback_language_lists_and_one_mark() {
        let build = |id| {
            document(
                "000000000000",
                *LAYOUT_CASES.iter().find(|case| case.id == id).unwrap(),
                Pack::Layout,
            )
            .unwrap()
        };
        let french = build("P9b");
        assert_eq!(
            french["contests"][0]["presentation"]["i18n"]["fr"]["description"],
            "Choisissez un conseiller."
        );
        assert_eq!(french["contests"][0]["min_votes"], 1);
        assert_eq!(french["contests"][0]["max_votes"], 1);
        assert_eq!(
            build("P9c")["elections"][0]["presentation"]["i18n"]["en"]["description"],
            ""
        );
        assert!(build("P12a")["contests"][0]["presentation"]["i18n"]["en"]
            .get("description")
            .is_none());
        assert!(array(&build("P6c")["candidates"])
            .unwrap()
            .iter()
            .all(|c| c["type"] == "council-list"));
        let reversed = build("P10b");
        assert_eq!(
            reversed["contests"][0]["presentation"]["types_presentation"]["north"]["sort_order"],
            1
        );
        assert_eq!(
            reversed["candidates"][0]["presentation"]["subtype"],
            "incumbent"
        );
    }

    #[test]
    fn named_fixtures_distinguish_sorting_language_and_marks() {
        let build = |id| {
            document(
                "000000000000",
                *LAYOUT_CASES.iter().find(|case| case.id == id).unwrap(),
                Pack::Layout,
            )
            .unwrap()
        };
        assert_eq!(
            build("P15b")["contests"][0]["presentation"]["types_presentation"]["north"]
                ["subtypes_presentation"]["newcomer"]["sort_order"],
            0
        );
        assert_eq!(build("P16b")["candidates"][2]["type"], "east");
        assert_eq!(
            build("P17a")["elections"][0]["presentation"]["language_conf"]["default_language_code"],
            "fr"
        );
        assert_eq!(
            build("P19b")["contests"][0]["presentation"]["over_vote_policy"],
            "allowed-with-msg"
        );
        assert_eq!(expected_candidate("P19b"), "Bob");
        assert_eq!(expected_candidate("P16b"), "Alice");
        assert_eq!(
            build("P21a")["contests"][0]["presentation"]["shuffle_category_list"],
            json!(["north"])
        );
        assert_eq!(
            build("P22a")["contests"][0]["presentation"]["types_presentation"]["north"]["name"],
            "North ward"
        );
        assert!(
            build("P22b")["contests"][0]["presentation"]["types_presentation"]["north"]["name"]
                .is_null()
        );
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
