// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use headless_chrome::types::PrintToPdfOptions;
use serde::{Deserialize, Serialize};
use strum_macros::{Display, EnumString};

use super::messaging::{MessageChannel, MessageReason, TemplateButton};

#[allow(non_camel_case_types)]
#[derive(
    Display, Serialize, Deserialize, Debug, PartialEq, Eq, Clone, EnumString,
)]
pub enum AudienceSelection {
    #[strum(serialize = "ALL_USERS")]
    ALL_USERS,
    #[strum(serialize = "NOT_VOTED")]
    NOT_VOTED,
    #[strum(serialize = "VOTED")]
    VOTED,
    #[strum(serialize = "SELECTED")]
    SELECTED,
}

#[allow(non_camel_case_types)]
#[derive(
    Display, Serialize, Deserialize, Debug, PartialEq, Eq, Clone, EnumString,
)]
pub enum TemplateType {
    #[strum(serialize = "CREDENTIALS")]
    CREDENTIALS,
    #[strum(serialize = "BALLOT_RECEIPT")]
    BALLOT_RECEIPT,
    #[strum(serialize = "PARTICIPATION_REPORT")]
    PARTICIPATION_REPORT,
    #[strum(serialize = "ELECTORAL_RESULTS")]
    ELECTORAL_RESULTS,
    #[strum(serialize = "OTP")]
    OTP,
    #[strum(serialize = "TALLY_REPORT")]
    TALLY_REPORT,
    #[strum(serialize = "MANUALLY_VERIFY_VOTER")]
    MANUALLY_VERIFY_VOTER,
    #[strum(serialize = "MANUALLY_VERIFY_APPROVAL")]
    MANUALLY_VERIFY_APPROVAL,
}

#[allow(non_camel_case_types)]
#[derive(
    Display, Serialize, Deserialize, Debug, PartialEq, Eq, Clone, EnumString,
)]
pub enum TemplateMethod {
    #[strum(serialize = "EMAIL")]
    EMAIL,
    #[strum(serialize = "SMS")]
    SMS,
    #[strum(serialize = "DOCUMENT")]
    DOCUMENT,
    #[strum(serialize = "WHATSAPP")]
    WHATSAPP,
    #[strum(serialize = "VIBER")]
    VIBER,
    #[strum(serialize = "MESSENGER")]
    MESSENGER,
}

impl TemplateMethod {
    /// The messaging channel this method sends through; `None` for
    /// documents.
    pub fn channel(&self) -> Option<MessageChannel> {
        match self {
            TemplateMethod::EMAIL => Some(MessageChannel::EMAIL),
            TemplateMethod::SMS => Some(MessageChannel::SMS),
            TemplateMethod::WHATSAPP => Some(MessageChannel::WHATSAPP),
            TemplateMethod::VIBER => Some(MessageChannel::VIBER),
            TemplateMethod::MESSENGER => Some(MessageChannel::MESSENGER),
            TemplateMethod::DOCUMENT => None,
        }
    }
}

/// How the first release chose the channel of each voter of a bulk send.
/// Parse-only: payloads that carry it still parse, and it is ignored. Each
/// voter is reached on their own one channel, and there is no override.
#[allow(non_camel_case_types)]
#[derive(
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    Copy,
    EnumString,
    Default,
)]
pub enum ChannelSelection {
    #[default]
    SINGLE_CHANNEL,
    VOTER_PREFERENCE,
}

/// Content for WhatsApp, Viber and Messenger.
///
/// WhatsApp and Viber send provider-approved templates: `message` is the
/// approved wording as a preview, and `parameters` fill the template's
/// placeholders in order. Messenger sends `message` as in-conversation text.
/// Every string is rendered per voter like email and SMS bodies.
#[derive(Deserialize, Debug, Serialize, Clone, Default, PartialEq)]
pub struct InstantMessageConfig {
    pub message: String,
    #[serde(default)]
    pub parameters: Vec<String>,
    /// The approved template's name or ID at the provider. Without it the
    /// event's binding for the template alias, or its default, is used.
    #[serde(default)]
    pub provider_template: Option<String>,
    /// The provider's language code of that template, such as `en_US`.
    #[serde(default)]
    pub provider_language: Option<String>,
    /// The values of that template's buttons, in its button order. `None`:
    /// the provider's default for the purpose; empty: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buttons: Option<Vec<TemplateButton>>,
}

#[derive(Deserialize, Debug, Serialize, Clone, Default)]
pub struct EmailConfig {
    pub subject: String,
    pub plaintext_body: String,
    pub html_body: Option<String>,
}

#[derive(Deserialize, Debug, Serialize, Clone, Default)]
pub struct SmsConfig {
    pub message: String,
}

