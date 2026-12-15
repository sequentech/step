// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Native synthetic Town Hall, packed codec and core review tests.
//! No ballots are cast. Synthetic challenge material stays in temporary files.
#[path = "background/sampling.rs"]
mod sampling;
#[path = "background/seed.rs"]
mod seed;
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    env,
    fs::{self, File},
    path::Path,
    process::{Command, Stdio},
};
use tempfile::NamedTempFile;

// OVCS binds synthetic ballot keys to the same test ceremony as ReviewRules.py.
const CEREMONY_ID: &str = "7b1c0000-0000-4000-8000-0000000000e1";
const SUITE: &str = "scripts/e2e/robot/battery/ballot/ballot-meaning.robot";
const FIXTURE: &str =
    include_str!("../../../scripts/e2e/robot/battery/ballot/fixtures/town-hall.json");
const STEPS: [&str; 2] = [
    "Publish the Town Hall ballot and verify its settings",
    "Mark the ballot as intended; the voting screen must not continue",
];

#[derive(Clone, Copy)]
enum Intention {
    MayorInvalidAndCouncilY,
    BothContestsEmpty,
}

// Exact Town Hall cases that terminate at the voting screen, without encryption.
struct Story {
    id: &'static str,
    title: &'static str,
    blank_votes: &'static str,
    invalid_votes: &'static str,
    whole_blank: &'static str,
    decline: &'static str,
    layout: &'static str,
    intention: Intention,
}

const STORIES: [Story; 13] = [
    Story {
        id: "ballot-meaning-row-04-bo",
        title: "Row 04: Bo marks Mayor invalid and votes Y for Council",
        blank_votes: "allowed",
        invalid_votes: "not-allowed",
        whole_blank: "disabled",
        decline: "enabled",
        layout: "multiple-contests",
        intention: Intention::MayorInvalidAndCouncilY,
    },
    Story {
        id: "ballot-meaning-row-09-bo",
        title: "Row 09: Bo marks Mayor invalid and votes Y for Council",
        blank_votes: "warn",
        invalid_votes: "not-allowed",
        whole_blank: "enabled",
        decline: "disabled",
        layout: "single-contest",
        intention: Intention::MayorInvalidAndCouncilY,
    },
    Story {
        id: "ballot-meaning-row-14-bo",
        title: "Row 14: Bo marks Mayor invalid and votes Y for Council",
        blank_votes: "warn-only-in-review",
        invalid_votes: "not-allowed",
        whole_blank: "enabled",
        decline: "disabled",
        layout: "single-contest",
        intention: Intention::MayorInvalidAndCouncilY,
    },
    Story {
        id: "ballot-meaning-row-16-ed",
        title: "Row 16: Ed leaves both contests empty",
        blank_votes: "not-allowed",
        invalid_votes: "allowed",
        whole_blank: "enabled",
        decline: "disabled",
        layout: "multiple-contests",
        intention: Intention::BothContestsEmpty,
    },
    Story {
        id: "ballot-meaning-row-17-ed",
        title: "Row 17: Ed leaves both contests empty",
        blank_votes: "not-allowed",
        invalid_votes: "warn",
        whole_blank: "enabled",
        decline: "disabled",
        layout: "single-contest",
        intention: Intention::BothContestsEmpty,
    },
    Story {
        id: "ballot-meaning-row-18-ed",
        title: "Row 18: Ed leaves both contests empty",
        blank_votes: "not-allowed",
        invalid_votes: "warn-invalid-implicit-and-explicit",
        whole_blank: "disabled",
        decline: "disabled",
        layout: "single-contest",
        intention: Intention::BothContestsEmpty,
    },
    Story {
        id: "ballot-meaning-row-19-bo",
        title: "Row 19: Bo marks Mayor invalid and votes Y for Council",
        blank_votes: "not-allowed",
        invalid_votes: "not-allowed",
        whole_blank: "disabled",
        decline: "disabled",
        layout: "multiple-contests",
        intention: Intention::MayorInvalidAndCouncilY,
    },
    Story {
        id: "ballot-meaning-row-19-ed",
        title: "Row 19: Ed leaves both contests empty",
        blank_votes: "not-allowed",
        invalid_votes: "not-allowed",
        whole_blank: "disabled",
        decline: "disabled",
        layout: "multiple-contests",
        intention: Intention::BothContestsEmpty,
    },
    Story {
        id: "ballot-meaning-row-20-ed",
        title: "Row 20: Ed leaves both contests empty",
        blank_votes: "not-allowed",
        invalid_votes: "allowed-with-exclusive-explicit",
        whole_blank: "enabled",
        decline: "enabled",
        layout: "multiple-contests",
        intention: Intention::BothContestsEmpty,
    },
    Story {
        id: "ballot-meaning-control-invalid-refused-bo",
        title: "Control invalid refused: Bo marks Mayor invalid and votes Y for Council",
        blank_votes: "allowed",
        invalid_votes: "not-allowed",
        whole_blank: "enabled",
        decline: "enabled",
        layout: "multiple-contests",
        intention: Intention::MayorInvalidAndCouncilY,
    },
    Story {
        id: "ballot-meaning-control-blank-refused-ed",
        title: "Control blank refused: Ed leaves both contests empty",
        blank_votes: "not-allowed",
        invalid_votes: "allowed",
        whole_blank: "enabled",
        decline: "enabled",
        layout: "multiple-contests",
        intention: Intention::BothContestsEmpty,
    },
    Story {
        id: "ballot-meaning-control-blank-refused-no-whole-blank-ed",
        title: "Control blank refused no whole blank: Ed leaves both contests empty",
        blank_votes: "not-allowed",
        invalid_votes: "allowed",
        whole_blank: "disabled",
        decline: "enabled",
        layout: "multiple-contests",
        intention: Intention::BothContestsEmpty,
    },
    Story {
        id: "ballot-meaning-control-per-contest-blank-refused-ed",
        title: "Control per contest blank refused: Ed leaves both contests empty",
        blank_votes: "not-allowed",
        invalid_votes: "allowed",
        whole_blank: "enabled",
        decline: "enabled",
        layout: "single-contest",
        intention: Intention::BothContestsEmpty,
    },
];

