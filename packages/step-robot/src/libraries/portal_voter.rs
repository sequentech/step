// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `PortalVoter`: one synthetic voter in a real browser on the voting portal.
//! Ported from `scripts/e2e/robot/battery/portal/PortalVoter.py`; the page
//! keywords drive the browser through [`crate::browser`].
//!
//! Each case gets a fresh browser context and the first synthetic voter of the
//! case's own election event (see `BatteryElection`). The challenged ballot is
//! downloaded into a private temporary directory and opened with the product's
//! sequent-core tool (`battery_audit_ballot`, [`super::audit_tool`]) outside the
//! portal session; only its meaning and the verification verdict are logged.
//! The cast ballot is never opened.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Map, Value as Json};

use super::audit_tool;
use super::battery_election::BatteryElection;
use super::browser::{self, Page};
use super::event_branding::VOTER_DETAILS;
use super::journeys::client::env;
use super::observations::{self as seen, tuples_repr};
use super::py::{self, assertion, repr, repr_str};
use super::settings::is_falsy;
use super::{fixtures, product};
use crate::browser::session::{
    self, the_one, Elements, RequestLog, Shot, Surface, ACTION_MS, TRANSITION_MS,
};
use crate::browser::{WaitFor, WaitState};
use crate::exec::Ctx;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

/// The alert the portal adds to an under-voted contest.
pub const UNDER_VOTE: &str = "errors.implicit.underVote";
/// The event realm attribute the login theme reads.
pub const CREDENTIAL_POLICY: &str = "credential-input-policy";

// Selectors, each from the OVCS source; README.md lists file and line.
pub const LOGIN_BUTTON: &str = "#kc-login";
pub const CLICK_TO_VOTE: &str = ".election-item .click-to-vote-button";
/// The ballot list's error or notice in place of the description (ElectionSelectionScreen.tsx:655).
pub const CHOOSER_WARNING: &str = ".election-selection-screen .election-selection-warning";
pub const START_VOTING: &str = ".start-voting-button";
pub const DEMO_DIALOG: &str = ".demo-dialog";
pub const ELIGIBILITY_CHECKBOX: &str = ".security-confirmation-checkbox input[type=checkbox]";
pub const VOTING_SCREEN: &str = ".voting-screen.screen";
pub const VOTING_CANDIDATE: &str = ".voting-screen .contest .candidate-item";
pub const CANDIDATE_TITLE: &str = ".candidate-title";
pub const CANDIDATE_INPUT: &str = "input.candidate-input";
pub const NEXT_BUTTON: &str = ".voting-screen .next-button";
pub const NEXT_WARNING: &str = ".ballot-validation-dialog .dialog-paper";
pub const REVIEW_CAST: &str = ".review-screen .cast-ballot-button";
pub const REVIEW_CANDIDATE_TITLE: &str = ".review-screen .contest .candidate-item .candidate-title";
pub const REVIEW_BALLOT_ID: &str = ".review-screen .hash-text";
pub const REVIEW_HELP_BUTTON: &str = ".review-screen .hash-help-button";
pub const HELP_DIALOG: &str = ".review-ballot-id-help-dialog";
pub const ROW_AUDIT_BUTTON: &str = ".review-actions .actions-container .audit-button";
pub const AUDIT_CONFIRM: &str = ".audit-ballot-dialog .ok-button";
pub const AUDIT_SCREEN_DOWNLOAD: &str = ".audit-screen .download-auditable-ballot-button";
pub const RESTART: &str = ".audit-screen .restart-voting-button";
pub const AUDIT_DATA: &str = ".audit-screen .auditable-ballot-data";
/// The audit screen.
const AUDIT_SCREEN: &str = ".audit-screen";
pub const UNFILLED_DIALOG: &str = ".unfilled-contests-dialog";
pub const UNFILLED_OK: &str = ".unfilled-contests-dialog .ok-button";
pub const UNFILLED_ITEM: &str = ".unfilled-contests-dialog .unfilled-contest";
pub const CONFIRM_DIALOG: &str = ".confirm-cast-ballot-dialog";
pub const CONFIRM_OK: &str = ".confirm-cast-ballot-dialog .ok-button";
pub const CONFIRM_PAPER: &str = ".confirm-cast-ballot-dialog .dialog-paper";
/// The dialogs at cast whose paper a step captures or accepts.
pub const DIALOGS_AT_CAST: [&str; 2] = ["unfilled", "confirm"];
pub const RECEIPT_ID: &str = ".confirmation-screen .ballot-id-value-desktop";
pub const CONTEST_INSTRUCTION: &str = ".voting-screen .contest .contest-description";
pub const CONFIRMATION_SCREEN: &str = ".confirmation-screen";

/// The paper selector of the dialog `kind` ("unfilled" or "confirm") on the
/// product under test. On OVCS both dialogs at cast are the ui-essentials
/// Dialog (paper "dialog-paper"); release 10.1's unfilled-positions dialog is a
/// SlateDialog (paper "slate-dialog-paper").
///
/// # Errors
/// When the product is unknown, or `KeyError` for another kind.
pub fn dialog_paper(kind: &str) -> Result<String, Failure> {
    dialog_paper_for(kind, product::is_ovcs()?)
}

/// [`dialog_paper`] on OVCS (`ovcs`) or release-10.1.
///
/// # Errors
/// `KeyError` for a kind other than "unfilled" or "confirm".
pub fn dialog_paper_for(kind: &str, ovcs: bool) -> Result<String, Failure> {
    match kind {
        "confirm" => Ok(CONFIRM_PAPER.into()),
        "unfilled" if ovcs => Ok(format!("{UNFILLED_DIALOG} .dialog-paper")),
        "unfilled" => Ok(format!("{UNFILLED_DIALOG} .slate-dialog-paper")),
        other => Err(py::key_error(other)),
    }
}

