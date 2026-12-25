// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The part of the form that finds the voter in the census and keeps what was typed. A later step makes the account, or
//! the changes to it, once the voter has proven more. With the mode `LOGIN` the form is a login instead: voters say who
//! they are with some attributes, and with their password.

use super::{
    channels::{self, Policy},
    consent::{self, Approved, Placement},
    entered,
    hints::Prefill,
};
use crate::census::{attributes_for_events, session};
use futures_util::future::BoxFuture;
use http::StatusCode;
use ironkeep::{
    ik_core::{Error, Result, event::EventKind, policy::Owner, user::NewUser},
    ik_crypto::Secret,
    ik_login::{
        Button, Choice, Field, FieldKind, Move, Remarks, Turn,
        extend::{Part, Sheet},
        rel,
    },
    ik_store::{Match, Page, UserFilter, UserRow},
    ik_web::Params,
};
use sequent_common::names::note;
use sequent_messaging::{Channel, Offer, contacts::is_contact};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

#[derive(Debug)]
pub struct Deferred;

const PASSWORD: &str = "password";
const PASSWORD_AGAIN: &str = "password-confirm";
const AGAIN: &str = "-confirm";
const VERIFIED: &str = "VERIFIED";
/// Whoever reads the events takes these details as words of other steps.
const RESERVED_DETAILS: [&str; 5] = ["type", "msgBody", "voter_cert_subject_dn", "ca_cert_issuer_cn", "deny-type"];
/// The profile of some realms has the terms in this attribute.
const TERMS: &str = "termsOfService";

/// What the form is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// As before there were modes: it does not ask for the password twice.
    Unset,
    Registration,
    Login,
}

impl Mode {
    fn parse(setting: Option<&str>) -> Self {
        match setting {
            None => Self::Unset,
            Some("LOGIN") => Self::Login,
            Some(_) => Self::Registration,
        }
    }
}

#[derive(Debug)]
struct Settings {
    mode: Mode,
    needs_password: bool,
    /// Which attribute says that a voter is verified.
    status: String,
    /// What finds the voter.
    search: Vec<String>,
    /// What the voter must not have yet.
    unset: Vec<String>,
    /// What no two voters may share.
    unique: Vec<String>,
    /// The attribute with the second in which the password stops to count.
    expires: String,
    hidden: Vec<String>,
    /// The field with the post, which decides about the channels.
    post: Option<String>,
    channels: Policy,
    /// The client can say what is in the form at first.
    takes_hints: bool,
    /// The consent to messages stands before the button that sends the form.
    has_late_consent: bool,
}

impl Settings {
    fn of(turn: &Turn) -> Self {
        let list = |name: &str| split(turn.setting(name).unwrap_or_default());
        let or = |name: &str, usual: &str| turn.setting(name).unwrap_or(usual).to_owned();
        let mode = Mode::parse(turn.setting("form-mode"));
        let channels = Policy::parse(turn.setting("channel-choice-policy"));
        Self {
            mode,
            needs_password: turn.setting("password-required").is_none_or(|text| text.eq_ignore_ascii_case("true")),
            status: or("user-status", "sequent.read-only.id-card-number-validated"),
            search: list("search-attributes"),
            unset: list("unset-attributes"),
            unique: list("unique-attributes"),
            expires: or("password-expiration-user-attribute", "sequent.read-only.expirationDate"),
            hidden: split(&or("hidden-profile-attributes", "locale")),
            post: turn.setting("post-election-attribute").map(str::to_owned),
            // Who logs in has chosen before.
            channels: if mode == Mode::Login { Policy::Nothing } else { channels },
            takes_hints: turn.setting("prefill-parameters-policy") == Some("ACCEPT"),
            has_late_consent: mode == Mode::Registration
                && channels.asks()
                && turn.setting("messaging-consent-placement") == Some("BEFORE_SUBMIT"),
        }
    }

    fn is_login(&self) -> bool {
        self.mode == Mode::Login
    }

