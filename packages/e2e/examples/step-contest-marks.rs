// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Service-free election stories. Inputs and expectations are static, never
//! inferred from the helper. No Robot files are needed to run this binary.
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    env,
    fs::{self, File},
    path::Path,
    process::{Command, Stdio},
};
use tempfile::NamedTempFile;

const FIXTURE: &str = include_str!("../../voting-load/fixtures/election.json");
const SUITES: &[(&str, &str)] = &[
    (
        "election/contest_marks_rules",
        include_str!("election_rules/contest_marks_rules.json"),
    ),
    (
        "election/contest_selection_rules",
        include_str!("election_rules/contest_selection_rules.json"),
    ),
    (
        "election/contest_publication",
        include_str!("election_rules/contest_publication.json"),
    ),
    (
        "election/election_publication",
        include_str!("election_rules/election_publication.json"),
    ),
    (
        "election/slates",
        include_str!("election_rules/slates.json"),
    ),
    (
        "event/settings-refused-by-ballot-builder",
        include_str!("election_rules/builder_refusals.json"),
    ),
];
type Fields = BTreeMap<String, Value>;
type Marks = BTreeMap<String, i64>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    title: String,
    #[serde(default)]
    settings: Fields,
    #[serde(default)]
    published: Fields,
    refused: Option<String>,
    slates: Option<Value>,
    ballot: Option<Ballot>,
    slate: Option<Slate>,
    #[serde(default)]
    malformed: bool,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Ballot {
    marks: Marks,
    decoded: Option<Marks>,
    expect: Fields,
    state: Option<String>,
    write_in: Option<String>,
    written: Option<String>,
    encoding_error: Option<String>,
    encryption_error: Option<String>,
    acclaimed: bool,
    decline: bool,
    blank: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Slate {
    choose: String,
    before: Vec<String>,
    after: Option<Vec<String>>,
    removes: Option<bool>,
    order: Option<Vec<String>>,
    mobile: Option<String>,
    #[serde(default)]
    blue: Fields,
}

fn one(value: &Value) -> Result<&Value> {
    match value.as_array().map(Vec::as_slice) {
        Some([item]) => Ok(item),
        _ => bail!("Expected exactly one contest or style"),
    }
}

// Only expose a fixed failure description or a path from the static test,
// never raw helper responses, temporary paths, logs, or the source fixture.
fn check(actual: &Value, expected: &Fields) -> Result<()> {
    for (path, value) in expected {
        let target = if value == "<absent>" {
            None
        } else {
            Some(value)
        };
        ensure!(
            actual.pointer(path) == target,
            "Wrong or missing field: {path}"
        );
    }
    Ok(())
}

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

fn document(permissive: bool, case: &Case, template: &Value) -> Result<Value> {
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
    if permissive {
        contest["min_votes"] = json!(0);
        contest["max_votes"] = json!(2);
        for key in [
            "invalid_vote_policy",
            "blank_vote_policy",
            "under_vote_policy",
            "over_vote_policy",
        ] {
            contest["presentation"][key] = json!("allowed");
        }
    }
    let mut names = vec!["Alice", "Bob", "Carol"];
    if let Some(b) = &case.ballot {
        if b.write_in.is_some() {
            names.push("Write-in");
        }
        if b.marks.contains_key("Spoil") {
            names.push("Spoil");
        }
    }
    let mut slates = case
        .slates
        .as_ref()
        .map(|v| v.to_string().replace("{contest}", &contest_id));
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
        if let Some(text) = &mut slates {
            *text = text.replace(&format!("{{{name}}}"), &id);
        }
    }
    doc["candidates"] = Value::Array(candidates);
    if let Some(text) = slates {
        doc["elections"][0]["annotations"]["sequent.slates"] = json!(text);
    }
    for (path, value) in &case.settings {
        let (base, key) = path.rsplit_once('/').context("Invalid setting pointer")?;
        let target = doc
            .pointer_mut(base)
            .and_then(Value::as_object_mut)
            .context("Missing setting parent")?;
        if value == "<absent>" {
            target.remove(key);
        } else {
            target.insert(key.to_owned(), value.clone());
        }
    }
    Ok(doc)
}