static UNABLE_TO_FETCH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"unableToFetchData:\s*"((?:[^"\\]|\\.)*)""#).expect("regex"));

/// The ballot list's data-fetch warning as the portal renders it in the voter's
/// language: the warning Alert holding the first sentence of
/// `electionSelectionScreen.errors.unableToFetchData`. `None` when that text
/// cannot be read, so the case keeps the bounded wait.
pub fn fetch_warning(language: &str) -> Option<String> {
    let path = fixtures::repository_root()
        .join("packages/voting-portal/src/translations")
        .join(format!("{language}.ts"));
    let text = std::fs::read_to_string(path).ok()?;
    let found = UNABLE_TO_FETCH.captures(&text)?;
    let first_sentence = found[1]
        .split('.')
        .next()
        .unwrap_or_default()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    Some(format!("{CHOOSER_WARNING}:has-text(\"{first_sentence}\")"))
}

/// The voter's browser state. The page keywords fill the fields the ported
/// keywords read, as the Python attributes of the same names.
pub struct PortalVoter {
    /// The voter's page, opened by "a fresh browser session is opened for the voter".
    pub page: Option<Page>,
    /// The private directory of the challenged ballot, made with the page and
    /// removed with it ([`Self::open_private`], [`Self::close_private`]).
    pub private: Option<PathBuf>,
    /// The portal language: `en` or `fr`.
    pub language: String,
    /// What Next led to in "the voter selects only ... and continues to review":
    /// `warning` or `none`.
    pub next_dialog: Option<String>,
    /// What the voter met after Cast ([`seen::cast_dialog`]).
    pub cast_seen: Option<String>,
    /// The dialog open at cast: `unfilled`, `confirm` or none.
    pub open_dialog: Option<String>,
    /// What accepting the dialog led to: "the cast confirmation" or "the receipt".
    pub after_accept: Option<String>,
    /// The ballot ID the review showed ([`seen::ballot_id`]).
    pub review_id: Option<String>,
    /// The review's ID when the voter challenged the ballot.
    pub challenged_id: Option<String>,
    /// The audit tool's `verify` answer for the challenged ballot.
    pub audit: Option<Json>,
    /// The downloaded challenged ballot.
    pub challenged: Option<Json>,
    /// The ballot ID the receipt showed.
    pub receipt_id: Option<String>,
}

impl Default for PortalVoter {
    fn default() -> Self {
        Self {
            page: None,
            private: None,
            language: "en".into(),
            next_dialog: None,
            cast_seen: None,
            open_dialog: None,
            after_accept: None,
            review_id: None,
            challenged_id: None,
            audit: None,
            challenged: None,
            receipt_id: None,
        }
    }
}

impl Library for PortalVoter {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn close(&mut self) {
        self.close_private();
    }
}

fn none_subscript() -> Failure {
    Failure::fail("TypeError: 'NoneType' object is not subscriptable")
}

fn repr_option(value: Option<&String>) -> String {
    value.map_or_else(|| "None".into(), |text| repr_str(text))
}

fn str_option(value: Option<&String>) -> String {
    value.cloned().unwrap_or_else(|| "None".into())
}

fn option_json(value: Option<&String>) -> Json {
    value.map_or(Json::Null, |text| json!(text))
}

impl PortalVoter {
    /// Makes the private directory of the challenged ballot (`portal-voter-*`).
    ///
    /// # Errors
    /// When it cannot be made.
    pub fn open_private(&mut self) -> Result<&Path, Failure> {
        let directory = super::scratch::private_directory("portal-voter-")
            .map_err(|error| Failure::fail(format!("OSError: {error}")))?;
        Ok(self.private.insert(directory))
    }

    /// Removes the private directory.
    pub fn close_private(&mut self) {
        if let Some(directory) = self.private.take() {
            let _ = std::fs::remove_dir_all(directory);
        }
    }

    fn directory(&self) -> Result<&Path, Failure> {
        self.private.as_deref().ok_or_else(|| {
            Failure::fail("TypeError: expected str, bytes or os.PathLike object, not NoneType")
        })
    }

    /// The audit tool's answer for the challenged ballot.
    ///
    /// # Errors
    /// Before the ballot was opened.
    pub fn audit(&self) -> Result<&Json, Failure> {
        self.audit.as_ref().ok_or_else(none_subscript)
    }

    /// The downloaded challenged ballot.
    ///
    /// # Errors
    /// Before the ballot was downloaded.
    pub fn challenged(&self) -> Result<&Json, Failure> {
        self.challenged.as_ref().ok_or_else(none_subscript)
    }

    /// The published ballot style of the election the challenged ballot belongs to.
    fn challenged_style(&self, election: &BatteryElection) -> Result<Json, Failure> {
        let election_id = py::at(py::at(self.challenged()?, "config")?, "election_id")?.clone();
        let styles: Vec<Json> = election
            .published_styles()?
            .into_iter()
            .filter(|style| style.get("election_id") == Some(&election_id))
            .collect();
        if styles.len() != 1 {
            return Err(assertion(format!(
                "Expected one published ballot style for the election, found {}",
                styles.len()
            )));
        }
        Ok(styles.into_iter().next().expect("one style"))
    }

    /// The ballot box's signed receipt the audit screen adds to the download
    /// when receipts are signed by the ballot box, or `None`.
    fn received(&self) -> Option<&Json> {
        self.challenged
            .as_ref()
            .and_then(|ballot| ballot.get("received_ballot"))
            .filter(|received| !received.is_null())
    }

    /// Verifies the auditable ballot itself, without the receipt the download
    /// wraps around it. With signed receipts the expected ID is the hash the
    /// receipt names, since the review shows the ballot box's short ID.
    ///
    /// # Errors
    /// When the tool cannot run or the style cannot be read.
    pub fn verify(
        &self,
        ctx: &mut Ctx<'_>,
        election: &BatteryElection,
        ballot: &Json,
    ) -> Result<Json, Failure> {
        let received = self.received().filter(|received| !is_falsy(received));
        let auditable: Map<String, Json> = ballot
            .as_object()
            .ok_or_else(|| Failure::fail("AttributeError: object has no attribute 'items'"))?
            .iter()
            .filter(|(key, _)| key.as_str() != "received_ballot")
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let expected = match received {
            Some(received) => py::at(received, "ballot_hash")?.clone(),
            None => option_json(self.challenged_id.as_ref()),
        };
        let request = json!({
            "auditable_ballot": auditable,
            "ballot_style": self.challenged_style(election)?,
            "expected_ballot_id": expected,
        });
        audit_tool::run(ctx, "verify", &request, self.directory()?)
    }
}

fn on(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut PortalVoter, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    ctx.on::<PortalVoter>(|me, ctx| f(me, ctx).map(|()| Value::None))
}

/// Runs `f` with this library's state and the case's `BatteryElection`.
fn with_election(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut PortalVoter, &mut BatteryElection, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    on(ctx, |me, ctx| {
        ctx.with_library::<BatteryElection, _>("BatteryElection", |election, ctx| {
            f(me, election, ctx)
        })?
    })
}

fn kw_plain_password(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    // The login theme renders a plain password field unless the realm's
    // `credential-input-policy` is `structured` or `pattern` (sequent.voting-portal
    // login.ftl:10). The synthetic census passwords are not PINs.
    with_election(ctx, |_, election, _| plain_password(election))
}

/// Authors the login theme's default password field on the event realm.
///
/// # Errors
/// When the document has no event realm.
pub fn plain_password(election: &mut BatteryElection) -> Result<(), Failure> {
    let realm = py::at_mut(&mut election.document, "keycloak_event_realm")?;
    let attributes = py::object(realm, "realm")?
        .entry("attributes")
        .or_insert_with(|| json!({}));
    py::set(attributes, CREDENTIAL_POLICY, json!("standard"))?;
    election.overlay.push((
        "event realm".into(),
        format!("attributes.{CREDENTIAL_POLICY}"),
        Some(json!("standard")),
    ));
    Ok(())
}

fn kw_language(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let language = args.string("language")?;
    let code = match language.as_str() {
        "English" => "en",
        "French" => "fr",
        other => return Err(py::key_error(other)),
    };
    on(ctx, |me, _| {
        me.language = code.into();
        Ok(())
    })
}

fn kw_no_next_warning(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, _| {
        if me.next_dialog.as_deref() != Some("none") {
            return Err(assertion(format!(
                "A {} dialog appeared at Next",
                str_option(me.next_dialog.as_ref())
            )));
        }
        Ok(())
    })
}

fn kw_check_opens(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_election(ctx, |me, election, ctx| check_opens(me, election, ctx))
}

/// "the downloaded ballot should open correctly against the published election key".
///
/// # Errors
/// When the ballot does not open.
pub fn check_opens(
    me: &mut PortalVoter,
    election: &BatteryElection,
    ctx: &mut Ctx<'_>,
) -> Result<(), Failure> {
    let challenged = me.challenged()?.clone();
    me.audit = Some(me.verify(ctx, election, &challenged)?);
    let style = me.challenged_style(election)?;
    let published_key = py::at(py::at(&style, "public_key")?, "public_key")?.clone();
    let embedded_key = py::at(
        py::at(py::at(&challenged, "config")?, "public_key")?,
        "public_key",
    )?
    .clone();
    let audit = me.audit()?;
    let mut verdict = Map::new();
    verdict.insert(
        "ciphertext re-encrypts from the revealed plaintext and randomness".into(),
        py::at(audit, "ciphertext_verified")?.clone(),
    );
    verdict.insert(
        "embedded ballot style equals the published one".into(),
        py::at(audit, "ballot_style_matches")?.clone(),
    );
    verdict.insert(
        "embedded public key equals the published key".into(),
        json!(py::eq(&embedded_key, &published_key)),
    );
    ctx.info(format!(
        "Audit verdict: {}",
        py::dumps(&Json::Object(verdict.clone()))
    ));
    let failed: Vec<String> = verdict
        .iter()
        .filter(|(_, ok)| **ok != Json::Bool(true))
        .map(|(name, _)| name.clone())
        .collect();
    if !failed.is_empty() {
        return Err(assertion(format!(
            "The challenged ballot does not open: {}; {}",
            py::repr_list(&failed),
            py::str(py::at(audit, "verification_error")?)
        )));
    }
    Ok(())
}

fn kw_check_plaintext(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let names = args.string("names")?;
    with_election(ctx, |me, election, ctx| {
        let audit = me.audit()?;
        let contests = py::at(audit, "contests")?;
        let meaning = seen::decoded_meaning(contests, &election.names)?;
        ctx.info(format!(
            "Decoded challenged ballot: {}",
            py::dumps(&meaning)
        ));
        let decode_error = py::at(audit, "decode_error")?;
        if !is_falsy(decode_error) {
            return Err(assertion(format!(
                "The ballot did not decode: {}",
                py::str(decode_error)
            )));
        }
        let mut chosen: Vec<String> = names
            .split(',')
            .map(|name| name.trim().to_string())
            .collect();
        chosen.sort();
        let ranks: Map<String, Json> = chosen.iter().map(|name| (name.clone(), json!(0))).collect();
        let expected = json!([{"selected": chosen, "ranks": ranks, "flags": [], "errors": []}]);
        if !py::eq(&meaning, &expected) {
            return Err(assertion(format!(
                "Decoded meaning {}, expected {}",
                repr(&meaning),
                repr(&expected)
            )));
        }
        let contest = py::single(py::list(contests)?.clone())?;
        if !py::eq(
            py::at(&contest, "contest_id")?,
            &option_json(election.contest.as_ref()),
        ) {
            return Err(assertion("The ballot opened for a different contest"));
        }
        // The portal's DOM carries no candidate id (Candidate.tsx uses React useId),
        // so identity is checked here: the stored ids of the named candidates.
        let wanted: Vec<String> = election
            .names
            .iter()
            .filter(|(_, name)| {
                name.as_str()
                    .is_some_and(|name| chosen.iter().any(|c| c == name))
            })
            .map(|(id, _)| id.clone())
            .collect();
        let mut selected: Vec<String> = py::list(py::at(&contest, "selected_candidate_ids")?)?
            .iter()
            .map(py::str)
            .collect();
        selected.sort();
        if wanted.len() != chosen.len() || selected != wanted {
            return Err(assertion(format!(
                "The decoded selection is not the stored ids of {}",
                chosen.join(", ")
            )));
        }
        ctx.info(format!(
            "The decoded selection is the stored candidate id of {}.",
            chosen.join(", ")
        ));
        Ok(())
    })
}

fn kw_check_alert(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let flagged = args.string("flagged")?;
    on(ctx, |me, _| {
        let contest = py::single(py::list(py::at(me.audit()?, "contests")?)?.clone())?;
        let alerted = py::list(py::at(&contest, "invalid_alerts")?)?
            .iter()
            .any(|alert| alert == UNDER_VOTE);
        let actual = if alerted { "yes" } else { "no" };
        if actual != flagged {
            return Err(assertion(format!(
                "Under-vote alert in the ballot: {actual}, expected {flagged}"
            )));
        }
        Ok(())
    })
}

fn kw_check_ballot_id(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, check_ballot_id)
}

/// "its ballot ID should be the one the review screen displayed". Without
/// signed receipts the review shows the ballot hash, which the tool
/// recomputes. With them it shows the ballot box's ID, which the box signed
/// for that same hash: the download's receipt must name both the review's ID
/// and the recomputed hash.
///
/// # Errors
/// When the IDs differ, or before the ballot was opened.
pub fn check_ballot_id(me: &mut PortalVoter, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
    let audit = me.audit()?;
    if is_falsy(py::at(audit, "ballot_id_matches_file")?)
        || is_falsy(py::at(audit, "ballot_id_matches_expected")?)
    {
        return Err(assertion(format!(
            "Recomputed ID {}, file {}, review {}",
            py::str(py::at(audit, "ballot_id")?),
            py::str(py::at(audit, "ballot_id_in_file")?),
            str_option(me.challenged_id.as_ref())
        )));
    }
    let challenged = str_option(me.challenged_id.as_ref());
    let Some(received) = me.received() else {
        ctx.info(format!(
            "The recomputed ballot ID equals the review's {challenged}."
        ));
        return Ok(());
    };
    let named = received.get("ballot_id").cloned().unwrap_or(Json::Null);
    if !py::eq(&named, &option_json(me.challenged_id.as_ref())) {
        return Err(assertion(format!(
            "The ballot box's receipt names {}, the review showed {challenged}",
            py::str(&named)
        )));
    }
    ctx.info(format!(
        "The review's ballot-box ID {challenged} is the receipt's, for the recomputed hash."
    ));
    Ok(())
}

fn kw_check_altered(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_election(ctx, |me, election, ctx| {
        let request = json!({"auditable_ballot": me.challenged()?, "part": "randomness"});
        let tampered = audit_tool::run(ctx, "tamper", &request, me.directory()?)?;
        let altered = py::at(&tampered, "auditable_ballot")?.clone();
        let verdict = py::at(&me.verify(ctx, election, &altered)?, "ciphertext_verified")?.clone();
        ctx.info(format!(
            "Negative control, altered opening: verified = {}.",
            py::str(&verdict)
        ));
        if verdict != Json::Bool(false) {
            return Err(assertion("The negative control verified"));
        }
        Ok(())
    })
}

fn kw_nothing_stored(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_election(ctx, |_, election, ctx| {
        let rows = election.stored_ballots(ctx)?;
        if !rows.is_empty() {
            return Err(assertion(format!(
                "{} ballot(s) stored after the challenge",
                rows.len()
            )));
        }
        ctx.info("The event's cast_vote table holds no ballot.");
        Ok(())
    })
}

fn kw_check_cast_dialog(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = args.string("expected")?;
    on(ctx, |me, _| {
        if me.cast_seen.as_deref() != Some(expected.as_str()) {
            return Err(assertion(format!(
                "At cast the voter met {}, expected {}",
                repr_option(me.cast_seen.as_ref()),
                repr_str(&expected)
            )));
        }
        Ok(())
    })
}

fn kw_no_second_dialog(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, _| {
        if me.after_accept.as_deref() != Some("the receipt") {
            return Err(assertion(format!(
                "After accepting, the voter met {}",
                str_option(me.after_accept.as_ref())
            )));
        }
        Ok(())
    })
}

