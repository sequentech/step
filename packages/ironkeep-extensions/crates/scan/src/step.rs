// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The step of a login in which people show their identity document and their face.
//!
//! The camera opens the pages of the scanner, first for the document and then for the face, and then takes a photo of the
//! person with the document if the realm wants one. We compare the faces, check that the document is a real one, apply the
//! rules of the realm to what was read, and note it in the login. People look at it once more before they go on.

use crate::{
    BadSettings, camera,
    names::{self, Name, Reader},
    pages::{self, Capture, Tries},
    reading::Reading,
    report::{self, Component, ENTERED, MISSING, Report, Trouble},
    rules::{self, Kept, MIDDLE_NAME},
    services::{Judgement, Likeness},
    sessions::{self, InjectionPolicy, Order, Outcome, Picture, Service, failures, holding, today},
    settings::{self, Services},
    text::folded,
};
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{Error, Result, event::EventKind},
    ik_crypto::random,
    ik_login::{Move, Turn, extend::Step},
    ik_web::Params,
};
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashSet},
    sync::{LazyLock, Mutex, PoisonError},
};

/// Notes of this step.
mod note {
    pub const CASE: &str = "scanovate-case-id";
    pub const LIVENESS: &str = "scanovate-liveness-token";
    pub const OCR: &str = "scanovate-ocr-token";
    pub const HOLDING: &str = "scanovate-holding-token";
    /// The attempt whose data people are looking at.
    pub const CONFIRMATION: &str = "scanovate-confirmation-case";
    /// Goes with every event of an attempt, and people can tell it to the support.
    pub const ATTEMPT: &str = "scanovate-diagnostic-attempt";
    pub const ENTERED: &str = "scanovate-diagnostic-entered";
}

/// Notes that other steps read.
mod shared {
    pub const MIDDLE_NAME_TIER: &str = "middleNameOcrTier";
    pub const MIDDLE_NAME_PRESENT: &str = "middleNameOcrPresent";
    pub const MIDDLE_NAME_SOURCE: &str = "middleNameSource";
    pub const IDENTITY_METHOD: &str = "identity-method";
    pub const EMAIL: &str = "email";
    pub const PHONE: &str = "sequent.read-only.mobile-number";
    pub const DOCUMENT_NUMBER: &str = "sequent.read-only.id-card-number";
}

/// What the status of somebody and the note about the method say after a scan that went well.
const VERIFIED: &str = "VERIFIED";
const USUAL_STATUS: &str = "sequent.read-only.id-card-number-validated";
const USUAL_DOCUMENT_TYPE: &str = "sequent.read-only.id-card-type";
const USUAL_MIDDLE_NAME: &str = "middleName";
const USUAL_ATTEMPTS: u32 = 3;
/// The error of the events about failures.
const FAILED: &str = "scanovate_verification_failed";

pub struct Scan;

impl Step for Scan {
    fn id(&self) -> &'static str {
        "scanovate-authenticator"
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async move {
            let status = setting(turn, settings::STATUS, USUAL_STATUS);
            let is_verified = turn.user().is_some_and(|user| {
                user.attributes.0.get(&status).and_then(|values| values.first()).is_some_and(|value| value == VERIFIED)
            });
            if is_verified {
                // That was in another login, and is no proof of who this is.
                turn.remove_note(shared::IDENTITY_METHOD);
                return Ok(Move::Pass);
            }
            Attempt::new(turn).await?.show_or_begin().await
        })
    }

    fn answer<'a>(&'a self, turn: &'a mut Turn, form: &'a Params) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async move {
            let mut attempt = Attempt::new(turn).await?;
            if form.get(pages::BACK) == Some("true") && attempt.turn.has_step_before() {
                // The answers can change there, and what was checked was checked against these.
                attempt.forget().await?;
                return Ok(Move::Back);
            }
            match form.get(pages::ACTION) {
                Some(pages::CAPTURE) => attempt.capture(form).await,
                Some(pages::CONFIRM) => attempt.confirm().await,
                Some(pages::RETRY) => {
                    let (case, device) = (attempt.note(note::CASE), camera::device(form));
                    tracing::info!(case = report::id(&case.unwrap_or_default()), device, "somebody starts over");
                    attempt.begin().await
                }
                // Such as when somebody loads the page again.
                _ => attempt.show_or_begin().await,
            }
        })
    }
}

