// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `VoterOptions`: what the voter observes of the OVCS-only event and contest
//! options in the real portal. Ported from
//! `scripts/e2e/robot/battery/portal/VoterOptions.py`, without the keywords that
//! drive the page (see [`super::browser`]).
//!
//! The page is `PortalVoter`'s; this library only reads it, and reads the
//! challenged ballot `PortalVoter` downloaded. Nothing here logs a field value,
//! a signature or a credential: only whether each is present.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value as Json};

use super::observations as seen;
use super::portal_voter::PortalVoter;
use super::py::{self, assertion, repr_str};
use super::settings::is_falsy;
use crate::exec::Ctx;
use crate::library::{no_state, Args, Failure, KeywordDef, KwResult, LibraryDef, Scope};
use crate::value::Value;

// Selectors and texts from the OVCS source (README.md, "OVCS voter options").
pub const CAPTURE_NOTICE: &str = ".capture-notice";
pub const CAPTURE_WATERMARK: &str = ".capture-watermark";
pub const CAPTURE_COVER: &str = ".capture-cover";
pub const CAPTURE_REMINDER: &str = ".capture-reminder-alert";
pub const PRINT_NOTICE: &str = ".capture-print-notice";
pub const AUDIO: &str = ".audio-instructions";
pub const AUDIO_PLAY: &str = ".audio-instructions-play";
pub const AUDIO_TRANSCRIPT_TOGGLE: &str = ".audio-instructions-transcript-toggle";
pub const AUDIO_TEXT: &str = ".audio-instructions-text";
pub const A11Y_BUTTON: &str = ".accessibility-settings-button";
pub const A11Y_DIALOG: &str = ".accessibility-settings-dialog";
pub const A11Y_OPTION: &str = ".accessibility-setting-textSize .accessibility-setting-option";
pub const PAPER_GRID: &str = ".voting-screen .contest .candidates-paper-grid";
pub const PAPER_NAME: &str = ".paper-candidate-name";
pub const PAPER_CELL: &str = ".voting-screen .contest .paper-candidate";
pub const PAPER_INPUT: &str = "input.paper-candidate-input";
pub const PAPER_SUBTITLE: &str = ".voting-screen .contest .contest-paper-subtitle";
pub const LIST_ITEM: &str = ".voting-screen .contest .candidate-item";
pub const REVIEW_BALLOT_ID: &str = ".review-screen .hash-text";
pub const NEXT: &str = ".voting-screen .next-button";
pub const NEXT_WARNING: &str = ".ballot-validation-dialog .dialog-paper";
pub const REVIEW_CAST: &str = ".review-screen .cast-ballot-button";
pub const START_SCREEN: &str = ".start-voting-button";
pub const VOTING_SCREEN: &str = ".voting-screen .contest";
/// Two animation frames: the sync point before reading an absence.
pub const SETTLE: &str =
    "() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)))";

/// The ballot's voter signature parts.
pub const SIGNATURE_KEYS: [&str; 2] = ["voter_signing_pk", "voter_ballot_signature"];
/// The ballot's voter credential.
pub const CREDENTIAL_KEY: &str = "voter_credential";
/// The file of the stack's test credential issuer's public key.
pub const ISSUER_KEY_FILE: &str = "STEP_E2E_CREDENTIAL_ISSUER_PUBLIC_KEY_FILE";

fn truthy(ballot: &Json, key: &str) -> bool {
    ballot.get(key).is_some_and(|value| !is_falsy(value))
}

fn no_get(value: &Json) -> Failure {
    Failure::fail(format!(
        "AttributeError: '{}' object has no attribute 'get'",
        py::type_name(value)
    ))
}

