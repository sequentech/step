// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `VoterOptions`: what the voter observes of the OVCS-only event and contest
//! options in the real portal. Ported from
//! `scripts/e2e/robot/battery/portal/VoterOptions.py`.
//!
//! The page is `PortalVoter`'s; this library only reads it, and reads the
//! challenged ballot `PortalVoter` downloaded. Nothing here logs a field value,
//! a signature or a credential: only whether each is present.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value as Json};

use super::browser::{flat, voter_page, Page};
use super::observations::{self as seen, tuples_repr};
use super::portal_voter::PortalVoter;
use super::py::{self, assertion, repr_str};
use super::settings::is_falsy;
use crate::browser::session::{self, Elements, Surface, ACTION_MS, TRANSITION_MS};
use crate::browser::{Filter, TextMatch, WaitFor, WaitState};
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

// ----- Page keywords ---------------------------------------------------------------------------

/// Toggles a paper cell's checkbox the way a keyboard voter does: focus it and
/// press Space. The checkbox is an invisible input over the whole cell
/// (ui-essentials PaperBallot.tsx:158-166) and the cell's "more information"
/// details sit above it (:197-199, z-index 1), so a click at the cell's centre
/// can land on the summary and open the details instead of marking.
///
/// # Errors
/// The driver's error.
pub fn toggle_paper<E: Elements>(checkbox: &E) -> Result<(), Failure> {
    Ok(checkbox.press("Space")?)
}

/// The sync point before reading an absence: the screen's own anchor is
/// visible, then two animation frames pass, so React has committed whatever
/// the last action rendered. Not a sleep: both waits end on an event of the page.
///
/// # Errors
/// The driver's error.
pub fn settle<P: Surface>(page: &P, anchor: &str) -> Result<(), Failure> {
    // `wait_for(state="visible")` with the page's default timeout.
    page.locator(anchor).first().wait_visible(ACTION_MS)?;
    page.evaluate(SETTLE)?;
    Ok(())
}

fn with_page(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&Page, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    let page = voter_page(ctx)?;
    f(&page, ctx).map(|()| Value::None)
}

