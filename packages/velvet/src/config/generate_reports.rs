// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use sequent_core::{
    ballot::{
        deserialize_lenient_tally_reports_policy, ConsolidatedReportPolicy, TallyReportsPolicy,
    },
    election_config::manifest::ConfigurationStamp,
    types::{
        ceremonies::TallyType,
        date_time::{DateFormat, TimeZone},
        hasura::core::TallySessionConfiguration,
        templates::PrintToPdfOptionsLocal,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashMap, str::FromStr};
use strum_macros::EnumString;

#[derive(Serialize, Deserialize, Debug, Default)]
pub struct PipeConfigGenerateReports {
    pub enable_pdfs: bool,
    pub report_content_template: Option<String>,
    pub pdf_options: Option<PrintToPdfOptionsLocal>,
    pub execution_annotations: HashMap<String, String>,
    pub system_template: String,
    pub extra_data: Value,
    pub tally_type: TallyType,
    pub tally_session_configuration: Option<TallySessionConfiguration>,
    /// Variables every report of the run gets besides its data: the event's
    /// zone (`electionEventTimezone`) and its timezone texts
    /// (VOTE-LIFECYCLE). A report's own data of the same name wins.
    #[serde(default)]
    pub template_variables: serde_json::Map<String, Value>,
    /// Each election's zone, by election id: a report's
    /// `electionTimezone`.
    #[serde(default)]
    pub election_time_zones: HashMap<String, String>,
    /// How many copies each report is printed in. Its HTML and PDF then
    /// hold them one after another, each named in
    /// `execution_annotations.copy_number` and `copy_total`. Absent: one.
    #[serde(default)]
    pub copies: Option<u32>,
    /// The signed configuration the event was imported from. Each report
    /// then gets `report-manifest.json`, the hash manifest of its files,
    /// beside them.
    #[serde(default)]
    pub configuration: Option<ConfigurationStamp>,
    /// Which reports to render. Configs written before it existed lack it,
    /// and configs written by a newer version may name one this version
    /// doesn't know: both render every report.
    #[serde(default, deserialize_with = "deserialize_lenient_tally_reports_policy")]
    pub tally_reports_policy: Option<TallyReportsPolicy>,
}

impl PipeConfigGenerateReports {
    pub fn get_tally_reports_policy(&self) -> TallyReportsPolicy {
        self.tally_reports_policy.clone().unwrap_or_default()
    }
}

#[derive(Serialize, Deserialize, Debug, Default, EnumString)]
pub enum CandidatesOrderPolicy {
    #[default]
    SortByWinningPosition,
    AsInBallot,
}

#[derive(Serialize, Deserialize, Debug, Default)]
pub struct ContestReportConfig {
    pub candidates_order: CandidatesOrderPolicy,
}

pub const CONTEST_REPORT_CONFIG: &'static str = "sequent:velvet:contest-report-config";

#[cfg(test)]
mod tests {
    use super::*;

    fn config_json() -> Value {
        json!({
            "enable_pdfs": false,
            "report_content_template": null,
            "pdf_options": null,
            "execution_annotations": {},
            "system_template": "",
            "extra_data": {},
            "tally_type": "ELECTORAL_RESULTS",
            "tally_session_configuration": null
        })
    }

    #[test]
    fn a_config_written_before_the_reports_policy_renders_every_report() {
        let config: PipeConfigGenerateReports = serde_json::from_value(config_json()).unwrap();

        assert_eq!(config.tally_reports_policy, None);
        assert_eq!(config.get_tally_reports_policy(), TallyReportsPolicy::ALL);
    }

    #[test]
    fn a_config_with_a_reports_policy_this_version_does_not_know_renders_every_report() {
        for policy in [json!("a-newer-policy"), json!(7), Value::Null] {
            let mut config = config_json();
            config["tally_reports_policy"] = policy;
            let config: PipeConfigGenerateReports = serde_json::from_value(config).unwrap();

            assert_eq!(config.get_tally_reports_policy(), TallyReportsPolicy::ALL);
        }
    }

    #[test]
    fn the_tally_reports_policy_is_written_by_its_code() {
        let config = serde_json::to_value(PipeConfigGenerateReports {
            tally_reports_policy: Some(TallyReportsPolicy::NO_AREA_REPORTS),
            ..Default::default()
        })
        .unwrap();

        assert_eq!(config["tally_reports_policy"], json!("no-area-reports"));
        assert_eq!(
            serde_json::from_value::<PipeConfigGenerateReports>(config)
                .unwrap()
                .get_tally_reports_policy(),
            TallyReportsPolicy::NO_AREA_REPORTS
        );
    }
}
