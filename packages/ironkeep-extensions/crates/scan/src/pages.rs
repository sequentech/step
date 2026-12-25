// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What people see: the camera, what was read from their document, and what went wrong.

use crate::{
    routes,
    rules::{DEFAULT, Kept},
    settings::Services,
};
use ironkeep::{
    ik_core::text::Texts,
    ik_login::{Button, Field, Kind, Level, Page, Turn, Weight},
};
use jiff::civil::Date;
use serde_json::{Value, json};
use url::Url;

/// What the buttons and the camera send, in `action`.
pub const ACTION: &str = "action";
pub const CAPTURE: &str = "capture";
pub const CONFIRM: &str = "confirm";
pub const RETRY: &str = "retry";
/// Leads to the page before with the value `true`.
pub const BACK: &str = "back";

pub const INTERNAL: &str = "scanovateInternalError";
pub const FAKE: &str = "scanovateDocumentAuthenticationError";
pub const UNREADABLE: &str = "scanovateDocumentUnreadableError";
pub const NO_MORE: &str = "scanovateMaxRetriesError";
pub const NO_PHOTO: &str = "scanovateCaptureInvalidError";
pub const NOT_ALIVE: &str = "scanovateLivenessError";
pub const OTHER_FACE: &str = "scanovateFaceMismatchError";
pub const NO_FACE: &str = "scanovateFaceNotFoundError";

/// The addresses of one attempt, each with its token.
pub struct Capture {
    pub ocr: String,
    pub liveness: String,
    pub liveness_token: String,
    /// Of the photo with the document, if one is wanted.
    pub holding_token: Option<String>,
}

/// The tries that somebody has.
#[derive(Clone, Copy, Debug)]
pub struct Tries {
    pub left: u32,
    pub most: u32,
}

/// The camera. It needs scripts, so people without them only get the button to start over.
pub fn capture(turn: &Turn, document: Option<&str>, services: &Services, capture: &Capture, tries: Tries) -> Page {
    let texts = &turn.texts;
    let name = document_name(texts, document);
    let holding = capture.holding_token.as_ref().map(|token| {
        json!({
            "url": address(turn, routes::HOLDING), "token": token, "seconds": services.holding,
            "livenessResult": {"url": address(turn, routes::LIVENESS), "token": capture.liveness_token},
        })
    });
    let data = json!({
        "documentType": document.unwrap_or(DEFAULT),
        "documentName": name,
        "attemptsLeft": tries.left,
        "maxAttempts": tries.most,
        "documentCamera": services.camera.as_str(),
        "ocr": {"url": capture.ocr},
        "liveness": {"url": capture.liveness},
        "holding": holding,
        "clientBaseUrl": turn.client.base_url(&turn.call.urls),
        "texts": texts.patterns(|key| key.starts_with("scanovate")),
    });
    let retry = Button::new(Weight::Secondary, texts.get("scanovateStartOver", &[])).named(ACTION, RETRY);
    let widget = json!({"element": ELEMENT, "src": SCRIPT, "data": without_none(data)});
    own("sequent-scan-capture", texts.get("scanovateDocumentStepTitle", &[]), json!({"widget": widget}))
        .text(texts.get("scanovateDocumentStepLead", &[&name]))
        .form(Vec::new(), with_back(turn, vec![retry]))
}

/// The camera, and the file that has it: see `WIDGET.md`.
const ELEMENT: &str = "sequent-document-capture";
const SCRIPT: &str = "scan/web/document-capture.js";

/// A page of ours. The server is about to get `Kind::Own` and `Page::widget` for the name and the element, which are in the
/// data until then. This is the only place to change.
fn own(kind: &str, title: impl Into<String>, mut data: Value) -> Page {
    if let Some(data) = data.as_object_mut() {
        data.insert("page".to_owned(), kind.into());
    }
    Page::new(Kind::Info, title).data(data)
}

/// Where the page sends something itself: below the host that it is from, whichever that is.
fn address(turn: &Turn, path: &str) -> String {
    let Ok(mut url) = Url::parse(&turn.call.urls.frontend) else { return String::new() };
    if let Ok(mut parts) = url.path_segments_mut() {
        parts.pop_if_empty().extend(["realms", &turn.realm.name, "identity-verification"]).extend(path.split('/'));
    }
    url.path().to_owned()
}

/// The way back to the page before this one, if there is one.
fn with_back(turn: &Turn, mut buttons: Vec<Button>) -> Vec<Button> {
    if turn.has_step_before() {
        buttons.push(Button::new(Weight::Link, turn.texts.get("doBack", &[])).named(BACK, "true"));
    }
    buttons
}

/// What is missing is not there, instead of being null.
fn without_none(mut data: Value) -> Value {
    if let Some(data) = data.as_object_mut() {
        data.retain(|_, value| !value.is_null());
    }
    data
}

