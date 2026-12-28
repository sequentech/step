// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::{types::hasura_types::*, utils::read_config::read_config};
use clap::Args;
use colored::Colorize;
use graphql_client::{GraphQLQuery, Response};
use sequent_core::types::ceremonies::TallyResolution;
use serde::{Deserialize, Serialize};

#[derive(Args)]
#[command(about = "Submit tally resolutions", long_about = None)]
pub struct SubmitTallyResolution {
    /// Election event id
    #[arg(long)]
    election_event_id: String,

    /// Tally session id
    #[arg(long)]
    tally_id: String,

    /// Tally resolutions in format: contest_id:candidate_id (can be repeated)
    #[arg(long = "resolution", value_name = "CONTEST_ID:CANDIDATE_ID")]
    resolutions: Vec<String>,

    /// The tie-break record the resolution decides (its
    /// `tally_session_resolution` id), with a single --resolution. A tie for
    /// several seats has one record per seat: name the record to revise any
    /// but the most recent decision. Without it the resolution goes to the
    /// contest's pending record, else to its most recent one.
    #[arg(long = "resolution-id", value_name = "RESOLUTION_ID")]
    resolution_id: Option<String>,
}

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "src/graphql/schema.json",
    query_path = "src/graphql/submit_tally_resolution.graphql",
    response_derives = "Debug,Clone,Deserialize,Serialize"
)]
pub struct SubmitTallyResolutionMutation;

impl SubmitTallyResolution {
    /// The resolutions to submit, from `--resolution` and `--resolution-id`.
    pub fn parse_resolutions(&self) -> Result<Vec<TallyResolution>, String> {
        let mut resolutions = Vec::new();
        for res_str in &self.resolutions {
            let parts: Vec<&str> = res_str.split(':').collect();
            if parts.len() != 2 {
                return Err(format!(
                    "Invalid resolution format: {}. Expected format: contest_id:candidate_id",
                    res_str
                ));
            }
            resolutions.push(TallyResolution {
                contest_id: parts[0].to_string(),
                selected_candidate_id: parts[1].to_string(),
                resolution_id: None,
            });
        }

        if resolutions.is_empty() {
            return Err(
                "At least one resolution is required. Use --resolution CONTEST_ID:CANDIDATE_ID"
                    .to_string(),
            );
        }
        if let Some(resolution_id) = &self.resolution_id {
            let [resolution] = resolutions.as_mut_slice() else {
                return Err(format!(
                    "--resolution-id names the record of a single --resolution, not of {}",
                    resolutions.len()
                ));
            };
            resolution.resolution_id = Some(resolution_id.clone());
        }
        Ok(resolutions)
    }

    pub fn run(&self) {
        let resolutions = match self.parse_resolutions() {
            Ok(resolutions) => resolutions,
            Err(err) => {
                eprintln!("Error! {err}");
                return;
            }
        };

        match submit_tally_resolution(&self.election_event_id, &self.tally_id, resolutions) {
            Ok(count) => {
                println!(
                    "{}",
                    format!("Success! {} tally resolution(s) submitted.", count).green()
                );
            }
            Err(err) => {
                eprintln!("Error! Failed to submit resolutions: {}", err)
            }
        }
    }
}

/// The variables of the `submit_tally_resolution` action for `resolutions`.
pub fn request_variables(
    election_event_id: &str,
    tally_id: &str,
    resolutions: Vec<TallyResolution>,
) -> submit_tally_resolution_mutation::Variables {
    submit_tally_resolution_mutation::Variables {
        election_event_id: election_event_id.to_string(),
        tally_session_id: tally_id.to_string(),
        resolutions: resolutions
            .into_iter()
            .map(|r| submit_tally_resolution_mutation::TallyResolutionInput {
                contest_id: r.contest_id,
                selected_candidate_id: r.selected_candidate_id,
                resolution_id: r.resolution_id,
            })
            .collect(),
    }
}