    /// Whether a login says no more than that it did not work.
    fn is_terse(&self, turn: &Turn) -> bool {
        self.is_login() && self.needs_password && turn.realm.attribute("credential-input-policy") == Some("structured")
    }

    fn post<'a>(&self, typed: &'a Params) -> Option<&'a str> {
        typed.get(self.post.as_deref()?)
    }

    /// What nobody can say about themselves in this form: what it hides, and that they are verified.
    fn not_asked(&self) -> Vec<&str> {
        self.hidden.iter().chain([&self.status]).map(String::as_str).collect()
    }

    fn hints(&self, turn: &Turn) -> Prefill {
        if self.takes_hints { Prefill::of(turn, &self.not_asked()) } else { Prefill::default() }
    }
}

/// Why an answer is not taken: the error for the event, and what people read.
#[derive(Debug, PartialEq, Eq)]
struct Problem {
    error: String,
    remarks: Remarks,
}

impl Problem {
    fn new(error: impl Into<String>, field: &str, text: impl Into<String>) -> Self {
        Self { error: error.into(), remarks: vec![(field.to_owned(), text.into())] }
    }
}

fn split(list: &str) -> Vec<String> {
    list.split(',').map(str::trim).filter(|name| !name.is_empty()).map(str::to_owned).collect()
}

impl Part for Deferred {
    fn id(&self) -> &'static str {
        "deferred-registration-user-creation"
    }

    fn takes_user(&self) -> bool {
        true
    }

    fn only_asks(&self) -> bool {
        true
    }

    /// Adds the password to the fields of the profile, and takes away what the realm hides. The page gets `formMode`, and
    /// if people choose a channel for codes:
    ///
    /// - `messagingChannels`: those of the post in the answer, in the order in which people see them.
    /// - `messagingSecondFactors`: `MESSAGE_CODE`, `AUTHENTICATOR_APP` (only together with mail).
    /// - `messagingPostAttribute`: the field with the post, and `messagingChannelsByPost`: the channels of each post.
    /// - `messagingConsentVersion`: the consent has the value `<version>:<channel>`.
    /// - `messagingAllChannels`: those that any post offers. `messagingOrganization`: who writes the messages.
    ///   `messagingPage`: the name of the page of Messenger.
    /// - `messagingConsentPlacement`: the approved words, if the consent stands before the button.
    ///
    /// All of that is for interfaces with a form of their own. The fields say the same: what belongs to a channel is there
    /// once somebody has chosen it.
    fn show<'a>(&'a self, turn: &'a mut Turn, sheet: &'a mut Sheet) -> BoxFuture<'a, Result<Option<Move>>> {
        Box::pin(async {
            let settings = Settings::of(turn);
            sheet.fields.retain(|field| !is_hidden(turn, &settings, &field.name));
            settings.hints(turn).fill_in(sheet);
            if !sheet.is_again {
                begin_again(turn, sheet);
                choose_usual(turn, sheet);
            }
            // The realm may have the part of Ironkeep that asks for a password, too.
            let has_password = sheet.fields.iter().any(|field| field.name == PASSWORD);
            if settings.needs_password && !has_password {
                add_password(turn, &settings, sheet);
            }
            if settings.is_login() {
                let realm = turn.realm.display_name();
                sheet.page.title = turn.texts.get("loginTitle", &[realm]).into_owned();
                sheet.page.links.retain(|link| link.rel != rel::LOGIN);
                if let Some(form) = &mut sheet.page.form {
                    form.buttons = vec![Button::primary(turn.texts.get("doLogIn", &[]))];
                }
            }
            if settings.channels.asks() {
                ask_for_channel(turn, &settings, sheet);
            }
            Ok(None)
        })
    }

    fn check<'a>(
        &'a self,
        turn: &'a mut Turn,
        typed: &'a Params,
        new: &'a mut NewUser,
        wrong: &'a mut Remarks,
    ) -> BoxFuture<'a, Result<Option<Move>>> {
        Box::pin(async {
            let settings = Settings::of(turn);
            // What an earlier answer has found is about the voter of that one.
            turn.remove_note(&settings.status);
            new.row.attributes.0.retain(|name, _| !is_hidden(turn, &settings, name));
            wrong.retain(|(name, _)| !is_hidden(turn, &settings, name));
            if let Some(problem) = judge(turn, &settings, typed, new, wrong).await? {
                if settings.is_login() {
                    // The password may have been right, but that is not enough.
                    turn.forget_user();
                }
                turn.blame(problem.error);
                *wrong = if settings.is_terse(turn) {
                    vec![(PASSWORD.to_owned(), turn.texts.get("structuredCredentialError", &[]).into_owned())]
                } else {
                    problem.remarks
                };
            }
            Ok(None)
        })
    }

    fn finish<'a>(&'a self, turn: &'a mut Turn, typed: &'a Params, _: NewUser) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let settings = Settings::of(turn);
            if !settings.is_login() && turn.user().is_some() {
                // Somebody went back in the browser, to a form that is not theirs any more.
                let (error, text) = ("different_user_authenticating", "expiredActionMessage");
                return Ok(turn.refuse(error, StatusCode::BAD_REQUEST, text, &[]));
            }
            let voter = find_voter(turn, &settings.search, typed).await?;
            let id = voter.as_ref().map(|voter| voter.id.as_str());
            entered::keep(turn, typed, id, settings.channels.asks(), &settings.not_asked());
            if settings.channels.asks() {
                keep_channels(turn, &settings, typed);
            }
            let event = turn.event(EventKind::Register).detail("register_method", "form");
            let details = describe(turn, &settings, typed, voter.as_ref());
            let event = details.iter().fold(event, |event, (name, value)| event.detail(name, value));
            let event = match id {
                Some(id) => event.user(id),
                None => event,
            };
            turn.web.record(&turn.realm, event).await;
            Ok(Move::Pass)
        })
    }
}

