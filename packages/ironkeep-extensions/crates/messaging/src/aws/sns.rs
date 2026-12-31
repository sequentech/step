// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! SMS through SNS.

use super::{AwsError, Request, call};
use crate::sms::SmsError;
use ironkeep::ik_core::App;

/// Who the SMS come from.
#[derive(Clone, Debug, Default)]
pub struct Sns {
    /// A name, where the country of the user allows one.
    pub sender_id: Option<String>,
    /// A number of ours. It wins.
    pub origination_number: Option<String>,
}

impl Sns {
    pub(crate) async fn publish(&self, app: &App, number: &str, text: &str) -> Result<(), SmsError> {
        let request = Request {
            host: "sns",
            path: "/",
            content_type: "application/x-www-form-urlencoded; charset=utf-8",
            body: self.form(number, text).into_bytes(),
        };
        let answer = call(app, "sns", request).await.map_err(|error| match error {
            AwsError::NoAnswer(failure) => SmsError::NoAnswer(failure),
            AwsError::NoCredentials(_) | AwsError::NoRegion => SmsError::NoCredentials,
        })?;
        if answer.is_good() { Ok(()) } else { Err(SmsError::Refused(answer.status)) }
    }

    fn form(&self, number: &str, text: &str) -> String {
        let sender = match (&self.origination_number, &self.sender_id) {
            (Some(number), _) => Some(("AWS.MM.SMS.OriginationNumber", number.as_str())),
            (None, Some(id)) => Some(("AWS.SNS.SMS.SenderID", id.as_str())),
            (None, None) => None,
        };
        let attributes = sender.into_iter().chain([("AWS.SNS.SMS.SMSType", "Transactional")]);
        let mut form = url::form_urlencoded::Serializer::new(String::new());
        form.extend_pairs([
            ("Action", "Publish"),
            ("Version", "2010-03-31"),
            ("PhoneNumber", number),
            ("Message", text),
        ]);
        for (index, (name, value)) in attributes.enumerate() {
            let entry = format!("MessageAttributes.entry.{}", index + 1);
            form.append_pair(&format!("{entry}.Name"), name);
            form.append_pair(&format!("{entry}.Value.DataType"), "String");
            form.append_pair(&format!("{entry}.Value.StringValue"), value);
        }
        form.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sender_is_a_number_or_a_name() {
        let some = |text: &str| Some(text.to_owned());
        let cases = [
            (None, None, vec![]),
            (some("Office"), None, vec![("AWS.SNS.SMS.SenderID", "Office")]),
            (some("Office"), some("+15550100"), vec![("AWS.MM.SMS.OriginationNumber", "+15550100")]),
        ];
        for (sender_id, origination_number, expected) in cases {
            let form = Sns { sender_id, origination_number }.form("+34600111222", "Code 1&2");
            let pairs: Vec<_> = url::form_urlencoded::parse(form.as_bytes()).into_owned().collect();
            let value = |name: &str| pairs.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str());
            assert_eq!((value("Action"), value("PhoneNumber")), (Some("Publish"), Some("+34600111222")));
            assert_eq!(value("Message"), Some("Code 1&2"));
            let all = expected.iter().chain(&[("AWS.SNS.SMS.SMSType", "Transactional")]);
            for (index, (name, text)) in all.enumerate() {
                let entry = format!("MessageAttributes.entry.{}", index + 1);
                assert_eq!(value(&format!("{entry}.Name")), Some(*name));
                assert_eq!(value(&format!("{entry}.Value.StringValue")), Some(*text));
            }
            assert_eq!(value(&format!("MessageAttributes.entry.{}.Name", expected.len() + 2)), None);
        }
    }
}