fn get(row: &Json, key: &str) -> Json {
    row.get(key).cloned().unwrap_or(Json::Null)
}

fn kw_one_stored(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    // One valid ballot in the case's election. Its ID is compared with the receipt
    // only when the row carries the ballot box's own ID (`ballot_id_source` "box").
    with_election(ctx, |me, election, ctx| {
        let rows = election.stored_ballots(ctx)?;
        let stored: Vec<Vec<Json>> = rows
            .iter()
            .map(|row| {
                Ok(vec![
                    py::at(row, "status")?.clone(),
                    py::at(row, "election_id")?.clone(),
                ])
            })
            .collect::<Result<_, Failure>>()?;
        if stored != vec![vec![json!("valid"), json!(election.election()?)]] {
            return Err(assertion(format!(
                "Stored ballots {}, expected one valid ballot in the case's election",
                tuples_repr(&stored)
            )));
        }
        let row = &rows[0];
        let source = get(row, "ballot_id_source");
        if source != json!("box") {
            return Err(assertion(format!(
                "The stored ballot carries a {} ID, not the ballot box's; the receipt cannot be checked against it",
                repr(&source)
            )));
        }
        let ballot_id = py::at(row, "ballot_id")?;
        if !py::eq(ballot_id, &option_json(me.receipt_id.as_ref())) {
            return Err(assertion(format!(
                "Stored ballot {}, the receipt shows {}",
                py::str(ballot_id),
                str_option(me.receipt_id.as_ref())
            )));
        }
        if me.receipt_id == me.challenged_id {
            return Err(assertion(
                "The receipt shows the challenged ballot's ID, not a fresh one",
            ));
        }
        ctx.info(
            "One valid ballot is stored with the receipt's ID; the challenged ID is not stored.",
        );
        Ok(())
    })
}