pub fn submit_tally_resolution(
    election_event_id: &str,
    tally_id: &str,
    resolutions: Vec<TallyResolution>,
) -> Result<usize, Box<dyn std::error::Error>> {
    let config = read_config()?;
    let client = reqwest::blocking::Client::new();

    let request_body = SubmitTallyResolutionMutation::build_query(request_variables(
        election_event_id,
        tally_id,
        resolutions,
    ));

    let response = client
        .post(&config.endpoint_url)
        .bearer_auth(config.auth_token)
        .json(&request_body)
        .send()?;

    if response.status().is_success() {
        let response_body: Response<submit_tally_resolution_mutation::ResponseData> =
            response.json()?;
        if let Some(data) = response_body.data {
            if let Some(result) = data.submit_tally_resolution {
                Ok(result.resolved_count as usize)
            } else {
                Err(Box::from("failed submitting tally resolutions"))
            }
        } else if let Some(errors) = response_body.errors {
            let error_messages: Vec<String> = errors.into_iter().map(|e| e.message).collect();
            Err(Box::from(error_messages.join(", ")))
        } else {
            Err(Box::from("Unknown error occurred"))
        }
    } else {
        let status = response.status();
        let error_message = response.text()?;
        let error = format!("HTTP Status: {}\nError Message: {}", status, error_message);
        Err(Box::from(error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use serde_json::json;

    #[derive(Parser)]
    struct Arguments {
        #[command(flatten)]
        submit: SubmitTallyResolution,
    }

    fn parse(extra: &[&str]) -> Result<Vec<TallyResolution>, String> {
        let mut args = vec!["cli", "--election-event-id", "event", "--tally-id", "tally"];
        args.extend_from_slice(extra);
        Arguments::try_parse_from(args)
            .map_err(|err| err.to_string())?
            .submit
            .parse_resolutions()
    }

    fn body(resolutions: Vec<TallyResolution>) -> serde_json::Value {
        serde_json::to_value(SubmitTallyResolutionMutation::build_query(
            request_variables("event", "tally", resolutions),
        ))
        .unwrap()
    }

    #[test]
    fn a_resolution_without_a_record_leaves_the_record_to_windmill() {
        let resolutions = parse(&["--resolution", "contest:ada", "--resolution", "other:bo"])
            .expect("two resolutions");
        assert!(resolutions.iter().all(|r| r.resolution_id.is_none()));
        assert_eq!(
            body(resolutions)["variables"],
            json!({
                "election_event_id": "event",
                "tally_session_id": "tally",
                "resolutions": [
                    {"contest_id": "contest", "selected_candidate_id": "ada", "resolution_id": null},
                    {"contest_id": "other", "selected_candidate_id": "bo", "resolution_id": null},
                ],
            })
        );
    }

    #[test]
    fn the_resolution_id_names_the_record_the_resolution_revises() {
        let resolutions = parse(&["--resolution", "contest:cy", "--resolution-id", "seat-1"])
            .expect("one named resolution");
        let request = body(resolutions);
        assert_eq!(
            request["variables"]["resolutions"],
            json!([{"contest_id": "contest", "selected_candidate_id": "cy", "resolution_id": "seat-1"}])
        );
        assert_eq!(request["operationName"], "SubmitTallyResolutionMutation");
    }

    #[test]
    fn the_resolution_id_needs_exactly_one_resolution() {
        let several = parse(&[
            "--resolution",
            "contest:cy",
            "--resolution",
            "other:bo",
            "--resolution-id",
            "seat-1",
        ])
        .expect_err("two resolutions and one record");
        assert!(
            several.contains("single --resolution, not of 2"),
            "{several}"
        );
        let none = parse(&["--resolution-id", "seat-1"]).expect_err("no resolution");
        assert!(
            none.contains("At least one resolution is required"),
            "{none}"
        );
        let malformed = parse(&["--resolution", "contest"]).expect_err("no candidate");
        assert!(
            malformed.contains("Invalid resolution format"),
            "{malformed}"
        );
    }
}