/// Whether some element matching `selector` is visible.
fn shown(page: &Page, selector: &str) -> Result<bool, Failure> {
    let found = page.locator(selector);
    for index in 0..found.count()? {
        if found.nth(index as i64).is_visible()? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn kw_capture_notice(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // `.capture-notice` with its title (CaptureProtection/CaptureNotice.tsx:15-36).
    let title = args.string("title")?;
    let expected = yes_no(&args.string("flag")?, "capture notice")?;
    with_page(ctx, |page, _| {
        settle(page, START_SCREEN)?;
        let notice = page.locator_with(
            &format!("{CAPTURE_NOTICE} .capture-notice-title"),
            Filter::default().has_text(title.as_str()),
        );
        let actual = notice.count()? > 0 && notice.first().is_visible()?;
        if actual != expected {
            return Err(assertion(format!(
                "The start screen notice {} is {}",
                repr_str(&title),
                if actual { "shown" } else { "absent" }
            )));
        }
        Ok(())
    })
}

fn kw_no_audio(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_page(ctx, |page, _| {
        settle(page, START_SCREEN)?;
        if page.locator(AUDIO).count()? > 0 {
            return Err(assertion("The start screen offers audio instructions"));
        }
        Ok(())
    })
}

/// The flattened inner texts under `selector`.
fn flat_texts(page: &Page, selector: &str) -> Result<Vec<String>, Failure> {
    Ok(page
        .locator(selector)
        .all_inner_texts()?
        .iter()
        .map(|text| flat(text))
        .collect())
}

fn kw_audio_transcript(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // The transcript of the start screen's instructions (ui-essentials
    // AudioInstructions.tsx:195-219); with a voice it can also be played.
    let text = args.string("text")?;
    with_page(ctx, |page, ctx| {
        session::click(
            page,
            AUDIO_TRANSCRIPT_TOGGLE,
            "The audio instructions' transcript toggle",
            ACTION_MS,
        )?;
        let actual = flat_texts(page, AUDIO_TEXT)?;
        if actual != [text.clone()] {
            return Err(assertion(format!(
                "The transcript reads {}, expected {}",
                py::repr_list(&actual),
                py::repr_list(&[&text])
            )));
        }
        let player = if page.locator(AUDIO_PLAY).count()? > 0 {
            "with a play button"
        } else {
            "as a transcript only"
        };
        ctx.info(format!(
            "The start screen offers its audio instructions {player}."
        ));
        Ok(())
    })
}

fn kw_accessibility_button(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = yes_no(&args.string("flag")?, "accessibility settings")?;
    with_page(ctx, |page, _| {
        settle(page, START_SCREEN)?;
        if shown(page, A11Y_BUTTON)? != expected {
            return Err(assertion(format!(
                "The accessibility settings button is {}",
                if expected { "absent" } else { "shown" }
            )));
        }
        Ok(())
    })
}

fn kw_text_size(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // The menu applies the choice to the document (ui-core accessibilitySettings.ts:131-143).
    let label = args.string("label")?;
    let value = args.string("value")?;
    with_page(ctx, |page, _| {
        session::click(
            page,
            A11Y_BUTTON,
            "The accessibility settings button",
            ACTION_MS,
        )?;
        let dialog = page.locator(A11Y_DIALOG);
        dialog.locator(".dialog-paper").wait_for()?;
        dialog
            .locator_with(
                A11Y_OPTION,
                Filter::default().has_text(TextMatch::trimmed_exact(&label)),
            )
            .click()?;
        let actual =
            page.evaluate("document.documentElement.getAttribute('data-a11y-text-size')")?;
        dialog.locator(".ok-button").click()?;
        dialog
            .locator(".dialog-paper")
            .wait_for_with(WaitFor::default().state(WaitState::Hidden))?;
        if actual != Json::String(value.clone()) {
            return Err(assertion(format!(
                "The page text size is {}, expected {}",
                py::repr(&actual),
                repr_str(&value)
            )));
        }
        Ok(())
    })
}

/// Fails with `<what> is absent|present` unless the voting screen, settled,
/// holds `selector` exactly when `expected`.
fn presence(page: &Page, selector: &str, expected: bool, what: &str) -> Result<(), Failure> {
    settle(page, VOTING_SCREEN)?;
    if (page.locator(selector).count()? > 0) != expected {
        return Err(assertion(format!(
            "{what} is {}",
            if expected { "absent" } else { "present" }
        )));
    }
    Ok(())
}

fn kw_watermark(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = yes_no(&args.string("flag")?, "watermark")?;
    with_page(ctx, |page, _| {
        presence(page, CAPTURE_WATERMARK, expected, "The capture watermark")
    })
}

fn kw_print_block(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // The print block puts its notice in the page (CaptureGuard.tsx:116-128).
    let expected = yes_no(&args.string("flag")?, "print block")?;
    with_page(ctx, |page, _| {
        presence(page, PRINT_NOTICE, expected, "The print block")
    })
}

fn kw_cover(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // The window losing the focus is what the mask follows (useWindowUse.ts:56-80).
    let expected = yes_no(&args.string("flag")?, "cover")?;
    with_page(ctx, |page, _| {
        page.evaluate("window.dispatchEvent(new FocusEvent('blur'))")?;
        if expected {
            page.locator(CAPTURE_COVER)
                .wait_for_with(WaitFor::default().timeout(ACTION_MS))?;
        } else {
            settle(page, VOTING_SCREEN)?;
        }
        let covered = shown(page, CAPTURE_COVER)?;
        page.evaluate("window.dispatchEvent(new FocusEvent('focus'))")?;
        if covered != expected {
            return Err(assertion(format!(
                "Leaving the window {} the ballot",
                if expected { "did not hide" } else { "hid" }
            )));
        }
        if expected {
            page.locator(CAPTURE_COVER).wait_for_with(
                WaitFor::default()
                    .state(WaitState::Detached)
                    .timeout(ACTION_MS),
            )?;
        }
        close_reminders(page)
    })
}

fn kw_screenshot_reminder(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let text = args.string("text")?;
    with_page(ctx, |page, _| {
        page.keyboard().press("PrintScreen")?;
        let reminder =
            page.locator_with(CAPTURE_REMINDER, Filter::default().has_text(text.as_str()));
        reminder
            .first()
            .wait_for_with(WaitFor::default().timeout(ACTION_MS))?;
        close_reminders(page)
    })
}

fn kw_no_screenshot_reminder(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_page(ctx, |page, _| no_screenshot_reminder(page))
}

/// After the screenshot key and a settled render, no capture reminder is shown.
fn no_screenshot_reminder<P: Surface>(page: &P) -> Result<(), Failure> {
    page.press_key("PrintScreen")?;
    settle(page, VOTING_SCREEN)?;
    if page.locator(CAPTURE_REMINDER).count()? > 0 {
        return Err(assertion("A capture reminder appeared"));
    }
    Ok(())
}

fn close_reminders(page: &Page) -> Result<(), Failure> {
    let selector = format!("{CAPTURE_REMINDER} button");
    for index in 0..page.locator(&selector).count()? {
        let button = page.locator(&selector).nth(index as i64);
        if button.is_visible()? {
            button.click()?;
        }
    }
    Ok(())
}

/// Each cell name of the paper grid under `scope` as (DOM text, rendered text,
/// computed text-transform); the cell's uppercase is CSS (PaperBallot.tsx:132),
/// so the DOM keeps the candidate's name (`{title}`, PaperBallot.tsx:316-318).
fn read_paper_cells(page: &Page, scope: &str) -> Result<Vec<(String, String, String)>, Failure> {
    let names = page.locator(&format!("{scope} .paper-candidate {PAPER_NAME}"));
    let mut cells = Vec::new();
    for index in 0..names.count()? {
        let name = names.nth(index as i64);
        cells.push((
            name.text_content()?.unwrap_or_default(),
            name.inner_text()?,
            py::str(&name.evaluate("node => getComputedStyle(node).textTransform")?),
        ));
    }
    Ok(cells)
}

fn kw_paper_grid(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // `candidates_layout` paper-grid (ui-essentials ballot/paperGrid.ts:68-74,
    // Question.tsx:394-405; PaperBallot.tsx:291-318). Cells are named as authored
    // ("1. Alice"); the voter sees them in capitals, through the cell's CSS
    // text-transform, which is checked.
    let expected: Vec<String> = args.varargs.iter().map(Value::to_robot_string).collect();
    with_page(ctx, |page, ctx| {
        if page.locator(PAPER_GRID).count()? == 0 {
            return Err(assertion("The contest is not drawn as a paper grid"));
        }
        let raw = read_paper_cells(page, ".voting-screen .contest")?;
        let actual: Vec<String> = paper_cells(&raw)?
            .into_iter()
            .map(|(number, name)| format!("{number}. {name}"))
            .collect();
        if actual != expected {
            return Err(assertion(format!(
                "The paper grid reads {}, expected {}",
                py::repr_list(&actual),
                py::repr_list(&expected)
            )));
        }
        let rendered: Vec<String> = raw.iter().map(|(_, rendered, _)| flat(rendered)).collect();
        ctx.info(format!("The voter sees {}.", py::repr_list(&rendered)));
        Ok(())
    })
}

fn kw_paper_subtitle(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // The subtitle sets no text-transform of its own (PaperBallot.tsx:75-80; the
    // uppercase at :67 is the contest title's), so the rendered text is compared as it is.
    let text = args.string("text")?;
    with_page(ctx, |page, _| {
        let actual = flat_texts(page, PAPER_SUBTITLE)?;
        if actual != [text.clone()] {
            return Err(assertion(format!(
                "The paper grid heading reads {}, expected {}",
                py::repr_list(&actual),
                py::repr_list(&[&text])
            )));
        }
        let transform = page
            .locator(PAPER_SUBTITLE)
            .first()
            .evaluate("node => getComputedStyle(node).textTransform")?;
        if transform != json!("none") {
            return Err(assertion(format!(
                "The paper grid heading has text-transform {}",
                py::str(&transform)
            )));
        }
        Ok(())
    })
}

fn kw_descriptions(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // `Name=text` per candidate, in screen order; an empty text means no
    // description. The voting screen shows the English i18n description, or the
    // plain description when there is none (sequent-core ballot_style.rs:265-290;
    // ui-core translate.ts:9-24; ui-essentials ballot/Answer.tsx:274, Candidate.tsx:250).
    let expected: Vec<Vec<Json>> = args
        .varargs
        .iter()
        .map(|pair| {
            pair.to_robot_string()
                .splitn(2, '=')
                .map(|part| json!(part.trim()))
                .collect()
        })
        .collect();
    with_page(ctx, |page, _| {
        let items = page.locator(LIST_ITEM);
        let mut actual = Vec::new();
        for index in 0..items.count()? {
            let item = items.nth(index as i64);
            let name = flat(&item.locator(".candidate-title").first().inner_text()?);
            let found = item.locator(".candidate-description");
            let text = if found.count()? > 0 {
                flat(&found.first().inner_text()?)
            } else {
                String::new()
            };
            actual.push(vec![json!(name), json!(text)]);
        }
        if actual != expected {
            return Err(assertion(format!(
                "The candidates and descriptions read {}, expected {}",
                tuples_repr(&actual),
                tuples_repr(&expected)
            )));
        }
        Ok(())
    })
}

fn kw_list(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_page(ctx, |page, _| {
        if page.locator(PAPER_GRID).count()? > 0 {
            return Err(assertion("The contest is drawn as a paper grid"));
        }
        if page.locator(LIST_ITEM).count()? == 0 {
            return Err(assertion("The contest lists no candidate"));
        }
        Ok(())
    })
}

fn kw_mark_paper(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // Mark the one cell named `name` and clear the others, require exactly that
    // mark, then Next. Fails when the cell is missing, repeated or not marked.
    let name = args.string("name")?;
    let page = voter_page(ctx)?;
    let review_id = mark_paper(&page, &name)?;
    voter(ctx, |me, _| {
        me.review_id = Some(review_id);
        Ok(())
    })
}

/// "the voter marks only ${name} on the paper grid and continues to review";
/// returns the review's ballot ID.
fn mark_paper(page: &Page, name: &str) -> Result<String, Failure> {
    let cells = paper_cells(&read_paper_cells(page, ".voting-screen .contest")?)?;
    let target = pick(&cells, name)?;
    let boxes = page.locator(&format!("{PAPER_CELL} {PAPER_INPUT}"));
    let count = boxes.count()?;
    if count != cells.len() {
        return Err(assertion(format!(
            "{count} paper checkboxes for {} cells",
            cells.len()
        )));
    }
    for index in 0..cells.len() {
        let checkbox = boxes.nth(index as i64);
        if checkbox.is_checked()? != (index == target) {
            toggle_paper(&checkbox)?;
        }
    }
    let mut marks = Vec::new();
    for index in 0..cells.len() {
        marks.push(boxes.nth(index as i64).is_checked()?);
    }
    check_marks(&cells, &marks, name)?;
    session::click(page, NEXT, "Next on the voting page", ACTION_MS)?;
    let reached = session::first_visible(
        page,
        &[("warning", NEXT_WARNING), ("review", REVIEW_CAST)],
        TRANSITION_MS,
    )?;
    if reached != "review" {
        return Err(assertion(format!(
            "After Next the voter met a {reached} dialog"
        )));
    }
    session::first_visible(
        page,
        &[("ready", &format!("{REVIEW_CAST}:enabled"))],
        TRANSITION_MS,
    )?;
    seen::ballot_id(&page.locator(REVIEW_BALLOT_ID).inner_text()?)
}

fn kw_paper_review(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // The review draws the paper grid too and lists only the checked cells
    // (Question.tsx:260; Answer.tsx:237-240), in the same uppercase cells.
    let name = args.string("name")?;
    with_page(ctx, |page, _| {
        let cells = paper_cells(&read_paper_cells(page, ".review-screen .contest")?)?;
        if cells.len() != 1 || cells[0].1 != name {
            let rows: Vec<Vec<Json>> = cells
                .iter()
                .map(|(number, shown)| vec![json!(number), json!(shown)])
                .collect();
            return Err(assertion(format!(
                "The review shows {}, expected only {name}",
                tuples_repr(&rows)
            )));
        }
        Ok(())
    })
}

/// The keywords that read the voter's page.
fn page_keywords() -> Vec<KeywordDef> {
    vec![
        KeywordDef::native(
            "the start screen should tell the voter \"${title}\": ${flag}",
            &[],
            kw_capture_notice,
        ),
        KeywordDef::native(
            "the start screen should offer no audio instructions",
            &[],
            kw_no_audio,
        ),
        KeywordDef::native(
            "the start screen audio instructions should read \"${text}\"",
            &[],
            kw_audio_transcript,
        ),
        KeywordDef::native(
            "the header should offer accessibility settings: ${flag}",
            &[],
            kw_accessibility_button,
        ),
        KeywordDef::native(
            "choosing the text size \"${label}\" should set the page text size to ${value}",
            &[],
            kw_text_size,
        ),
        KeywordDef::native(
            "the ballot should carry the capture watermark: ${flag}",
            &[],
            kw_watermark,
        ),
        KeywordDef::native("printing should be blocked: ${flag}", &[], kw_print_block),
        KeywordDef::native(
            "leaving the window should hide the ballot: ${flag}",
            &[],
            kw_cover,
        ),
        KeywordDef::native(
            "a screenshot key should remind the voter \"${text}\"",
            &[],
            kw_screenshot_reminder,
        ),
        KeywordDef::native(
            "a screenshot key should bring no reminder",
            &[],
            kw_no_screenshot_reminder,
        ),
        KeywordDef::native(
            "the candidates should be drawn as a paper grid numbered",
            &["*cells"],
            kw_paper_grid,
        ),
        KeywordDef::native(
            "the paper grid heading should read \"${text}\"",
            &[],
            kw_paper_subtitle,
        ),
        KeywordDef::native(
            "the candidate descriptions should be",
            &["*pairs"],
            kw_descriptions,
        ),
        KeywordDef::native("the candidates should be drawn as a list", &[], kw_list),
        KeywordDef::native(
            "the voter marks only ${name} on the paper grid and continues to review",
            &[],
            kw_mark_paper,
        ),
        KeywordDef::native(
            "the paper-grid review should show only ${name}",
            &[],
            kw_paper_review,
        ),
    ]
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
    use crate::libraries::fake_page::FakePage;

    /// From `PaperCells.test_a_missing_candidate_fails`: names compare as written.
    #[test]
    fn a_missing_candidate_fails() {
        let cells = [(1, "ALICE".to_string()), (2, "Bob".to_string())];
        assert_eq!(
            pick(&cells, "Alice").unwrap_err().message,
            "0 paper cells are named 'Alice': ['ALICE', 'Bob']"
        );
    }

    /// From `PaperCells.test_a_duplicated_candidate_fails`.
    #[test]
    fn a_duplicated_candidate_fails() {
        let cells = [(1, "Alice".to_string()), (2, "Alice".to_string())];
        assert_eq!(
            pick(&cells, "Alice").unwrap_err().message,
            "2 paper cells are named 'Alice': ['Alice', 'Alice']"
        );
    }

    /// From `PaperCells.test_the_marks_must_be_exactly_the_choice`.
    #[test]
    fn the_marks_must_be_exactly_the_choice() {
        let cells = [(1, "Alice".to_string()), (2, "Bob".to_string())];
        check_marks(&cells, &[true, false], "Alice").unwrap();
        for marks in [[false, false], [true, true], [false, true]] {
            assert!(check_marks(&cells, &marks, "Alice").is_err(), "{marks:?}");
        }
    }

    /// From `PaperToggle.test_a_cell_is_toggled_from_the_keyboard_not_by_a_click`: the
    /// cell's details summary sits over the invisible checkbox (PaperBallot.tsx:158-166).
    #[test]
    fn a_cell_is_toggled_from_the_keyboard_not_by_a_click() {
        let page = FakePage::showing(&[("input.cell", "")]);
        toggle_paper(&page.locator("input.cell")).unwrap();
        assert_eq!(page.calls(), ["press input.cell Space"]);
    }

    /// From `AbsenceAfterAnchor.test_no_reminder_is_read_after_the_key_and_a_settled_render`.
    #[test]
    fn no_reminder_is_read_after_the_key_and_a_settled_render() {
        let page = FakePage::showing(&[(VOTING_SCREEN, "")]);
        no_screenshot_reminder(&page).unwrap();
        let calls = page.calls();
        let at = |call: &str| calls.iter().position(|c| c == call).unwrap();
        assert!(at("key PrintScreen") < at(&format!("evaluate {SETTLE}")));
        assert!(at(&format!("evaluate {SETTLE}")) < at(&format!("count {CAPTURE_REMINDER}")));
        page.state.borrow_mut().show(CAPTURE_REMINDER, "");
        assert_eq!(
            no_screenshot_reminder(&page).unwrap_err().message,
            "A capture reminder appeared"
        );
    }

    #[test]
    fn an_absence_is_read_only_after_the_screen_and_a_render_settle() {
        let page = FakePage::showing(&[(".voting-screen .contest", "")]);
        settle(&page, ".voting-screen .contest").expect("settled");
        assert_eq!(
            page.calls(),
            [
                "wait .voting-screen .contest".to_string(),
                format!("evaluate {SETTLE}")
            ]
        );
    }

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
