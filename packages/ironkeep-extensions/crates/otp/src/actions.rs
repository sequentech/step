// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Required actions with a code. `mobile-otp-ra` and `email-otp-ra` ask for a new number or address, and take it over once
//! the code that was sent there came back. `message-otp-ra` and `verify-email-otp-ra` send a code to what the user has.

use crate::{
    challenge::{Challenge, Guess, digits},
    credential,
    page::{CODE, Look, RESEND, code_page, over_page},
    send::{self, Channel, Proof, Target},
    settings::{Courier, Settings},
    step::{EXPIRED, INVALID, TOO_MANY, count_users, deliver},
};
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{Error, Result, event::EventKind, profile::By},
    ik_login::{Button, Field, FieldKind, Kind, Level, Move, Page, Turn, extend::Action},
    ik_store::UserRow,
    ik_web::Params,
};
use sequent_messaging::destination::normalize_number;

/// The field with the new number or address, and the button that leads back to it.
const CONTACT: &str = "contact";
const CHANGE: &str = "changeValue";
/// The longest address that a user can have.
const LONGEST: usize = 255;

/// Takes over a new contact.
pub(crate) struct NewContact {
    alias: &'static str,
    channel: Channel,
    /// Of its texts.
    prefix: &'static str,
}

pub(crate) const MOBILE: NewContact =
    NewContact { alias: "mobile-otp-ra", channel: Channel::Sms, prefix: "resetMobileOtp" };
pub(crate) const EMAIL: NewContact =
    NewContact { alias: "email-otp-ra", channel: Channel::Email, prefix: "resetEmailOtp" };

/// Confirms a contact that the user has.
pub(crate) struct OwnContact {
    alias: &'static str,
    courier: Courier,
}

pub(crate) const MESSAGE: OwnContact = OwnContact { alias: "message-otp-ra", courier: Courier::Both };
pub(crate) const VERIFY_EMAIL: OwnContact = OwnContact { alias: "verify-email-otp-ra", courier: Courier::Email };

/// Judges what somebody typed: the keys of the event and of the text, if it is not the code.
pub(crate) async fn judge(
    turn: &Turn,
    settings: &Settings,
    challenge: &mut Challenge,
    typed: &str,
) -> Result<std::result::Result<(), &'static str>> {
    if !challenge.count(turn, settings).await? {
        failed(turn, TOO_MANY).await;
        return Ok(Err(""));
    }
    let (error, text) = match challenge.check(turn, typed, None) {
        Guess::Right { .. } if challenge.close(turn, false).await? => return Ok(Ok(())),
        Guess::Expired => (EXPIRED, "codeExpired"),
        Guess::Missing => (INVALID, ""),
        Guess::Right { .. } | Guess::Wrong => (INVALID, "codeInvalid"),
    };
    failed(turn, if challenge.is_over(settings) { TOO_MANY } else { error }).await;
    Ok(Err(text))
}

async fn failed(turn: &Turn, error: &str) {
    turn.web.record(&turn.realm, turn.event(EventKind::CustomRequiredAction).error(error)).await;
}

/// Sends a code. False if nobody could.
pub(crate) async fn send_to(
    turn: &Turn,
    settings: &Settings,
    challenge: &mut Challenge,
    targets: Vec<Target>,
    contact: Option<String>,
) -> Result<bool> {
    let code = digits(settings.length);
    let known = (!targets.is_empty()).then_some(code.as_str());
    if !challenge.renew(turn, settings, contact, known).await? {
        return Ok(true);
    }
    let messages = send::messages(turn, settings, targets, &Proof::code(&code));
    let is_sent = deliver(&turn.web, &turn.realm, &messages, turn.event(EventKind::CustomRequiredAction)).await;
    if !is_sent {
        challenge.close(turn, true).await?;
    }
    Ok(is_sent)
}

/// A number or an address that could be one, as it is stored.
fn read_contact(channel: &Channel, typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.is_empty() || typed.len() > LONGEST || typed.chars().any(char::is_control) {
        return None;
    }
    if *channel == Channel::Email {
        let (name, domain) = typed.rsplit_once('@')?;
        let is_whole = !name.is_empty() && domain.contains('.') && !typed.contains(char::is_whitespace);
        return is_whole.then(|| typed.to_lowercase());
    }
    let is_number = typed.chars().all(|c| c.is_ascii_digit() || "+-() .".contains(c));
    (is_number && typed.chars().any(|c| c.is_ascii_digit())).then(|| normalize_number(typed))
}