/// What was read, for a last look. `none` names a value that the document does not have, as opposed to one that was not read.
pub fn confirmation(texts: &Texts, document: Option<&str>, rows: &[Kept], none: Option<&str>) -> Page {
    let name = document_name(texts, document);
    let shown = |label: String, value: String| {
        let mut field = Field::text("", label).value(Some(value));
        field.readonly = true;
        field
    };
    let mut fields: Vec<Field> = rows
        .iter()
        .map(|row| {
            let value = if none == Some(row.name.as_str()) {
                texts.get("scanovateConfirmNone", &[]).into_owned()
            } else if row.value.trim().is_empty() {
                texts.get("empty", &[]).into_owned()
            } else {
                row.value.clone()
            };
            Field { name: row.name.clone().into(), ..shown(texts.get(&row.name, &[]).into_owned(), value) }
        })
        .collect();
    if document.is_some_and(|document| document != DEFAULT) {
        let label = texts.get("scanovateConfirmDocument", &[]).into_owned();
        fields.push(Field { name: "documentType".into(), ..shown(label, capitalized(&name)) });
    }
    let button = |weight, key: &str, action: &str| Button::new(weight, texts.get(key, &[])).named(ACTION, action);
    let buttons = vec![
        button(Weight::Primary, "scanovateConfirmSubmit", CONFIRM),
        button(Weight::Secondary, "scanovateConfirmRetry", RETRY),
    ];
    let dates: Vec<_> = rows.iter().filter(|row| is_date(row)).map(|row| &row.name).collect();
    own("sequent-scan-confirmation", texts.get("scanovateConfirmTitle", &[]), json!({"dates": dates}))
        .text(texts.get("scanovateConfirmLead", &[&name]))
        .form(fields, buttons)
}

/// Interfaces can write these in the way of the reader.
fn is_date(row: &Kept) -> bool {
    row.is_date && row.value.parse::<Date>().is_ok()
}

/// What went wrong, and how to do better. `reference` is the id of the attempt, for the support.
pub fn failure(turn: &Turn, key: &str, can_retry: bool, tries: Tries, reference: Option<&str>) -> Page {
    let texts = &turn.texts;
    let say = |key: &str| texts.get(key, &[]).into_owned();
    let title = if can_retry { "scanovateErrorHeading" } else { "scanovateErrorFinalHeading" };
    let data = json!({"error": key, "canRetry": can_retry, "attemptsLeft": tries.left, "reference": reference});
    let mut page = own("sequent-scan-error", say(title), data).message(Level::Error, say(key));
    if can_retry {
        let tips: Vec<String> = tips(key).iter().map(|tip| format!("- {}", say(tip))).collect();
        page = page.text(format!("{}\n{}", say("scanovateErrorTipsTitle"), tips.join("\n")));
        page = match tries.left {
            0 => page,
            1 => page.message(Level::Info, say("scanovateAttemptsLeftOne")),
            left => page.message(Level::Info, texts.get("scanovateAttemptsLeft", &[&left.to_string()])),
        };
    }
    let retry = can_retry.then(|| Button::primary(say("scanovateTryAgain")).named(ACTION, RETRY));
    let buttons = with_back(turn, retry.into_iter().collect());
    if !buttons.is_empty() {
        page = page.form(Vec::new(), buttons);
    }
    if let Some(reference) = reference {
        page = page.message(Level::Info, format!("{}: {reference}", say("scanovateSupportReferenceLabel")));
    }
    page
}

fn tips(key: &str) -> &'static [&'static str] {
    match key {
        "scanovateVerificationFailedError" => {
            &["scanovateTipValidDocument", "scanovateTipFaceUncovered", "scanovateTipLookAtCamera"]
        }
        NOT_ALIVE => &["scanovateTipFaceUncovered", "scanovateTipLookAtCamera", "scanovateIntroTipLight"],
        "scanovateAttributesError" => &["scanovateTipSameDocument", "scanovateTipCheckDetails"],
        OTHER_FACE => &["scanovateTipSameDocument", "scanovateTipFaceUncovered", "scanovateTipLookAtCamera"],
        NO_FACE => &["scanovateTipLight", "scanovateTipFaceUncovered", "scanovateTipCorners"],
        INTERNAL => &["scanovateTipWait", "scanovateTipConnection"],
        _ => &["scanovateTipLight", "scanovateTipCorners", "scanovateTipSteady"],
    }
}

/// What people call the type of their document, inside of a sentence.
fn document_name(texts: &Texts, document: Option<&str>) -> String {
    let own = document.and_then(|document| texts.optional(&format!("scanovateDocumentType.{document}"), &[]));
    own.unwrap_or_else(|| texts.get("scanovateDocumentGeneric", &[])).into_owned()
}

fn capitalized(name: &str) -> String {
    let mut letters = name.chars();
    letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect()
}
