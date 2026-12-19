// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `instructions`: contest instruction text that agrees with the contest's
//! selection limit. Ported from `scripts/e2e/robot/battery/portal/instructions.py`.
//!
//! The fixture contest carries the free-text description "Vote for no more than
//! 1" (and its French translation). The OVCS portal shows that description as
//! written (ui-essentials `ballot/Question.tsx`, `.contest-description`), so a
//! case that raises `max_votes` would show a voter an instruction that
//! contradicts the ballot. Before import, each inherited instruction is
//! rewritten in the OVCS portal's own wording for the contest's maximum
//! (`contest.paperBallot.voteForNoMoreThan` in
//! `packages/voting-portal/src/translations/<lang>.ts`). A description a case
//! authored itself is never touched.
//!
//! Release 10.1 has no `voteForNoMoreThan` translation. There the inherited
//! instruction is rewritten in the fixture's own wording for the contest's
//! maximum instead.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value as Json};

use super::battery_election::BatteryElection;
use super::py::{self, assertion};
use super::{fixtures, product};
use crate::exec::Ctx;
use crate::library::{no_state, Args, Failure, KeywordDef, KwResult, LibraryDef, Scope};
use crate::value::Value;

/// The languages the fixture's inherited instruction is written in.
const LANGUAGES: [&str; 2] = ["en", "fr"];

static INHERITED_EN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^Vote for no more than (\d+)\n?\z").expect("regex"));
static INHERITED_FR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:Votez pour au plus (\d+)|Votez pour (\d+) au maximum)\n?\z").expect("regex")
});
static TRANSLATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"voteForNoMoreThan_other:\s*"((?:[^"\\]|\\.)*)""#).expect("regex")
});

/// `contest.paperBallot.voteForNoMoreThan_other` of the OVCS portal for
/// `count`; on release 10.1 the fixture's own wording.
///
/// # Errors
/// When the product is unknown or the translation cannot be read.
pub fn wording(language: &str, count: &str) -> Result<String, Failure> {
    wording_for(product::is_ovcs()?, language, count)
}

fn wording_for(ovcs: bool, language: &str, count: &str) -> Result<String, Failure> {
    if !ovcs {
        return match language {
            "en" => Ok(format!("Vote for no more than {count}")),
            "fr" => Ok(format!("Votez pour au plus {count}")),
            other => Err(py::key_error(other)),
        };
    }
    let path = fixtures::repository_root()
        .join("packages/voting-portal/src/translations")
        .join(format!("{language}.ts"));
    let text = std::fs::read_to_string(&path).map_err(|_| {
        Failure::fail(format!(
            "FileNotFoundError: [Errno 2] No such file or directory: {}",
            py::repr_str(&path.display().to_string())
        ))
    })?;
    let found = TRANSLATION.captures(&text).ok_or_else(|| {
        assertion(format!(
            "The {language} portal translation has no voteForNoMoreThan_other"
        ))
    })?;
    Ok(found[1].replace("{{count}}", count))
}

fn count(language: &str, text: &Json) -> Option<i64> {
    let text = text.as_str().unwrap_or_default();
    let pattern = match language {
        "en" => &INHERITED_EN,
        "fr" => &INHERITED_FR,
        _ => return None,
    };
    let found = pattern.captures(text)?;
    found
        .iter()
        .skip(1)
        .flatten()
        .find_map(|group| group.as_str().parse().ok())
}

/// `(label, language, path)` of each instruction text of a contest; the path
/// is `None` for the contest's own `description`.
fn texts(contest: &Json) -> Vec<(String, &'static str, Option<String>)> {
    let mut found = vec![("description".to_string(), "en", None)];
    let i18n = contest
        .get("presentation")
        .filter(|p| !super::settings::is_falsy(p))
        .and_then(|p| p.get("i18n"))
        .filter(|i| !super::settings::is_falsy(i))
        .and_then(Json::as_object);
    for (language, values) in i18n.into_iter().flatten() {
        let Some(language) = LANGUAGES.iter().find(|known| **known == language) else {
            continue;
        };
        if values
            .as_object()
            .is_some_and(|v| v.contains_key("description"))
        {
            found.push((
                format!("{language} description"),
                language,
                Some((*language).to_string()),
            ));
        }
    }
    found
}

fn text_at<'a>(contest: &'a Json, path: Option<&String>) -> Option<&'a Json> {
    match path {
        None => contest.get("description"),
        Some(language) => contest
            .get("presentation")?
            .get("i18n")?
            .get(language)?
            .get("description"),
    }
}