/// A replica of headless_chrome::types::PrintToPdfOptions version = "1.0.12"
/// that implements Clone
#[derive(Deserialize, Debug, Serialize, Clone, Default)]
pub struct PrintToPdfOptionsLocal {
    pub landscape: Option<bool>,
    pub display_header_footer: Option<bool>,
    pub print_background: Option<bool>,
    pub scale: Option<f64>,
    pub paper_width: Option<f64>,
    pub paper_height: Option<f64>,
    pub margin_top: Option<f64>,
    pub margin_bottom: Option<f64>,
    pub margin_left: Option<f64>,
    pub margin_right: Option<f64>,
    pub page_ranges: Option<String>,
    pub ignore_invalid_page_ranges: Option<bool>,
    pub header_template: Option<String>,
    pub footer_template: Option<String>,
    pub prefer_css_page_size: Option<bool>,
    pub transfer_mode: Option<String>,
    pub generate_document_outline: Option<bool>,
    pub generate_tagged_pdf: Option<bool>,
}

impl PrintToPdfOptionsLocal {
    pub fn from_pdf_options(
        pdf_options: PrintToPdfOptions,
    ) -> PrintToPdfOptionsLocal {
        PrintToPdfOptionsLocal {
            landscape: pdf_options.landscape,
            display_header_footer: pdf_options.display_header_footer,
            print_background: pdf_options.print_background,
            scale: pdf_options.scale,
            paper_width: pdf_options.paper_width,
            paper_height: pdf_options.paper_height,
            margin_top: pdf_options.margin_top,
            margin_bottom: pdf_options.margin_bottom,
            margin_left: pdf_options.margin_left,
            margin_right: pdf_options.margin_right,
            page_ranges: pdf_options.page_ranges.clone(),
            ignore_invalid_page_ranges: pdf_options.ignore_invalid_page_ranges,
            header_template: pdf_options.header_template.clone(),
            footer_template: pdf_options.footer_template.clone(),
            prefer_css_page_size: pdf_options.prefer_css_page_size,
            transfer_mode: None,
            generate_document_outline: pdf_options.generate_document_outline,
            generate_tagged_pdf: pdf_options.generate_tagged_pdf,
        }
    }

    /// Ignores Transfer mode which is private and not clonable
    pub fn to_print_to_pdf_options(&self) -> PrintToPdfOptions {
        PrintToPdfOptions {
            landscape: self.landscape,
            display_header_footer: self.display_header_footer,
            print_background: self.print_background,
            scale: self.scale,
            paper_width: self.paper_width,
            paper_height: self.paper_height,
            margin_top: self.margin_top,
            margin_bottom: self.margin_bottom,
            margin_left: self.margin_left,
            margin_right: self.margin_right,
            page_ranges: self.page_ranges.clone(),
            ignore_invalid_page_ranges: self.ignore_invalid_page_ranges,
            header_template: self.header_template.clone(),
            footer_template: self.footer_template.clone(),
            prefer_css_page_size: self.prefer_css_page_size,
            generate_document_outline: self.generate_document_outline,
            generate_tagged_pdf: self.generate_tagged_pdf,
            transfer_mode: None,
        }
    }
}
#[derive(Deserialize, Debug, Serialize, Clone)]
pub struct SendTemplateBody {
    // TODO: Rename this struct
    pub audience_selection: Option<AudienceSelection>,
    pub audience_voter_ids: Option<Vec<String>>,
    pub communication_method: Option<TemplateMethod>,
    pub schedule_now: Option<bool>,
    pub schedule_date: Option<String>,
    pub email: Option<EmailConfig>,
    pub sms: Option<SmsConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whatsapp: Option<InstantMessageConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viber: Option<InstantMessageConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub messenger: Option<InstantMessageConfig>,
    /// Parse-only (first release): ignored, and never written again.
    #[serde(default, skip_serializing)]
    pub channel_selection: ChannelSelection,
    /// Identifies the send across its retries, so a voter already reached
    /// is not messaged again. Set by the task itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_id: Option<String>,
    pub document: Option<String>,
    pub name: Option<String>,
    pub alias: Option<String>,
    pub pdf_options: Option<PrintToPdfOptionsLocal>,
    pub report_options: Option<ReportOptions>,
    #[serde(default)]
    pub secret_attribute_names: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_local: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_timezone: Option<String>,
}

impl SendTemplateBody {
    /// Why this send can't be scheduled, if it can't: a send to selected
    /// voters must name at least one, or it would reach the whole realm.
    /// Checked when the send is scheduled and again when it runs.
    pub fn audience_refusal(&self) -> Option<MessageReason> {
        let names_a_voter = self
            .audience_voter_ids
            .as_ref()
            .is_some_and(|ids| ids.iter().any(|id| !id.trim().is_empty()));
        (self.audience_selection == Some(AudienceSelection::SELECTED)
            && !names_a_voter)
            .then_some(MessageReason::SELECTED_WITHOUT_VOTERS)
    }
}

/// Struct for the DEFAULT extra_config JSON file.
#[derive(Serialize, Deserialize, Debug)]
pub struct ReportExtraConfig {
    pub pdf_options: PrintToPdfOptionsLocal,
    pub communication_templates: CommunicationTemplatesExtraConfig,
    pub report_options: ReportOptions,
}

/// Struct for DEFAULT Communication Templates in extra_config JSON file.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct CommunicationTemplatesExtraConfig {
    pub email_config: EmailConfig,
    pub sms_config: SmsConfig,
}