impl NewContact {
    fn text(&self, turn: &Turn, part: &str) -> String {
        turn.texts.get(&format!("{}.auth.{part}", self.prefix), &[]).into_owned()
    }

    fn error(&self, turn: &Turn, part: &str) -> String {
        self.text(turn, &format!("error.{part}"))
    }

    fn target(&self, contact: &str) -> Target {
        Target { channel: self.channel.clone(), to: contact.to_owned() }
    }

    fn entry_page(&self, turn: &Turn, typed: Option<&str>, wrong: Option<String>) -> Page {
        let is_mail = self.channel == Channel::Email;
        let (kind, label, help, autocomplete) = match is_mail {
            true => (FieldKind::Email, "enterEmailLabel", "enterEmailHelp", "email"),
            false => (FieldKind::Tel, "enterMobileLabel", "enterMobileHelp", "tel"),
        };
        let field = Field::new(CONTACT, kind, self.text(turn, label)).help(Some(self.text(turn, help)));
        let field =
            field.value(typed.map(str::to_owned)).error(wrong).autocomplete(autocomplete).autofocus().required();
        Page::new(Kind::UpdateEmail, self.text(turn, "enterContactTitle"))
            .form(vec![field.max_length(255)], vec![Button::primary(self.text(turn, "sendCodeButton"))])
    }

    fn code_page(&self, turn: &Turn, settings: &Settings, challenge: &Challenge, wrong: Option<String>) -> Page {
        let title = self.text(turn, "enterOtpTitle");
        if challenge.is_over(settings) {
            return over_page(turn, title);
        }
        // In full: the user has typed it just now.
        let contact = challenge.sent.as_ref().and_then(|sent| sent.contact.as_deref()).unwrap_or_default();
        let text = turn.texts.get("messageOtp.auth.address", &[contact]).into_owned();
        let back = Some((CHANGE, self.text(turn, "changeContact")));
        code_page(turn, settings, challenge, Look { title, text, back, wrong, place: None, chat: None })
    }

    /// The page for the contact, or for its code if one is on the way.
    fn page(&self, turn: &Turn, settings: &Settings, challenge: &Challenge) -> Page {
        match pending(challenge) {
            None if !challenge.is_over(settings) => self.entry_page(turn, None, None),
            _ => self.code_page(turn, settings, challenge, None),
        }
    }

    async fn enter(&self, turn: &Turn, settings: &Settings, challenge: &mut Challenge, typed: &str) -> Result<Page> {
        let entry = |wrong| self.entry_page(turn, Some(typed), Some(self.error(turn, wrong)));
        let Some(contact) = read_contact(&self.channel, typed) else { return Ok(entry("invalidInput")) };
        let begins = |code: &String| contact.starts_with(code.as_str());
        if self.channel == Channel::Sms && !settings.countries.is_empty() && !settings.countries.iter().any(begins) {
            return Ok(entry("invalidCountry"));
        }
        if challenge.wait(turn, settings) > 0 {
            return Ok(entry("resendTimer"));
        }
        if !send_to(turn, settings, challenge, vec![self.target(&contact)], Some(contact.clone())).await? {
            return Ok(entry("sendError"));
        }
        Ok(self.code_page(turn, settings, challenge, None))
    }

    /// Whether so many others have this contact as there may be.
    async fn is_in_use(&self, turn: &Turn, settings: &Settings, contact: &str) -> Result<bool> {
        let Some(most) = settings.reuse else { return Ok(false) };
        Ok(count_users(turn, settings, &self.target(contact), turn.user()).await? >= most)
    }

    /// Writes the contact into the account. False if somebody else has it.
    ///
    /// The profile may not know the attribute, or not let anybody change it by hand. The code has shown whose the contact
    /// is, so it is written like what a mapper brings.
    async fn take_over(&self, turn: &mut Turn, settings: &Settings, known: &UserRow, contact: &str) -> Result<bool> {
        let is_mail = self.channel == Channel::Email;
        let change = |user: &mut UserRow| {
            if is_mail {
                (user.email, user.email_verified) = (Some(contact.to_owned()), true);
            } else {
                user.attributes.0.insert(settings.phone.clone(), vec![contact.to_owned()]);
                // The address has nothing to do with it.
                user.email_verified = known.email_verified && user.email == known.email;
            }
            Ok(())
        };
        let user = match turn.web.update_user(&turn.realm, By::Mapper, &known.id, change).await {
            Ok((_, user)) => user,
            Err(Error::Taken(_)) => return Ok(false),
            Err(error) => return Err(error),
        };
        // The rules of the profile leave out what breaks them. Then the action is not done.
        let has_it = match is_mail {
            true => user.email.as_deref() == Some(contact),
            false => user.attributes.0.get(&settings.phone).is_some_and(|own| own.as_slice() == [contact]),
        };
        if !has_it {
            return Err(Error::invalid("the profile of the realm refuses the contact"));
        }
        turn.set_user(user);
        Ok(true)
    }
}