/// Whether the form does not have a field of the profile: this part of the form, or the profile itself, says so.
fn is_hidden(turn: &Turn, settings: &Settings, name: &str) -> bool {
    settings.hidden.iter().any(|hidden| hidden == name)
        || turn.realm.profile.attribute(name).is_some_and(|attribute| {
            let annotations = attribute.rep.annotations.as_ref();
            annotations.and_then(|all| all.get("hidden")).and_then(|value| value.as_str()) == Some("true")
        })
}

/// Somebody who comes back from a later step finds what they have typed, besides the password.
fn begin_again(turn: &Turn, sheet: &mut Sheet) {
    let entered = entered::fields(turn);
    for field in sheet.fields.iter_mut().filter(|field| !field.readonly) {
        match entered.get(field.name.as_ref()) {
            Some(value) if field.kind == FieldKind::List => {
                field.values = value.split(entered::BETWEEN).map(str::to_owned).collect();
            }
            Some(value) => field.value = Some(value.clone()),
            None => {}
        }
    }
}

/// Fields that are still empty begin with what the profile has in their annotation `default`: a text, or several.
fn choose_usual(turn: &Turn, sheet: &mut Sheet) {
    let is_empty = |field: &&mut Field| {
        !field.readonly && field.values.is_empty() && field.value.as_ref().is_none_or(String::is_empty)
    };
    for field in sheet.fields.iter_mut().filter(is_empty) {
        let attribute = turn.realm.profile.attribute(&field.name);
        let annotations = attribute.and_then(|attribute| attribute.rep.annotations.as_ref());
        let Some(usual) = annotations.and_then(|all| all.get("default")) else { continue };
        let mut usual: Vec<String> = match usual {
            Value::Array(all) => all.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
            one => one.as_str().map(str::to_owned).into_iter().collect(),
        };
        if field.kind == FieldKind::List {
            field.values = usual;
        } else {
            field.value = usual.drain(..).next();
        }
    }
}

