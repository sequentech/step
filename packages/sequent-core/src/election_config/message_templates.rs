// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The tenant's message (communication) templates, as a workbook tab and as a
//! plan field, and how they become the platform's own templates
//! (meta#15596).
//!
//! **The tab.** `MessageTemplates`, one row per template, channel and
//! language:
//!
//! | alias | name | type | channel | language | subject | body | body_html |
//!
//! `channel` is `email` or `sms`. An email row fills `subject`, `body`
//! (plain text) and `body_html`; an SMS row fills `body` with the SMS text.
//! `type` is the platform's template type (`CREDENTIALS`, `OTP`,
//! `MANUALLY_VERIFY_VOTER`, ...). `name` and `type` may be written on one
//! row of a template only.
//!
//! **The platform's templates.** The platform stores a template per alias,
//! in one language, with an email and an SMS part — the Templates screen of
//! the Admin Portal. So each template becomes one platform template per
//! language: the primary language (English when the template has it, else
//! the first in code order) keeps the alias, every other is stored as
//! `<alias>-<language>`, named `<name> (<LANGUAGE>)`. They travel as
//! `bundle.templates`, so as `export_templates-<tenant>.csv` in the
//! package's "Message templates" section (`package_templates`).

use super::architect::Translated;
use super::build::CommunicationTemplate;
use super::paths::Cell;
use super::problem::{Code, Problem};
use super::sheet::{Row, Workbook};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The tab's key, normalised as `sheet.rs` normalises them.
pub use super::sheet::SHEET_MESSAGE_TEMPLATES;

/// The tab's title, as written.
pub const SHEET_TITLE: &str = "MessageTemplates";

/// The tab's columns, in order.
pub const COLUMNS: [&str; 8] = [
    "alias",
    "name",
    "type",
    "channel",
    "language",
    "subject",
    "body",
    "body_html",
];

/// The language a template's own alias is stored in, when it has it.
const PRIMARY_LANGUAGE: &str = "en";

/// One message template, in every language it is written in.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlannedTemplate {
    /// The platform's alias for the template in its primary language.
    pub alias: String,

    /// What the Admin Portal lists it as; the alias when empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,

    /// The platform's template type: `CREDENTIALS`, `OTP`, ...
    #[serde(
        default,
        rename = "type",
        skip_serializing_if = "String::is_empty"
    )]
    pub template_type: String,

    /// The email's subject, per language.
    #[serde(default, skip_serializing_if = "Translated::is_empty")]
    pub subject: Translated,

    /// The email's plain-text body, per language.
    #[serde(default, skip_serializing_if = "Translated::is_empty")]
    pub body: Translated,

    /// The email's HTML body, per language.
    #[serde(default, skip_serializing_if = "Translated::is_empty")]
    pub html: Translated,

    /// The SMS text, per language.
    #[serde(default, skip_serializing_if = "Translated::is_empty")]
    pub sms: Translated,
}

fn own<'a>(translated: &'a Translated, language: &str) -> &'a str {
    translated
        .by_language
        .get(language)
        .map(String::as_str)
        .unwrap_or_default()
}

impl PlannedTemplate {
    fn has_email(&self, language: &str) -> bool {
        [&self.subject, &self.body, &self.html]
            .iter()
            .any(|part| !own(part, language).trim().is_empty())
    }

    fn has_sms(&self, language: &str) -> bool {
        !own(&self.sms, language).trim().is_empty()
    }

    /// Every language the template is written in, in code order.
    pub fn languages(&self) -> Vec<String> {
        let mut languages = BTreeSet::new();
        for part in [&self.subject, &self.body, &self.html, &self.sms] {
            for (language, text) in &part.by_language {
                if !text.trim().is_empty() {
                    languages.insert(language.clone());
                }
            }
        }
        languages.into_iter().collect()
    }

    /// The language that keeps the plain alias.
    pub fn primary_language(&self) -> Option<String> {
        let languages = self.languages();
        if languages
            .iter()
            .any(|language| language == PRIMARY_LANGUAGE)
        {
            return Some(PRIMARY_LANGUAGE.to_string());
        }
        languages.into_iter().next()
    }

