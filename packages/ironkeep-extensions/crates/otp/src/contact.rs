// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `message-channel-ra`: people choose another channel for their codes and notices. A code goes to the new contact, and the
//! account changes only when it comes back. The old contact hears of it then.
//!
//! Messenger is not among the choices yet: its code needs a link on the page.

use crate::{
    actions::{done, judge, send_to},
    challenge::Challenge,
    page::{CODE, Look, RESEND, code_page, over_page},
    send::{Target, mask},
    settings::{Courier, Settings},
    step::count_users,
};
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{Error, Result, event::EventKind, profile::By},
    ik_login::{Button, Choice, Field, FieldKind, Kind, Move, Page, Turn, Weight, extend::Action},
    ik_model::Map,
    ik_store::UserRow,
    ik_web::Params,
};
use sequent_common::names::{field, note};
use sequent_messaging::{
    Channel, Notice, NoticeTo, Offer, Ours, Post, Reason, Recipient, Source, VoterChannel, change,
    contacts::{Consent, consent_value, consent_version, persist},
    destination::{is_number, normalize_mail},
    post::record,
};
use serde::{Deserialize, Serialize};
use std::result::Result as Outcome;

/// Fields and buttons.
const CHANNEL: &str = "channel";
const CONTACT: &str = "contact";
const CHANGE: &str = "changeValue";
/// The longest address that a user can have.
const LONGEST: usize = 255;

pub(crate) struct ContactChange {
    alias: &'static str,
}

pub(crate) const CONTACT_CHANGE: ContactChange = ContactChange { alias: "message-channel-ra" };
/// The name in the first release. Realms still have it.
pub(crate) const OLD_CONTACT_CHANGE: ContactChange = ContactChange { alias: "messaging-app-otp-ra" };

/// What waits for its code. It is stored with the code, so nobody can change one without the other.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Wanted {
    channel: Channel,
    to: String,
    /// What the user has agreed to.
    consent: String,
}

impl Wanted {
    fn of(challenge: &Challenge) -> Option<Self> {
        let sent = challenge.sent.as_ref().filter(|sent| !sent.has_failed)?;
        serde_json::from_str(sent.contact.as_deref()?).ok()
    }

    fn target(&self) -> Target {
        VoterChannel::new(self.channel, self.to.as_str(), Source::Recorded).into()
    }