fn add_password(turn: &Turn, settings: &Settings, sheet: &mut Sheet) {
    let texts = &turn.texts;
    let (label, usage) = if settings.is_terse(turn) {
        ("structuredCredentialLabel", "current-password")
    } else if settings.is_login() {
        (PASSWORD, "current-password")
    } else {
        (PASSWORD, "new-password")
    };
    let mut password = Field::password(PASSWORD, texts.get(label, &[]), usage).required();
    if settings.is_terse(turn) {
        password.help = texts.optional("structuredCredentialHint", &[]).map(Into::into);
        password.pattern = turn.realm.attribute("credential-input-pattern").map(str::to_owned);
        password.placeholder = turn.realm.attribute("credential-input-placeholder").map(str::to_owned);
    }
    let mut added = vec![password];
    if settings.mode == Mode::Registration {
        added.push(Field::password(PASSWORD_AGAIN, texts.get("passwordConfirm", &[]), usage).required());
    }
    let place = place_of_password(turn, &sheet.fields);
    sheet.fields.splice(place..place, added);
}

/// Where the password goes: after the field that the profile names, or first if the realm wants that, or else after the
/// name and the address.
fn place_of_password(turn: &Turn, fields: &[Field]) -> usize {
    let is_named = |field: &Field| {
        let attribute = turn.realm.profile.attribute(&field.name);
        let annotations = attribute.and_then(|attribute| attribute.rep.annotations.as_ref());
        annotations.and_then(|all| all.get("showPasswordAfterThis")).and_then(|value| value.as_str()) == Some("true")
    };
    if let Some(place) = fields.iter().position(is_named) {
        return place + 1;
    }
    if turn.realm.attribute("credential-field-position") == Some("FIRST") {
        return 0;
    }
    fields.iter().rposition(|field| ["username", "email"].contains(&field.name.as_ref())).map_or(0, |place| place + 1)
}

fn ask_for_channel(turn: &Turn, settings: &Settings, sheet: &mut Sheet) {
    let realm = &turn.realm;
    let list = |channels: &[Channel]| -> Vec<&str> { channels.iter().map(|channel| channel.name()).collect() };
    let post = sheet.typed.as_ref().and_then(|typed| settings.post(typed));
    let offered = channels::offered(realm, post);
    let posts = settings.post.as_deref().map(|name| posts(turn, name)).unwrap_or_default();
    let by_post: Vec<_> = posts.into_iter().map(|post| (channels::offered(realm, Some(&post)), post)).collect();
    let is_anywhere = |channel: &Channel| by_post.iter().any(|(there, _)| there.contains(channel));
    let all: Vec<_> =
        Channel::ORDER.into_iter().filter(|channel| offered.contains(channel) || is_anywhere(channel)).collect();
    let offer = Offer::of(realm).filter(|_| all.contains(&Channel::Messenger));
    let page = offer.as_ref().and_then(Offer::messenger_page).map(|page| page.display_name());
    let approved = match placement(turn, settings) {
        Placement::BeforeSubmit(approved) => Some(approved),
        Placement::Inline | Placement::Missing => None,
    };
    let data = json!({
        "messagingChannels": list(&offered),
        "messagingAllChannels": list(&all),
        "messagingSecondFactors": settings.channels.factors(),
        "messagingChannelsByPost":
            by_post.iter().map(|(there, post)| (post.clone(), list(there).into())).collect::<Map<_, Value>>(),
        "messagingPostAttribute": settings.post,
        "messagingOrganization": realm.display_name(),
        "messagingConsentVersion": channels::consent_version(realm),
        "messagingConsentPlacement": approved,
        "messagingPage": page,
    });
    if let Value::Object(data) = data {
        sheet.data.extend(data.into_iter().filter(|(_, value)| !value.is_null()));
    }

    let mut fields = Vec::new();
    fields.push(channel_field(turn, sheet, &all));
    if all.contains(&Channel::Email) && settings.channels == Policy::CodesOrApp {
        fields.push(factor_field(turn, sheet));
    }
    fields.extend(all.iter().filter_map(|channel| number_field(turn, sheet, *channel)));
    let page = page.as_deref();
    fields.extend(all.iter().map(|channel| consent_field(turn, sheet, *channel, approved.as_ref(), page)));
    sheet.fields.extend(fields);
}