    /// The platform alias of the template in `language`.
    pub fn platform_alias(&self, language: &str) -> String {
        if self.primary_language().as_deref() == Some(language) {
            self.alias.clone()
        } else {
            format!("{}-{}", self.alias, language)
        }
    }
}

fn cell_text(row: &Row, column: &str) -> String {
    match row.get(column) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    }
}

fn refuse(
    problems: &mut Vec<Problem>,
    row: &Row,
    column: &str,
    code: Code,
    message: String,
) {
    let origin = row.origin(Some(column));
    problems
        .push(Problem::error(code, origin.to_string(), message).at(&origin));
}

/// The templates the workbook's `MessageTemplates` tab holds, in the order
/// they first appear, and what is wrong with its rows.
pub fn read(workbook: &Workbook) -> (Vec<PlannedTemplate>, Vec<Problem>) {
    let mut templates: Vec<PlannedTemplate> = Vec::new();
    let mut problems = Vec::new();
    let mut seen: BTreeMap<(String, String, String), usize> = BTreeMap::new();

    for row in workbook.rows(SHEET_MESSAGE_TEMPLATES) {
        let alias = cell_text(row, "alias").trim().to_string();
        if alias.is_empty() {
            refuse(
                &mut problems,
                row,
                "alias",
                Code::MissingField,
                "a message template needs an alias".into(),
            );
            continue;
        }
        let channel = cell_text(row, "channel").trim().to_lowercase();
        if channel != "email" && channel != "sms" {
            refuse(
                &mut problems,
                row,
                "channel",
                Code::InvalidValue,
                format!("'{channel}' is not a channel: write email or sms"),
            );
            continue;
        }
        let language = cell_text(row, "language").trim().to_lowercase();
        if language.is_empty() {
            refuse(
                &mut problems,
                row,
                "language",
                Code::MissingField,
                "a message template row needs a language, such as en".into(),
            );
            continue;
        }
        let key = (alias.clone(), channel.clone(), language.clone());
        if let Some(earlier) = seen.get(&key) {
            refuse(&mut problems, row, "alias", Code::DuplicateId, format!(
                "'{alias}' already has its {channel} in '{language}' on row {earlier}"
            ));
            continue;
        }
        seen.insert(key, row.number);

        let index = match templates.iter().position(|each| each.alias == alias)
        {
            Some(index) => index,
            None => {
                templates.push(PlannedTemplate {
                    alias: alias.clone(),
                    ..PlannedTemplate::default()
                });
                templates.len() - 1
            }
        };
        let template = &mut templates[index];
        for (column, field) in [
            ("name", &mut template.name),
            ("type", &mut template.template_type),
        ] {
            let value = cell_text(row, column).trim().to_string();
            if field.is_empty() && !value.is_empty() {
                *field = value;
            }
        }
        let mut put = |translated: &mut Translated, column: &str| {
            let text = cell_text(row, column);
            if !text.trim().is_empty() {
                translated.by_language.insert(language.clone(), text);
            }
        };
        if channel == "email" {
            put(&mut template.subject, "subject");
            put(&mut template.body, "body");
            put(&mut template.html, "body_html");
        } else {
            put(&mut template.sms, "body");
        }
    }
    (templates, problems)
}

