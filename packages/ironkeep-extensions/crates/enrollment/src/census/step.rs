// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `lookup-and-update-user`: hands the application in, and does what the platform decides.

use super::{
    application::{NewCredential, Rules, applicant, attributes_for_events, consent, identity_method, names},
    note, notice,
    platform::{Application, Decision, LateRejection, PLATFORM, Recorded, Status, Trouble},
    reference::support_reference,
    result::{EMAIL_IN_USE, Outcome, courier, failure},
    typed,
    voter::{Changes, already_set, email_is_taken},
};
use crate::form::entered;
use futures_util::future::BoxFuture;
use ik_core::{
    Error, Result,
    event::{Event, EventKind},
    user::{NewCredentials, UPDATE_PASSWORD, set_action},
};
use ik_crypto::{PasswordHash, Secret};
use ik_login::{Move, Turn, extend::Step};
use ik_store::UserRow;
use ik_web::Params;
use ironkeep::{ik_core, ik_crypto, ik_login, ik_store, ik_web};
use sequent_messaging::contacts::{is_contact, persist};
use serde_json::{Map, Value};

/// The step `lookup-and-update-user`.
#[derive(Debug)]
pub struct Lookup;

/// What events call the application that was refused.
const NO_MATCH: &str = "The data provided for enrollment does not match any existing user in the registry";
const NOT_UNSET: &str = "User Attributes Not Unset";
const NO_APPROVAL: &str = "Error generating approval.";

impl Step for Lookup {
    fn id(&self) -> &'static str {
        "lookup-and-update-user"
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(run(turn))
    }

    /// There is nothing to answer: whoever loads the page again sees it again.
    fn answer<'a>(&'a self, turn: &'a mut Turn, _: &'a Params) -> BoxFuture<'a, Result<Move>> {
        Box::pin(run(turn))
    }
}

async fn run(turn: &mut Turn) -> Result<Move> {
    if courier(turn).is_none() {
        return Err(Error::internal(
            "the setting messageCourierAttribute of lookup-and-update-user has an unknown value",
        ));
    }
    if let Some(late) = turn.note::<LateRejection>(note::LATE_REJECTION) {
        return reject_email_in_use(turn, late).await;
    }
    if let Some(outcome) = Outcome::remembered(turn) {
        return Ok(show(turn, &outcome));
    }
    let password = entered::password(turn)?.unwrap_or_else(|| Secret::new(""));
    let applicant = applicant(turn);
    let decision = match hand_in(turn, &password, &applicant).await {
        Ok(decision) => decision,
        Err(NoDecision::Trouble(trouble)) => return Ok(no_decision(turn, &trouble).await),
        Err(NoDecision::Error(error)) => return Err(error),
    };
    note_decision(turn, &decision);

    let voter = match &decision.user_id {
        Some(id) if decision.status == Status::Accepted => turn.web.store.get().await?.user(&turn.realm.id, id).await?,
        _ => None,
    };
    let mut outcome = Outcome::new(turn, &decision);
    if let Some(voter) = voter {
        return accept(turn, voter, &decision, password, outcome).await;
    }
    if outcome.status == Status::Accepted {
        tracing::error!(realm = turn.realm.name, "an accepted application names nobody who is there");
        outcome.status = Status::Rejected;
    }
    outcome.remember(turn);
    let event = event(turn, None);
    let event = if outcome.status == Status::Rejected { event.error(NO_MATCH) } else { event };
    turn.web.record(&turn.realm, event).await;
    Ok(tell(turn, &outcome).await)
}

enum NoDecision {
    Trouble(Trouble),
    Error(Error),
}

impl From<Error> for NoDecision {
    fn from(error: Error) -> Self {
        Self::Error(error)
    }
}

async fn hand_in(turn: &Turn, password: &Secret, applicant: &Map<String, Value>) -> Result<Decision, NoDecision> {
    let now = turn.web.clock.millis();
    // The platform keeps the hash, and gives it to the voter if people approve the application later.
    let (text, params) = (password.clone(), *turn.realm.settings.password_policy.params());
    let hash = turn.web.cpu.run(&turn.realm.id, move || PasswordHash::hash(text.expose(), &params)).await?;
    let factor = app_credential(turn, now)?.unwrap_or_else(|| NewCredential::message_codes(now));
    let credentials = [NewCredential::password(&hash, now), factor];
    let annotations = Rules::of(turn).annotations(&session(turn), identity_method(turn), &credentials)?;
    let application = Application { applicant, annotations: &annotations };
    PLATFORM.verify(&turn.web, &turn.realm, application).await.map_err(NoDecision::Trouble)
}