fn text_at_mut<'a>(contest: &'a mut Json, path: Option<&String>) -> Option<&'a mut Json> {
    match path {
        None => contest.get_mut("description"),
        Some(language) => contest
            .get_mut("presentation")?
            .get_mut("i18n")?
            .get_mut(language)?
            .get_mut("description"),
    }
}

fn name(contest: &Json) -> String {
    let truthy = |value: Option<&Json>| value.filter(|v| !super::settings::is_falsy(v)).cloned();
    let english = contest
        .get("presentation")
        .and_then(|p| p.get("i18n"))
        .and_then(|i| i.get("en"));
    let value = truthy(contest.get("name"))
        .or_else(|| truthy(english.and_then(|e| e.get("name"))))
        .or_else(|| contest.get("id").cloned())
        .unwrap_or_else(|| json!("contest"));
    py::str(&value)
}

/// Each inherited instruction whose number is not the contest's `max_votes`.
pub fn contradictions(document: &Json) -> Vec<String> {
    let mut found = Vec::new();
    for contest in document
        .get("contests")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
    {
        let max_votes = contest.get("max_votes").cloned().unwrap_or(Json::Null);
        for (label, language, path) in texts(contest) {
            let Some(number) =
                text_at(contest, path.as_ref()).and_then(|text| count(language, text))
            else {
                continue;
            };
            if !py::eq(&json!(number), &max_votes) {
                found.push(format!(
                    "{}: {label} says {number}, max_votes is {}",
                    name(contest),
                    py::str(&max_votes)
                ));
            }
        }
    }
    found
}

/// Rewrites every inherited instruction for its contest's `max_votes`.
///
/// # Errors
/// When the wording cannot be read or a contest has no `max_votes`.
pub fn follow_selection_limits(document: &mut Json) -> Result<(), Failure> {
    follow_for(product::is_ovcs()?, document)
}

fn follow_for(ovcs: bool, document: &mut Json) -> Result<(), Failure> {
    let Some(contests) = document.get_mut("contests").and_then(Json::as_array_mut) else {
        return Ok(());
    };
    for contest in contests {
        for (_, language, path) in texts(contest) {
            let inherited = text_at(contest, path.as_ref()).and_then(|text| count(language, text));
            if inherited.is_none() {
                continue;
            }
            let max_votes = py::str(py::at(contest, "max_votes")?);
            let text = wording_for(ovcs, language, &max_votes)?;
            if let Some(slot) = text_at_mut(contest, path.as_ref()) {
                *slot = json!(text);
            }
        }
    }
    Ok(())
}

fn kw_follow(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    ctx.with_library::<BatteryElection, _>("BatteryElection", |election, _| {
        follow_selection_limits(&mut election.document)?;
        let left = contradictions(&election.document);
        if !left.is_empty() {
            return Err(assertion(format!(
                "Contest instructions contradict their limits: {}",
                left.join("; ")
            )));
        }
        Ok(Value::None)
    })?
}