    /// As [`persist`] reads it.
    fn notes(&self) -> Map<String> {
        [
            (note::VERIFIED_CHANNEL, self.channel.name()),
            (note::VERIFIED_DESTINATION, &self.to),
            (note::VERIFIED_CONSENT, &self.consent),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .into()
    }
}

/// What is wrong with the form for a contact.
#[derive(Default)]
struct Wrong {
    contact: Option<String>,
    consent: Option<String>,
}

fn text(turn: &Turn, key: &str, args: &[&str]) -> String {
    turn.texts.get(key, args).into_owned()
}

fn error(turn: &Turn, part: &str) -> String {
    text(turn, &format!("resetAppOtp.auth.error.{part}"), &[])
}

fn label(turn: &Turn, channel: Channel) -> String {
    text(turn, channel.label_key(), &[])
}

/// The channels that the user can change to, or why there are none.
fn offered(turn: &Turn) -> Outcome<Vec<Channel>, Reason> {
    let user = turn.user().ok_or(Reason::NoContactChannel)?;
    let mut channels = change::for_user(&turn.realm, Post::of(turn).sender(), user)?;
    channels.retain(|channel| *channel != Channel::Messenger);
    if channels.is_empty() { Err(Reason::NotOfferedForCodes) } else { Ok(channels) }
}

/// A contact as it is stored, or the text about it.
fn read_contact(turn: &Turn, settings: &Settings, channel: Channel, typed: &str) -> Outcome<String, String> {
    let typed = if typed.len() > LONGEST { "" } else { typed.trim() };
    if !channel.has_number() {
        return normalize_mail(typed).ok_or_else(|| text(turn, "messaging.email.invalid", &[]));
    }
    if !is_number(typed) {
        return Err(text(turn, "messaging.number.invalid", &[]));
    }
    let is_known = settings.countries.is_empty() || settings.countries.iter().any(|code| typed.starts_with(code));
    if is_known { Ok(typed.to_owned()) } else { Err(error(turn, "invalidCountry")) }
}

fn choice_page(turn: &Turn, channels: &[Channel], wrong: Option<String>) -> Page {
    let organization = turn.realm.display_name();
    let option = |channel: &Channel| Choice { value: channel.name().to_owned(), label: label(turn, *channel) };
    let field = Field::new(CHANNEL, FieldKind::Radio, text(turn, "messaging.channelChoice.label", &[organization]));
    let help = text(turn, "messaging.channelChoice.help", &[organization]);
    let field = Field { options: channels.iter().map(option).collect(), ..field.help(Some(help)).error(wrong) };
    Page::new(Kind::Own("message-channel"), text(turn, "resetAppOtp.auth.enterContactTitle", &[]))
        .form(vec![field.required()], vec![Button::primary(text(turn, "doContinue", &[]))])
}

fn contact_page(turn: &Turn, channels: &[Channel], channel: Channel, typed: Option<&str>, wrong: Wrong) -> Page {
    let (organization, name) = (turn.realm.display_name(), label(turn, channel));
    let own_mail = turn.user().and_then(|user| user.email.as_deref()).filter(|_| channel == Channel::Email);
    let contact = if channel.has_number() {
        let label = text(turn, &format!("messaging.number.{}", channel.name()), &[]);
        let help = text(turn, "messaging.number.help", &[organization]);
        Field::new(CONTACT, FieldKind::Tel, label).help(Some(help)).autocomplete("tel")
    } else {
        let help = text(turn, "messaging.email.help", &[organization]);
        let label = text(turn, "messaging.email.label", &[]);
        Field::new(CONTACT, FieldKind::Email, label).help(Some(help)).autocomplete("email")
    };
    let contact = contact.value(typed.or(own_mail)).error(wrong.contact).autofocus().required().max_length(255);
    let consent =
        Field::checkbox(field::MESSAGE_CONSENT, text(turn, "messaging.consent", &[organization, &name]), false)
            .value(Some(consent_value(consent_version(&turn.realm), channel)))
            .error(wrong.consent)
            .required();
    let mut buttons = vec![Button::primary(text(turn, "resetAppOtp.auth.sendCodeButton", &[]))];
    if channels.len() > 1 {
        buttons.push(Button::new(Weight::Link, text(turn, "doBack", &[])).named(CHANGE, "true"));
    }
    Page::new(Kind::Own("message-channel"), text(turn, "resetAppOtp.auth.enterContactTitle", &[]))
        .form(vec![Field::hidden(CHANNEL, channel.name()), contact, consent], buttons)
}

fn entry_page(turn: &Turn, channels: &[Channel]) -> Page {
    match channels {
        [only] => contact_page(turn, channels, *only, None, Wrong::default()),
        _ => choice_page(turn, channels, None),
    }
}

impl ContactChange {
    /// The settings of the action itself: those of a login have nothing to do with it.
    fn settings(&self, turn: &Turn) -> Settings {
        let own = turn.realm.required_action(self.alias).and_then(|action| action.config.as_ref());
        let read = |name: &str| own?.get(name).map(String::as_str).filter(|value| !value.is_empty());
        Settings {
            courier: Courier::Chosen,
            is_deferred: false,
            is_link: false,
            test_code: None,
            ..Settings::read(read)
        }
    }

    fn code_page(&self, turn: &Turn, settings: &Settings, challenge: &Challenge, wrong: Option<String>) -> Page {
        let title = text(turn, "resetAppOtp.auth.enterOtpTitle", &[]);
        if challenge.is_over(settings) {
            return over_page(turn, title);
        }
        let mut words = Vec::new();
        if let Some(wanted) = Wanted::of(challenge) {
            let name = label(turn, wanted.channel);
            words.push(text(turn, "messageOtp.auth.sentTo", &[&name, &mask(&wanted.target())]));
            let offer = Offer::of(&turn.realm);
            if let Some(sender) = offer.as_ref().and_then(|offer| offer.sender(wanted.channel))
                && wanted.channel.is_app()
            {
                words.push(text(turn, "messageOtp.auth.openApp", &[&name, sender]));
            }
        }
        let back = Some((CHANGE, text(turn, "resetAppOtp.auth.changeContact", &[])));
        code_page(
            turn,
            settings,
            challenge,
            Look { title, text: words.join(" "), back, wrong, place: None, chat: None },
        )
    }