fn list(value: &Value) -> Result<&[Value]> {
    value
        .as_array()
        .map(Vec::as_slice)
        .context("Expected a list")
}

fn text(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| !s.is_empty())
        .context("Expected a value")
}

fn english_name(value: &Value) -> Result<&str> {
    value["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| value["presentation"]["i18n"]["en"]["name"].as_str())
        .context("Expected an English name")
}

#[derive(Clone, Copy)]
enum Operation {
    Keygen,
    Publish,
    Screen,
    Encrypt,
    Verify,
    Decrypt,
    Compare,
    IntegrityControl,
}

impl Operation {
    fn name(self) -> &'static str {
        match self {
            Self::Keygen => "keygen",
            Self::Publish => "publish",
            Self::Screen => "screen",
            Self::Encrypt => "encrypt",
            Self::Verify => "verify",
            Self::Decrypt => "decrypt",
            Self::Compare => "packed_plaintexts_equal",
            Self::IntegrityControl => "tamper",
        }
    }

    fn run(self, helper: &Path, request: &Value) -> Result<Value> {
        let work = tempfile::tempdir()?;
        let input = work.path().join("request.json");
        let output = work.path().join("response.json");
        serde_json::to_writer(File::create(&input)?, request)?;
        let done = Command::new(helper)
            .arg(self.name())
            .arg("--in")
            .arg(input)
            .arg("--out")
            .arg(&output)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        ensure!(done.success(), "Release {} helper failed", self.name());
        let mut response: Value = serde_json::from_reader(File::open(output)?)?;
        ensure!(
            response["ok"] == true && response["result"].is_object(),
            "Release {} helper returned no result",
            self.name()
        );
        Ok(response["result"].take())
    }
}

impl Story {
    fn publication_request(&self, key: &str) -> Result<Value> {
        let mut rows: Value = serde_json::from_str(FIXTURE)?;
        let contests = rows["contests"]
            .as_array_mut()
            .context("Missing fixture contests")?;
        for contest in contests {
            if english_name(contest)? == "Mayor" {
                contest["presentation"]["invalid_vote_policy"] = json!(self.invalid_votes);
            }
            contest["presentation"]["blank_vote_policy"] = json!(self.blank_votes);
        }
        rows["election"]["presentation"]["blank_ballots_policy"] = json!(self.whole_blank);
        rows["election"]["presentation"]["decline_to_vote_policy"] = json!(self.decline);
        rows["election_event"]["presentation"]["contest_encryption_policy"] = json!(self.layout);
        rows["public_key"] = json!(key);
        Ok(rows)
    }