fn typed<'a>(sheet: &'a Sheet, name: &str) -> Option<&'a str> {
    sheet.typed.as_ref()?.get(name)
}

fn name_of(turn: &Turn, channel: Channel) -> String {
    turn.texts.get(channel.label_key(), &[]).into_owned()
}

/// Has the channels of all posts, because nobody knows yet which post it will be. The answer says if the post does not have
/// the one that somebody has chosen.
fn channel_field(turn: &Turn, sheet: &Sheet, all: &[Channel]) -> Field {
    let label = turn.texts.get("messaging.channelChoice.label", &[]);
    let mut field = Field::new(entered::CHANNEL, FieldKind::Radio, label).required();
    let choice = |channel: &Channel| Choice { value: channel.name().to_owned(), label: name_of(turn, *channel) };
    field.options = all.iter().map(choice).collect();
    let only = match all {
        [only] => Some(only.name()),
        _ => None,
    };
    field.value = typed(sheet, entered::CHANNEL).or(only).map(str::to_owned);
    field
}

/// Those who choose mail can have codes from an app instead, once their address is confirmed.
fn factor_field(turn: &Turn, sheet: &Sheet) -> Field {
    let texts = &turn.texts;
    let is_chosen = typed(sheet, entered::SECOND_FACTOR) == Some(channels::APP);
    let field = Field::checkbox(entered::SECOND_FACTOR, texts.get("authenticatorApp.option", &[]), is_chosen);
    let field = field.value(Some(channels::APP)).help(Some(texts.get("authenticatorApp.optionHelp", &[])));
    field.when(entered::CHANNEL, Channel::Email.name())
}

/// The number for a channel that has one of its own.
fn number_field(turn: &Turn, sheet: &Sheet, channel: Channel) -> Option<Field> {
    let (name, label) = match channel {
        Channel::Whatsapp => (entered::WHATSAPP, "messaging.number.WHATSAPP"),
        Channel::Viber => (entered::VIBER, "messaging.number.VIBER"),
        // The profile has these.
        Channel::Sms | Channel::Email | Channel::Messenger => return None,
    };
    let (texts, realm) = (&turn.texts, turn.realm.display_name());
    let field = Field::new(name, FieldKind::Tel, texts.get(label, &[])).required().autocomplete("tel");
    let field = field.value(typed(sheet, name)).help(Some(texts.get("messaging.number.help", &[realm])));
    Some(field.when(entered::CHANNEL, channel.name()))
}

/// The consent to messages of one channel. Its words name the channel and who writes, so each channel has its own, and
/// nobody has agreed to one by choosing it. It is the last thing before the button, where the approved notice belongs that
/// some realms have. `page` is the name of our page at Messenger.
fn consent_field(
    turn: &Turn,
    sheet: &Sheet,
    channel: Channel,
    approved: Option<&Approved>,
    page: Option<&str>,
) -> Field {
    let texts = &turn.texts;
    let value = channels::consent(channels::consent_version(&turn.realm), channel);
    let label = texts.get("messaging.consent", &[turn.realm.display_name(), &name_of(turn, channel)]).into_owned();
    let help = match channel {
        Channel::Email => approved.and_then(|all| all.notice(texts.locale(), &label)).map(str::to_owned),
        Channel::Messenger => page.map(|page| texts.get("messageOtp.messenger.connectHelp", &[page]).into_owned()),
        Channel::Sms | Channel::Whatsapp | Channel::Viber => None,
    };
    let is_given = sheet.typed.as_ref().is_some_and(|typed| typed.all(entered::CONSENT).any(|given| given == value));
    let field = Field::checkbox(entered::CONSENT, label, is_given).required().value(Some(value));
    field.help(help).when(entered::CHANNEL, channel.name())
}