fn kw_one_stored_hidden(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    // Under signed receipts the ballot box withholds the stored ballot's ID, so
    // this checks the voter, the election and the status.
    with_election(ctx, |_, election, ctx| {
        let rows = election.stored_ballots(ctx)?;
        let stored: Vec<Vec<Json>> = rows
            .iter()
            .map(|row| {
                Ok(vec![
                    py::at(row, "status")?.clone(),
                    py::at(row, "election_id")?.clone(),
                    get(row, "voter"),
                ])
            })
            .collect::<Result<_, Failure>>()?;
        let expected = vec![vec![json!("valid"), json!(election.election()?), json!(1)]];
        let same = stored.len() == expected.len()
            && stored
                .iter()
                .zip(&expected)
                .all(|(left, right)| left.iter().zip(right).all(|(l, r)| py::eq(l, r)));
        if !same {
            return Err(assertion(format!(
                "Stored ballots {}, expected {}",
                tuples_repr(&stored),
                tuples_repr(&expected)
            )));
        }
        ctx.info(format!(
            "One valid ballot of voter 1 is stored (ballot ID source: {}).",
            py::str(&get(&rows[0], "ballot_id_source"))
        ));
        Ok(())
    })
}

fn kw_receipt_short(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, _| {
        if seen::ballot_id_kind(me.receipt_id.as_deref().unwrap_or_default()) != "ballot box" {
            return Err(assertion(format!(
                "The receipt shows {}, not a ballot-box ID",
                str_option(me.receipt_id.as_ref())
            )));
        }
        if me.receipt_id == me.challenged_id {
            return Err(assertion(
                "The receipt shows the challenged ballot's ID, not a fresh one",
            ));
        }
        Ok(())
    })
}

// ----- Page keywords ---------------------------------------------------------------------------

/// The page of the open session.
fn page(me: &PortalVoter, attribute: &str) -> Result<Page, Failure> {
    browser::page_of(&me.page, attribute)
}

/// `session.first_visible` with the transition timeout.
fn first_visible<'a>(page: &Page, choices: &[(&'a str, &str)]) -> Result<&'a str, Failure> {
    session::first_visible(page, choices, TRANSITION_MS)
}

fn kw_fresh_session(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        me.page = Some(session::new_page()?);
        me.close_private();
        me.open_private()?;
        ctx.info("Opened a new browser context with no cookies or storage.");
        Ok(())
    })
}

fn kw_close(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        let passed = ctx.test_status().as_deref() == Some("PASS");
        session::publish_screenshots(ctx, passed);
        session::close_page_logged(ctx, me.page.as_ref());
        me.close_private();
        me.page = None;
        Ok(())
    })
}

/// What a capture of the whole voter portal page paints over: the header's
/// voter details, as the branding screenshots do, and on the audit screen the
/// challenged ballot's revealed content. Only what the page shows is masked.
///
/// # Errors
/// The driver's error.
pub fn page_masks<S: Surface>(page: &S) -> Result<Vec<&'static str>, Failure> {
    let mut mask = Vec::new();
    if page.locator(VOTER_DETAILS).count()? > 0 {
        mask.push(VOTER_DETAILS);
    }
    if page.locator(AUDIT_SCREEN).count()? > 0 {
        mask.push(AUDIT_DATA);
    }
    Ok(mask)
}

/// Keeps the visible page as `browser/<name>.png` in the Robot output, if the
/// case passes, masked as [`page_masks`] says.
///
/// # Errors
/// When the capture is refused or the driver fails.
pub fn screenshot(page: &Page, name: &str) -> Result<(), Failure> {
    session::screenshot(
        page,
        &format!("browser/{name}"),
        Shot {
            mask: &page_masks(page)?,
            ..Shot::default()
        },
    )
}

fn kw_screenshot(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    on(ctx, |me, _| screenshot(&page(me, "locator")?, &name))
}

/// "the unmarked council ballot is captured for the Explorer": only the
/// tested voting screen, never the surrounding account and header UI.
///
/// # Errors
/// When the screen is not the unmarked two-seat council ballot, or the capture fails.
pub fn capture_unmarked_council_ballot(ctx: &mut Ctx<'_>, page: &Page) -> Result<(), Failure> {
    check_order(ctx, page, &["Alice".into(), "Bob".into(), "Carol".into()])?;
    let screen = page.locator(VOTING_SCREEN);
    let instructions = the_one(
        &screen.locator(".contest-description"),
        "Council instructions",
    )?;
    if instructions.inner_text()?.trim() != "Vote for no more than 2" {
        return Err(assertion(
            "The ballot does not display the two-selection instructions",
        ));
    }
    if screen
        .locator(&format!("{CANDIDATE_INPUT}:checked"))
        .count()?
        > 0
    {
        return Err(assertion(
            "The Explorer only captures the unmarked council ballot",
        ));
    }
    session::screenshot(
        page,
        "browser/explorer-pc08/ballot-screen",
        Shot {
            element: Some(&screen),
            ..Shot::default()
        },
    )
}

fn kw_capture_council(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        capture_unmarked_council_ballot(ctx, &page(me, "locator")?)
    })
}

fn kw_screenshot_dialog(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // Only the dialog the cast step asserted, not the review of the ballot behind it.
    let name = args.string("name")?;
    on(ctx, |me, _| {
        let Some(kind) = me.open_dialog.clone() else {
            return Err(assertion("No dialog is open to capture"));
        };
        let page = page(me, "locator")?;
        let paper = page.locator(&dialog_paper(&kind)?);
        session::screenshot(
            &page,
            &format!("browser/{name}"),
            Shot {
                element: Some(&paper),
                ..Shot::default()
            },
        )
    })
}

fn kw_screenshot_help(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    on(ctx, |me, _| {
        let page = page(me, "locator")?;
        help_dialog_has_audit(&page)?;
        screenshot(&page, &name)?;
        close_help_dialog(&page)
    })
}

fn kw_sign_in(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, sign_in)
}

/// "the voter signs in to the voting portal": the case's first voter, through
/// the event realm's login form, onto the ballot list.
///
/// # Errors
/// When the ballot list is not reached, or the portal is not a secure context.
pub fn sign_in(me: &mut PortalVoter, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
    let (username, event) = ctx
        .with_library::<BatteryElection, _>("BatteryElection", |e, _| {
            Ok::<_, Failure>((e.voter(1)?, e.event()?))
        })??;
    let tenant = env("SUPER_ADMIN_TENANT_ID")?;
    let portal = env("VOTING_PORTAL_URL")?.trim_end_matches('/').to_string();
    let page = page(me, "on")?;
    let mut requests = RequestLog::new(&page)?;
    let entered = (|| -> Result<(), Failure> {
        page.goto(&format!(
            "{portal}/tenant/{tenant}/event/{event}/login?lang={}",
            me.language
        ))?;
        let warning = fetch_warning(&me.language);
        let mut landing = vec![("login", LOGIN_BUTTON), ("chooser", CLICK_TO_VOTE)];
        if let Some(warning) = &warning {
            landing.push(("fetch warning", warning));
        }
        if first_visible(&page, &landing)? == "login" {
            // The synthetic census sets each voter's password to the username.
            session::keycloak_login(&page, &[("username", &username)], &username)?;
        }
        enter_ballot_list(
            &page,
            warning.as_deref(),
            &|| requests.summary(),
            &mut || diagnose(&page, "sign-in"),
        )
    })();
    requests.stop();
    entered?;
    if is_falsy(&page.evaluate("window.isSecureContext")?) {
        return Err(assertion("The portal did not run as a secure context"));
    }
    ctx.info("Voter 1 signed in through the event realm's login form.");
    Ok(())
}

