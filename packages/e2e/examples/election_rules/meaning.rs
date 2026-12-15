// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Accepted Town Hall ballots. Use the release's ordinary disposable challenge
//! helper. Only literal test expectations and step names enter the report.
use super::*;
use serde::Deserialize;
const REFERENCE: [&str; 4] = ["custom", "A first", "show", "off"];
const BACKGROUNDS: &str = "scripts/e2e/robot/battery/ballot/ballot-backgrounds.robot";
const CODEC: &str = "scripts/e2e/robot/battery/ballot/packed-codec.robot";
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Case {
    pub id: String,
    title: String,
    // blank, invalid, whole blank, decline, layout, portal whole-blank mark
    settings: [&'static str; 6],
    background: Option<[&'static str; 4]>,
    audit: Option<&'static str>,
    codec: Option<&'static str>,
    // voter, screen, Mayor, Council, whole-election mark
    checks: Vec<[&'static str; 5]>,
}
pub(super) fn cases(seed: &seed::Seed) -> Result<Vec<Case>> {
    let mut cases: Vec<Case> = serde_json::from_str(include_str!("meaning.json"))?;
    let (sample, _) = sampling::backgrounds(seed);
    for (slot, mask) in sample.into_iter().enumerate() {
        let row = slot + 1;
        let id = format!("ballot-background-seed-1-{row}");
        let case = cases
            .iter_mut()
            .find(|c| c.id == id)
            .context("Missing background slot")?;
        let [order, listing, audit, confirm] = [
            ["alphabetical", "custom"][usize::from(mask >> 3)],
            ["A first", "B first"][usize::from((mask >> 2) & 1)],
            ["show", "show-in-help"][usize::from((mask >> 1) & 1)],
            ["off", "on"][usize::from(mask & 1)],
        ];
        case.background = Some([order, listing, audit, confirm]);
        case.id = format!("ballot-background-seed-{}-{row}", seed.digits);
        case.title=format!("Seed {} background {row}: every voter's ballot means the same with candidate order {order}, Mayor listing {listing}, audit button {audit}, cast confirmation {confirm}",seed.digits);
    }
    Ok(cases)
}

fn named<'a>(entries: &'a Value, name: &str) -> Result<&'a Value> {
    list(entries)?
        .iter()
        .find(|e| english_name(e).ok() == Some(name))
        .context("Ballot entry missing")
}

fn publish(
    helper: &Path,
    settings: [&'static str; 6],
    background: Option<[&str; 4]>,
) -> Result<(Value, Value)> {
    let [blank_votes, invalid_votes, whole_blank, decline, layout, _] = settings;
    let rules = Story {
        id: "",
        title: "",
        blank_votes,
        invalid_votes,
        whole_blank,
        decline,
        layout,
        intention: Intention::BothContestsEmpty,
    };
    let keys = Operation::Keygen.run(helper, &json!({}))?;
    let key = text(&keys["public_key"])?;
    let mut rows = rules.publication_request(key)?;
    if let Some([order, listing, audit, confirm]) = background {
        for c in rows["contests"].as_array_mut().context("No contests")? {
            c["presentation"]["candidates_order"] = json!(order);
        }
        let mayor = named(&rows["contests"], "Mayor")?["id"].clone();
        for c in rows["candidates"].as_array_mut().context("No candidates")? {
            let name = english_name(c)?;
            if c["contest_id"] == mayor && matches!(name, "A" | "B") {
                let first = (name == "A") == (listing == "A first");
                c["presentation"]["sort_order"] = json!(if first { 1 } else { 2 });
            }
        }
        rows["election"]["presentation"]["audit_button_cfg"] = json!(audit);
        rows["election"]["presentation"]["cast_vote_confirm"] = json!(confirm == "on");
    }
    let mut published = Operation::Publish.run(helper, &rows)?;
    ensure!(published["refusal"].is_null(), "Publication refused");
    let style = published["ballot_style"].take();
    rules.verify_publication(&style, key)?;
    if let Some([order, listing, audit, confirm]) = background {
        for c in list(&style["contests"])? {
            ensure!(
                c["presentation"]["candidates_order"] == order,
                "Wrong candidate ordering"
            );
        }
        let candidates = &named(&style["contests"], "Mayor")?["candidates"];
        for name in ["A", "B"] {
            let first = (name == "A") == (listing == "A first");
            ensure!(
                named(candidates, name)?["presentation"]["sort_order"] == if first { 1 } else { 2 },
                "Wrong Mayor listing"
            );
        }
        ensure!(
            style["election_presentation"]["audit_button_cfg"] == audit,
            "Wrong audit button"
        );
        ensure!(
            style["election_presentation"]["cast_vote_confirm"] == (confirm == "on"),
            "Wrong cast confirmation"
        );
    }
    Ok((style, keys))
}

fn selection(style: &Value, voter: &str, blank: bool) -> Result<Value> {
    let (mayor, council) = match voter {
        "Ada" => ("A", "X"),
        "Bo" => ("", "Y"),
        "Cy" => ("Blank vote", "X"),
        "Di" | "Ed" => ("", ""),
        _ => bail!("Unknown intention"),
    };
    let mut selections = vec![];
    for c in list(&style["contests"])? {
        let is_mayor = english_name(c)? == "Mayor";
        let choice = if is_mayor { mayor } else { council };
        let mut choices = vec![];
        for candidate in list(&c["candidates"])? {
            let selected = english_name(candidate)? == choice;
            choices.push(json!({"id":text(&candidate["id"])?,"selected":if selected{0}else{-1},"write_in_text":null}));
        }
        selections.push(json!({"contest_id":text(&c["id"])?,"choices":choices,
            "is_explicit_invalid":voter=="Bo" && is_mayor,"is_decline_to_vote":voter=="Di",
            "is_blank_ballot":voter=="Ed" && blank,"invalid_errors":[],"invalid_alerts":[]}));
    }
    Ok(json!(selections))
}

fn check_meaning(
    style: &Value,
    opened: &Value,
    [_, _, mayor, council, mark]: [&str; 5],
) -> Result<()> {
    ensure!(
        opened.get("decode_error") == Some(&Value::Null),
        "Could not decode ballot"
    );
    let contests = list(&opened["contests"])?;
    ensure!(contests.len() == 2, "Expected two decoded contests");
    for (name, expected) in [("Mayor", mayor), ("Council", council)] {
        let original = named(&style["contests"], name)?;
        let c = contests
            .iter()
            .find(|c| c["contest_id"] == original["id"])
            .context("Missing contest")?;
        ensure!(
            c["is_decline_to_vote"] == (mark == "declined")
                && c["is_blank_ballot"] == (mark == "whole blank"),
            "{name}: wrong whole-ballot mark"
        );
        let mut selected = vec![];
        for id in list(&c["selected_candidate_ids"])? {
            let candidate = list(&original["candidates"])?
                .iter()
                .find(|item| item["id"] == *id)
                .context("Unknown candidate")?;
            selected.push(english_name(candidate)?);
        }
        selected.sort_unstable();
        let mut actual = if selected.is_empty() {
            "nothing".to_owned()
        } else {
            selected.join(", ")
        };
        if c["is_explicit_invalid"]
            .as_bool()
            .context("Missing invalid mark")?
        {
            actual.push_str(" + invalid mark");
        }
        for kind in ["errors", "alerts"] {
            let keys = list(&c[format!("invalid_{kind}")])?
                .iter()
                .map(text)
                .collect::<Result<Vec<_>>>()?;
            if !keys.is_empty() {
                let labels = keys
                    .iter()
                    .map(|s| s.strip_prefix("errors.").unwrap_or(s))
                    .collect::<Vec<_>>();
                actual.push_str(&format!("; {kind}: {}", labels.join(", ")));
            }
        }
        ensure!(
            actual == expected,
            "{name}: decoded choice, alerts or errors differ from expectation"
        );
    }
    Ok(())
}

fn check_voter(
    helper: &Path,
    style: &Value,
    keys: &Value,
    check: [&str; 5],
    whole: bool,
    stage: &mut usize,
) -> Result<()> {
    let [voter, screen, ..] = check;
    *stage = 1;
    if voter != "Di" {
        let s = Operation::Screen.run(
            helper,
            &json!({"ballot_style":style,"selections":selection(style,voter,false)?}),
        )?;
        ensure!(
            s["refusal"].is_null()
                && s["next_refused"] == false
                && s["warning_dialog"] == (screen == "warned"),
            "{voter}: wrong screen decision"
        );
    } else {
        ensure!(
            screen == "not shown",
            "Decline does not show the voting screen"
        );
    }
    *stage = 2;
    let enc = Operation::Encrypt.run(
        helper,
        &json!({"ballot_style":style,"selections":selection(style,voter,whole)?}),
    )?;
    ensure!(enc["encrypted"] == true, "{voter}: challenge not encrypted");
    let ballot = &enc["auditable_ballot"];
    *stage = 3;
    let opened=Operation::Verify.run(helper,&json!({"auditable_ballot":ballot,"ballot_style":style,"expected_ballot_id":text(&enc["ballot_id"])?}))?;
    ensure!(
        opened["ciphertext_verified"] == true
            && opened["ballot_id_matches_file"] == true
            && opened["ballot_style_matches"] == true,
        "{voter}: opening, ID or ballot style mismatch"
    );
    check_meaning(style, &opened, check)?;
    *stage = 4;
    let decrypted = Operation::Decrypt.run(
        helper,
        &json!({"auditable_ballot":ballot,"private_key":keys["private_key"]}),
    )?;
    ensure!(
        decrypted["plaintexts_match"] == true,
        "{voter}: trustee decryption differs from opening"
    );
    check_meaning(style, &decrypted, check)?;
    *stage = 5;
    // Negative control on the disposable fixture only, as in check_opened.
    let control = Operation::IntegrityControl.run(
        helper,
        &json!({"auditable_ballot":ballot,"part":"plaintext"}),
    )?;
    let rejected = Operation::Verify.run(
        helper,
        &json!({"auditable_ballot":control["auditable_ballot"]}),
    )?;
    ensure!(
        rejected["ciphertext_verified"] == false,
        "{voter}: inconsistent opening not rejected"
    );
    Ok(())
}

impl Case {
    fn compare(&self, helper: &Path, codec: &str, stage: &mut usize) -> Result<()> {
        let mut inputs = vec![];
        for second in [false, true] {
            let mut settings = self.settings;
            let mut bg = REFERENCE;
            match codec {
                "decline" => settings[3] = if second { "disabled" } else { "enabled" },
                "whole-blank" => settings[2] = if second { "disabled" } else { "enabled" },
                "confirmation" => bg[3] = if second { "on" } else { "off" },
                "order" => bg[0] = if second { "alphabetical" } else { "custom" },
                _ => bail!("Unknown packed comparison"),
            }
            let display = matches!(codec, "confirmation" | "order");
            let (style, _) = publish(helper, settings, display.then_some(bg))?;
            inputs.push(json!({"ballot_style":style,"selections":selection(&style,"Ada",false)?}));
        }
        *stage = 1;
        let result =
            Operation::Compare.run(helper, &json!({"first":inputs[0],"second":inputs[1]}))?;
        ensure!(
            result["refusal"].is_null()
                && result["equal"] == matches!(codec, "confirmation" | "order"),
            "Unexpected packed comparison"
        );
        Ok(())
    }

    fn check_audit(&self, helper: &Path, control: &str, stage: &mut usize) -> Result<()> {
        let (style, _) = publish(helper, self.settings, None)?;
        *stage = 1;
        if control == "capacity" {
            ensure!(
                style["multi_contest_encoding_mode"] == "expanded-capacity",
                "Expected expanded-capacity packed layout"
            );
            return Ok(());
        }
        let enc = Operation::Encrypt.run(
            helper,
            &json!({"ballot_style":style,"selections":selection(&style,"Ada",false)?}),
        )?;
        ensure!(
            enc["encrypted"] == true,
            "Could not encrypt synthetic challenge"
        );
        let ballot = &enc["auditable_ballot"];
        *stage = 2;
        match control {
            "original" => {
                let verified=Operation::Verify.run(helper,&json!({"auditable_ballot":ballot,"expected_ballot_id":text(&enc["ballot_id"])?}))?;
                ensure!(
                    verified["layout"] == self.settings[4],
                    "Unexpected challenge layout"
                );
                ensure!(
                    verified["ciphertext_verified"] == true
                        && verified["ballot_id_matches_expected"] == true,
                    "Challenge verification or ID mismatch"
                );
            }
            "unrelated-key" => {
                let other = Operation::Keygen.run(helper, &json!({}))?;
                let decrypted = Operation::Decrypt.run(
                    helper,
                    &json!({"auditable_ballot":ballot,"private_key":other["private_key"]}),
                )?;
                ensure!(
                    decrypted["plaintexts_match"] == false,
                    "Unrelated key matched the opening"
                );
            }
            "plaintext" | "randomness" => {
                let inconsistent = Operation::IntegrityControl
                    .run(helper, &json!({"auditable_ballot":ballot,"part":control}))?;
                let checked = Operation::Verify.run(
                    helper,
                    &json!({"auditable_ballot":inconsistent["auditable_ballot"]}),
                )?;
                ensure!(
                    checked["ciphertext_verified"] == false,
                    "Inconsistent {control} was not rejected"
                );
            }
            _ => bail!("Unknown integrity control"),
        }
        Ok(())
    }

    pub fn run(&self, helper: &Path, out: &Path) -> Result<()> {
        fs::create_dir(out)?;
        let (suite, steps): (&str, &[&str]) = if let Some(control) = self.audit {
            let suite = "scripts/e2e/robot/battery/ballot/audit-verification.robot";
            if control == "capacity" {
                (
                    suite,
                    &["Publish Town Hall", "Check expanded-capacity layout"],
                )
            } else {
                (
                    suite,
                    &[
                        "Publish Town Hall",
                        "Encrypt disposable challenge",
                        "Check challenge verification outcome",
                    ],
                )
            }
        } else if self.codec.is_some() {
            (
                CODEC,
                &[
                    "Publish both versions and select A and X",
                    "Compare packed encodings of the same choices",
                ],
            )
        } else {
            (
                if self.background.is_some() {
                    BACKGROUNDS
                } else {
                    SUITE
                },
                &[
                    "Publish Town Hall with the expected policies",
                    "Check screen decisions",
                    "Encrypt synthetic challenges",
                    "Verify openings, IDs, choices and marks",
                    "Check trustee decryption against the same expectations",
                    "Reject inconsistent openings",
                ],
            )
        };
        let mut stage = 0;
        manifest(&self.id, &self.title, suite, steps, out, stage, "running")?;
        let result = (|| {
            if let Some(control) = self.audit {
                return self.check_audit(helper, control, &mut stage);
            }
            if let Some(codec) = self.codec {
                return self.compare(helper, codec, &mut stage);
            }
            if let Some(bg) = self.background {
                if self.id != "ballot-background-reference" {
                    ensure!(bg != REFERENCE, "No background change");
                    publish(helper, self.settings, Some(REFERENCE))?;
                }
            }
            let (style, keys) = publish(helper, self.settings, self.background)?;
            ensure!(!self.checks.is_empty(), "No ballot checks");
            for &check in &self.checks {
                check_voter(
                    helper,
                    &style,
                    &keys,
                    check,
                    self.settings[5] == "yes",
                    &mut stage,
                )?;
            }
            Ok(())
        })();
        manifest(
            &self.id,
            &self.title,
            suite,
            steps,
            out,
            stage,
            if result.is_ok() { "passed" } else { "failed" },
        )?;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn historical_pr_examples_still_match() {
        let snapshot: Vec<Case> = serde_json::from_str(include_str!("meaning.json")).unwrap();
        let generated = cases(&seed::Seed {
            digits: "1".into(),
            source: "default",
        })
        .unwrap();
        assert_eq!(snapshot.len(), generated.len());
        for (old, new) in snapshot.iter().zip(generated.iter()) {
            assert_eq!(
                (&old.id, &old.title, old.background),
                (&new.id, &new.title, new.background)
            );
        }
    }
    #[test]
    fn exact_accepted_matrix() {
        let reference =
            include_str!("../../../../scripts/e2e/robot/battery/ballot/ballot-meaning.robot");
        let cases = cases(&seed::Seed {
            digits: "1".into(),
            source: "default",
        })
        .unwrap();
        let mut source = reference.lines().filter(|s| s.contains("    accepted    "));
        for c in cases
            .iter()
            .filter(|c| c.audit.is_none() && c.codec.is_none() && c.background.is_none())
        {
            let row = source.next().unwrap().split("    ").collect::<Vec<_>>();
            assert_eq!(c.title, row[0]);
            assert_eq!(c.checks, [[row[2], row[3], row[5], row[6], row[7]]]);
            let name = &row[1][1..];
            let settings = reference
                .lines()
                .find(|s| s.starts_with(&format!("&{name}    ")))
                .unwrap();
            let values = settings
                .split("    ")
                .skip(1)
                .map(|s| s.split_once('=').unwrap().1)
                .collect::<Vec<_>>();
            assert_eq!(c.settings.as_slice(), values);
            assert_eq!(
                c.id,
                format!(
                    "ballot-meaning-{}-{}",
                    name.trim_matches(['{', '}'])
                        .replace(' ', "-")
                        .to_lowercase(),
                    row[2].to_lowercase()
                )
            );
        }
        assert_eq!(source.next(), None);
    }
    #[test]
    fn display_controls_use_all_five_base_expectations() {
        let cases = cases(&seed::Seed {
            digits: "1".into(),
            source: "default",
        })
        .unwrap();
        let base = cases
            .iter()
            .filter(|c| c.title.starts_with("Control base:"))
            .flat_map(|c| c.checks.clone())
            .collect::<Vec<_>>();
        assert_eq!(base.len(), 5);
        let backgrounds = cases
            .iter()
            .filter(|c| c.background.is_some())
            .collect::<Vec<_>>();
        assert_eq!(backgrounds.len(), 6);
        for c in backgrounds {
            assert_eq!(c.checks, base);
        }
        assert_eq!(cases.iter().filter(|c| c.codec.is_some()).count(), 4);
        assert_eq!(cases.len(), 134);
        let source =
            include_str!("../../../../scripts/e2e/robot/battery/ballot/audit-verification.robot");
        let titles = source
            .split_once("*** Test Cases ***")
            .unwrap()
            .1
            .lines()
            .filter(|s| !s.is_empty() && !s.starts_with(char::is_whitespace));
        // OVCS adds six proof/ciphertext controls and a legacy layout story.
        // Keep their Robot coverage separate from the shared native plan.
        let ovcs_only = [
            "A packed challenge ballot with a ciphertext component swapped does not verify",
            "A packed challenge ballot with its second Naor-Yung ciphertext swapped does not verify",
            "A packed challenge ballot with its proof commitments swapped does not verify",
            "A per-contest challenge ballot with a ciphertext component swapped does not verify",
            "A per-contest challenge ballot with its second Naor-Yung ciphertext swapped does not verify",
            "A per-contest challenge ballot with its proof commitments swapped does not verify",
            "Contests that refuse over-votes publish the legacy packed layout and Ada's challenge ballot verifies in it",
        ];
        let (branch, shared): (Vec<_>, Vec<_>) = titles.partition(|s| ovcs_only.contains(s));
        assert_eq!(branch, ovcs_only);
        assert!(shared.into_iter().eq(cases
            .iter()
            .filter(|c| c.audit.is_some())
            .map(|c| c.title.as_str())));
    }
}