/// The app that the voter has set up in this enrollment. Its secret is sealed until here, as the password is.
fn app_credential(turn: &Turn, now: i64) -> Result<Option<NewCredential>> {
    use super::SecondFactor;
    let is_wanted = turn.note(note::SECOND_FACTOR) == Some(SecondFactor::AuthenticatorApp);
    let is_confirmed = typed(turn, note::APP_CONFIRMED).as_deref() == Some("true");
    let sealed = turn.note::<String>(note::APP_SECRET).filter(|_| is_wanted && is_confirmed);
    let Some(sealed) = sealed else { return Ok(None) };
    let secret = turn.web.vault.open(&format!("enrollment app {}", turn.realm.id), &sealed);
    let secret = secret.map_err(|error| Error::internal(error.to_string()))?;
    Ok((!secret.is_empty()).then(|| NewCredential::app(&secret, &turn.realm.settings.otp, now)))
}

/// The id under which events and the platform know this enrollment.
fn session(turn: &Turn) -> String {
    turn.event(EventKind::Register).details.get("code_id").cloned().unwrap_or_default()
}

/// An event about this enrollment, with what the voter has typed, but without contacts.
fn event(turn: &Turn, voter: Option<&UserRow>) -> Event {
    let mut event = turn.event(EventKind::Register);
    for attribute in &turn.realm.profile.attributes {
        if let Some(value) = typed(turn, &attribute.name).filter(|value| !is_contact(&attribute.name, value)) {
            event.set(&attribute.name, value);
        }
    }
    event.set("authenticator_class_name", "LookupAndUpdateUser");
    event.set("session_id", session(turn));
    match voter {
        Some(voter) => {
            event.set("user_profile_attributes", attributes_for_events(voter));
            event.set("username", &voter.username);
            event.set("register_method", "form");
            event.user(&voter.id)
        }
        None => match typed(turn, note::USER_ID) {
            Some(id) => event.user(id),
            None => event,
        },
    }
}

async fn no_decision(turn: &mut Turn, trouble: &Trouble) -> Move {
    tracing::error!(realm = turn.realm.name, %trouble, "an application gets no decision");
    let mut event = event(turn, None);
    if let Trouble::Refused(status, text) = trouble {
        event.set("status_code", status.to_string());
        event.set("message", text.as_deref().unwrap_or_default());
    }
    turn.web.record(&turn.realm, event.error(NO_APPROVAL)).await;
    failure(turn, "approvalGenerationError", &session(turn)).into()
}

fn note_decision(turn: &mut Turn, decision: &Decision) {
    match decision.application_id.as_deref().and_then(support_reference) {
        Some(reference) => turn.set_note(note::SUPPORT_REFERENCE, reference),
        None => turn.remove_note(note::SUPPORT_REFERENCE),
    }
    turn.set_note(note::FIELDS_MATCH, &decision.fields_match);
    let kind = decision.kind.as_deref().unwrap_or("null");
    turn.detail("verification_status", format!("{kind} {}", decision.status.as_str()));
    let json = |value: &Option<_>| value.as_ref().and_then(|value| serde_json::to_string(value).ok());
    let details = [
        ("mismatches", decision.mismatches.as_ref().map(Value::to_string)),
        ("fieldsMatched", json(&decision.fields_match)),
        ("attributesUnset", json(&decision.attributes_unset)),
    ];
    for (name, value) in details {
        if let Some(value) = value {
            turn.detail(name, value);
        }
    }
}

fn show(turn: &mut Turn, outcome: &Outcome) -> Move {
    outcome.page(turn).into()
}

/// The page for somebody who is not enrolled, or not yet. The same goes to where the voter reads messages.
async fn tell(turn: &mut Turn, outcome: &Outcome) -> Move {
    let page = outcome.page(turn);
    let is_sent = notice::undecided(turn, outcome).await;
    if is_sent { page.into() } else { failure(turn, "messageNotSent", &session(turn)).into() }
}