/// Where the consent to messages stands.
fn placement(turn: &Turn, settings: &Settings) -> Placement {
    if !settings.has_late_consent {
        return Placement::Inline;
    }
    let (realm, locales) = (&turn.realm, &turn.realm.settings.locales);
    let others = locales.supported.iter().filter(|_| locales.enabled).map(String::as_str);
    let languages = [turn.texts.locale(), locales.default.as_str()].into_iter().chain(others);
    let approved = Approved::read(realm.attribute(consent::REALM_ATTRIBUTE), channels::consent_version(realm));
    let approved = approved.filter(|approved| approved.speaks(languages));
    Placement::before_submit(realm.profile.attribute(TERMS).is_some(), approved)
}

/// The posts that the profile allows.
fn posts(turn: &Turn, attribute: &str) -> Vec<String> {
    let attribute = turn.realm.profile.attribute(attribute);
    let rules = attribute.and_then(|attribute| attribute.rep.validations.as_ref()?.get("options"));
    let options = rules.and_then(|rule| rule.get("options")).and_then(Value::as_array).into_iter().flatten();
    options.filter_map(Value::as_str).filter(|post| !post.trim().is_empty()).map(str::to_owned).collect()
}

/// What events say about an answer: what the form had in it and what the census has about the voter, but neither passwords
/// nor how to reach anybody.
fn describe(turn: &Turn, settings: &Settings, typed: &Params, voter: Option<&UserRow>) -> BTreeMap<String, String> {
    let is_known = |name: &str| turn.realm.profile.attribute(name).is_some() && !is_hidden(turn, settings, name);
    let is_told = |(name, value): &(&str, &str)| {
        is_known(name) && !value.is_empty() && !RESERVED_DETAILS.contains(name) && !is_contact(name, value)
    };
    let mut details = BTreeMap::new();
    for (name, value) in typed.iter().filter(is_told) {
        let all: &mut String = details.entry(name.to_owned()).or_default();
        // Events have one text for each name.
        all.push_str(if all.is_empty() { "" } else { "::" });
        all.push_str(value);
    }
    details.extend(voter.map(|voter| ("user_attributes".to_owned(), attributes_for_events(voter))));
    details.insert("authenticator_class_name".to_owned(), "DeferredRegistrationUserCreation".to_owned());
    details
}

fn keep_channels(turn: &mut Turn, settings: &Settings, typed: &Params) {
    match channels::given_consent(typed, channels::consent_version(&turn.realm)) {
        Some(consent) => turn.set_note(note::VERIFIED_CONSENT, consent),
        None => turn.remove_note(note::VERIFIED_CONSENT),
    }
    let offered = channels::offered(&turn.realm, settings.post(typed));
    turn.set_note(entered::OFFERED, Channel::list(&offered));
}