/// How the downloaded auditable ballot is signed, in the words the cases use.
///
/// # Errors
/// When the ballot is not an object.
pub fn signature_reading(ballot: &Json) -> Result<&'static str, Failure> {
    if !ballot.is_object() {
        return Err(no_get(ballot));
    }
    let signed = SIGNATURE_KEYS.iter().all(|key| truthy(ballot, key));
    let partly = SIGNATURE_KEYS.iter().any(|key| truthy(ballot, key));
    let credential = truthy(ballot, CREDENTIAL_KEY);
    Ok(match (signed, credential) {
        (true, true) => "a voter signature and a credential",
        (true, false) => "a voter signature and no credential",
        _ if partly || credential => "an incomplete voter signature",
        _ => "no voter signature",
    })
}

fn get(value: &Json, key: &str) -> Json {
    value.get(key).cloned().unwrap_or(Json::Null)
}

fn or_empty(value: Option<&Json>) -> Json {
    value
        .filter(|value| !is_falsy(value))
        .cloned()
        .unwrap_or_else(|| json!({}))
}

/// What does not tie the ballot's credential to the stack's test issuer: the
/// published issuer key must be the operator's, and the credential's statement
/// must name that key's id and version and the ballot's own signing key. The
/// issuer's signature itself is the portal's check.
///
/// # Errors
/// When the ballot's parts are not of the expected types.
pub fn credential_problems(ballot: &Json, issuer_public_key: &str) -> Result<Vec<String>, Failure> {
    if !ballot.is_object() {
        return Err(no_get(ballot));
    }
    let mut problems = Vec::new();
    let config = or_empty(ballot.get("config"));
    let issuer = or_empty(config.get("voter_credential_issuer"));
    let published = match issuer.get("public_key") {
        None => String::new(),
        Some(Json::String(text)) => text.clone(),
        Some(other) => {
            return Err(Failure::fail(format!(
                "AttributeError: '{}' object has no attribute 'strip'",
                py::type_name(other)
            )))
        }
    };
    if published.trim() != issuer_public_key.trim() {
        problems.push("the published issuer key is not the test issuer's".to_string());
    }
    let credential = get(ballot, "voter_credential");
    if is_falsy(&credential) {
        problems.push("the ballot carries no credential".to_string());
        return Ok(problems);
    }
    let statement = or_empty(credential.get("statement"));
    let names_key = py::eq(&get(&statement, "issuer_key_id"), &get(&issuer, "key_id"))
        && py::eq(
            &get(&statement, "issuer_key_version"),
            &get(&issuer, "key_version"),
        );
    if !names_key {
        problems.push("the credential names another issuer key or version".to_string());
    }
    if !py::eq(
        &get(&statement, "voter_signing_pk"),
        &get(ballot, "voter_signing_pk"),
    ) {
        problems.push("the credential is for another voter signing key".to_string());
    }
    Ok(problems)
}

/// Whether the download carries the ballot box's receipt for the reviewed ballot.
///
/// # Errors
/// When the ballot is not an object.
pub fn receipt_reading(
    ballot: &Json,
    review_id: &Json,
    recomputed_hash: &Json,
) -> Result<&'static str, Failure> {
    if !ballot.is_object() {
        return Err(no_get(ballot));
    }
    let received = get(ballot, "received_ballot");
    if is_falsy(&received) {
        return Ok("no ballot box receipt");
    }
    if py::eq(&get(&received, "ballot_id"), review_id)
        && py::eq(&get(&received, "ballot_hash"), recomputed_hash)
    {
        return Ok("the ballot box's receipt for the review's ballot ID");
    }
    Ok("a ballot box receipt for another ballot")
}

static PAPER_CELL_TEXT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)^\s*(\d+)\.\s+(.*?)\s*$").expect("regex"));

/// A paper cell reads "<number>. <name>" (ui-essentials PaperBallot.tsx:316-318).
///
/// # Errors
/// When the cell reads otherwise.
pub fn paper_name(text: &str) -> Result<(i64, String), Failure> {
    let failed = || {
        assertion(format!(
            "The paper cell reads {}, not '<number>. <name>'",
            repr_str(text)
        ))
    };
    let found = PAPER_CELL_TEXT.captures(text).ok_or_else(failed)?;
    let number = found[1].parse().map_err(|_| failed())?;
    Ok((number, found[2].to_string()))
}