async fn accept(
    turn: &mut Turn,
    voter: UserRow,
    decision: &Decision,
    password: Secret,
    outcome: Outcome,
) -> Result<Move> {
    let rules = Rules::of(turn);
    let unset = names(Some(&rules.unset));
    if let Some(name) = already_set(&voter, &unset) {
        // The name is enough: the value may be a contact.
        let event = event(turn, Some(&voter)).error(format!("{NOT_UNSET}: {name}"));
        turn.web.record(&turn.realm, event).await;
        outcome.remember(turn);
        return Ok(failure(turn, "userShouldHaveUnsetAttributes", &session(turn)).into());
    }
    let changes = Changes::of(turn, &names(Some(&rules.update)), decision.fields_match.as_ref());
    let late = LateRejection { application: decision.application_id.clone(), user: voter.id.clone() };
    let conn = turn.web.store.get().await?;
    let is_taken = email_is_taken(&conn, &turn.realm, &voter.id, changes.email()).await?;
    drop(conn);
    if is_taken {
        return reject_email_in_use(turn, late).await;
    }
    let voter = match change(turn, &voter, &changes, password).await {
        // Somebody was faster than the look above.
        Err(Error::Taken("email")) => return reject_email_in_use(turn, late).await,
        changed => changed?,
    };
    outcome.remember(turn);
    let is_logged_in = has_setting(turn, "auto-login");
    if is_logged_in {
        turn.detail("auto_login", "true");
    }
    let event = event(turn, Some(&voter));
    turn.web.record(&turn.realm, event).await;
    if is_logged_in {
        turn.set_proven_user(voter);
        return Ok(Move::Pass);
    }
    // Nobody is logged in: the voter comes back with the password.
    let is_sent = notice::accepted(turn, &voter, decision.fields_match.as_ref()).await;
    Ok(if is_sent { show(turn, &outcome) } else { failure(turn, "messageNotSent", &session(turn)).into() })
}

/// Gives the voter what the application says, all at once.
async fn change(turn: &Turn, voter: &UserRow, changes: &Changes, password: Secret) -> Result<UserRow> {
    let now = turn.web.clock.now();
    let millis = turn.web.clock.millis();
    let factor = app_credential(turn, millis)?;
    let factor = factor.or_else(|| has_setting(turn, "auto-2fa").then(|| NewCredential::message_codes(millis)));
    let stored = factor.map(|factor| factor.to_row(&voter.id)).transpose()?;
    let new = |password: Option<Secret>| NewCredentials {
        password,
        stored: stored.iter().cloned().collect(),
        ..NewCredentials::default()
    };
    let update = |user: &mut UserRow| {
        changes.apply(user, now);
        persist(user, turn, consent(turn));
        Ok(())
    };
    let password = Some(password).filter(|password| !password.is_empty());
    let has_password = password.is_some();
    if has_password {
        match turn.web.update_user_with(&turn.realm, &voter.id, new(password), update).await {
            Err(Error::Password(_)) => {}
            changed => return Ok(changed?.1),
        }
    }
    // The enrollment counts all the same, and the voter chooses a password at the next login.
    let update = |user: &mut UserRow| {
        changes.apply(user, now);
        persist(user, turn, consent(turn));
        set_action(user, UPDATE_PASSWORD, true);
        Ok(())
    };
    Ok(turn.web.update_user_with(&turn.realm, &voter.id, new(None), update).await?.1)
}

fn has_setting(turn: &Turn, name: &str) -> bool {
    turn.setting(name).is_some_and(|value| value.eq_ignore_ascii_case("true"))
}

/// Takes an acceptance back, because another voter has the address. The platform writes that down first: as long as it has
/// not, the page can be loaded again to ask once more, and never says that the enrollment is done.
async fn reject_email_in_use(turn: &mut Turn, late: LateRejection) -> Result<Move> {
    turn.set_note(note::LATE_REJECTION, &late);
    let session = session(turn);
    let recorded = PLATFORM.reject_email_in_use(&turn.web, &turn.realm, &session, &late).await;
    let event = event(turn, None).user(&late.user);
    if recorded != Recorded::Yes {
        let event = event.detail("email_in_use_rejection", recorded.as_str()).error(EMAIL_IN_USE);
        turn.web.record(&turn.realm, event).await;
        let text = match recorded {
            Recorded::Refused => "emailInUseRejectionNotRecorded",
            _ => "approvalGenerationError",
        };
        return Ok(failure(turn, text, &session).into());
    }
    turn.remove_note(note::LATE_REJECTION);
    let outcome = Outcome::late_rejection();
    outcome.remember(turn);
    turn.web.record(&turn.realm, event.error(EMAIL_IN_USE)).await;
    Ok(tell(turn, &outcome).await)
}