    fn verify_publication(&self, style: &Value, key: &str) -> Result<()> {
        let contests = list(&style["contests"])?;
        let mut names = contests
            .iter()
            .map(english_name)
            .collect::<Result<Vec<_>>>()?;
        names.sort_unstable();
        ensure!(
            names == ["Council", "Mayor"],
            "Unexpected published contests"
        );
        for contest in contests {
            let presentation = &contest["presentation"];
            ensure!(
                presentation["blank_vote_policy"] == self.blank_votes,
                "Wrong blank-vote policy"
            );
            if english_name(contest)? == "Mayor" {
                ensure!(
                    presentation["invalid_vote_policy"] == self.invalid_votes,
                    "Wrong explicit-invalid policy"
                );
            }
        }
        let election = &style["election_presentation"];
        ensure!(
            election["blank_ballots_policy"] == self.whole_blank,
            "Wrong whole-blank policy"
        );
        ensure!(
            election["decline_to_vote_policy"] == self.decline,
            "Wrong decline policy"
        );
        ensure!(
            style["election_event_presentation"]["contest_encryption_policy"] == self.layout,
            "Wrong encoding layout"
        );
        ensure!(
            style["public_key"]
                == json!({"public_key":key,"is_demo":false,"keys_ceremony_id":CEREMONY_ID,"configuration_id":null}),
            "Published key does not match the test key"
        );
        Ok(())
    }

    fn marks(&self, style: &Value) -> Result<Value> {
        let bo = matches!(self.intention, Intention::MayorInvalidAndCouncilY);
        let mut selections = vec![];
        for contest in list(&style["contests"])? {
            let name = english_name(contest)?;
            let mut matches = 0;
            let mut choices = vec![];
            for candidate in list(&contest["candidates"])? {
                let selected = bo && name == "Council" && english_name(candidate)? == "Y";
                matches += usize::from(selected);
                choices.push(json!({
                    "id":text(&candidate["id"])?,
                    "selected":if selected { 0 } else { -1 },
                    "write_in_text":null
                }));
            }
            ensure!(
                matches == usize::from(bo && name == "Council"),
                "Wrong fixture choices"
            );
            selections.push(json!({
                "contest_id":text(&contest["id"])?,
                "is_explicit_invalid":bo && name == "Mayor",
                "is_decline_to_vote":false,
                "is_blank_ballot":false,
                "invalid_errors":[],
                "invalid_alerts":[],
                "choices":choices
            }));
        }
        Ok(json!(selections))
    }

    fn verify_screen(&self, screen: &Value) -> Result<()> {
        ensure!(
            screen["refusal"].is_null(),
            "Screen model could not encode the selection"
        );
        ensure!(
            screen["layout"] == self.layout,
            "Screen evaluated a different layout"
        );
        ensure!(
            screen["next_refused"] == true,
            "Expected the screen to stop the voter"
        );
        Ok(())
    }

    fn manifest(&self, out: &Path, step: usize, status: &str) -> Result<()> {
        manifest(self.id, self.title, SUITE, &STEPS, out, step, status)
    }

    fn run(&self, helper: &Path, out: &Path) -> Result<()> {
        fs::create_dir(out)?;
        let mut step = 0;
        let result = (|| {
            self.manifest(out, step, "running")?;
            let keys = Operation::Keygen.run(helper, &json!({}))?;
            let key = text(&keys["public_key"])?;
            let published = Operation::Publish.run(helper, &self.publication_request(key)?)?;
            ensure!(
                published["refusal"].is_null(),
                "Release helper did not publish"
            );
            let style = &published["ballot_style"];
            self.verify_publication(style, key)?;

            step = 1;
            self.manifest(out, step, "running")?;
            let screen = Operation::Screen.run(
                helper,
                &json!({
                    "ballot_style":style,"selections":self.marks(style)?
                }),
            )?;
            self.verify_screen(&screen)?;
            // The Robot columns for encryption/opening are all '-', so this story ends here.
            self.manifest(out, step, "passed")
        })();
        if result.is_err() {
            self.manifest(out, step, "failed")?;
        }
        result
    }
}