/// Why an attempt ends. Whatever it is, nothing of it stays.
enum Stop {
    /// Something was not right with the person or the document. It counts as one of the tries. With the key of the text.
    Failed(String),
    /// Something that is not the fault of the person, so that it does not count. With whether to try again.
    Broken(&'static str, bool),
    /// The settings have a mistake, which no other try repairs.
    Settings(Component, BadSettings),
    Service(Trouble),
    Error(Error),
}

impl From<Error> for Stop {
    fn from(error: Error) -> Self {
        Self::Error(error)
    }
}

impl From<Trouble> for Stop {
    fn from(trouble: Trouble) -> Self {
        Self::Service(trouble)
    }
}

impl Stop {
    fn failed(key: &str) -> Self {
        Self::Failed(key.to_owned())
    }
}

/// One request of a login in this step.
struct Attempt<'a> {
    turn: &'a mut Turn,
    report: Report,
    /// How often this person has failed in this login.
    failures: u32,
}

fn setting(turn: &Turn, name: &str, usual: &str) -> String {
    turn.setting(name).unwrap_or(usual).to_owned()
}

impl<'a> Attempt<'a> {
    async fn new(turn: &'a mut Turn) -> Result<Self> {
        let failures = failures::count(&turn.web, &turn.realm.id, turn.id()).await?;
        let mut attempt = Self { turn, report: Report::default(), failures };
        attempt.describe();
        Ok(attempt)
    }

    fn note(&self, name: &str) -> Option<String> {
        self.turn.note(name)
    }

    /// The type of the document that somebody chose, if they were asked for it.
    fn document(&self) -> Option<String> {
        self.note(&setting(self.turn, settings::DOCUMENT_TYPE, USUAL_DOCUMENT_TYPE))
    }

    fn case(&self) -> String {
        self.note(note::CASE).unwrap_or_default()
    }

    fn tries(&self) -> Tries {
        let most = self.turn.setting(settings::MAX_ATTEMPTS).and_then(|most| most.trim().parse::<i32>().ok());
        let most = most.map_or(USUAL_ATTEMPTS, |most| u32::try_from(most).unwrap_or_default());
        Tries { left: most.saturating_sub(self.failures), most }
    }

    /// Old pages can be sent again, and each of them leads to a camera: so not only the start of an attempt asks this.
    fn must_have_tries(&self) -> Result<(), Stop> {
        if self.tries().left > 0 {
            return Ok(());
        }
        tracing::warn!("no more tries for a scan");
        Err(Stop::Broken(pages::NO_MORE, false))
    }

    /// What every event of this attempt says.
    fn describe(&mut self) {
        let id = match self.note(note::ATTEMPT).filter(|id| report::is_allowed("attempt_id", id)) {
            Some(id) => id,
            None => self.new_id(),
        };
        self.report.set("attempt_id", id);
        self.report.set("stage", "capture");
        self.remember_entered();
        for name in ENTERED {
            let value = self.note(&format!("{}.{name}", note::ENTERED)).filter(|value| report::is_allowed(name, value));
            self.report.set(name, value.unwrap_or_else(|| unknown(name).to_owned()));
        }
    }

    fn new_id(&mut self) -> String {
        let id = random::uuid();
        self.turn.set_note(note::ATTEMPT, &id);
        id
    }