fn invoke(helper: &Path, dir: &Path, args: &[&str], malformed: bool) -> Result<Value> {
    let output = dir.join("response.json");
    if output.exists() {
        fs::remove_file(&output)?;
    }
    let status = Command::new(helper)
        .current_dir(dir)
        .args(["--out", "response.json"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    let mut response: Value = serde_json::from_reader(File::open(output)?)?;
    if malformed {
        ensure!(
            status.code() == Some(1)
                && response["ok"] == false
                && response["error"]
                    .as_str()
                    .is_some_and(|s| s.contains("parsing selection.json")),
            "Malformed selection did not trigger a runner exit 1 for invalid JSON"
        );
        return Ok(Value::Null);
    }
    ensure!(
        status.success() && response["ok"] == true && response["result"].is_object(),
        "Release helper failed"
    );
    Ok(response["result"].take())
}

fn selection(contest: &Value, b: &Ballot) -> Result<Value> {
    let mut choices = vec![];
    let mut names = vec![];
    for c in contest["candidates"]
        .as_array()
        .context("No published candidates")?
    {
        let name = c["name"].as_str().context("Missing candidate name")?;
        names.push(name);
        let selected = b.marks.get(name).copied().unwrap_or(0) - 1;
        let text = b.write_in.as_ref().filter(|_| name == "Write-in");
        choices.push(json!({"id":c["id"],"selected":selected,"write_in_text":text}));
    }
    names.sort_unstable();
    let mut expected = vec!["Alice", "Bob", "Carol"];
    if b.marks.contains_key("Spoil") {
        expected.push("Spoil");
    }
    if b.write_in.is_some() {
        expected.push("Write-in");
    }
    ensure!(
        names == expected && b.marks.keys().all(|k| names.contains(&k.as_str())),
        "Wrong published candidates"
    );
    Ok(
        json!([{"contest_id":contest["id"],"is_explicit_invalid":b.marks.contains_key("Spoil"),
        "is_decline_to_vote":b.decline,"is_blank_ballot":b.blank,"invalid_errors":[],"invalid_alerts":[],"choices":choices}]),
    )
}

// Return every ordinary choice by name, including unmarked candidates (zero).
fn marks(contest: &Value, decoded: &Value, write_in: Option<&str>) -> Result<Marks> {
    let mut result = Marks::new();
    let candidates = contest["candidates"]
        .as_array()
        .context("Missing candidates")?;
    for row in decoded["choices"].as_array().context("Missing choices")? {
        let id = row["id"].as_str().context("Missing choice ID")?;
        let candidate = candidates
            .iter()
            .find(|c| c["id"] == id)
            .context("Unknown choice")?;
        let name = candidate["name"]
            .as_str()
            .context("Missing candidate name")?;
        if candidate["presentation"]["is_explicit_invalid"] == true {
            ensure!(name == "Spoil", "Unexpected invalid marker");
            continue;
        }
        if let ("Write-in", Some(expected)) = (name, write_in) {
            let value = if expected == "<absent>" {
                Value::Null
            } else {
                json!(expected)
            };
            ensure!(
                row.get("write_in_text") == Some(&value),
                "Incorrect decoded write-in"
            );
        }
        let selected = row["selected"].as_i64().context("Missing mark")?;
        ensure!(
            result.insert(name.into(), selected + 1).is_none(),
            "Duplicate decoded choice"
        );
    }
    Ok(result)
}

fn verify_ballot(b: &Ballot, contest: &Value, result: &Value) -> Result<()> {
    check(result, &b.expect)?;
    let decoded = one(&result["contests"])?;
    ensure!(
        decoded["contest_id"] == contest["id"],
        "Unexpected contest ID"
    );
    if b.acclaimed {
        ensure!(
            decoded["acclaimed"] == true,
            "Acclaimed contest was encoded"
        );
        return Ok(());
    }
    if let Some(reason) = &b.encoding_error {
        ensure!(
            decoded["encoded"] == false
                && decoded["encoding_error"]
                    .as_str()
                    .is_some_and(|s| s.contains(reason)),
            "Missing expected encoding refusal"
        );
        return Ok(());
    }
    if let Some(reason) = &b.encryption_error {
        ensure!(
            result["encryption"]["accepted"] == false
                && result["encryption"]["error"]
                    .as_str()
                    .is_some_and(|s| s.contains(reason)),
            "Missing expected encryption refusal"
        );
    }
    ensure!(decoded["encoded"] == true, "Contest did not encode");
    if let Some(expected) = &b.state {
        let invalid = decoded["invalid"].as_bool().context("Missing validity")?;
        let blank = decoded["blank"].as_bool().context("Missing blank status")?;
        let state = if invalid {
            "invalid"
        } else if blank {
            "blank"
        } else {
            "valid"
        };
        ensure!(
            state == expected,
            "Wrong contest validity: expected {expected}, got {state}"
        );
    }
    let actual = marks(contest, decoded, b.written.as_deref())?;
    let mut expected = Marks::new();
    for candidate in contest["candidates"]
        .as_array()
        .context("Missing candidates")?
    {
        let name = candidate["name"]
            .as_str()
            .context("Missing candidate name")?;
        if name == "Spoil" {
            ensure!(
                candidate["presentation"]["is_explicit_invalid"] == true,
                "Missing invalid marker"
            );
            continue;
        }
        let mark = b.marks.get(name).copied().unwrap_or(0);
        let normalized = if contest["counting_algorithm"] == "plurality-at-large" {
            mark.min(1)
        } else {
            mark
        };
        expected.insert(name.into(), normalized);
    }
    ensure!(actual == expected, "Contest marks changed in the codec");
    if let Some(exact) = &b.decoded {
        ensure!(
            actual
                .into_iter()
                .filter(|(_, n)| *n > 0)
                .collect::<Marks>()
                == *exact,
            "Wrong decoded ranks or points"
        );
    }
    Ok(())
}

fn verify_slate(s: &Slate, contest: &Value, result: &Value) -> Result<()> {
    ensure!(result.get("problems").is_none(), "Failed to apply slate");
    let config = &result["config"];
    let slates = config["slates"]
        .as_array()
        .context("Missing published slates")?;
    if let Some(expected) = &s.after {
        let after = marks(contest, one(&result["selection"])?, None)?;
        let selected: Vec<_> = after
            .into_iter()
            .filter_map(|(name, n)| (n > 0).then_some(name))
            .collect();
        ensure!(
            selected == *expected,
            "Unexpected selection after choosing slate"
        );
    }
    if let Some(expected) = s.removes {
        ensure!(
            result["removes_choices"] == expected,
            "Incorrect slate removal status"
        );
    }
    if let Some(order) = &s.order {
        ensure!(
            slates.iter().map(|v| &v["id"]).eq(order),
            "Unexpected slate order"
        );
    }
    if let Some(state) = &s.mobile {
        ensure!(
            config["mobile_candidate_lists"] == *state,
            "Unexpected mobile list state"
        );
    }
    if !s.blue.is_empty() {
        let mut blue = slates.iter().filter(|v| v["id"] == "blue");
        let item = blue.next().context("Missing blue slate")?;
        ensure!(blue.next().is_none(), "Duplicate blue slate");
        for (k, v) in &s.blue {
            ensure!(item.get(k) == Some(v), "Wrong slate field: {k}");
        }
    }
    Ok(())
}
fn run_case(
    permissive: bool,
    case: &Case,
    template: &Value,
    helper: &Path,
    step: &mut usize,
) -> Result<()> {
    let work = tempfile::tempdir()?;
    let dir = work.path();
    let doc = document(permissive, case, template)?;
    serde_json::to_writer(File::create(dir.join("doc.json"))?, &doc)?;
    let result = invoke(helper, dir, &["publish", "doc.json"], false)?;
    if let Some(reason) = &case.refused {
        ensure!(
            result["refused"].as_str().is_some_and(|s| {
                // Event presentation errors use the debug form of serde's message.
                s.contains(reason) || (!permissive && s.replace("\\\"", "\"").contains(reason))
            }),
            "Publication did not return the expected refusal"
        );
        return Ok(());
    }
    let style = one(&result["styles"]).context("Missing published ballot style")?;
    let contest = one(&style["contests"])?;
    check(style, &case.published)?;
    if case.ballot.is_none() && case.slate.is_none() && !case.malformed {
        return Ok(());
    }
    for key in ["min_votes", "max_votes"] {
        ensure!(
            contest[key] == doc["contests"][0][key],
            "Wrong published {key}"
        );
    }
    *step = 1;
    serde_json::to_writer(File::create(dir.join("style.json"))?, style)?;
    let path = dir.join("selection.json");
    if let Some(s) = &case.slate {
        let initial = Ballot {
            marks: s.before.iter().map(|name| (name.clone(), 1)).collect(),
            ..Default::default()
        };
        serde_json::to_writer(File::create(path)?, &selection(contest, &initial)?)?;
        let result = invoke(
            helper,
            dir,
            &["apply-slate", "style.json", &s.choose, "selection.json"],
            false,
        )?;
        return verify_slate(s, contest, &result);
    }
    if case.malformed {
        fs::write(path, "{ this is not json")?;
    } else {
        let b = case.ballot.as_ref().context("Missing input ballot")?;
        serde_json::to_writer(File::create(path)?, &selection(contest, b)?)?;
    }
    let result = invoke(
        helper,
        dir,
        &["interpret", "style.json", "selection.json"],
        case.malformed,
    )?;
    if let Some(b) = &case.ballot {
        verify_ballot(b, contest, &result)?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [helper, out] = args.as_slice() else {
        bail!("Usage: step-contest-marks RELEASE_HELPER NEW_REPORT_DIR");
    };
    let helper = Path::new(helper).canonicalize()?;
    let out = Path::new(out);
    fs::create_dir(out)?;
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
    let mut failed = 0;
    for (suite, data) in SUITES {
        for case in serde_json::from_str::<Vec<Case>>(data)? {
            let id = &case.id;
            ensure!(
                !id.is_empty()
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
                "Invalid case ID"
            );
            let dir = out.join(id);
            fs::create_dir(&dir)?;
            let mut step = 0;
            let mut titles = vec![if case.refused.is_some() {
                "Check the exact publication refusal"
            } else {
                "Publish and check the council ballot style"
            }];
            if case.slate.is_some() {
                titles.push("Apply slate and check the resulting selection and configuration");
            }
            if case.ballot.is_some() {
                titles.push("Check encoding, decoded marks and ballot rules");
            }
            if case.malformed {
                titles.push("Confirm that malformed JSON causes runner exit 1");
            }
            let result = run_case(
                suite.starts_with("election/"),
                &case,
                &template,
                &helper,
                &mut step,
            );
            let verdict = if result.is_ok() { "passed" } else { "failed" };
            let mut steps: Vec<_> = titles
                .into_iter()
                .enumerate()
                .map(|(i, title)| {
                    let status = if i < step {
                        "passed"
                    } else if i == step {
                        verdict
                    } else {
                        "pending"
                    };
                    json!({"title":title,"status":status})
                })
                .collect();
            if let Some(reason) = &case.refused {
                steps[0]["expected"] = json!(reason);
            }
            if !case.published.is_empty() {
                steps[0]["expected"] = json!(serde_json::to_string(&case.published)?);
            }
            if let Err(e) = result {
                failed += 1;
                let reason = if e.is::<std::io::Error>() || e.is::<serde_json::Error>() {
                    "Cannot read or write release test data".to_string()
                } else {
                    e.to_string()
                };
                steps[step]["detail"] = json!(reason);
                eprintln!("{id}: {reason}");
            } else {
                println!("{id}: passed");
            }
            let report = json!({"schemaVersion":1,"caseId":id,"title":case.title,"status":verdict,"steps":steps,
            "source":{"suite":format!("scripts/e2e/robot/battery/{suite}.robot"),"case":case.title},"artifacts":[],"buildSha":env::var("STEP_E2E_BUILD_SHA").ok()});
            let mut file = NamedTempFile::new_in(&dir)?;
            serde_json::to_writer(&mut file, &report)?;
            file.persist(dir.join("run.json"))?;
        }
    }
    ensure!(failed == 0, "{failed} election rule cases failed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_stories_and_native_plan() {
        let mut ids = vec![];
        for (suite, data) in SUITES {
            let path = format!(
                "{}/../../scripts/e2e/robot/battery/{suite}.robot",
                env!("CARGO_MANIFEST_DIR")
            );
            let reference = fs::read_to_string(path).unwrap();
            let titles = reference
                .split_once("*** Test Cases ***")
                .unwrap()
                .1
                .split("*** Keywords ***")
                .next()
                .unwrap()
                .lines()
                .filter(|l| !l.is_empty() && !l.starts_with(char::is_whitespace));
            let cases: Vec<Case> = serde_json::from_str(data).unwrap();
            assert_eq!(
                titles.collect::<Vec<_>>(),
                cases.iter().map(|c| c.title.as_str()).collect::<Vec<_>>()
            );
            for c in cases {
                assert!(
                    [
                        c.refused.is_some(),
                        c.malformed,
                        c.slate.is_some(),
                        c.ballot.is_some()
                    ]
                    .into_iter()
                    .filter(|v| *v)
                    .count()
                        <= 1
                );
                ids.push(c.id);
            }
        }
        let expected: Vec<_> = include_str!("../../../scripts/e2e/native-cases.tsv")
            .lines()
            .filter_map(|line| line.strip_suffix("\tcontest-marks"))
            .collect();
        assert_eq!(ids, expected);
    }
    #[test]
    fn absence_is_not_null() {
        let fields = Fields::from([("/flag".into(), json!("<absent>"))]);
        assert!(check(&json!({}), &fields).is_ok());
        assert!(check(&json!({"flag":null}), &fields).is_err());
    }
    #[test]
    fn wrong_candidate_or_missing_unmarked_choice_fails() {
        let contest =
            json!({"id":"one","candidates":[{"id":"a","name":"Alice"},{"id":"b","name":"Bob"}]});
        let ballot = Ballot {
            marks: Marks::from([("Alice".into(), 1)]),
            ..Default::default()
        };
        let mut result = json!({"contests":[{"contest_id":"one","encoded":true,"choices":[{"id":"a","selected":0},{"id":"b","selected":-1}]}]});
        verify_ballot(&ballot, &contest, &result).unwrap();
        result["contests"][0]["choices"][1]["selected"] = json!(0);
        assert!(verify_ballot(&ballot, &contest, &result).is_err());
        result["contests"][0]["choices"]
            .as_array_mut()
            .unwrap()
            .pop();
        assert!(verify_ballot(&ballot, &contest, &result).is_err());
    }
}