/// The tab's rows: per template, its email then its SMS, each in `languages`
/// order first and then any other language it is written in.
pub fn rows(
    templates: &[PlannedTemplate],
    languages: &[String],
) -> Vec<Vec<Cell>> {
    let text = |value: &str| {
        if value.is_empty() {
            Cell::Blank
        } else {
            Cell::text(value.to_string())
        }
    };
    let mut rows = Vec::new();
    for template in templates {
        let mut order: Vec<String> = languages.to_vec();
        for language in template.languages() {
            if !order.contains(&language) {
                order.push(language);
            }
        }
        let mut first = true;
        let mut head = |first: &mut bool| {
            let cells = if *first {
                vec![text(&template.name), text(&template.template_type)]
            } else {
                vec![Cell::Blank, Cell::Blank]
            };
            *first = false;
            cells
        };
        for language in &order {
            if template.has_email(language) {
                let mut row = vec![text(&template.alias)];
                row.extend(head(&mut first));
                row.extend([
                    text("email"),
                    text(language),
                    text(own(&template.subject, language)),
                    text(own(&template.body, language)),
                    text(own(&template.html, language)),
                ]);
                rows.push(row);
            }
        }
        for language in &order {
            if template.has_sms(language) {
                let mut row = vec![text(&template.alias)];
                row.extend(head(&mut first));
                row.extend([
                    text("sms"),
                    text(language),
                    Cell::Blank,
                    text(own(&template.sms, language)),
                    Cell::Blank,
                ]);
                rows.push(row);
            }
        }
    }
    rows
}

/// The stored template's parts for one language: `email` and `sms`, as the
/// Admin Portal stores them.
pub fn stored_document(template: &PlannedTemplate, language: &str) -> Value {
    let mut stored = Map::new();
    if template.has_email(language) {
        let html = own(&template.html, language);
        stored.insert(
            "email".into(),
            json!({
                "subject": own(&template.subject, language),
                "plaintext_body": own(&template.body, language),
                "html_body": if html.is_empty() { Value::Null } else { Value::String(html.into()) },
            }),
        );
    }
    if template.has_sms(language) {
        stored.insert(
            "sms".into(),
            json!({"message": own(&template.sms, language)}),
        );
    }
    Value::Object(stored)
}