    /// Takes down what somebody had typed, before the document says something else.
    fn remember_entered(&mut self) {
        if self.note(note::ENTERED).is_some() {
            return;
        }
        let presence = |name: &str| report::presence(self.note(name).as_deref()).to_owned();
        let type_of_document = setting(self.turn, settings::DOCUMENT_TYPE, USUAL_DOCUMENT_TYPE);
        let choice = |name: &str| report::choice(self.note(name).as_deref(), &self.offered(name)).to_owned();
        let values = [
            presence(shared::EMAIL),
            presence(shared::PHONE),
            presence(shared::DOCUMENT_NUMBER),
            choice(&type_of_document),
            choice("embassy"),
            choice("country"),
        ];
        for (name, value) in ENTERED.into_iter().zip(values) {
            self.turn.set_note(&format!("{}.{name}", note::ENTERED), value);
        }
        self.turn.set_note(note::ENTERED, "v1");
    }

    /// The choices that the realm offers for an attribute.
    fn offered(&self, name: &str) -> BTreeSet<String> {
        let attribute = self.turn.realm.profile.attribute(name);
        let checks = attribute.and_then(|attribute| attribute.rep.validations.as_ref());
        let options = checks.and_then(|checks| checks.get("options")?.get("options")?.as_array());
        options.into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
    }

    /// Shows the camera for the attempt that is there, or for a new one.
    async fn show_or_begin(&mut self) -> Result<Move> {
        if self.note(note::CASE).is_none() {
            return self.begin().await;
        }
        let shown = self.show().await;
        self.end(shown).await
    }

    async fn begin(&mut self) -> Result<Move> {
        if let Err(stop) = self.must_have_tries() {
            return self.end(Err(stop)).await;
        }
        self.forget().await?;
        self.new_id();
        self.report = Report::default();
        self.describe();
        let case = random::uuid();
        self.turn.set_note(note::CASE, &case);
        tracing::info!(case, "a scan begins");
        let shown = self.show().await;
        self.end(shown).await
    }

    fn services(&mut self) -> Result<Services, Stop> {
        self.report.set("stage", "configuration");
        let document = self.document();
        let services = Services::read(|name| self.turn.setting(name), document.as_deref());
        services.map_err(|(component, error)| Stop::Settings(component, error))
    }

    /// Shows the camera. Each time the page is loaded it gets new tokens, and the old ones end.
    async fn show(&mut self) -> Result<Move, Stop> {
        self.must_have_tries()?;
        let services = self.services()?;
        self.close_sessions().await?;
        let (case, document) = (self.case(), self.document());
        let language = services.language(self.turn.texts.locale()).map(str::to_owned);
        let language = language.as_deref().map(|language| ("translation_language", language));

        let order = Order {
            case: case.clone(),
            policy: InjectionPolicy::parse(self.turn.realm.attribute(InjectionPolicy::ATTRIBUTE)),
            wants_name: self.wants_name(document.as_deref()),
            document: document.clone(),
        };
        let secret = services.pages.secret.expose();
        let (web, realm) = (&self.turn.web, &self.turn.realm.id);
        let ocr_token = sessions::open(web, realm, Service::Ocr, order.clone(), secret).await?;
        let liveness_token = sessions::open(web, realm, Service::Liveness, order, secret).await?;
        let holding_token = match services.holding {
            Some(_) => Some(holding::open(web, realm).await?),
            None => None,
        };

        let address = |service: Service, token: &str| {
            let ocr_type = (service == Service::Ocr).then_some(("ocr_type", services.ocr_type.as_str()));
            let rest = [("case_id", case.as_str()), ("token", token)];
            let parameters: Vec<_> = ocr_type.into_iter().chain(language).chain(rest).collect();
            services.pages.address(service.path(), &parameters)
        };
        let capture = Capture {
            ocr: address(Service::Ocr, &ocr_token),
            liveness: address(Service::Liveness, &liveness_token),
            liveness_token,
            holding_token,
        };
        self.turn.set_note(note::OCR, &ocr_token);
        self.turn.set_note(note::LIVENESS, &capture.liveness_token);
        if let Some(token) = &capture.holding_token {
            self.turn.set_note(note::HOLDING, token);
        }
        Ok(pages::capture(self.turn, document.as_deref(), &services, &capture, self.tries()).into())
    }