/// The text a voter sees for DOM text under a CSS text-transform. Only the
/// transforms the paper grid uses are known: `uppercase` on its cells and
/// `none`; any other fails rather than guess.
///
/// # Errors
/// For another transform.
pub fn seen_as(dom_text: &str, transform: &str) -> Result<String, Failure> {
    match transform {
        "uppercase" => Ok(dom_text.to_uppercase()),
        "none" => Ok(dom_text.to_string()),
        other => Err(assertion(format!(
            "Unexpected text-transform {}",
            repr_str(other)
        ))),
    }
}

fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `(dom_text, rendered_text, text_transform)` per paper cell name, as read from
/// the page, into `(number, name)` from the DOM text. The rendered text (what
/// the voter sees) must be the DOM text under the cell's computed transform.
///
/// # Errors
/// When a cell is unreadable or shows other text.
pub fn paper_cells(cells: &[(String, String, String)]) -> Result<Vec<(i64, String)>, Failure> {
    let mut read = Vec::new();
    for (dom, rendered, transform) in cells {
        let (dom, rendered) = (flat(dom), flat(rendered));
        if rendered != seen_as(&dom, transform)? {
            return Err(assertion(format!(
                "The cell shows {}, not {} under text-transform {transform}",
                repr_str(&rendered),
                repr_str(&dom)
            )));
        }
        read.push(paper_name(&dom)?);
    }
    Ok(read)
}

/// The index of the one cell named exactly `name`.
///
/// # Errors
/// When it is missing or repeated.
pub fn pick(cells: &[(i64, String)], name: &str) -> Result<usize, Failure> {
    let found: Vec<usize> = cells
        .iter()
        .enumerate()
        .filter(|(_, (_, shown))| shown == name)
        .map(|(index, _)| index)
        .collect();
    if found.len() != 1 {
        let names: Vec<&str> = cells.iter().map(|(_, shown)| shown.as_str()).collect();
        return Err(assertion(format!(
            "{} paper cells are named {}: {}",
            found.len(),
            repr_str(name),
            py::repr_list(&names)
        )));
    }
    Ok(found[0])
}

/// Exactly the named cell is marked.
///
/// # Errors
/// When other cells are marked.
pub fn check_marks(cells: &[(i64, String)], marks: &[bool], name: &str) -> Result<(), Failure> {
    let marked: Vec<&str> = cells
        .iter()
        .zip(marks)
        .filter(|(_, mark)| **mark)
        .map(|((_, shown), _)| shown.as_str())
        .collect();
    if marked != [name] {
        return Err(assertion(format!(
            "The paper grid has {} marked, expected only {name}",
            py::repr_list(&marked)
        )));
    }
    Ok(())
}

/// "yes" or "no".
///
/// # Errors
/// `ValueError` for anything else.
pub fn yes_no(flag: &str, what: &str) -> Result<bool, Failure> {
    match flag {
        "yes" => Ok(true),
        "no" => Ok(false),
        other => Err(py::value_error(format!(
            "{what}: write yes or no, not {}",
            repr_str(other)
        ))),
    }
}

fn voter<R>(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut PortalVoter, &mut Ctx<'_>) -> Result<R, Failure>,
) -> KwResult {
    ctx.with_library::<PortalVoter, _>("PortalVoter", |me, ctx| f(me, ctx))??;
    Ok(Value::None)
}

fn kw_review_id_kind(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let kind = args.string("kind")?;
    voter(ctx, |me, _| {
        let actual = match me.review_id.as_deref().filter(|id| !id.is_empty()) {
            Some(id) => seen::ballot_id_kind(id),
            None => "nothing",
        };
        let wanted = match kind.as_str() {
            "the ballot box's short ID" => "ballot box",
            "the ballot hash" => "ballot hash",
            other => return Err(py::key_error(other)),
        };
        if actual != wanted {
            return Err(assertion(format!(
                "The review shows a {actual} ID, expected {kind}"
            )));
        }
        Ok(())
    })
}

