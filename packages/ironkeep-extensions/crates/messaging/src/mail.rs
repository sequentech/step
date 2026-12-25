// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What our mails say. The words are those of the realm, by the keys that its files have always had.

use ironkeep::ik_core::text::{Block, BlockKind, Rich, Span, Texts, escape};

/// A mail before it has an address.
#[derive(Clone, PartialEq, Eq)]
pub struct Mail {
    pub subject: String,
    pub body: Rich,
    /// For those who read only text.
    pub plain: String,
}

/// Stands in a text for the fields that follow.
const FIELDS: &str = "\u{e000}";

/// A code, link or password must not get into a log.
impl std::fmt::Debug for Mail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Mail(***)")
    }
}

/// What a confirmation tells somebody.
#[derive(Clone, Copy, Debug)]
pub struct Confirmation<'a> {
    pub realm: &'a str,
    /// What the user signs in with.
    pub username: &'a str,
    pub enrollment_url: &'a str,
    pub login_url: &'a str,
    /// Whether the user enrolled at a machine of an office.
    pub is_kiosk: bool,
    /// The office that the user votes at, if it is not the one that they enrolled at.
    pub other_post: Option<&'a str>,
}

impl Mail {
    /// A mail whose texts have these keys. The same arguments fill the text and the HTML, where they stay plain text.
    pub fn new(texts: &Texts, subject: (&str, &[&str]), html: &str, plain: &str, args: &[&str]) -> Self {
        let written = texts.get(plain, args).into_owned();
        Self {
            subject: texts.get(subject.0, subject.1).into_owned(),
            body: texts.rich(html, args).unwrap_or_else(|| Rich::parse(&escape(&written))),
            plain: written,
        }
    }

    pub fn code(texts: &Texts, realm: &str, code: &str, minutes: &str) -> Self {
        let key = "messageOtp.sendCode.email";
        Self::by_key(texts, key, &[realm], &[realm, code, minutes])
    }

    /// The same with a link in place of the code.
    pub fn link(texts: &Texts, realm: &str, link: &str, minutes: &str) -> Self {
        Self::by_key(texts, "messageOtp.sendLink.email", &[realm], &[realm, link, minutes])
    }

    pub fn new_password(texts: &Texts, realm: &str, password: &str) -> Self {
        Self::by_key(texts, "newPassword.email", &[realm], &[realm, password])
    }

    fn by_key(texts: &Texts, key: &str, about: &[&str], args: &[&str]) -> Self {
        let of = |part: &str| format!("{key}.{part}");
        Self::new(texts, (&of("subject"), about), &of("htmlBody"), &of("textBody"), args)
    }

    /// Somebody could sign up, and is told how to go on.
    pub fn confirmed(texts: &Texts, about: &Confirmation<'_>) -> Self {
        let subject = ("messageSuccessEmailSubject", &[about.realm][..]);
        let (enroll, login) = (about.enrollment_url, about.login_url);
        if let Some(post) = about.other_post {
            let args = [about.realm, about.username, post, enroll, login];
            let (html, plain) = ("messageSuccessDiffPostEmailHtmlBody", "messageSuccessDiffPostEmailTextBody");
            return Self::new(texts, subject, html, plain, &args);
        }
        let args = [about.realm, about.username, enroll, login];
        let (html, plain) = if about.is_kiosk {
            ("messageSuccessEmailHtmlBodyKiosk", "messageSuccessEmailTextBodyKiosk")
        } else {
            ("messageSuccessEmailHtmlBody", "messageSuccessEmailTextBody")
        };
        Self::new(texts, subject, html, plain, &args)
    }

    /// An application waits for somebody who looks at it. `fields` are those that were not as expected.
    pub fn pending(texts: &Texts, realm: &str, reason: &str, fields: &[(String, String)]) -> Self {
        let (html, plain) = ("messagePendingEmailHtmlBody", "messagePendingEmailTextBody");
        let mut mail = Self::new(texts, ("messagePendingEmailSubject", &[realm]), html, plain, &[reason, FIELDS]);
        let lines: Vec<String> = fields.iter().map(|(name, value)| format!("- {name}: {value}")).collect();
        mail.plain = mail.plain.replace(FIELDS, &lines.join("\n"));
        insert_fields(&mut mail.body, fields);
        mail
    }