    /// Whether the name on the photo is wanted, which can be read as soon as the scanner sends the photo.
    fn wants_name(&self, document: Option<&str>) -> bool {
        let rules = rules::rules_for(self.turn.setting(settings::STORE), document);
        Reader::from_env().is_some()
            && rules.is_ok_and(|rules| rules::printed_middle_name(&rules.unwrap_or_default()).is_some())
    }

    /// The camera says that it is done.
    async fn capture(&mut self, form: &Params) -> Result<Move> {
        if self.note(note::CASE).is_none() {
            tracing::warn!("a scan ends that never began");
            return self.begin().await;
        }
        let ocr_token = self.note(note::OCR).unwrap_or_default();
        let judged = self.judge(form, &ocr_token).await;
        names::discard(&ocr_token);
        self.end(judged).await
    }

    async fn judge(&mut self, form: &Params, ocr_token: &str) -> Result<Move, Stop> {
        self.report.set("case_id", self.case());
        self.must_have_tries()?;
        let services = self.services()?;

        self.report.set("stage", "ocr");
        let document = self.result(&services, Service::Ocr, note::OCR).await?;
        self.tell_document(&document);
        tracing::info!(case = report::id(&self.case()), camera = camera::describe(form), "a document was scanned");
        let (true, Some(portrait), Some(photo), Some(reading)) =
            (document.passed, document.face, document.document, document.reading)
        else {
            return Err(Stop::failed(pages::UNREADABLE));
        };
        self.check_document(&services, &photo).await?;

        self.report.set("stage", "liveness");
        let person = self.result(&services, Service::Liveness, note::LIVENESS).await?;
        self.tell_person(&person);
        let (true, Some(face)) = (person.passed, person.face) else { return Err(Stop::failed(pages::NOT_ALIVE)) };

        self.report.set("stage", "face_document");
        self.compare(&services, &portrait, &face, "face_match_document").await?;
        if services.holding.is_some() {
            self.report.set("stage", "face_holding");
            let photo = self.holding_photo().await?;
            self.compare(&services, &photo, &face, "face_match_holding").await?;
        }
        self.apply_rules(reading, &photo, ocr_token).await
    }

    /// Takes what the scanner has found. The token is over then.
    async fn result(&mut self, services: &Services, service: Service, name: &str) -> Result<Outcome, Stop> {
        let outcome = match self.note(name) {
            Some(token) => sessions::outcome(&self.turn.web, service, &token, services.pages.wait).await?,
            None => None,
        };
        let Some(outcome) = outcome else {
            if service == Service::Liveness {
                self.report.set("liveness_status", report::UNKNOWN);
            }
            tracing::error!(service = service.path(), case = report::id(&self.case()), "the scanner sends no result");
            return Err(Stop::Broken(pages::INTERNAL, true));
        };
        self.turn.remove_note(name);
        Ok(outcome)
    }

    fn tell_document(&mut self, document: &Outcome) {
        let status = report::status(&document.status);
        for (side, result) in &document.sides {
            self.report.set(&format!("ocr_{side}_status"), status);
            self.report.set(&format!("ocr_{side}_result"), report::status(result));
        }
        if document.sides.is_empty() {
            self.report.set("ocr_front_status", status);
        }
    }

    fn tell_person(&mut self, person: &Outcome) {
        self.report.set("liveness_status", report::status(&person.status));
        self.report.set("liveness_passed", person.passed.to_string());
        if person.injection != "true" {
            let policy = InjectionPolicy::parse(self.turn.realm.attribute(InjectionPolicy::ATTRIBUTE));
            self.report.set("liveness_injection", &person.injection);
            self.report.set("liveness_injection_score", &person.injection_score);
            self.report.set("injection_policy", policy.as_str());
        }
    }