/// The contact that waits for its code.
fn pending(challenge: &Challenge) -> Option<&String> {
    challenge.sent.as_ref().filter(|sent| !sent.has_failed)?.contact.as_ref()
}

/// Notes that the action was done.
pub(crate) async fn done(turn: &mut Turn, alias: &'static str) -> Result<Move> {
    credential::ensure(turn).await?;
    let event = turn.event(EventKind::CustomRequiredAction).detail("custom_required_action", alias);
    turn.web.record(&turn.realm, event).await;
    Ok(Move::Pass)
}

impl Action for NewContact {
    fn alias(&self) -> &'static str {
        self.alias
    }

    fn changes_proofs<'a>(&'a self, _: &'a Turn) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async { Ok(true) })
    }

    fn start<'a>(&'a self, turn: &'a mut Turn, _: Option<&'a str>) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let settings = Settings::of_realm(&turn.realm);
            let challenge = Challenge::find(turn, self.alias).await?;
            Ok(self.page(turn, &settings, &challenge).into())
        })
    }

    fn answer<'a>(&'a self, turn: &'a mut Turn, _: Option<&'a str>, form: &'a Params) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let Some(user) = turn.user().cloned() else { return Ok(Move::Skip) };
            let settings = Settings::of_realm(&turn.realm);
            let mut challenge = Challenge::find(turn, self.alias).await?;
            if challenge.is_over(&settings) {
                return Ok(self.page(turn, &settings, &challenge).into());
            }
            let Some(contact) = pending(&challenge).cloned() else {
                let typed = form.get(CONTACT).unwrap_or_default();
                return Ok(self.enter(turn, &settings, &mut challenge, typed).await?.into());
            };
            let is_pressed = |name: &str| form.get(name) == Some("true");
            if is_pressed(CHANGE) {
                challenge.forget_contact(turn).await?;
                return Ok(self.entry_page(turn, None, None).into());
            }
            if is_pressed(RESEND) {
                let wrong = if challenge.wait(turn, &settings) > 0 {
                    Some("resendTimer")
                } else {
                    let targets = vec![self.target(&contact)];
                    let is_sent = send_to(turn, &settings, &mut challenge, targets, Some(contact)).await?;
                    (!is_sent).then_some("sendError")
                };
                let wrong = wrong.map(|part| self.error(turn, part));
                return Ok(self.code_page(turn, &settings, &challenge, wrong).into());
            }
            let typed = form.get(CODE).unwrap_or_default();
            let wrong = match judge(turn, &settings, &mut challenge, typed).await? {
                Err("") => turn.texts.get("messageOtp.auth.noCode", &[]).into_owned(),
                Err(part) => self.error(turn, part),
                Ok(()) if self.is_in_use(turn, &settings, &contact).await? => self.error(turn, "maxReceiverReuse"),
                Ok(()) if self.take_over(turn, &settings, &user, &contact).await? => {
                    return done(turn, self.alias).await;
                }
                Ok(()) => self.error(turn, "maxReceiverReuse"),
            };
            Ok(self.code_page(turn, &settings, &challenge, Some(wrong)).into())
        })
    }
}

impl OwnContact {
    fn targets(&self, turn: &Turn) -> (Settings, Vec<Target>) {
        let settings = Settings { courier: self.courier, ..Settings::of_realm(&turn.realm) };
        let targets = turn.user().map(|user| match self.courier {
            // It is about the address, whatever channel the user has chosen.
            Courier::Email => send::contacts(Courier::Email, None, user.email.as_deref()),
            _ => send::targets(turn, &settings, user),
        });
        (settings, targets.unwrap_or_default())
    }

    fn page(&self, turn: &Turn, settings: &Settings, challenge: &Challenge, wrong: Option<String>) -> Page {
        let texts = &turn.texts;
        let title = texts.get("messageOtp.auth.title", &[]).into_owned();
        if challenge.is_over(settings) {
            return over_page(turn, title);
        }
        let has_failed = challenge.sent.as_ref().is_some_and(|sent| sent.has_failed);
        let contacts: Vec<_> = self.targets(turn).1.iter().map(send::mask).collect();
        let text = match has_failed {
            true => texts.get("messageOtp.delivery.failedCode", &[]).into_owned(),
            false => texts.get("messageOtp.auth.address", &[&contacts.join(", ")]).into_owned(),
        };
        code_page(turn, settings, challenge, Look { title, text, back: None, wrong, place: None, chat: None })
    }