    /// An application was turned down.
    pub fn rejected(texts: &Texts, realm: &str, reason: &str, fields: &[(String, String)]) -> Self {
        let (html, plain) = ("messageRejectedEmailHtmlBody", "messageRejectedEmailTextBody");
        Self::new(texts, ("messageRejectedEmailSubject", &[realm]), html, plain, &[reason, &list(fields)])
    }

    /// The contact of an account is another one now. It goes to the old one.
    pub fn contact_changed(texts: &Texts, organization: &str, channel: &str) -> Self {
        let key = "contactChanged.notice.text";
        Self::new(texts, ("contactChanged.notice.subject", &[organization]), key, key, &[organization, channel])
    }

    /// Tells the support of the platform that somebody could not sign up.
    pub fn support(texts: &Texts, details: &[(String, String)]) -> Self {
        let (html, plain) = ("messageSupportErrorEmailHtmlBody", "messageSupportErrorEmailTextBody");
        let mut mail = Self::new(texts, ("userRegistrationErrorNotificationSubject", &[]), html, plain, &[]);
        let title = "Event Details:";
        let lines: Vec<String> = details.iter().map(|(name, value)| format!("{name}: {value}")).collect();
        let lines = if lines.is_empty() { vec!["No additional details provided.".to_owned()] } else { lines };
        mail.plain = format!("{}\n\n{title}\n{}", mail.plain, lines.join("\n"));
        mail.body.0.push(Block { kind: BlockKind::Paragraph, spans: vec![span(title)] });
        let item = BlockKind::Item { depth: 1, number: None };
        mail.body.0.extend(lines.iter().map(|line| Block { kind: item, spans: vec![span(line)] }));
        mail
    }

    /// The body for senders that take HTML.
    pub fn html(&self) -> String {
        self.body.0.iter().map(block_html).collect()
    }
}

/// Fields such as `name: value, name: value`.
pub fn list(fields: &[(String, String)]) -> String {
    fields.iter().map(|(name, value)| format!("{name}: {value}")).collect::<Vec<_>>().join(", ")
}

fn span(text: &str) -> Span {
    Span { text: text.to_owned(), ..Span::default() }
}

/// Puts the fields where the text wants them, one in each line and with strong values.
fn insert_fields(body: &mut Rich, fields: &[(String, String)]) {
    for block in &mut body.0 {
        let spans = std::mem::take(&mut block.spans);
        for one in spans {
            let Some((before, after)) = one.text.split_once(FIELDS) else {
                block.spans.push(one);
                continue;
            };
            block.spans.push(Span { text: before.to_owned(), ..one.clone() });
            for (index, (name, value)) in fields.iter().enumerate() {
                let start = if index == 0 { "" } else { "\n" };
                block.spans.push(span(&format!("{start}- {name}: ")));
                block.spans.push(Span { strong: true, ..span(value) });
            }
            block.spans.push(Span { text: after.to_owned(), ..one });
        }
        block.spans.retain(|span| !span.text.is_empty());
    }
}

fn block_html(block: &Block) -> String {
    let content: String = block.spans.iter().map(span_html).collect();
    match block.kind {
        BlockKind::Paragraph => format!("<p>{content}</p>"),
        BlockKind::Heading { level } => format!("<h{level}>{content}</h{level}>"),
        // Every program shows this, and nobody needs to know where a list ends.
        BlockKind::Item { number: Some(number), .. } => format!("<p>{number}. {content}</p>"),
        BlockKind::Item { number: None, .. } => format!("<p>• {content}</p>"),
    }
}

fn span_html(span: &Span) -> String {
    let mut html = escape(&span.text).replace('\n', "<br>");
    if span.strong {
        html = format!("<strong>{html}</strong>");
    }
    if span.em {
        html = format!("<em>{html}</em>");
    }
    match span.href.as_deref().filter(|href| !href.starts_with('/')) {
        Some(href) => format!("<a href=\"{}\">{html}</a>", escape(href)),
        None => html,
    }
}