    /// Whether the photo shows a real document.
    async fn check_document(&mut self, services: &Services, photo: &Picture) -> Result<(), Stop> {
        self.report.set("stage", "document_liveness");
        let judgement = services.genuine.judge(&self.turn.web, photo).await?;
        tracing::info!(case = report::id(&self.case()), ?judgement, "a document was checked");
        match judgement {
            Judgement::Real(score) | Judgement::Fake(score) => {
                self.report.set("document_liveness", report::score(score));
            }
            Judgement::Unclear => {}
        }
        match judgement {
            Judgement::Real(_) => Ok(()),
            Judgement::Fake(_) => Err(Stop::failed(pages::FAKE)),
            Judgement::Unclear => Err(Stop::failed(pages::UNREADABLE)),
        }
    }

    async fn holding_photo(&mut self) -> Result<Picture, Stop> {
        let photo = match self.note(note::HOLDING) {
            Some(token) => holding::take(&self.turn.web, &token).await?,
            None => None,
        };
        self.turn.remove_note(note::HOLDING);
        photo.ok_or(Stop::Broken(pages::NO_PHOTO, true))
    }

    /// Whether a photo shows the person who was in front of the camera.
    async fn compare(
        &mut self,
        services: &Services,
        photo: &Picture,
        face: &Picture,
        name: &'static str,
    ) -> Result<(), Stop> {
        // Next to somebody who holds their document there is the portrait in it.
        let may_have_more = name == "face_match_holding";
        let likeness = services.faces.compare(&self.turn.web, photo, face, may_have_more).await?;
        tracing::info!(case = report::id(&self.case()), comparison = name, ?likeness, "two faces were compared");
        match likeness {
            Likeness::Same(score) | Likeness::Other(score) => self.report.set(name, report::score(score)),
            Likeness::NoFace => {}
        }
        match likeness {
            Likeness::Same(_) => Ok(()),
            Likeness::Other(_) => Err(Stop::failed(pages::OTHER_FACE)),
            Likeness::NoFace => Err(Stop::failed(pages::NO_FACE)),
        }
    }

    /// Checks what was read, and notes what the realm wants of it.
    async fn apply_rules(&mut self, mut reading: Reading, photo: &Picture, ocr_token: &str) -> Result<Move, Stop> {
        let (case, document) = (self.case(), self.document());
        let document = document.as_deref();
        self.tell_reading(&reading);
        tracing::info!(case = report::id(&case), fields = reading.summary(), "a document was read");
        self.report.set("stage", "validation");

        let in_checks = |error| Stop::Settings(Component::ValidationRules, error);
        let checks = rules::rules_for(self.turn.setting(settings::VALIDATE), document).map_err(in_checks)?;
        let checks = checks.ok_or_else(|| in_checks(BadSettings::new("no rules check this type of document")))?;
        let message = rules::check(&reading, &checks, |name| self.note(name), today(&self.turn.web));
        if let Some(message) = message.map_err(in_checks)? {
            return Err(Stop::Failed(message));
        }

        let in_store = |error| Stop::Settings(Component::StorageRules, error);
        let store = rules::rules_for(self.turn.setting(settings::STORE), document).map_err(in_store)?;
        let is_missing = store.is_none();
        let store = store.unwrap_or_default();
        let middle_name = match rules::printed_middle_name(&store) {
            Some(attribute) => Some(self.middle_name(attribute, &reading, photo, document, ocr_token).await),
            None => {
                if !is_missing {
                    warn_once(&self.turn.realm.name, document);
                }
                None
            }
        };
        if let Some(name) = middle_name.as_ref().and_then(|name| name.value.as_deref()) {
            reading = reading.with_printed(MIDDLE_NAME, name);
        }
        let kept = rules::keep(&reading, &store).map_err(in_store)?;

        // Other cameras of this login may have used up the tries while this one was judged.
        self.failures = failures::count(&self.turn.web, &self.turn.realm.id, self.turn.id()).await?;
        self.must_have_tries()?;
        self.turn.remove_note(note::CASE);
        for row in &kept {
            self.turn.set_note(&row.name, &row.value);
        }
        self.turn.set_note(&setting(self.turn, settings::STATUS, USUAL_STATUS), VERIFIED);
        if let Some(name) = &middle_name {
            self.turn.set_note(shared::MIDDLE_NAME_TIER, name.tier);
            self.turn.set_note(shared::MIDDLE_NAME_PRESENT, name.presence);
            self.turn.set_note(shared::MIDDLE_NAME_SOURCE, name.source());
        }
        if kept.is_empty() {
            return Ok(self.succeed().await?);
        }
        self.turn.set_note(note::CONFIRMATION, &case);
        let attribute = middle_name.as_ref().map_or(USUAL_MIDDLE_NAME, |name| name.attribute.as_str());
        let rows = with_middle_name(kept, attribute, self.note(attribute));
        let none = middle_name.as_ref().filter(|name| name.presence == "false").map(|name| name.attribute.as_str());
        Ok(pages::confirmation(&self.turn.texts, document, &rows, none).into())
    }