fn none_challenged() -> Failure {
    Failure::fail("AttributeError: 'NoneType' object has no attribute 'get'")
}

fn kw_signature(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let reading = args.string("reading")?;
    voter(ctx, |me, ctx| {
        let ballot = me.challenged.as_ref().ok_or_else(none_challenged)?;
        let actual = signature_reading(ballot)?;
        if actual != reading {
            return Err(assertion(format!(
                "The challenged ballot carries {actual}, expected {reading}"
            )));
        }
        ctx.info(format!("The challenged ballot carries {actual}."));
        Ok(())
    })
}

fn kw_credential_issuer(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    voter(ctx, |me, ctx| {
        let path = std::env::var(ISSUER_KEY_FILE).unwrap_or_default();
        if path.is_empty() {
            return Err(assertion(format!(
                "{ISSUER_KEY_FILE} is not set: run this case only with the test issuer"
            )));
        }
        let key = std::fs::read_to_string(&path).map_err(|_| {
            Failure::fail(format!(
                "FileNotFoundError: [Errno 2] No such file or directory: {}",
                repr_str(&path)
            ))
        })?;
        let ballot = me.challenged.as_ref().ok_or_else(none_challenged)?;
        let problems = credential_problems(ballot, &key)?;
        if !problems.is_empty() {
            return Err(assertion(format!(
                "The credential does not come from the test issuer: {}",
                problems.join("; ")
            )));
        }
        ctx.info("The credential names the test issuer's key, and the published issuer key is the test issuer's.");
        Ok(())
    })
}

fn kw_receipt(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let reading = args.string("reading")?;
    voter(ctx, |me, ctx| {
        let review = me.challenged_id.as_ref().map_or(Json::Null, |id| json!(id));
        let recomputed = py::at(me.audit()?, "ballot_id")?;
        let ballot = me.challenged.as_ref().ok_or_else(none_challenged)?;
        let actual = receipt_reading(ballot, &review, recomputed)?;
        if actual != reading {
            return Err(assertion(format!(
                "The download holds {actual}, expected {reading}"
            )));
        }
        ctx.info(format!("The download holds {actual}."));
        Ok(())
    })
}

/// The keywords that read the voter's page: the browser driver adds them here
/// (see [`super::browser`]). Until then they stay pending.
fn page_keywords() -> Vec<KeywordDef> {
    Vec::new()
}