/// Looks for the first thing that is wrong. `wrong` has what the profile says.
async fn judge(
    turn: &mut Turn,
    settings: &Settings,
    typed: &Params,
    new: &NewUser,
    wrong: &Remarks,
) -> Result<Option<Problem>> {
    if matches!(placement(turn, settings), Placement::Missing) {
        let text = turn.texts.get("unexpectedErrorHandlingRequestMessage", &[]).into_owned();
        return Ok(Some(Problem::new("invalid_registration", "", text)));
    }
    let changed = settings.hints(turn).changed(turn, typed);
    if !changed.is_empty() {
        return Ok(Some(Problem { error: "invalid_registration".to_owned(), remarks: changed }));
    }
    let mut found = None;
    let voter = find_voter(turn, &settings.search, typed).await?;
    for (name, value) in describe(turn, settings, typed, voter.as_ref()) {
        turn.blame_detail(&name, value);
    }
    if let Some(voter) = &voter {
        turn.blame_user(&voter.id);
    }
    if !wrong.is_empty() {
        if settings.is_login() && settings.needs_password {
            waste_time(turn).await?;
        }
        return Ok(Some(Problem { error: missing(typed, wrong), remarks: wrong.clone() }));
    }
    if !settings.search.is_empty() {
        let Some(voter) = voter else {
            if settings.is_login() && settings.needs_password {
                waste_time(turn).await?;
            }
            let text = turn.texts.get("userNotFound", &[&session(turn)]).into_owned();
            return Ok(Some(Problem::new("User not found", "", text)));
        };
        if settings.is_login()
            && settings.needs_password
            && let Some(problem) = log_in(turn, settings, &voter, typed).await?
        {
            return Ok(Some(problem));
        }
        if first(&voter, &settings.status).is_some_and(|value| value.eq_ignore_ascii_case(VERIFIED)) {
            // Later steps say that this is done already. Nobody is logged in by it.
            turn.set_note(&settings.status, VERIFIED);
            turn.forget_user();
            return Ok(None);
        }
        if let Some(problem) = census_differs(turn, settings, &voter, typed).await? {
            return Ok(Some(problem));
        }
        found = Some(voter);
    }
    let mut remarks = again_differs(turn, typed);
    let mut error = if remarks.is_empty() { None } else { Some("Invalid input".to_owned()) };
    if settings.needs_password
        && !settings.is_login()
        && let Some(problem) = judge_password(turn, settings, typed, new).await?
    {
        remarks.extend(problem.remarks);
        error = Some(problem.error);
    }
    if settings.channels.asks() {
        let offered = channels::offered(&turn.realm, settings.post(typed));
        let version = channels::consent_version(&turn.realm);
        let problems = channels::check(settings.channels, &offered, version, typed);
        let channel = typed.get(entered::CHANNEL).and_then(Channel::parse);
        let channel = channel.map(|channel| name_of(turn, channel)).unwrap_or_default();
        let text = |key: &str| turn.texts.get(key, &[&channel]).into_owned();
        remarks.extend(problems.into_iter().map(|(field, key)| (field.to_owned(), text(key))));
    }
    if remarks.is_empty() {
        if settings.is_login()
            && let Some(voter) = found
        {
            turn.set_user(voter);
        }
        return Ok(None);
    }
    Ok(Some(Problem { error: error.unwrap_or_else(|| "invalid_registration".to_owned()), remarks }))
}

/// The voter who has all these attributes, if there is exactly one, and if all were given.
async fn find_voter(turn: &Turn, names: &[String], typed: &Params) -> Result<Option<UserRow>> {
    if names.is_empty() {
        return Ok(None);
    }
    let mut filter = UserFilter { people: true, ..UserFilter::default() };
    for name in names {
        let Some(value) = typed.get(name).map(str::trim).filter(|value| !value.is_empty()) else { return Ok(None) };
        let exact = Some(Match::Exact(value.to_lowercase()));
        match name.as_str() {
            "username" => filter.username = exact,
            "email" => filter.email = exact,
            "firstName" => filter.first_name = exact,
            "lastName" => filter.last_name = exact,
            _ => filter.attributes.push((name.clone(), value.to_owned())),
        }
    }
    let conn = turn.web.store.get().await?;
    let found = conn.users(&turn.realm.id, &filter, Page::new(0, 2)).await?;
    Ok(<[UserRow; 1]>::try_from(found).ok().map(|[voter]| voter))
}

/// The error if the profile does not accept an answer: which fields are missing, if that is why.
fn missing(typed: &Params, wrong: &Remarks) -> String {
    let is_missing = |name: &str| typed.get(name).is_none_or(|value| value.trim().is_empty());
    let names: Vec<&str> = wrong.iter().map(|(name, _)| name.as_str()).filter(|name| is_missing(name)).collect();
    if names.is_empty() { "invalid_registration".to_owned() } else { format!("Missing Fields: {}", names.join(", ")) }
}

/// Takes as long as the comparison of a password, so that nobody learns from the time whether there is such a voter.
async fn waste_time(turn: &Turn) -> Result<()> {
    turn.web.compare_with_nobody(&turn.realm, &Secret::new("SlightlyLongerDummyPassword".to_owned())).await
}