    fn tell_reading(&mut self, reading: &Reading) {
        let report = &mut self.report;
        report.set("extracted_document_type", report::document(reading.raw_field("document_type")));
        report.set("extracted_issuing_country", report::country(reading.raw_field("issuing_country_code")));
        report.set("extracted_nationality", report::country(reading.raw_field("nationality_code")));
        let number = reading.raw_field("document_number").filter(|number| !number.is_null());
        let is_there = number.is_some_and(|number| number.as_str().is_none_or(|number| !number.trim().is_empty()));
        report.set("extracted_document_number_state", if is_there { "present_redacted" } else { MISSING });
        for name in report::CHECKS {
            report.set(&format!("check_{name}"), report::check(reading.check(name)));
        }
    }

    /// Reads the middle name on the photo. It is the last thing to do, when everything else is right.
    async fn middle_name(
        &mut self,
        attribute: &str,
        reading: &Reading,
        photo: &Picture,
        document: Option<&str>,
        ocr_token: &str,
    ) -> MiddleName {
        let found = names::read(&self.turn.web, ocr_token, photo, reading, document).await;
        found.log(report::id(&self.case()));
        found.tell(&mut self.report);
        let typed: Option<String> = self.note(attribute);
        let value = found.name.as_ref().map(|name| best_spelling(name, typed.as_deref()).to_owned());
        MiddleName { attribute: attribute.to_owned(), value, tier: found.tier().as_str(), presence: found.presence() }
    }

    async fn confirm(&mut self) -> Result<Move> {
        let status = setting(self.turn, settings::STATUS, USUAL_STATUS);
        if self.note(note::CONFIRMATION).is_none() || self.note(&status).as_deref() != Some(VERIFIED) {
            tracing::warn!("somebody confirms what was never read");
            return self.begin().await;
        }
        self.succeed().await
    }

    async fn succeed(&mut self) -> Result<Move> {
        failures::forget(&self.turn.web, &self.turn.realm.id, self.turn.id()).await?;
        self.turn.remove_note(note::CONFIRMATION);
        self.turn.set_note(shared::IDENTITY_METHOD, VERIFIED);
        let mut event = self.turn.event(self.kind_of_event()).detail("action", "ScanovateAuthenticator: user verified");
        self.report.all().for_each(|(name, value)| event.set(&name, value));
        self.turn.web.record(&self.turn.realm, event).await;
        Ok(Move::Pass)
    }

