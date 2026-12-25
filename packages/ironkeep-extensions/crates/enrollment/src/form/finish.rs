// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The last page of an enrollment. No login follows it: people get to know the rest by mail or in a message.
//!
//! Interfaces that do not know these kinds of pages show the title, the text and the link, so the text says everything.
//! The `data` has the same in parts.

use ironkeep::{
    ik_core::text::Texts,
    ik_login::{Href, Kind, Page, rel},
};
use serde_json::{Value, json};

/// The fields in which somebody differs from the census, with what they have typed. Nothing, if they left it empty.
pub type Differences<'a> = &'a [(String, Option<String>)];

/// An enrollment that officials have to look at.
#[derive(Clone, Copy, Debug, Default)]
pub struct UnderReview<'a> {
    /// The key of a text.
    pub reason: Option<&'a str>,
    pub differences: Differences<'a>,
    /// Until when there will be an answer, for people: see [`super::windows::reply_by_text`].
    pub reply_by: Option<&'a str>,
    /// Where the answer goes, if that is known.
    pub notice: Option<Notice<'a>>,
    /// By which support finds the enrollment, `XXXX-XXXX`. Anything else is not shown.
    pub reference: Option<&'a str>,
}

/// Where somebody hears from us.
#[derive(Clone, Copy, Debug)]
pub struct Notice<'a> {
    /// `EMAIL`, `SMS` ..
    pub channel: &'a str,
    /// Without most of it: whoever sees the page may be somebody else.
    pub address: Option<&'a str>,
}

/// The reason that means that nobody in the census was compared, so there are no differences to show.
const NO_VOTER: &str = "NO_VOTER";

/// `registration-finish`: the enrollment is complete.
pub fn complete(texts: &Texts) -> Page {
    page(texts, "sequent-registration-finish", "registerFinishTitle", vec![rich(texts, "registerFinishMessage")])
}

/// Somebody who has enrolled before.
pub fn known_already(texts: &Texts) -> Page {
    page(texts, "sequent-message-finish", "messageFinishTitle", vec![rich(texts, "messageFinish")])
}

/// `registration-rejected-finish`: the enrollment was refused. `reason` is the key of a text.
pub fn refused(texts: &Texts, reason: Option<&str>, differences: Differences<'_>) -> Page {
    let mut text = why(texts, reason, differences);
    text.push(rich(texts, "registerFinishRejectedMessage"));
    let data = json!({"differences": list(texts, differences)});
    page(texts, "sequent-registration-rejected-finish", "registerFinishRejectedTitle", text).data(data)
}

/// `registration-manual-finish`: officials will look at it.
pub fn under_review(texts: &Texts, review: UnderReview<'_>) -> Page {
    let UnderReview { reason, reply_by, notice, .. } = review;
    let differences = if reason == Some(NO_VOTER) { &[] } else { review.differences };
    let reference = review.reference.filter(|reference| is_reference(reference));
    let mut text = why(texts, reason, differences);
    if notice.is_none() {
        // It says that an answer comes one way or another. Below is the one way, if it is known.
        text.push(rich(texts, "registerFinishManualMessage"));
    }
    text.extend(reply_by.map(|time| texts.get("enrollment.replyBy", &[time]).into_owned()));
    text.extend(notice.map(|Notice { channel, address }| {
        let channel = texts.get(&format!("messageChannel.{channel}"), &[]).into_owned();
        match address.filter(|address| !address.is_empty()) {
            Some(address) => texts.get("messageOtp.pending.channelAddress", &[&channel, address]).into_owned(),
            None => texts.get("messageOtp.pending.channel", &[&channel]).into_owned(),
        }
    }));
    text.extend(reference.map(|code| texts.get("messageOtp.pending.reference", &[code]).into_owned()));
    let mut data = json!({"differences": list(texts, differences), "replyBy": reply_by});
    if let (Some(code), Some(data)) = (reference, data.as_object_mut()) {
        // For a button that copies it.
        let label = |key: &str| texts.get(key, &[]).into_owned();
        let copy = [label("messageOtp.pending.copyReference"), label("messageOtp.pending.referenceCopied")];
        data.insert("reference".to_owned(), json!({"code": code, "copy": copy[0], "copied": copy[1]}));
    }
    page(texts, "sequent-registration-manual-finish", "registerFinishManualTitle", text).data(data)
}