/// Compares the password. Failures count for the voter, as with every other login.
async fn log_in(turn: &mut Turn, settings: &Settings, voter: &UserRow, typed: &Params) -> Result<Option<Problem>> {
    let say = |turn: &Turn, error: &str, key: &str| {
        Some(Problem::new(error, PASSWORD, turn.texts.get(key, &[]).into_owned()))
    };
    let Some(password) = typed.get(PASSWORD) else {
        waste_time(turn).await?;
        return Ok(say(turn, "Missing Fields", "missingPasswordMessage"));
    };
    let password = Secret::new(password.to_owned());
    if let Some(error) = turn.compare_password(Some(voter.clone()), &voter.username, &password).await? {
        // The error says why. People read the same in all cases.
        return Ok(say(turn, error, "invalidPasswordMessage"));
    }
    let end = first(voter, &settings.expires).and_then(|end| end.trim().parse::<i64>().ok());
    if end.is_some_and(|end| turn.web.clock.now() > end) {
        turn.forget_user();
        return Ok(say(turn, "expired_code", "invalidPasswordMessage"));
    }
    Ok(None)
}

/// Whether the voter has something already that only an enrollment gives, or shares something with another voter.
async fn census_differs(turn: &Turn, settings: &Settings, voter: &UserRow, typed: &Params) -> Result<Option<Problem>> {
    // The event names the attributes, never their values.
    let say = |error: &str, key: &str, name: &str| {
        let text = turn.texts.get(key, &[&session(turn)]).into_owned();
        Some(Problem::new(format!("{error}: {name}"), "", text))
    };
    let is_set = |name: &&String| first(voter, name).is_some_and(|value| !value.trim().is_empty());
    if let Some(name) = settings.unset.iter().find(is_set) {
        return Ok(say("User Attributes Not Unset", "userAttributesNotUnset", name));
    }
    for name in &settings.unique {
        let Some(value) = typed.get(name).map(str::trim).filter(|value| !value.is_empty()) else { continue };
        let filter = UserFilter { attributes: vec![(name.clone(), value.to_owned())], ..UserFilter::default() };
        if turn.web.store.get().await?.count_users(&turn.realm.id, &filter).await? > 1 {
            return Ok(say("User Attributes Not Unique", "userAttributesNotUnique", name));
        }
    }
    Ok(None)
}

/// Fields that were typed twice, such as `email-confirm`, and differ.
fn again_differs(turn: &Turn, typed: &Params) -> Remarks {
    let again = typed.iter().filter(|(name, _)| *name != PASSWORD_AGAIN);
    let again = again.filter_map(|(name, value)| Some((name, name.strip_suffix(AGAIN)?, value)));
    let differs = again.filter(|(_, name, value)| typed.given(name) != Some(*value));
    differs.map(|(name, ..)| (name.to_owned(), turn.texts.get("invalidConfirmationValue", &[]).into_owned())).collect()
}

async fn judge_password(turn: &Turn, settings: &Settings, typed: &Params, new: &NewUser) -> Result<Option<Problem>> {
    let say =
        |error: &str, field: &str, key: &str| Some(Problem::new(error, field, turn.texts.get(key, &[]).into_owned()));
    let Some(password) = typed.get(PASSWORD).filter(|password| !password.trim().is_empty()) else {
        return Ok(say("Missing Fields: password", PASSWORD, "missingPasswordMessage"));
    };
    if settings.mode == Mode::Registration && typed.get(PASSWORD_AGAIN) != Some(password) {
        return Ok(say("Passwords not matched", PASSWORD_AGAIN, "invalidPasswordConfirmMessage"));
    }
    let owner = Owner { username: &new.row.username, email: new.row.email.as_deref() };
    match turn.web.check_new_password(&turn.realm, &Secret::new(password.to_owned()), owner).await {
        Ok(()) => Ok(None),
        Err(Error::Password(violation)) => {
            let text = turn.texts.violation(&violation, &turn.texts.get(PASSWORD, &[]));
            Ok(Some(Problem::new(format!("Passwords not strong enough: {}", violation.key), PASSWORD, text)))
        }
        Err(error) => Err(error),
    }
}

fn first<'a>(voter: &'a UserRow, name: &str) -> Option<&'a str> {
    voter.attributes.0.get(name)?.first().map(String::as_str)
}