    fn kind_of_event(&self) -> EventKind {
        let is_new = self.turn.call.path.contains("/login-actions/registration");
        if is_new { EventKind::Register } else { EventKind::Login }
    }

    /// What follows. If the attempt has failed, somebody finds out why from the event, and the person from the page.
    async fn end(&mut self, result: Result<Move, Stop>) -> Result<Move> {
        let stop = match result {
            Ok(next) => return Ok(next),
            Err(stop) => stop,
        };
        let (key, can_retry) = match stop {
            Stop::Error(error) => return Err(error),
            Stop::Failed(key) => {
                self.failures = failures::add(&self.turn.web, &self.turn.realm.id, self.turn.id()).await?;
                self.report.set("failure_reason", report::reason(&key));
                if self.tries().left > 0 { (key, true) } else { (pages::NO_MORE.to_owned(), false) }
            }
            Stop::Broken(key, can_retry) => (key.to_owned(), can_retry),
            Stop::Settings(component, error) => {
                self.report.set("stage", "configuration");
                self.report.set("config_component", component.as_str());
                tracing::error!(component = component.as_str(), %error, "the settings of the scan are wrong");
                (pages::INTERNAL.to_owned(), false)
            }
            Stop::Service(trouble) => {
                self.report.set("service_error", trouble.as_str());
                if let Trouble::Http(status) = trouble {
                    self.report.set("http_status", status.to_string());
                }
                (pages::INTERNAL.to_owned(), true)
            }
        };
        if let Some(case) = self.note(note::CASE) {
            self.report.set("case_id", case);
        }
        self.report.set("error", report::reason(&key));
        if !self.report.has("failure_reason") {
            self.report.set("failure_reason", report::reason(&key));
        }
        self.report.set("can_retry", can_retry.to_string());
        self.report.set("failed_attempts", self.failures.min(9999).to_string());
        self.forget().await?;

        let mut event = self.turn.event(self.kind_of_event()).error(FAILED);
        self.report.allowed().for_each(|(name, value)| event.set(&name, value));
        self.turn.web.record(&self.turn.realm, event).await;
        if !self.turn.is_required() {
            // Another way of the flow may do.
            return Ok(Move::Skip);
        }
        let reference = self.note(note::ATTEMPT);
        Ok(pages::failure(self.turn, &key, can_retry, self.tries(), reference.as_deref()).into())
    }

    /// Forgets the tokens and everything that came with them.
    async fn close_sessions(&mut self) -> Result<()> {
        for (service, name) in [(Service::Ocr, note::OCR), (Service::Liveness, note::LIVENESS)] {
            if let Some(token) = self.note(name) {
                names::discard(&token);
                sessions::close(&self.turn.web, service, &token).await?;
                self.turn.remove_note(name);
            }
        }
        if let Some(token) = self.note(note::HOLDING) {
            holding::take(&self.turn.web, &token).await?;
            self.turn.remove_note(note::HOLDING);
        }
        Ok(())
    }

    /// Forgets the attempt. What somebody has proven with it counts no more.
    async fn forget(&mut self) -> Result<()> {
        self.close_sessions().await?;
        let status = setting(self.turn, settings::STATUS, USUAL_STATUS);
        for name in [
            note::CASE,
            note::CONFIRMATION,
            shared::MIDDLE_NAME_TIER,
            shared::MIDDLE_NAME_PRESENT,
            shared::MIDDLE_NAME_SOURCE,
            shared::IDENTITY_METHOD,
            &status,
        ] {
            self.turn.remove_note(name);
        }
        Ok(())
    }
}

/// What an event says when nobody took down what somebody had typed.
fn unknown(name: &str) -> &'static str {
    if name.ends_with("_state") { report::UNKNOWN } else { report::REDACTED }
}

struct MiddleName {
    attribute: String,
    /// None if nothing sure was read.
    value: Option<String>,
    tier: &'static str,
    presence: &'static str,
}