/// The library definition.
pub fn library() -> LibraryDef {
    LibraryDef {
        name: "instructions".into(),
        scope: Scope::Global,
        create: no_state,
        keywords: vec![KeywordDef::native(
            "each contest's instruction follows its selection limit",
            &[],
            kw_follow,
        )],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The OVCS wording comes from the voting portal's translations, which only an
    /// OVCS checkout has (`scripts/e2e/product`), as test_instructions.py skipped.
    fn ovcs_checkout() -> bool {
        let path = fixtures::repository_root().join("scripts/e2e/product");
        let ovcs = std::fs::read_to_string(path).is_ok_and(|text| text.trim() == product::OVCS);
        if !ovcs {
            eprintln!("skipped: needs the OVCS voting portal translations");
        }
        ovcs
    }

    fn contest(max_votes: i64, description: &str, french: &str) -> Json {
        json!({
            "max_votes": max_votes,
            "description": description,
            "presentation": {"i18n": {
                "en": {"name": "Mayor", "description": description},
                "fr": {"name": "Maire", "description": french},
            }},
        })
    }

    #[test]
    fn ovcs_follows_the_portal_translations() {
        if !ovcs_checkout() {
            return;
        }
        let mut document =
            json!({"contests": [contest(2, "Vote for no more than 1", "Votez pour au plus 1")]});
        follow_for(true, &mut document).expect("follow");
        let changed = &document["contests"][0];
        assert_eq!(changed["description"], json!("Vote for no more than 2"));
        assert_eq!(
            changed["presentation"]["i18n"]["en"]["description"],
            json!("Vote for no more than 2")
        );
        assert_eq!(
            changed["presentation"]["i18n"]["fr"]["description"],
            json!("Votez pour 2 au maximum")
        );
        assert!(contradictions(&document).is_empty());
        assert_eq!(
            wording_for(true, "fr", "3").ok(),
            Some("Votez pour 3 au maximum".into())
        );
    }

    #[test]
    fn release_follows_the_fixtures_own_wording() {
        let mut document =
            json!({"contests": [contest(2, "Vote for no more than 1", "Votez pour au plus 1")]});
        follow_for(false, &mut document).expect("follow");
        let changed = &document["contests"][0];
        assert_eq!(
            changed["presentation"]["i18n"]["fr"]["description"],
            json!("Votez pour au plus 2")
        );
        assert_eq!(
            wording_for(false, "en", "2").ok(),
            Some("Vote for no more than 2".into())
        );
    }

    #[test]
    fn authored_descriptions_are_kept_and_contradictions_listed() {
        if !ovcs_checkout() {
            return;
        }
        let mut document = json!({"contests": [contest(2, "Choose one councillor.", "Choisissez un conseiller.")]});
        follow_for(true, &mut document).expect("follow");
        assert_eq!(
            document["contests"][0]["description"],
            json!("Choose one councillor.")
        );
        assert_eq!(
            document["contests"][0]["presentation"]["i18n"]["fr"]["description"],
            json!("Choisissez un conseiller.")
        );
        let document =
            json!({"contests": [contest(2, "Vote for no more than 1", "Votez pour 2 au maximum")]});
        assert_eq!(
            contradictions(&document),
            vec![
                "Mayor: description says 1, max_votes is 2".to_string(),
                "Mayor: en description says 1, max_votes is 2".to_string(),
            ]
        );
    }

    #[test]
    fn the_fixture_contest_is_consistent_once_followed() {
        if !ovcs_checkout() {
            return;
        }
        let mut document =
            fixtures::council_event("http://127.0.0.1:3000", "unit").expect("fixture");
        for item in document["contests"].as_array_mut().expect("contests") {
            item["max_votes"] = json!(2);
        }
        assert!(!contradictions(&document).is_empty());
        follow_for(true, &mut document).expect("follow");
        assert!(contradictions(&document).is_empty());
    }

    // Ported from test_instructions.py.

    /// Instructions.test_one_selection_reads_as_the_ovcs_translation_says
    #[test]
    fn one_selection_reads_as_the_ovcs_translation_says() {
        if !ovcs_checkout() {
            return;
        }
        let mut document =
            json!({"contests": [contest(1, "Vote for no more than 1", "Votez pour au plus 1")]});
        follow_for(true, &mut document).expect("follow");
        assert_eq!(
            document["contests"][0]["presentation"]["i18n"]["fr"]["description"],
            json!("Votez pour 1 au maximum")
        );
        assert_eq!(
            document["contests"][0]["description"],
            json!("Vote for no more than 1")
        );
    }

    /// Instructions.test_wording_comes_from_the_ovcs_portal_translations
    #[test]
    fn wording_comes_from_the_ovcs_portal_translations() {
        if !ovcs_checkout() {
            return;
        }
        assert_eq!(
            wording_for(true, "en", "3").ok(),
            Some("Vote for no more than 3".into())
        );
        assert_eq!(
            wording_for(true, "fr", "3").ok(),
            Some("Votez pour 3 au maximum".into())
        );
    }

    /// ReleaseInstructions.test_wording_is_the_fixtures_own
    #[test]
    fn release_wording_is_the_fixtures_own() {
        assert_eq!(
            wording_for(false, "en", "2").ok(),
            Some("Vote for no more than 2".into())
        );
        assert_eq!(
            wording_for(false, "fr", "3").ok(),
            Some("Votez pour au plus 3".into())
        );
    }

    /// ReleaseInstructions.test_the_inherited_instruction_follows_two_selections
    #[test]
    fn release_inherited_instruction_follows_two_selections() {
        let mut document =
            json!({"contests": [contest(2, "Vote for no more than 1", "Votez pour au plus 1")]});
        follow_for(false, &mut document).expect("follow");
        let changed = &document["contests"][0];
        assert_eq!(changed["description"], json!("Vote for no more than 2"));
        assert_eq!(
            changed["presentation"]["i18n"]["en"]["description"],
            json!("Vote for no more than 2")
        );
        assert_eq!(
            changed["presentation"]["i18n"]["fr"]["description"],
            json!("Votez pour au plus 2")
        );
        assert!(contradictions(&document).is_empty());
    }

    /// ReleaseInstructions.test_an_authored_description_is_kept
    #[test]
    fn release_keeps_an_authored_description() {
        let mut document = json!({"contests": [contest(2, "Choose one councillor.", "Choisissez un conseiller.")]});
        follow_for(false, &mut document).expect("follow");
        assert_eq!(
            document["contests"][0]["description"],
            json!("Choose one councillor.")
        );
    }
}