    /// The answer to the pages before the code.
    async fn enter(
        &self,
        turn: &Turn,
        settings: &Settings,
        challenge: &mut Challenge,
        channels: &[Channel],
        form: &Params,
    ) -> Result<Page> {
        if form.get(CHANGE) == Some("true") {
            return Ok(entry_page(turn, channels));
        }
        let chosen = form.get(CHANNEL).and_then(Channel::parse).filter(|channel| channels.contains(channel));
        let Some(channel) = chosen else {
            let wrong = text(turn, "messaging.channelChoice.required", &[]);
            return Ok(choice_page(turn, channels, Some(wrong)));
        };
        let Some(typed) = form.get(CONTACT) else {
            return Ok(contact_page(turn, channels, channel, None, Wrong::default()));
        };
        let refuse = |wrong| Ok(contact_page(turn, channels, channel, Some(typed), wrong));
        let refuse_contact = |wrong| refuse(Wrong { contact: Some(wrong), consent: None });
        let to = match read_contact(turn, settings, channel, typed) {
            Ok(to) => to,
            Err(wrong) => return refuse_contact(wrong),
        };
        let consent = consent_value(consent_version(&turn.realm), channel);
        if form.get(field::MESSAGE_CONSENT) != Some(consent.as_str()) {
            let wrong = text(turn, "messaging.consent.required", &[&label(turn, channel)]);
            return refuse(Wrong { contact: None, consent: Some(wrong) });
        }
        if challenge.wait(turn, settings) > 0 {
            return refuse_contact(error(turn, "resendTimer"));
        }
        let wanted = Wanted { channel, to, consent };
        if !self.send(turn, settings, challenge, &wanted).await? {
            return refuse_contact(error(turn, "sendError"));
        }
        Ok(self.code_page(turn, settings, challenge, None))
    }

    async fn send(&self, turn: &Turn, settings: &Settings, challenge: &mut Challenge, wanted: &Wanted) -> Result<bool> {
        let contact = serde_json::to_string(wanted).map_err(|error| Error::internal(error.to_string()))?;
        send_to(turn, settings, challenge, vec![wanted.target()], Some(contact)).await
    }

    /// Whether so many others have this contact as there may be. An address is somebody's alone, unless the realm says
    /// something else.
    async fn is_in_use(&self, turn: &Turn, settings: &Settings, wanted: &Wanted) -> Result<bool> {
        let is_unique = wanted.channel == Channel::Email && !turn.realm.settings.login.duplicate_emails;
        let Some(most) = (if is_unique { Some(1) } else { settings.reuse }) else { return Ok(false) };
        Ok(count_users(turn, settings, &wanted.target(), turn.user()).await? >= most)
    }

    /// Writes the new channel into the account. False if somebody else has the address.
    async fn take_over(&self, turn: &mut Turn, known: &UserRow, wanted: &Wanted) -> Result<bool> {
        let (notes, is_mail) = (wanted.notes(), wanted.channel == Channel::Email);
        let consent = Consent {
            organization: turn.realm.display_name(),
            version: consent_version(&turn.realm),
            now: turn.web.clock.millis(),
        };
        let change = |user: &mut UserRow| {
            persist(user, &notes, consent);
            if is_mail {
                (user.email, user.email_verified) = (Some(wanted.to.clone()), true);
            } else {
                // The address has nothing to do with it.
                user.email_verified = known.email_verified && user.email == known.email;
            }
            Ok(())
        };
        // The code has shown whose the contact is, so it is written like what a mapper brings.
        let user = match turn.web.update_user(&turn.realm, By::Mapper, &known.id, change).await {
            Ok((_, user)) => user,
            Err(Error::Taken(_)) => return Ok(false),
            Err(error) => return Err(error),
        };
        // The rules of the profile leave out what breaks them. Then the action is not done.
        if VoterChannel::of(&user).is_none_or(|now| (now.channel, &now.destination) != (wanted.channel, &wanted.to)) {
            return Err(Error::invalid("the profile of the realm refuses the contact"));
        }
        turn.set_user(user);
        Ok(true)
    }