impl MiddleName {
    fn source(&self) -> &'static str {
        if self.value.is_some() { "ocr" } else { "voter_typed" }
    }
}

/// If somebody typed the same name, or that they have none, it stays the way they wrote it.
fn best_spelling<'a>(name: &'a Name, typed: Option<&'a str>) -> &'a str {
    typed.filter(|typed| folded(typed) == folded(&name.folded)).unwrap_or(&name.value)
}

/// The middle name stands behind the first name, even if nothing read it: approvals compare it by itself.
fn with_middle_name(mut rows: Vec<Kept>, attribute: &str, typed: Option<String>) -> Vec<Kept> {
    let find = |rows: &[Kept], name: &str| rows.iter().position(|row| row.name == name);
    let row = match find(&rows, attribute) {
        Some(place) => rows.remove(place),
        None => {
            let value = typed.filter(|typed| !folded(typed).is_empty()).unwrap_or_default();
            Kept { name: attribute.to_owned(), value, is_date: false }
        }
    };
    let place = find(&rows, "firstName").map(|place| place + 1).or_else(|| find(&rows, "lastName"));
    rows.insert(place.unwrap_or(rows.len()), row);
    rows
}

/// The reader of middle names runs, but no rule takes what it reads.
fn warn_once(realm: &str, document: Option<&str>) {
    static WARNED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);
    const MOST: usize = 1000;
    if Reader::from_env().is_none() {
        return;
    }
    let document = document.unwrap_or(rules::DEFAULT);
    let mut warned = WARNED.lock().unwrap_or_else(PoisonError::into_inner);
    if warned.len() < MOST && warned.insert(format!("{realm}/{document}")) {
        tracing::warn!(realm, document, "no rule keeps the middle name that could be read from the photo");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_keep_their_own_spelling() {
        let name = |value: &str, folded: &str| Name { value: value.to_owned(), folded: folded.to_owned() };
        for (read, typed, expected) in [
            (name("PEÑA", "PENA"), Some("Peña"), "Peña"),
            (name("PEÑA", "PENA"), Some("Pena"), "Pena"),
            (name("PEÑA", "PENA"), Some("Cruz"), "PEÑA"),
            (name("PEÑA", "PENA"), Some("n/a"), "PEÑA"),
            (name("PEÑA", "PENA"), None, "PEÑA"),
            (name("", ""), Some("N/A"), "N/A"),
            (name("", ""), Some("Cruz"), ""),
            (name("", ""), None, ""),
        ] {
            assert_eq!(best_spelling(&read, typed), expected, "{typed:?}");
        }
    }

    #[test]
    fn the_middle_name_stands_behind_the_first() {
        let row = |name: &str, value: &str| Kept { name: name.to_owned(), value: value.to_owned(), is_date: false };
        let names = |rows: Vec<Kept>, typed: Option<&str>| -> String {
            let rows = with_middle_name(rows, "middleName", typed.map(str::to_owned));
            rows.iter().map(|row| format!("{}={} ", row.name, row.value)).collect()
        };
        let (first, last, middle) = (row("firstName", "JUAN"), row("lastName", "DIAZ"), row("middleName", "CRUZ"));
        for (rows, typed, expected) in [
            (vec![first.clone(), last.clone()], Some("Cruz"), "firstName=JUAN middleName=Cruz lastName=DIAZ "),
            (vec![first.clone(), last.clone()], Some("n/a"), "firstName=JUAN middleName= lastName=DIAZ "),
            (vec![last.clone(), first, middle], Some("X"), "lastName=DIAZ firstName=JUAN middleName=CRUZ "),
            (vec![last], None, "middleName= lastName=DIAZ "),
            (vec![row("dateOfBirth", "1990-01-01")], None, "dateOfBirth=1990-01-01 middleName= "),
        ] {
            assert_eq!(names(rows, typed), expected);
        }
    }
}