/// Waits for an election card. Fails at once, as a product warning, only on
/// the data-fetch warning (`warning`, see [`fetch_warning`]) with no card, the
/// card checked once more after the warning is seen: the ballot list keeps
/// that error and never retries by itself (useVoterContext.ts:43-59, :135;
/// ElectionSelectionScreen.tsx:577-582). Any other notice keeps the bounded
/// wait and is reported only at its end, with the ballot list's requests
/// (`summary`) and the sign-in diagnosis (`diagnose`).
///
/// # Errors
/// `HARNESS TIMEOUT at entry: …` or `PRODUCT WARNING at entry: …`, or the driver's error.
pub fn enter_ballot_list<P: Surface>(
    page: &P,
    warning: Option<&str>,
    summary: &dyn Fn() -> String,
    diagnose: &mut dyn FnMut() -> Result<String, Failure>,
) -> Result<(), Failure> {
    let mut choices = vec![("chooser", CLICK_TO_VOTE)];
    if let Some(warning) = warning {
        choices.push(("fetch warning", warning));
    }
    let reached = match session::first_visible(page, &choices, TRANSITION_MS) {
        Ok(reached) => reached,
        // Only the bounded wait's own failure; a driver error goes on as it is.
        Err(error) if error.message.starts_with("None of ") => {
            let notice = page.locator(CHOOSER_WARNING);
            let shown = if notice.count()? > 0 {
                session::masked(&browser::flat(&notice.first().inner_text()?))
            } else {
                "none".into()
            };
            return Err(assertion(format!(
                "HARNESS TIMEOUT at entry: {}; ballot list notice: {}; requests: {}; {}",
                error.message,
                repr_str(&py::head(&shown, session::DIALOG_CHARS)),
                summary(),
                diagnose()?
            )));
        }
        Err(error) => return Err(error),
    };
    if reached == "fetch warning" && !page.locator(CLICK_TO_VOTE).first().is_visible()? {
        return Err(assertion(format!(
            "PRODUCT WARNING at entry: the voter saw the portal's data-fetch warning on the \
             ballot list, with no election card; requests: {}; {}",
            summary(),
            diagnose()?
        )));
    }
    Ok(())
}

/// How many diagnostic screenshots this process took: each gets its own name.
static DIAGNOSTICS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The name of the next diagnostic screenshot of `step`, never one taken
/// before, so a second sign-in diagnosis does not replace the first.
fn diagnostic_name(step: &str) -> String {
    let number = DIAGNOSTICS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    format!("browser/diagnostics/{step}-{number}")
}

/// Keycloak's visible error text, and a screenshot when the page may be captured.
fn diagnose(page: &Page, step: &str) -> Result<String, Failure> {
    let mut detail = format!("visible login error: {}", session::login_error(page)?);
    let name = diagnostic_name(step);
    match session::screenshot(
        page,
        &name,
        Shot {
            mask: &page_masks(page)?,
            keep_on_failure: true,
            ..Shot::default()
        },
    ) {
        Ok(()) => detail.push_str(&format!("; screenshot {name}.png")),
        // The capture's own refusal (an AssertionError in Python); a driver error goes on.
        Err(refused) if refused.message.starts_with("Screenshot ") => {
            detail.push_str(&format!("; no screenshot ({})", refused.message));
        }
        Err(error) => return Err(error),
    }
    Ok(detail)
}

static PLANNED_TIME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2}").expect("regex"));

fn kw_planned_close(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let local_time = args.string("local_time")?;
    on(ctx, |me, _| {
        let card = page(me, "locator")?.locator(".election-list-item");
        card.wait_for_with(WaitFor::default().timeout(TRANSITION_MS))?;
        let shown = browser::flat(&card.inner_text()?);
        if !shown.contains(&local_time) {
            let times: Vec<&str> = PLANNED_TIME.find_iter(&shown).map(|m| m.as_str()).collect();
            return Err(assertion(format!(
                "Expected planned close {local_time}, election card shows {}",
                py::repr_list(&times)
            )));
        }
        Ok(())
    })
}

fn kw_open_ballot(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    // Sign in as the case's first voter and open the voting screen.
    on(ctx, |me, ctx| {
        sign_in(me, ctx)?;
        start_voting(&page(me, "locator")?)
    })
}

fn strings(args: &Args) -> Vec<String> {
    args.varargs.iter().map(Value::to_robot_string).collect()
}

fn kw_role_texts(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let role = args.string("role")?;
    let expected = strings(args);
    on(ctx, |me, _| {
        let actual = session::texts_by_role(&page(me, "get_by_role")?, &role, None)?;
        if actual != expected {
            return Err(assertion(format!(
                "{role} elements read {}, expected {}",
                py::repr_list(&actual),
                py::repr_list(&expected)
            )));
        }
        Ok(())
    })
}

fn kw_check_text(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let text = args.string("text")?;
    on(ctx, |me, _| {
        let page = page(me, "get_by_text")?;
        if !session::shows_text(&page, &text, true)? {
            return Err(assertion(format!(
                "No visible element reads {} (page path {})",
                repr_str(&text),
                session::path_of(&page)
            )));
        }
        Ok(())
    })
}

fn kw_check_no_text(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let text = args.string("text")?;
    on(ctx, |me, _| {
        if session::shows_text(&page(me, "get_by_text")?, &text, true)? {
            return Err(assertion(format!(
                "A visible element reads {}",
                repr_str(&text)
            )));
        }
        Ok(())
    })
}

/// "the voter opens the election's start screen": from the ballot list, or
/// already there.
///
/// # Errors
/// When the portal treats the election as a demo, or nothing appears.
pub fn open_start_screen<P: Surface>(page: &P) -> Result<(), Failure> {
    let first_visible = |choices| session::first_visible(page, choices, TRANSITION_MS);
    if first_visible(&[("chooser", CLICK_TO_VOTE), ("start", START_VOTING)])? == "chooser" {
        page.locator(CLICK_TO_VOTE).first().click()?;
    }
    // The demo dialog opens over the start screen, whose button stays
    // visible under it: the dialog is looked for first, and again once the
    // button shows.
    let reached = first_visible(&[("demo", DEMO_DIALOG), ("start", START_VOTING)])?;
    if reached == "demo" || page.locator(DEMO_DIALOG).first().is_visible()? {
        return Err(assertion(DEMO_MESSAGE));
    }
    Ok(())
}

/// Why the start screen shows the demo dialog (`showDemo` in
/// `packages/voting-portal/src/store/ballotStyles/ballotStylesSlice.ts`).
const DEMO_MESSAGE: &str = "The start screen shows the portal's demo dialog: the election's \
     ballot style was published to a demo key (ballot_eml.public_key.is_demo), or the session \
     is a preview (sessionStorage isDemo)";

fn kw_open_start_screen(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, _| open_start_screen(&page(me, "locator")?))
}

/// "the voter starts voting": the start screen, its declaration if shown, then
/// the voting screen.
///
/// # Errors
/// When a screen does not appear.
pub fn start_voting(page: &Page) -> Result<(), Failure> {
    open_start_screen(page)?;
    let checkbox = page.locator(ELIGIBILITY_CHECKBOX);
    if checkbox.count()? > 0 && checkbox.is_visible()? {
        checkbox.check()?;
    }
    page.locator(START_VOTING).click()?;
    // Candidates in a collapsed list are attached but hidden; Next is always shown.
    page.locator(NEXT_BUTTON)
        .wait_for_with(WaitFor::default().timeout(TRANSITION_MS))?;
    page.locator(VOTING_CANDIDATE)
        .first()
        .wait_for_with(WaitFor::default().state(WaitState::Attached))?;
    Ok(())
}

