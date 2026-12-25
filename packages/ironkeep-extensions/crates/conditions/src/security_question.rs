// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The security question: the last characters of an attribute of the user, such as the number of their phone. It is a step
//! of a flow, `security-question-authenticator`, and a required action, `security-question-ra`, for those who have nothing
//! else besides their password yet. Both have the settings of the step.
//!
//! So few characters can be guessed. Wrong answers count like wrong codes, and lock the user as the realm says.

use crate::settings::{first_value, note, of_step};
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{
        Result,
        credential::OTP,
        lockout::{Factor, Verdict},
    },
    ik_crypto::digest,
    ik_login::{
        Button, Field, FieldKind, Kind, Move, Page, Turn,
        extend::{Action, Step},
    },
    ik_model::Map,
    ik_store::UserRow,
    ik_web::Params,
};

pub(crate) struct Question;
pub(crate) struct QuestionAction;

const STEP: &str = "security-question-authenticator";
const ACTION: &str = "security-question-ra";
/// The field with the answer.
const ANSWER: &str = "security-answer";
/// The note of a login that has had the question already.
const ASKED: &str = "already-executed-security-question";
const ERROR: &str = "invalid_user_credentials";

/// The second factors that make the question needless: their credentials, and the actions that set them up.
const CREDENTIALS: [&str; 2] = [OTP, "message-otp"];
const ACTIONS: [&str; 2] = ["CONFIGURE_TOTP", "message-otp-ra"];

/// What the answer is.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Rule {
    attribute: String,
    /// So many characters at the end of it. None if the setting is no number: then nothing is right.
    last: Option<usize>,
}

impl Rule {
    fn new(attribute: Option<&str>, last: Option<&str>) -> Self {
        let last = last.map_or(Some(4), |text| text.trim().parse().ok()).filter(|&last| last > 0);
        Self { attribute: attribute.unwrap_or("read-only.mobile-number").to_owned(), last }
    }

    fn of(settings: Option<&Map<String>>) -> Self {
        let text = |name| settings.and_then(|all| all.get(name)).map(String::as_str).filter(|text| !text.is_empty());
        Self::new(text("user-attribute"), text("num-last-chars"))
    }

    /// What the user has to answer. None if there is nothing to know, and so no right answer.
    fn answer(&self, user: &UserRow) -> Option<String> {
        ending(&first_value(user, &self.attribute)?, self.last?).map(str::to_owned)
    }
}

/// The last characters of a text that has at least so many.
fn ending(text: &str, last: usize) -> Option<&str> {
    let (at, _) = text.char_indices().rev().nth(last.checked_sub(1)?)?;
    text.get(at..)
}

/// Whether the user knows it. `None` from [`Rule::answer`] takes the same way as a wrong answer, and also counts.
async fn is_right(turn: &Turn, rule: &Rule, form: &Params) -> Result<bool> {
    let Some(user) = turn.user() else { return Ok(false) };
    let (right, given) = (rule.answer(user), form.get(ANSWER).unwrap_or_default());
    let check = async { Ok(right.is_some_and(|right| digest::ct_eq(right.as_bytes(), given.as_bytes()))) };
    let verdict = turn.web.attempt(&turn.realm, user, Factor::Second, turn.call.ip, check).await?;
    if verdict != Verdict::Right
        && let Some(error) = verdict.event_error(ERROR)
    {
        turn.wrong(error).await;
    }
    Ok(verdict.is_right())
}

/// Lets whoever knows the answer go on. One question is enough for a login, wherever it comes first.
async fn passed(turn: &mut Turn, rule: &Rule, form: &Params) -> Result<Move> {
    if !is_right(turn, rule, form).await? {
        return Ok(page(turn, true));
    }
    turn.set_note(ASKED, "true");
    Ok(Move::Pass)
}

fn page(turn: &Turn, is_wrong: bool) -> Move {
    let texts = &turn.texts;
    let error = is_wrong.then(|| texts.get("secretQuestionInvalid", &[]));
    let question = Field::new(ANSWER, FieldKind::Text, texts.get("securityQuestion.question", &[]));
    let question = question.autocomplete("off").required().autofocus().error(error);
    let title = texts.get("loginTitleHtml", &[turn.realm.display_name()]);
    let button = Button::primary(texts.get("doLogIn", &[])).named("login", "true");
    Page::new(Kind::Code, title).form(vec![question], vec![button]).into()
}

impl Step for Question {
    fn id(&self) -> &'static str {
        STEP
    }

    fn needs_user(&self) -> bool {
        true
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async { Ok(page(turn, false)) })
    }

    fn answer<'a>(&'a self, turn: &'a mut Turn, form: &'a Params) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let rule = Rule::new(turn.setting("user-attribute"), turn.setting("num-last-chars"));
            passed(turn, &rule, form).await
        })
    }
}

impl Action for QuestionAction {
    fn alias(&self) -> &'static str {
        ACTION
    }

    /// Nobody can ask for a question that they would have to answer.
    fn can_be_asked_for(&self) -> bool {
        false
    }

    fn is_due<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async {
            let Some(user) = turn.user() else { return Ok(false) };
            if note(turn, ASKED).is_some() || user.required_actions.iter().any(|name| ACTIONS.contains(&name.as_str()))
            {
                return Ok(false);
            }
            Ok(!turn.credentials().await?.iter().any(|row| CREDENTIALS.contains(&row.kind.as_str())))
        })
    }

    fn start<'a>(&'a self, turn: &'a mut Turn, _: Option<&'a str>) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async { Ok(page(turn, false)) })
    }

    fn answer<'a>(&'a self, turn: &'a mut Turn, _: Option<&'a str>, form: &'a Params) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let rule = Rule::of(of_step(&turn.realm, STEP));
            passed(turn, &rule, form).await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(number: Option<&str>) -> UserRow {
        let mut user = UserRow::default();
        if let Some(number) = number {
            user.attributes.0.insert("read-only.mobile-number".to_owned(), vec![number.to_owned()]);
        }
        user
    }

    #[test]
    fn the_answer_is_the_end_of_the_attribute() {
        for (number, last, answer) in [
            (Some("+34600123456"), None, Some("3456")),
            (Some("+34600123456"), Some("6"), Some("123456")),
            (Some("+34600123456"), Some(" 2 "), Some("56")),
            (Some("3456"), None, Some("3456")),
            // With less than that there is nothing to ask for, and nothing never is an answer.
            (Some("456"), None, None),
            (Some(""), None, None),
            (None, None, None),
            (Some("+34600123456"), Some("0"), None),
            (Some("+34600123456"), Some("-1"), None),
            (Some("+34600123456"), Some("four"), None),
            (Some("calle ñandú"), Some("5"), Some("ñandú")),
        ] {
            let rule = Rule::new(None, last);
            assert_eq!(rule.answer(&user(number)).as_deref(), answer, "{number:?} {last:?}");
        }
    }

    #[test]
    fn settings_of_the_step_have_defaults() {
        let usual = Rule { attribute: "read-only.mobile-number".to_owned(), last: Some(4) };
        assert_eq!(Rule::of(None), usual);
        let settings =
            |list: &[(&str, &str)]| list.iter().map(|&(a, b)| (a.to_owned(), b.to_owned())).collect::<Map<_>>();
        assert_eq!(Rule::of(Some(&settings(&[("user-attribute", ""), ("num-last-chars", "")]))), usual);
        let own = settings(&[("user-attribute", "birth"), ("num-last-chars", "2")]);
        assert_eq!(Rule::of(Some(&own)), Rule { attribute: "birth".to_owned(), last: Some(2) });
    }
}