fn page(texts: &Texts, kind: &'static str, title: &str, text: Vec<String>) -> Page {
    let restart = Href::here("login-actions/restart?skip_logout=true");
    Page::new(Kind::Own(kind), rich(texts, title)).text(text.join("\n\n")).link(
        rel::RESTART,
        texts.get("restartLoginTooltip", &[]),
        restart,
    )
}

/// A text that realms may write with tags.
fn rich(texts: &Texts, key: &str) -> String {
    texts.rich(key, &[]).map_or_else(|| key.to_owned(), |text| text.text())
}

fn why(texts: &Texts, reason: Option<&str>, differences: Differences<'_>) -> Vec<String> {
    let mut text: Vec<_> = reason.map(|reason| texts.get(reason, &[]).into_owned()).into_iter().collect();
    if !differences.is_empty() {
        let nothing = texts.get("empty", &[]);
        let line =
            |(name, value): &(String, Option<String>)| format!("• {name}: {}", value.as_deref().unwrap_or(&nothing));
        let lines: Vec<_> = differences.iter().map(line).collect();
        text.push(format!("{}\n{}", rich(texts, "rejectReasonListItems"), lines.join("\n")));
    }
    text
}

fn list(texts: &Texts, differences: Differences<'_>) -> Value {
    let label = |name: &str| texts.resolve(name);
    differences.iter().map(|(name, value)| json!({"name": name, "label": label(name), "value": value})).collect()
}

/// Whether it looks as support writes it. It comes from another service.
fn is_reference(text: &str) -> bool {
    let is_group =
        |group: &str| group.len() == 4 && group.bytes().all(|byte| byte.is_ascii_digit() || byte.is_ascii_uppercase());
    text.split_once('-').is_some_and(|(first, second)| is_group(first) && is_group(second))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(page: &Page) -> &str {
        page.text.as_deref().unwrap()
    }

    #[test]
    fn says_what_comes_next() {
        let texts = Texts::ours("en");
        let page = complete(&texts);
        assert_eq!((page.title.as_str(), text(&page)), ("registerFinishTitle", "registerFinishMessage"));
        assert_eq!(page.links[0].rel, "restart");
        assert_eq!(text(&known_already(&texts)), "messageFinish");
    }

    #[test]
    fn says_why_somebody_was_refused() {
        let texts = Texts::ours("en");
        let differences = [("birthDate".to_owned(), Some("2000-01-01".to_owned())), ("lastName".to_owned(), None)];
        let page = refused(&texts, Some("reason.key"), &differences);
        let lines = "reason.key\n\nrejectReasonListItems\n• birthDate: 2000-01-01\n• lastName: empty";
        assert_eq!(text(&page), format!("{lines}\n\nregisterFinishRejectedMessage"));
        assert_eq!(text(&refused(&texts, None, &[])), "registerFinishRejectedMessage");
    }

    #[test]
    fn says_when_and_where_an_answer_comes() {
        let texts = Texts::ours("en");
        let differences = [("birthDate".to_owned(), None)];
        let review = UnderReview { differences: &differences, ..UnderReview::default() };
        let keys = |review| {
            let page = under_review(&texts, review);
            text(&page).split("\n\n").map(str::to_owned).collect::<Vec<_>>()
        };
        assert_eq!(keys(review), ["rejectReasonListItems\n• birthDate: empty", "registerFinishManualMessage"]);
        // Nobody was compared.
        let unknown = UnderReview { reason: Some(NO_VOTER), ..review };
        assert_eq!(keys(unknown), [NO_VOTER, "registerFinishManualMessage"]);
        let notice = Some(Notice { channel: "SMS", address: Some("+1•••23") });
        let known =
            UnderReview { notice, reply_by: Some("Monday"), reference: Some("0AB1-9XYZ"), ..Default::default() };
        let expected = ["enrollment.replyBy", "messageOtp.pending.channelAddress", "messageOtp.pending.reference"];
        assert_eq!(keys(known), expected);
        assert_eq!(under_review(&texts, known).data.unwrap()["reference"]["code"], "0AB1-9XYZ");
        let notice = Some(Notice { channel: "SMS", address: None });
        let known = UnderReview { notice, reference: Some("<b>"), ..Default::default() };
        assert_eq!(keys(known), ["messageOtp.pending.channel"]);
    }

    #[test]
    fn knows_references() {
        for (text, is_good) in [("0AB1-9XYZ", true), ("0ab1-9XYZ", false), ("0AB19XYZ", false), ("0AB1-9XYZ-1", false)]
        {
            assert_eq!(is_reference(text), is_good, "{text}");
        }
    }
}