fn kw_start_voting(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, _| start_voting(&page(me, "locator")?))
}

/// "the candidates should be listed as": the voting screen's candidates, in order.
///
/// # Errors
/// When they differ.
pub fn check_order(ctx: &mut Ctx<'_>, page: &Page, expected: &[String]) -> Result<(), Failure> {
    let actual = browser::texts(page, &format!("{VOTING_CANDIDATE} {CANDIDATE_TITLE}"))?;
    if actual != expected {
        return Err(assertion(format!(
            "Candidates listed as {}, expected {}",
            py::repr_list(&actual),
            py::repr_list(expected)
        )));
    }
    ctx.info(format!("The voting screen listed {}.", actual.join(", ")));
    Ok(())
}

fn kw_check_order(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = strings(args);
    on(ctx, |me, ctx| {
        check_order(ctx, &page(me, "locator")?, &expected)
    })
}

fn kw_check_instruction(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // The council contest's description on the voting screen (ui-essentials
    // ballot/Question.tsx:410-418; release 10.1 Question.tsx:461), which carries
    // the instruction for its limit (instructions.py).
    let text = args.string("text")?;
    on(ctx, |me, ctx| {
        let actual: Vec<String> = page(me, "locator")?
            .locator(CONTEST_INSTRUCTION)
            .all_inner_texts()?
            .iter()
            .map(|text| browser::flat(text))
            .collect();
        if actual != [text.clone()] {
            return Err(assertion(format!(
                "The contest instruction reads {}, expected {}",
                py::repr_list(&actual),
                py::repr_list(&[&text])
            )));
        }
        ctx.info(format!(
            "The contest instruction reads {}.",
            repr_str(&text)
        ));
        Ok(())
    })
}

fn kw_check_legend(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // The visually hidden legend that names the contest and its limits for
    // assistive technology (ui-essentials ballot/Question.tsx:342-355, :473-477;
    // release 10.1 Question.tsx:345-358, :522-526).
    let text = args.string("text")?;
    on(ctx, |me, _| {
        let actual: Vec<String> = page(me, "locator")?
            .locator(".voting-screen .contest .candidates-legend")
            .all_text_contents()?
            .iter()
            .map(|text| browser::flat(text))
            .collect();
        if actual != [text.clone()] {
            return Err(assertion(format!(
                "The contest legend reads {}, expected {}",
                py::repr_list(&actual),
                py::repr_list(&[&text])
            )));
        }
        Ok(())
    })
}

fn kw_select_and_continue(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let names = args.string("names")?;
    on(ctx, |me, ctx| {
        let page = page(me, "locator")?;
        me.next_dialog = Some(select_and_continue(&page, &names)?.to_string());
        ctx.info(format!(
            "After Next the voter met: {}.",
            str_option(me.next_dialog.as_ref())
        ));
        Ok(())
    })
}

/// Marks exactly `names` (comma-separated), then Next; returns what Next led
/// to: `warning` or `none`.
fn select_and_continue(page: &Page, names: &str) -> Result<&'static str, Failure> {
    let wanted: BTreeSet<String> = names
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    let items = page.locator(VOTING_CANDIDATE);
    // Clear unwanted marks first: at the maximum the other candidates are disabled.
    for select in [false, true] {
        for index in 0..items.count()? {
            let item = items.nth(index as i64);
            let name = item
                .locator(CANDIDATE_TITLE)
                .inner_text()?
                .trim()
                .to_string();
            if wanted.contains(&name) != select {
                continue;
            }
            let checkbox = item.locator(CANDIDATE_INPUT);
            if checkbox.is_checked()? != select {
                item.locator(CANDIDATE_TITLE).click()?;
            }
            if checkbox.is_checked()? != select {
                return Err(assertion(format!("Could not set the selection of {name}")));
            }
        }
    }
    let count = items.count()?;
    let mut shown = Vec::new();
    for index in 0..count {
        shown.push(
            items
                .nth(index as i64)
                .locator(CANDIDATE_TITLE)
                .inner_text()?
                .trim()
                .to_string(),
        );
    }
    let mut marked = Vec::new();
    for (index, name) in shown.iter().enumerate() {
        if items
            .nth(index as i64)
            .locator(CANDIDATE_INPUT)
            .is_checked()?
        {
            marked.push(name.clone());
        }
    }
    let wanted: Vec<String> = wanted.into_iter().collect();
    seen::require_marked(&shown, &marked, &wanted)?;
    session::click(page, NEXT_BUTTON, "Next on the voting page", ACTION_MS)?;
    first_visible(page, &[("warning", NEXT_WARNING), ("none", REVIEW_CAST)])
}

fn kw_check_review(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let names = args.string("names")?;
    on(ctx, |me, ctx| {
        let mut expected: Vec<String> = names
            .split(',')
            .map(|name| name.trim().to_string())
            .collect();
        expected.sort();
        let page = page(me, "locator")?;
        // The ballot ID and the cast wait for the voter's credential and the ballot box's
        // receipt where the event asks for them (ReviewScreen.tsx:839-857, :592): cast
        // enabled means ready.
        first_visible(&page, &[("ready", &format!("{REVIEW_CAST}:enabled"))])?;
        let mut actual = browser::texts(&page, REVIEW_CANDIDATE_TITLE)?;
        actual.sort();
        if actual != expected {
            return Err(assertion(format!(
                "The review shows {}, expected {}",
                py::repr_list(&actual),
                py::repr_list(&expected)
            )));
        }
        me.review_id = Some(seen::ballot_id(
            &page.locator(REVIEW_BALLOT_ID).inner_text()?,
        )?);
        ctx.info(format!("The review shows {}.", actual.join(", ")));
        Ok(())
    })
}

/// Opens the review's ballot ID help; whether it offers the audit button.
fn help_dialog_has_audit(page: &Page) -> Result<bool, Failure> {
    session::click(
        page,
        REVIEW_HELP_BUTTON,
        "The review's ballot ID help button",
        ACTION_MS,
    )?;
    let dialog = page.locator(HELP_DIALOG);
    dialog.locator(".dialog-paper").wait_for()?;
    Ok(dialog.locator(".audit-button").count()? > 0)
}

fn close_help_dialog(page: &Page) -> Result<(), Failure> {
    let dialog = page.locator(HELP_DIALOG);
    dialog.locator(".cancel-button").click()?;
    dialog
        .locator(".dialog-paper")
        .wait_for_with(WaitFor::default().state(WaitState::Hidden))?;
    Ok(())
}

fn kw_audit_placement(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let place = args.string("place")?;
    let expected = match place.as_str() {
        "the action row" => "action-row",
        "the ballot ID help" => "help-dialog",
        "no place" => "absent",
        other => return Err(py::key_error(other)),
    };
    on(ctx, |me, ctx| {
        let page = page(me, "locator")?;
        let in_row = page.locator(ROW_AUDIT_BUTTON).count()? > 0;
        let in_help = help_dialog_has_audit(&page)?;
        close_help_dialog(&page)?;
        let actual = seen::audit_placement(in_row, in_help);
        if actual != expected {
            return Err(assertion(format!(
                "Audit button placement is {actual}, expected {expected}"
            )));
        }
        ctx.info(format!("The audit button is placed in {place}."));
        Ok(())
    })
}

fn kw_challenge(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, challenge)
}