#[path = "election_rules/council.rs"]
mod council;
#[path = "election_rules/meaning.rs"]
mod meaning;
#[path = "election_rules/review.rs"]
mod review;
fn manifest(
    id: &str,
    title: &str,
    suite: &str,
    titles: &[&str],
    out: &Path,
    step: usize,
    status: &str,
) -> Result<()> {
    let steps: Vec<_> = titles
        .iter()
        .enumerate()
        .map(|(i, title)| {
            let state = if i < step {
                "passed"
            } else if i == step {
                status
            } else {
                "pending"
            };
            json!({"title":title,"status":state})
        })
        .collect();
    let mut value = json!({
        "schemaVersion":1,"caseId":id,"title":title,"status":status,
        "source":{"suite":suite,"case":title},"steps":steps,"artifacts":[]
    });
    if let Ok(sha) = env::var("STEP_E2E_BUILD_SHA") {
        if sha.len() == 40 && sha.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            value["buildSha"] = json!(sha);
        }
    }
    let file = NamedTempFile::new_in(out)?;
    serde_json::to_writer(&file, &value)?;
    file.persist(out.join("run.json"))?;
    Ok(())
}

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let helper = args
        .next()
        .context("Provide release ballot helper and a new report directory")?;
    let report = args.next().context("Provide a new report directory")?;
    let id = args.next();
    ensure!(
        args.next().is_none(),
        "Expected helper, report directory and optional case ID"
    );
    let helper = Path::new(&helper)
        .canonicalize()
        .context("Release ballot helper not found")?;
    ensure!(helper.is_file(), "Release ballot helper must be a file");
    let cases: Vec<_> = STORIES
        .iter()
        .filter(|story| {
            id.as_deref()
                .is_none_or(|id| id == std::ffi::OsStr::new(story.id))
        })
        .collect();
    let reviews = review::cases()?
        .into_iter()
        .filter(|story| {
            id.as_deref()
                .is_none_or(|id| id == std::ffi::OsStr::new(&story.id))
        })
        .collect::<Vec<_>>();
    let seed = seed::Seed::read()?;
    let meanings = meaning::cases(&seed)?
        .into_iter()
        .filter(|case| {
            id.as_deref()
                .is_none_or(|id| id == std::ffi::OsStr::new(&case.id))
        })
        .collect::<Vec<_>>();
    ensure!(
        !cases.is_empty() || !reviews.is_empty() || !meanings.is_empty(),
        "Unknown case ID"
    );
    let report = Path::new(&report);
    fs::create_dir(report).context("Use a new report directory")?;
    seed.record(report)?;
    let mut failed = 0;
    for story in cases {
        match story.run(&helper, &report.join(story.id)) {
            Ok(()) => println!("{}: passed", story.id),
            Err(error) => {
                eprintln!("{}: {error}", story.id);
                failed += 1;
            }
        }
    }
    if !reviews.is_empty() {
        let template = council::template()?;
        for story in reviews {
            match story.run(&helper, &report.join(&story.id), &template) {
                Ok(()) => println!("{}: passed", story.id),
                Err(error) => {
                    eprintln!("{}: {error}", story.id);
                    failed += 1;
                }
            }
        }
    }
    for case in meanings {
        match case.run(&helper, &report.join(&case.id)) {
            Ok(()) => println!("{}: passed", case.id),
            Err(error) => {
                eprintln!("{}: {error}", case.id);
                failed += 1;
            }
        }
    }
    if failed != 0 {
        bail!("{failed} ballot screen case(s) failed");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn story_ids_keep_exact_robot_sources() {
        let suite = include_str!("../../../scripts/e2e/robot/battery/ballot/ballot-meaning.robot");
        let expected: std::collections::BTreeSet<_> = suite
            .lines()
            .filter(|line| line.ends_with("    must change the ballot    -    -    -    -"))
            .map(|line| line.split("    ").next().unwrap())
            .collect();
        let titles: std::collections::BTreeSet<_> =
            STORIES.iter().map(|story| story.title).collect();
        let ids: std::collections::BTreeSet<_> = STORIES.iter().map(|story| story.id).collect();
        assert_eq!(ids.len(), STORIES.len());
        assert_eq!(titles.len(), STORIES.len());
        assert_eq!(titles, expected);
    }

    #[test]
    fn screen_refusal_must_be_the_normal_rule_not_an_encoding_error() {
        let story = STORIES
            .iter()
            .find(|story| story.layout == "single-contest")
            .unwrap();
        let mut screen = json!({"layout":"single-contest","refusal":null,"next_refused":true});
        story.verify_screen(&screen).unwrap();
        screen["refusal"] = json!("could not encode");
        assert!(story.verify_screen(&screen).is_err());
        screen["refusal"] = Value::Null;
        screen["next_refused"] = json!(false);
        assert!(story.verify_screen(&screen).is_err());
    }
}