/// The entries an Activity Logs report prints.
#[allow(non_camel_case_types)]
#[derive(
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    Copy,
    EnumString,
    Default,
)]
pub enum ActivityLogView {
    /// Every entry its other options keep.
    #[default]
    ALL_ENTRIES,
    /// Each tally and closure of voting with the SBEI signatures and
    /// certificates that authorized it.
    TALLY_AUTHORIZATION,
}

/// Struct for DEFAULT ReportOptions in extra_config JSON file.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct ReportOptions {
    pub max_items_per_report: Option<usize>,
    pub max_threads: Option<usize>,
    /// Keep only this country, matched against each area's country
    /// annotation, name or id: the Transmission Report's page of each Post,
    /// the Activity Logs entries of its areas, and the vote receipts, ballot
    /// images, VVPAT, list of OVs who voted and Statistical Report of its
    /// areas in each Post.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    /// The Activity Logs report: keep only the entries of this kind of
    /// account, `SBEI`, `OFOV` or `VOTER` (any case); every kind when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_kind: Option<String>,
    /// The Activity Logs report's entries; every entry when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_view: Option<ActivityLogView>,
    /// The Statistical Report: add each Post's per-country breakdown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_country: Option<bool>,
    /// The results report's title, e.g. "Election Return"; the template's
    /// own title when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_title: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::SendTemplateBody;

    const LEGACY_BODY: &str = r#"{"audience_selection":"SELECTED","audience_voter_ids":["voter-1"],"communication_method":"EMAIL","schedule_now":false,"schedule_date":"2028-04-08T18:15:00Z","email":null,"sms":null,"document":null,"name":null,"alias":null,"pdf_options":null,"report_options":null,"secret_attribute_names":[]}"#;

    #[test]
    fn send_template_legacy_payload_keeps_its_wire_bytes() {
        let body: SendTemplateBody = serde_json::from_str(LEGACY_BODY).unwrap();
        assert_eq!(serde_json::to_string(&body).unwrap(), LEGACY_BODY);
    }

    #[test]
    fn send_template_channel_choice_is_read_and_dropped() {
        let mut input: serde_json::Value =
            serde_json::from_str(LEGACY_BODY).unwrap();
        input["channel_selection"] = serde_json::json!("VOTER_PREFERENCE");
        input["send_id"] = serde_json::json!("send-1");
        input["whatsapp"] = serde_json::json!({"message": "Hi"});
        let body: SendTemplateBody = serde_json::from_value(input).unwrap();
        let queued = serde_json::to_value(body).unwrap();
        // Each voter's own channel: the first release's choice isn't kept.
        assert!(queued.get("channel_selection").is_none());
        assert_eq!(queued["send_id"], "send-1");
        assert_eq!(queued["whatsapp"]["message"], "Hi");
        // A template without buttons keeps its shape; set ones are kept.
        assert!(queued["whatsapp"].get("buttons").is_none());
        let mut input = queued;
        input["whatsapp"]["buttons"] =
            serde_json::json!([{"type": "QUICK_REPLY", "parameter": "STOP"}]);
        let body: SendTemplateBody =
            serde_json::from_value(input.clone()).unwrap();
        assert_eq!(
            body.whatsapp
                .as_ref()
                .and_then(|w| w.buttons.as_ref())
                .map(Vec::len),
            Some(1)
        );
        assert_eq!(
            serde_json::to_value(body).unwrap()["whatsapp"]["buttons"],
            input["whatsapp"]["buttons"]
        );
    }

    #[test]
    fn selected_audiences_must_name_a_voter() {
        use super::AudienceSelection;
        use crate::types::messaging::MessageReason;
        let mut body: SendTemplateBody =
            serde_json::from_str(LEGACY_BODY).unwrap();
        assert_eq!(body.audience_refusal(), None);
        for ids in [None, Some(vec![]), Some(vec![" ".to_string()])] {
            body.audience_voter_ids = ids;
            assert_eq!(
                body.audience_refusal(),
                Some(MessageReason::SELECTED_WITHOUT_VOTERS)
            );
        }
        body.audience_selection = Some(AudienceSelection::ALL_USERS);
        assert_eq!(body.audience_refusal(), None);
    }

    #[test]
    fn send_template_zoned_schedule_survives_typed_task_serialization() {
        let mut input: serde_json::Value =
            serde_json::from_str(LEGACY_BODY).unwrap();
        input["schedule_local"] = serde_json::json!("2028-04-09T00:00");
        input["schedule_timezone"] = serde_json::json!("Asia/Kathmandu");
        // Harvest deserializes the incoming payload before Celery serializes
        // this typed body again; metadata must survive that boundary.
        let body: SendTemplateBody = serde_json::from_value(input).unwrap();
        let queued = serde_json::to_value(body).unwrap();
        assert_eq!(queued["schedule_local"], "2028-04-09T00:00");
        assert_eq!(queued["schedule_timezone"], "Asia/Kathmandu");
        assert_eq!(queued["schedule_date"], "2028-04-08T18:15:00Z");
    }
}