/// "the voter challenges the ballot and downloads it": the audit button of the
/// action row or of the ballot ID help, then the download into the private
/// directory.
///
/// # Errors
/// When there is no audit button, or the download fails.
pub fn challenge(me: &mut PortalVoter, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
    let page = page(me, "locator")?;
    if page.locator(ROW_AUDIT_BUTTON).count()? > 0 {
        page.locator(ROW_AUDIT_BUTTON).click()?;
    } else {
        if !help_dialog_has_audit(&page)? {
            return Err(assertion(
                "There is no audit button to challenge the ballot with",
            ));
        }
        page.locator(&format!("{HELP_DIALOG} .audit-button"))
            .click()?;
    }
    me.challenged_id = me.review_id.clone();
    ctx.info(format!(
        "The voter challenges the ballot with ID {}.",
        str_option(me.challenged_id.as_ref())
    ));
    page.locator(AUDIT_CONFIRM).click()?;
    let download_button = page.locator(AUDIT_SCREEN_DOWNLOAD);
    download_button.wait_for_with(WaitFor::default().timeout(TRANSITION_MS))?;
    let download = page.expect_download(None, || -> Result<(), Failure> {
        Ok(download_button.click()?)
    })?;
    let target = me.directory()?.join("challenged-ballot.json");
    download.save_as(&target)?;
    let text = std::fs::read_to_string(&target)
        .map_err(|error| Failure::fail(format!("OSError: {error}")))?;
    me.challenged = Some(py::json_loads(&text)?);
    ctx.info("The challenged ballot was downloaded to a private directory.");
    Ok(())
}

fn kw_start_again(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, _| {
        let page = page(me, "locator")?;
        page.locator(RESTART).click()?;
        start_voting(&page)
    })
}

fn kw_cast(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        let page = page(me, "locator")?;
        page.locator(REVIEW_CAST).click()?;
        let kind = first_visible(
            &page,
            &[
                ("unfilled", UNFILLED_OK),
                ("confirm", CONFIRM_OK),
                ("none", CONFIRMATION_SCREEN),
            ],
        )?;
        let mut entries = Vec::new();
        if kind == "unfilled" {
            let items = page.locator(UNFILLED_ITEM);
            for index in 0..items.count()? {
                let item = items.nth(index as i64);
                entries.push(seen::unfilled_entry(
                    &item.locator(".unfilled-contest-name").inner_text()?,
                    &item.locator(".unfilled-contest-count").inner_text()?,
                )?);
            }
        }
        me.cast_seen = Some(seen::cast_dialog(kind, &entries)?);
        me.open_dialog = DIALOGS_AT_CAST.contains(&kind).then(|| kind.to_string());
        ctx.info(format!(
            "After Cast the voter met: {}.",
            str_option(me.cast_seen.as_ref())
        ));
        Ok(())
    })
}

fn kw_accept(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        let Some(kind) = me.open_dialog.clone() else {
            return Err(assertion("No dialog is open to accept"));
        };
        let page = page(me, "locator")?;
        let paper = the_one(&page.locator(&dialog_paper(&kind)?), "The open dialog")?;
        paper.locator(".ok-button").click()?;
        // MUI keeps the closing dialog visible while it fades out.
        paper.wait_for_with(WaitFor::default().state(WaitState::Hidden))?;
        me.open_dialog = None;
        let after = first_visible(
            &page,
            &[
                ("the cast confirmation", CONFIRM_OK),
                ("the receipt", CONFIRMATION_SCREEN),
            ],
        )?;
        me.after_accept = Some(after.to_string());
        if after == "the cast confirmation" {
            me.open_dialog = Some("confirm".into());
        }
        ctx.info(format!("After accepting, the voter met {after}."));
        Ok(())
    })
}

fn kw_read_receipt(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        let page = page(me, "locator")?;
        page.locator(RECEIPT_ID)
            .wait_for_with(WaitFor::default().timeout(TRANSITION_MS))?;
        let receipt = seen::ballot_id(&page.locator(RECEIPT_ID).inner_text()?)?;
        ctx.info(format!("The receipt shows ballot ID {receipt}."));
        me.receipt_id = Some(receipt);
        Ok(())
    })
}

/// The keywords that drive the voter's page.
fn page_keywords() -> Vec<KeywordDef> {
    vec![
        KeywordDef::native(
            "a fresh browser session is opened for the voter",
            &[],
            kw_fresh_session,
        ),
        KeywordDef::native("the browser session is closed", &[], kw_close),
        KeywordDef::native("a screenshot named ${name} is saved", &[], kw_screenshot),
        KeywordDef::native(
            "the unmarked council ballot is captured for the Explorer",
            &[],
            kw_capture_council,
        ),
        KeywordDef::native(
            "a screenshot of the open dialog named ${name} is saved",
            &[],
            kw_screenshot_dialog,
        ),
        KeywordDef::native(
            "a screenshot of the ballot ID help named ${name} is saved",
            &[],
            kw_screenshot_help,
        ),
        KeywordDef::native("the voter signs in to the voting portal", &[], kw_sign_in),
        KeywordDef::native(
            "the election card should show the planned close \"${local_time}\"",
            &[],
            kw_planned_close,
        ),
        KeywordDef::native("the voter opens the ballot", &[], kw_open_ballot),
        KeywordDef::native(
            "the ${role} elements should read",
            &["*expected"],
            kw_role_texts,
        ),
        KeywordDef::native("the page should show \"${text}\"", &[], kw_check_text),
        KeywordDef::native(
            "the page should not show \"${text}\"",
            &[],
            kw_check_no_text,
        ),
        KeywordDef::native(
            "the voter opens the election's start screen",
            &[],
            kw_open_start_screen,
        ),
        KeywordDef::native("the voter starts voting", &[], kw_start_voting),
        KeywordDef::native(
            "the candidates should be listed as",
            &["*expected"],
            kw_check_order,
        ),
        KeywordDef::native(
            "the contest instruction should read \"${text}\"",
            &[],
            kw_check_instruction,
        ),
        KeywordDef::native(
            "the contest legend should read \"${text}\"",
            &[],
            kw_check_legend,
        ),
        KeywordDef::native(
            "the voter selects only ${names} and continues to review",
            &[],
            kw_select_and_continue,
        ),
        KeywordDef::native("the review should show only ${names}", &[], kw_check_review),
        KeywordDef::native(
            "the audit button should be placed in ${place}",
            &[],
            kw_audit_placement,
        ),
        KeywordDef::native(
            "the voter challenges the ballot and downloads it",
            &[],
            kw_challenge,
        ),
        KeywordDef::native("the voter starts again", &[], kw_start_again),
        KeywordDef::native("the voter casts the ballot", &[], kw_cast),
        KeywordDef::native("the voter accepts the dialog", &[], kw_accept),
        KeywordDef::native("the receipt should show a ballot ID", &[], kw_read_receipt),
    ]
}