/// The library definition.
pub fn library() -> LibraryDef {
    let mut keywords = vec![
        KeywordDef::native(
            "the review should show ${kind} as the ballot ID",
            &[],
            kw_review_id_kind,
        ),
        KeywordDef::native(
            "the challenged ballot should carry ${reading}",
            &[],
            kw_signature,
        ),
        KeywordDef::native(
            "the challenged ballot's credential should come from the test issuer",
            &[],
            kw_credential_issuer,
        ),
        KeywordDef::native("the download should hold ${reading}", &[], kw_receipt),
    ];
    keywords.extend(page_keywords());
    LibraryDef {
        name: "VoterOptions".into(),
        scope: Scope::Test,
        create: no_state,
        keywords,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures_read_as_the_cases_write_them() {
        assert_eq!(
            signature_reading(&json!({})).ok(),
            Some("no voter signature")
        );
        let signed = json!({"voter_signing_pk": "pk", "voter_ballot_signature": "sig"});
        assert_eq!(
            signature_reading(&signed).ok(),
            Some("a voter signature and no credential")
        );
        let mut credential = signed.clone();
        credential["voter_credential"] = json!({"statement": {}});
        assert_eq!(
            signature_reading(&credential).ok(),
            Some("a voter signature and a credential")
        );
        assert_eq!(
            signature_reading(&json!({"voter_signing_pk": "pk"})).ok(),
            Some("an incomplete voter signature")
        );
    }

    #[test]
    fn receipts_are_told_apart() {
        let (review, hash) = (json!("7K2M-9PQ4"), json!("abc"));
        assert_eq!(
            receipt_reading(&json!({}), &review, &hash).ok(),
            Some("no ballot box receipt")
        );
        let ballot = json!({"received_ballot": {"ballot_id": "7K2M-9PQ4", "ballot_hash": "abc"}});
        assert_eq!(
            receipt_reading(&ballot, &review, &hash).ok(),
            Some("the ballot box's receipt for the review's ballot ID")
        );
        assert_eq!(
            receipt_reading(&ballot, &review, &json!("other")).ok(),
            Some("a ballot box receipt for another ballot")
        );
    }

    #[test]
    fn paper_cells_read_as_the_voter_sees_them() {
        assert_eq!(paper_name(" 1.  Alice ").ok(), Some((1, "Alice".into())));
        assert_eq!(
            paper_name("Alice").expect_err("no number").message,
            "The paper cell reads 'Alice', not '<number>. <name>'"
        );
        assert_eq!(seen_as("Alice", "uppercase").ok(), Some("ALICE".into()));
        assert_eq!(seen_as("Alice", "none").ok(), Some("Alice".into()));
        assert!(seen_as("Alice", "capitalize").is_err());
        let cells = vec![
            (
                "1. Alice".to_string(),
                "1. ALICE".to_string(),
                "uppercase".to_string(),
            ),
            (
                "2. Bob".to_string(),
                "2. BOB".to_string(),
                "uppercase".to_string(),
            ),
        ];
        let read = paper_cells(&cells).expect("cells");
        assert_eq!(read, vec![(1, "Alice".to_string()), (2, "Bob".to_string())]);
        let wrong = vec![(
            "1. Alice".to_string(),
            "1. Alice".to_string(),
            "uppercase".to_string(),
        )];
        assert!(paper_cells(&wrong).is_err());
        assert_eq!(pick(&read, "Bob").ok(), Some(1));
        assert_eq!(
            pick(&read, "Zoe").expect_err("missing").message,
            "0 paper cells are named 'Zoe': ['Alice', 'Bob']"
        );
        assert!(check_marks(&read, &[false, true], "Bob").is_ok());
        assert_eq!(
            check_marks(&read, &[true, true], "Bob")
                .expect_err("two")
                .message,
            "The paper grid has ['Alice', 'Bob'] marked, expected only Bob"
        );
    }

    #[test]
    fn credentials_must_come_from_the_test_issuer() {
        let ballot = json!({
            "voter_signing_pk": "pk",
            "config": {"voter_credential_issuer": {"public_key": "KEY\n", "key_id": "k", "key_version": 1}},
            "voter_credential": {"statement": {"issuer_key_id": "k", "issuer_key_version": 1, "voter_signing_pk": "pk"}},
        });
        assert!(credential_problems(&ballot, "KEY")
            .expect("read")
            .is_empty());
        assert_eq!(
            credential_problems(&ballot, "OTHER").expect("read"),
            vec!["the published issuer key is not the test issuer's".to_string()]
        );
        let mut other = ballot.clone();
        other["voter_credential"]["statement"]["issuer_key_version"] = json!(2);
        other["voter_credential"]["statement"]["voter_signing_pk"] = json!("pk2");
        assert_eq!(
            credential_problems(&other, "KEY").expect("read"),
            vec![
                "the credential names another issuer key or version".to_string(),
                "the credential is for another voter signing key".to_string(),
            ]
        );
        let mut none = ballot;
        none["voter_credential"] = Json::Null;
        assert_eq!(
            credential_problems(&none, "KEY").expect("read"),
            vec!["the ballot carries no credential".to_string()]
        );
        assert_eq!(yes_no("yes", "x").ok(), Some(true));
        assert!(yes_no("maybe", "x").is_err());
    }
}