    /// Tells the old contact, so whoever lost an account that way hears of it. The change stays even if nobody can.
    async fn tell_old_contact(&self, turn: &Turn, known: &UserRow, wanted: &Wanted) {
        let Some(old) = VoterChannel::of(known) else { return };
        if (old.channel, &old.destination) == (wanted.channel, &wanted.to) {
            return;
        }
        let post = Post::of(turn);
        let notice = Notice::contact_changed(&turn.texts, turn.realm.display_name(), wanted.channel);
        let ours = Ours { courier: Courier::Chosen, email: known.email.clone(), number: None };
        let to = NoticeTo::of_user(Some(known));
        match post.send_notice(&to, ours, &notice, Some(Recipient::PreviousChannel)).await {
            Ok(outcome) if outcome.is_on_its_way() => {
                record(turn, EventKind::CustomRequiredAction, &outcome.sent).await;
            }
            Ok(outcome) => {
                let why = outcome.failure();
                tracing::warn!(action = self.alias, channel = %old.channel, why, "the old contact was not told");
            }
            Err(why) => {
                tracing::warn!(action = self.alias, channel = %old.channel, %why, "the old contact was not told")
            }
        }
    }

    /// The channels, unless the action cannot be done. Then the event says why.
    fn open(&self, turn: &mut Turn) -> Option<Vec<Channel>> {
        match offered(turn) {
            Ok(channels) => Some(channels),
            Err(reason) => {
                tracing::info!(action = self.alias, login = turn.id(), %reason, "nobody can change a channel here");
                turn.detail("reason", reason.to_string());
                None
            }
        }
    }
}

impl Action for ContactChange {
    fn alias(&self) -> &'static str {
        self.alias
    }

    fn changes_proofs<'a>(&'a self, _: &'a Turn) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async { Ok(true) })
    }

    fn start<'a>(&'a self, turn: &'a mut Turn, _: Option<&'a str>) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let Some(channels) = self.open(turn) else { return Ok(Move::Skip) };
            let settings = self.settings(turn);
            let challenge = Challenge::find(turn, self.alias).await?;
            if challenge.is_over(&settings) || Wanted::of(&challenge).is_some() {
                return Ok(self.code_page(turn, &settings, &challenge, None).into());
            }
            Ok(entry_page(turn, &channels).into())
        })
    }

    fn answer<'a>(&'a self, turn: &'a mut Turn, _: Option<&'a str>, form: &'a Params) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let Some(channels) = self.open(turn) else { return Ok(Move::Skip) };
            let Some(user) = turn.user().cloned() else { return Ok(Move::Skip) };
            let settings = self.settings(turn);
            let mut challenge = Challenge::find(turn, self.alias).await?;
            if challenge.is_over(&settings) {
                return Ok(self.code_page(turn, &settings, &challenge, None).into());
            }
            let Some(wanted) = Wanted::of(&challenge) else {
                return Ok(self.enter(turn, &settings, &mut challenge, &channels, form).await?.into());
            };
            let is_pressed = |name: &str| form.get(name) == Some("true");
            // What is offered may have changed since.
            if is_pressed(CHANGE) || !channels.contains(&wanted.channel) {
                challenge.forget_contact(turn).await?;
                return Ok(entry_page(turn, &channels).into());
            }
            if is_pressed(RESEND) {
                let wrong = if challenge.wait(turn, &settings) > 0 {
                    Some("resendTimer")
                } else {
                    let is_sent = self.send(turn, &settings, &mut challenge, &wanted).await?;
                    (!is_sent).then_some("sendError")
                };
                let wrong = wrong.map(|part| error(turn, part));
                return Ok(self.code_page(turn, &settings, &challenge, wrong).into());
            }
            let typed = form.get(CODE).unwrap_or_default();
            let wrong = match judge(turn, &settings, &mut challenge, typed).await? {
                Err("") => text(turn, "messageOtp.auth.noCode", &[]),
                Err(part) => error(turn, part),
                Ok(()) if self.is_in_use(turn, &settings, &wanted).await? => error(turn, "maxReceiverReuse"),
                Ok(()) if self.take_over(turn, &user, &wanted).await? => {
                    self.tell_old_contact(turn, &user, &wanted).await;
                    return done(turn, self.alias).await;
                }
                Ok(()) => error(turn, "maxReceiverReuse"),
            };
            Ok(self.code_page(turn, &settings, &challenge, Some(wrong)).into())
        })
    }
}