/// The library definition.
pub fn library() -> LibraryDef {
    let mut keywords = vec![
        KeywordDef::native("the event realm asks voters for a plain password", &[], kw_plain_password),
        KeywordDef::native("the voter reads the portal in ${language}", &[], kw_language),
        KeywordDef::native("no warning should appear before the review", &[], kw_no_next_warning),
        KeywordDef::native(
            "the downloaded ballot should open correctly against the published election key",
            &[],
            kw_check_opens,
        ),
        KeywordDef::native(
            "its plaintext should select only ${names}, ranked first, with no blank, invalid or declined flag",
            &[],
            kw_check_plaintext,
        ),
        KeywordDef::native(
            "the challenged ballot should carry the under-vote alert: ${flagged}",
            &[],
            kw_check_alert,
        ),
        KeywordDef::native(
            "its ballot ID should be the one the review screen displayed",
            &[],
            kw_check_ballot_id,
        ),
        KeywordDef::native("a copy with an altered opening should fail verification", &[], kw_check_altered),
        KeywordDef::native("no ballot should be stored for the voter", &[], kw_nothing_stored),
        KeywordDef::native("the dialog at cast should be ${expected}", &[], kw_check_cast_dialog),
        KeywordDef::native(
            "the ballot should be cast without a second confirmation",
            &[],
            kw_no_second_dialog,
        ),
        KeywordDef::native(
            "exactly one ballot should be stored: the fresh one on the receipt",
            &[],
            kw_one_stored,
        ),
        KeywordDef::native(
            "exactly one valid ballot should be stored in the election",
            &[],
            kw_one_stored_hidden,
        ),
        KeywordDef::native("the receipt should show the ballot box's short ID", &[], kw_receipt_short),
    ];
    keywords.extend(page_keywords());
    LibraryDef {
        name: "PortalVoter".into(),
        scope: Scope::Test,
        create: || Box::new(PortalVoter::default()),
        keywords,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::session::DIALOG_CHARS;
    use crate::libraries::fake_page::{FakePage, State};

    /// Review 10.1 #14: the start button stays visible under the demo
    /// dialog, so the start screen was taken as reached.
    #[test]
    fn the_demo_dialog_over_the_start_screen_is_reported() {
        let demo = FakePage::showing(&[(START_VOTING, "Start"), (DEMO_DIALOG, "Demo")]);
        let error = open_start_screen(&demo).expect_err("a demo");
        assert!(error.message.contains("demo dialog"), "{}", error.message);
        assert!(open_start_screen(&FakePage::showing(&[(START_VOTING, "Start")])).is_ok());
    }

    #[test]
    fn diagnostic_screenshots_never_share_a_name() {
        assert_ne!(diagnostic_name("sign-in"), diagnostic_name("sign-in"));
    }

    #[test]
    fn a_page_capture_masks_the_header_s_voter_details_and_the_audit_data() {
        let ballot_list = FakePage::showing(&[(VOTER_DETAILS, "e2e-a1")]);
        assert_eq!(page_masks(&ballot_list).unwrap(), [VOTER_DETAILS]);
        let audit = FakePage::showing(&[(VOTER_DETAILS, "e2e-a1"), (AUDIT_SCREEN, "")]);
        assert_eq!(page_masks(&audit).unwrap(), [VOTER_DETAILS, AUDIT_DATA]);
        assert!(page_masks(&FakePage::default()).unwrap().is_empty());
    }

    #[test]
    fn the_plain_password_is_authored_on_the_event_realm() {
        let mut election = BatteryElection {
            document: json!({"keycloak_event_realm": {"realm": "r"}}),
            ..BatteryElection::default()
        };
        plain_password(&mut election).expect("authored");
        assert_eq!(
            election.document["keycloak_event_realm"]["attributes"][CREDENTIAL_POLICY],
            json!("standard")
        );
        assert_eq!(
            election.overlay,
            vec![(
                "event realm".to_string(),
                "attributes.credential-input-policy".to_string(),
                Some(json!("standard"))
            )]
        );
    }

    #[test]
    fn the_receipt_only_counts_when_signed() {
        let mut voter = PortalVoter::default();
        assert!(voter.received().is_none());
        voter.challenged = Some(json!({"received_ballot": null}));
        assert!(voter.received().is_none());
        voter.challenged = Some(json!({"received_ballot": {"ballot_id": "7K2M-9PQ4"}}));
        assert!(voter.received().is_some());
        assert_eq!(
            voter.audit().expect_err("no audit").message,
            "TypeError: 'NoneType' object is not subscriptable"
        );
    }

    #[test]
    fn the_private_directory_is_made_and_removed() {
        let mut voter = PortalVoter::default();
        assert!(voter.directory().is_err());
        let directory = voter.open_private().expect("made").to_path_buf();
        assert!(directory.is_dir());
        voter.close_private();
        assert!(!directory.exists());
    }

    // The Entry tests of test_browser_session.py: entering the ballot list.

    const REQUESTS: &str = "GetVoterStatus 2xx errors=true (jwt)";

    /// A ballot list showing exactly `visible`; the warning Alert reads `notice`.
    fn ballot_list(visible: &[&str], notice: &str) -> FakePage {
        let page = FakePage::default();
        {
            let mut state = page.state.borrow_mut();
            for selector in visible {
                state.show(selector, notice);
            }
            // time.monotonic() advancing 50 s per read, as the Python test patches it.
            state.tick = 50.0;
        }
        page
    }

    fn enter(page: &FakePage, warning: Option<&str>) -> Result<(), Failure> {
        enter_ballot_list(page, warning, &|| REQUESTS.to_string(), &mut || {
            Ok("screenshot sign-in.png".to_string())
        })
    }

    fn english_warning() -> String {
        fetch_warning("en").expect("the OVCS translation")
    }

    #[test]
    fn a_card_beside_a_transient_notice_enters() {
        let page = ballot_list(
            &[CLICK_TO_VOTE, CHOOSER_WARNING],
            "The event is not published",
        );
        enter(&page, Some(&english_warning())).expect("entered");
    }

    #[test]
    fn a_card_beside_the_fetch_warning_still_enters() {
        let warning = english_warning();
        let page = ballot_list(&[CLICK_TO_VOTE, &warning], "");
        enter(&page, Some(&warning)).expect("entered");
    }

    #[test]
    fn the_fetch_warning_without_a_card_is_a_distinct_product_failure() {
        let warning = english_warning();
        let page = ballot_list(&[&warning], "");
        let message = enter(&page, Some(&warning)).expect_err("refused").message;
        assert!(
            message.starts_with(&format!(
                "PRODUCT WARNING at entry: the voter saw the portal's data-fetch warning on the \
                 ballot list, with no election card; requests: {REQUESTS}; screenshot sign-in.png"
            )),
            "{message}"
        );
    }

    #[test]
    fn another_notice_without_a_card_waits_to_the_bound_and_is_a_harness_timeout() {
        let page = ballot_list(&[CHOOSER_WARNING], "The event is not published");
        let message = enter(&page, Some(&english_warning()))
            .expect_err("timed out")
            .message;
        assert!(
            message.starts_with(
                "HARNESS TIMEOUT at entry: None of chooser, fetch warning appeared within 90s"
            ),
            "{message}"
        );
        assert!(
            message.contains("ballot list notice: 'The event is not published'; requests: "),
            "{message}"
        );
        assert!(message.ends_with("; screenshot sign-in.png"), "{message}");
    }

    #[test]
    fn without_the_translation_the_case_keeps_the_bounded_wait() {
        assert!(fetch_warning("xx").is_none());
        let page = ballot_list(&[CHOOSER_WARNING], "There was a problem fetching the data.");
        let message = enter(&page, fetch_warning("xx").as_deref())
            .expect_err("timed out")
            .message;
        assert!(
            message.starts_with("HARNESS TIMEOUT at entry: None of chooser appeared"),
            "{message}"
        );
    }

    #[test]
    fn a_card_rendered_just_after_the_warning_still_enters() {
        let warning = english_warning();
        let page = ballot_list(&[&warning], "");
        // The card is drawn after its first poll.
        page.state.borrow_mut().on_visible.insert(
            CLICK_TO_VOTE.to_string(),
            std::rc::Rc::new(|state: &mut State, reads: usize| {
                if reads >= 1 {
                    state.show(CLICK_TO_VOTE, "");
                }
            }),
        );
        enter(&page, Some(&warning)).expect("entered");
    }

    #[test]
    fn a_long_notice_is_masked_and_cut_before_it_is_quoted() {
        let notice = format!(
            "Event 11111111-2222-3333-4444-555555555555 {}",
            "x".repeat(300)
        );
        let page = ballot_list(&[CHOOSER_WARNING], &notice);
        let message = enter(&page, None).expect_err("timed out").message;
        let quoted = format!(
            "'Event <id> {}'",
            "x".repeat(DIALOG_CHARS - "Event <id> ".len())
        );
        assert!(message.contains(&quoted), "{message}");
    }

    #[test]
    fn the_fetch_warning_names_the_first_sentence() {
        let warning = fetch_warning("en").expect("the OVCS translation");
        assert!(warning.starts_with(&format!("{CHOOSER_WARNING}:has-text(\"")));
        assert!(fetch_warning("xx").is_none());
    }
}