/// The platform templates the plan's templates become: one per template and
/// language.
pub fn communication_templates(
    templates: &[PlannedTemplate],
) -> Vec<CommunicationTemplate> {
    let mut out = Vec::new();
    for template in templates {
        let primary = template.primary_language();
        for language in template.languages() {
            let is_primary = primary.as_deref() == Some(language.as_str());
            let base = if template.name.trim().is_empty() {
                template.alias.clone()
            } else {
                template.name.clone()
            };
            out.push(CommunicationTemplate {
                name: if is_primary {
                    base
                } else {
                    format!("{base} ({})", language.to_uppercase())
                },
                alias: template.platform_alias(&language),
                document: stored_document(template, &language).to_string(),
                communication_method: Some(
                    if template.has_email(&language) {
                        "EMAIL"
                    } else {
                        "SMS"
                    }
                    .to_string(),
                ),
                template_type: Some(template.template_type.clone())
                    .filter(|kind| !kind.trim().is_empty()),
                selected_methods: None,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::election_config::sheet::Sheet;

    fn row(number: usize, cells: &[(&str, &str)]) -> Row {
        Row {
            sheet: SHEET_TITLE.into(),
            number,
            cells: cells
                .iter()
                .filter(|(_, value)| !value.is_empty())
                .map(|(column, value)| {
                    (column.to_string(), Value::String(value.to_string()))
                })
                .collect(),
        }
    }

    fn workbook(rows: Vec<Row>) -> Workbook {
        Workbook::new(vec![Sheet {
            name: SHEET_TITLE.into(),
            key: SHEET_MESSAGE_TEMPLATES.into(),
            headers: COLUMNS.iter().map(|column| column.to_string()).collect(),
            rows,
        }])
        .unwrap()
    }

    fn otp_rows() -> Vec<Row> {
        vec![
            row(
                2,
                &[
                    ("alias", "otp"),
                    ("name", "One-time code"),
                    ("type", "OTP"),
                    ("channel", "email"),
                    ("language", "en"),
                    ("subject", "Your OTP"),
                    ("body", "Your OTP is {{code}}"),
                    ("body_html", "<p>Your OTP is {{code}}</p>"),
                ],
            ),
            row(
                3,
                &[
                    ("alias", "otp"),
                    ("channel", "email"),
                    ("language", "tl"),
                    ("subject", "Ang iyong OTP"),
                    ("body", "Ang iyong OTP ay {{code}}"),
                ],
            ),
            row(
                4,
                &[
                    ("alias", "otp"),
                    ("channel", "sms"),
                    ("language", "en"),
                    ("body", "OTP {{code}}"),
                ],
            ),
            row(
                5,
                &[
                    ("alias", "otp"),
                    ("channel", "sms"),
                    ("language", "tl"),
                    ("body", "OTP mo {{code}}"),
                ],
            ),
        ]
    }

    #[test]
    fn the_tab_reads_one_template_in_both_languages() {
        let (templates, problems) = read(&workbook(otp_rows()));
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(templates.len(), 1);
        let otp = &templates[0];
        assert_eq!(otp.name, "One-time code");
        assert_eq!(otp.template_type, "OTP");
        assert_eq!(own(&otp.subject, "tl"), "Ang iyong OTP");
        assert_eq!(own(&otp.sms, "en"), "OTP {{code}}");
        assert_eq!(own(&otp.html, "tl"), "");
        assert_eq!(otp.languages(), ["en", "tl"]);
    }

    #[test]
    fn rows_round_trip_through_the_tab() {
        let (templates, _) = read(&workbook(otp_rows()));
        let written = rows(&templates, &["en".into(), "tl".into()]);
        assert_eq!(written.len(), 4);
        let again: Vec<Row> = written
            .iter()
            .enumerate()
            .map(|(index, cells)| Row {
                sheet: SHEET_TITLE.into(),
                number: index + 2,
                cells: COLUMNS
                    .iter()
                    .zip(cells)
                    .filter_map(|(column, cell)| match cell {
                        Cell::Text(text) => Some((
                            column.to_string(),
                            Value::String(text.clone()),
                        )),
                        _ => None,
                    })
                    .collect(),
            })
            .collect();
        let (reread, problems) = read(&workbook(again));
        assert!(problems.is_empty());
        assert_eq!(reread, templates);
    }

    #[test]
    fn each_language_becomes_a_platform_template() {
        let (templates, _) = read(&workbook(otp_rows()));
        let platform = communication_templates(&templates);
        assert_eq!(platform.len(), 2);
        assert_eq!(platform[0].alias, "otp");
        assert_eq!(platform[0].name, "One-time code");
        assert_eq!(platform[0].template_type.as_deref(), Some("OTP"));
        assert_eq!(platform[0].communication_method.as_deref(), Some("EMAIL"));
        let document: Value =
            serde_json::from_str(&platform[0].document).unwrap();
        assert_eq!(
            document,
            json!({
                "email": {"subject": "Your OTP", "plaintext_body": "Your OTP is {{code}}",
                          "html_body": "<p>Your OTP is {{code}}</p>"},
                "sms": {"message": "OTP {{code}}"}
            })
        );
        assert_eq!(platform[1].alias, "otp-tl");
        assert_eq!(platform[1].name, "One-time code (TL)");
        let document: Value =
            serde_json::from_str(&platform[1].document).unwrap();
        assert_eq!(document["email"]["html_body"], Value::Null);
        assert_eq!(document["sms"]["message"], "OTP mo {{code}}");
    }

    #[test]
    fn a_bad_row_is_refused_with_its_cell() {
        let (templates, problems) = read(&workbook(vec![
            row(2, &[("alias", "a"), ("channel", "fax"), ("language", "en")]),
            row(3, &[("alias", "a"), ("channel", "sms"), ("body", "x")]),
            row(4, &[("channel", "sms"), ("language", "en"), ("body", "x")]),
            row(
                5,
                &[
                    ("alias", "a"),
                    ("channel", "sms"),
                    ("language", "en"),
                    ("body", "x"),
                ],
            ),
            row(
                6,
                &[
                    ("alias", "a"),
                    ("channel", "SMS"),
                    ("language", "EN"),
                    ("body", "y"),
                ],
            ),
        ]));
        assert_eq!(problems.len(), 4, "{problems:?}");
        assert_eq!(templates.len(), 1);
        assert_eq!(own(&templates[0].sms, "en"), "x");
    }
}