    /// Sends a code to what the user has. The code counts for these contacts only, in case they change meanwhile.
    async fn send(&self, turn: &Turn, settings: &Settings, challenge: &mut Challenge, to: Vec<Target>) -> Result<()> {
        let contact = joined(&to);
        send_to(turn, settings, challenge, to, Some(contact)).await.map(drop)
    }
}

fn joined(targets: &[Target]) -> String {
    targets.iter().map(|target| target.to.as_str()).collect::<Vec<_>>().join("\n")
}

impl Action for OwnContact {
    fn alias(&self) -> &'static str {
        self.alias
    }

    fn is_due<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<bool>> {
        let is_due = self.courier == Courier::Email && turn.user().is_some_and(|user| !user.email_verified);
        Box::pin(async move { Ok(is_due) })
    }

    fn start<'a>(&'a self, turn: &'a mut Turn, _: Option<&'a str>) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let (settings, targets) = self.targets(turn);
            if targets.is_empty() {
                let texts = &turn.texts;
                let page = Page::new(Kind::Error, texts.get("messageOtp.auth.title", &[]));
                return Ok(page.message(Level::Error, texts.get("messageOtp.auth.noChannel", &[])).into());
            }
            let mut challenge = Challenge::find(turn, self.alias).await?;
            // To load the page again sends nothing.
            if challenge.sent.is_none() {
                self.send(turn, &settings, &mut challenge, targets).await?;
            }
            Ok(self.page(turn, &settings, &challenge, None).into())
        })
    }

    fn answer<'a>(&'a self, turn: &'a mut Turn, _: Option<&'a str>, form: &'a Params) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let Some(user) = turn.user().map(|user| user.id.clone()) else { return Ok(Move::Skip) };
            let (settings, targets) = self.targets(turn);
            let mut challenge = Challenge::find(turn, self.alias).await?;
            if targets.is_empty() || challenge.is_over(&settings) {
                return self.start(turn, None).await;
            }
            let sent_to = challenge.sent.as_ref().and_then(|sent| sent.contact.clone());
            if form.get(RESEND) == Some("true") {
                if challenge.wait(turn, &settings) == 0 {
                    self.send(turn, &settings, &mut challenge, targets).await?;
                }
                return Ok(self.page(turn, &settings, &challenge, None).into());
            }
            let typed = form.get(CODE).unwrap_or_default();
            let part = match judge(turn, &settings, &mut challenge, typed).await? {
                Ok(()) if sent_to.as_ref() != Some(&joined(&targets)) => "noCode",
                Ok(()) => {
                    if self.courier == Courier::Email {
                        // Only the address that the code went to.
                        let confirm = |user: &mut UserRow| {
                            user.email_verified |= user.email == sent_to;
                            Ok(())
                        };
                        let (_, user) = turn.web.update_user(&turn.realm, By::Mapper, &user, confirm).await?;
                        turn.set_user(user);
                        let event = turn.event(EventKind::CustomRequiredAction);
                        turn.web.record(&turn.realm, event.detail("custom_required_action", self.alias)).await;
                        return Ok(Move::Pass);
                    }
                    return done(turn, self.alias).await;
                }
                Err("") => "noCode",
                Err(part) => part,
            };
            let wrong = turn.texts.get(&format!("messageOtp.auth.{part}"), &[]).into_owned();
            Ok(self.page(turn, &settings, &challenge, Some(wrong)).into())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contacts_have_to_look_like_some() {
        for (channel, typed, contact) in [
            (Channel::Email, " Ada@X.test ", Some("ada@x.test")),
            (Channel::Email, "ada", None),
            (Channel::Email, "@x.test", None),
            (Channel::Email, "ada@x", None),
            (Channel::Email, "ada lovelace@x.test", None),
            (Channel::Sms, " +34600123456 ", Some("+34600123456")),
            (Channel::Sms, "+34 (600) 12.34-56", Some("+34600123456")),
            (Channel::Sms, "ada@x.test", None),
            (Channel::Sms, "+", None),
            (Channel::Sms, "  ", None),
            (Channel::Sms, "+34\n600", None),
        ] {
            assert_eq!(read_contact(&channel, typed).as_deref(), contact, "{channel:?} {typed:?}");
        }
        assert_eq!(read_contact(&Channel::Sms, &"1".repeat(256)), None);
    }
}
