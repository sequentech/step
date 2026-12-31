// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::pipes::do_tally::counting_algorithm::utils::AreaBallotStyles;
use crate::pipes::error::{Error, Result};
use crate::pipes::pipe_inputs::{
    batch_file_name, list_batch_files, remove_batch_files, write_json, InputElectionConfig,
    JsonLayout, PipeInputs, BALLOTS_FILE,
};
use crate::pipes::Pipe;
use num_bigint::BigUint;
use sequent_core::ballot::{Contest, MultiContestEncodingMode};
use sequent_core::ballot_codec::multi_ballot::{
    BallotChoices, DecodedBallotChoices, MultiBallotCodecContext,
};
use sequent_core::plaintext::{
    map_decoded_ballot_choices_to_decoded_contests, DecodedVoteChoice, DecodedVoteContest,
};
use uuid::Uuid;

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::BufRead;
use std::path::Path;

use std::str::FromStr;
use tracing::{info, instrument, trace, warn};

use crate::pipes::pipe_name::{PipeName, PipeNameOutputDir};

pub const OUTPUT_DECODED_BALLOTS_FILE: &str = "decoded_mcballots.json";
pub const OUTPUT_DECODED_CONTEST_BALLOTS_FILE: &str = "decoded_ballots.json";

pub struct DecodeMCBallots {
    pub pipe_inputs: PipeInputs,
}

impl DecodeMCBallots {
    #[instrument(skip_all, name = "DecodeMCBallots::new")]
    pub fn new(pipe_inputs: PipeInputs) -> Self {
        Self { pipe_inputs }
    }
}

impl DecodeMCBallots {
    #[instrument(err, skip(contests))]
    fn decode_ballots(
        path: &Path,
        contests: &Vec<Contest>,
        include_decline_to_vote: bool,
        include_blank_ballots: bool,
        mode: MultiContestEncodingMode,
        serial_number_counter: &mut u32,
    ) -> Result<Vec<DecodedBallotChoices>> {
        let file = fs::File::open(path).map_err(|e| Error::FileAccess(path.to_path_buf(), e))?;
        let reader = std::io::BufReader::new(file);
        let mut decoded_ballots: Vec<DecodedBallotChoices> = vec![];

        // The codec context only depends on the contest configurations, so
        // it is built once, on the first ballot, and reused for every other
        // ballot in the file.
        let mut codec_context: Option<MultiBallotCodecContext> = None;

        for line in reader.lines() {
            let line = line?;

            let plaintext = BigUint::from_str(&line);

            if let Err(error) = &plaintext {
                if error.to_string() == "cannot parse integer from empty string" {
                    continue;
                }
            }

            let context = match codec_context.as_mut() {
                Some(context) => context,
                None => {
                    let context = MultiBallotCodecContext::new(
                        contests,
                        include_decline_to_vote,
                        include_blank_ballots,
                        mode,
                    )
                    .map_err(|_| Error::UnexpectedError("Wrong ballot format".into()))?;
                    codec_context.get_or_insert(context)
                }
            };

            // A line that is not a number, such as MALFORMED_PLAINTEXT_LINE, or a
            // value that does not fit the ballot layout stands for a plaintext
            // that did not decode.
            let decoded = match plaintext {
                Ok(plaintext) => BallotChoices::decode_from_bigint_with_context(
                    context,
                    &plaintext,
                    Some(serial_number_counter),
                ),
                Err(error) => Err(error.to_string()),
            };
            let decoded = match decoded {
                Ok(decoded) => decoded,
                Err(error) => {
                    warn!("Counting an undecodable ballot as invalid: {error}");
                    context.undecodable_ballot(Some(serial_number_counter))
                }
            };

            decoded_ballots.push(decoded);
        }

        Ok(decoded_ballots)
    }

    // contest_id -> (area_id -> dvc)
    #[instrument(skip_all)]
    fn get_contest_dvc_map(
        election_input: &InputElectionConfig,
    ) -> HashMap<String, HashMap<String, DecodedVoteChoice>> {
        let mut ret = HashMap::new();

        for contest in &election_input.contest_list {
            let mut map = HashMap::new();
            for candidate in &contest.contest.candidates {
                let choice = DecodedVoteChoice {
                    id: candidate.id.clone(),
                    selected: -1,
                    write_in_text: None,
                };
                map.insert(candidate.id.clone(), choice);
            }

            ret.insert(contest.id.to_string(), map);
        }

        ret
    }
}

impl Pipe for DecodeMCBallots {
    // FIXME This method is horrid
    #[instrument(err, skip_all, name = "DecodeMultiBallots::exec")]
    fn exec(&self) -> Result<()> {
        let mut serial_number_counter = 1;
        for election_input in &self.pipe_inputs.election_list {
            // In area id order, so that serial numbers are the same on every run.
            let mut area_contest_map: Vec<_> =
                election_input.get_area_contest_map().into_iter().collect();
            area_contest_map.sort_by_key(|(area_id, _)| *area_id);
            let ballot_styles = AreaBallotStyles::new(&election_input.ballot_styles);
            let mut areas_without_ballots = 0usize;
            // contest_id -> (area_id -> dvc)
            let contest_dvc_map: HashMap<String, HashMap<String, DecodedVoteChoice>> =
                Self::get_contest_dvc_map(election_input);
            // (contest_id, area_id, batch multiplier) -> dvc
            let mut output_map: HashMap<(String, Uuid, u64), Vec<DecodedVoteContest>> =
                HashMap::new();

            for (area_id, unsorted_contests) in area_contest_map {
                // One area's contests at a time: the codec takes owned ones.
                let mut contests: Vec<Contest> = unsorted_contests
                    .contests
                    .iter()
                    .map(|contest| Contest::clone(contest))
                    .collect();
                contests.sort_by_key(|c| c.id.clone());
                let area_ballots_dir = PipeInputs::mcballots_path(
                    self.pipe_inputs.root_path_ballots.as_path(),
                    &election_input.id,
                    &area_id,
                );

                let include_decline_to_vote = election_input
                    .presentation
                    .as_ref()
                    .and_then(|presentation| presentation.decline_to_vote_policy.clone())
                    == Some(sequent_core::ballot::DeclineToVotePolicy::ENABLED);

                let include_blank_ballots = election_input
                    .presentation
                    .as_ref()
                    .and_then(|presentation| presentation.blank_ballots_policy.clone())
                    == Some(sequent_core::ballot::BlankBallotsPolicy::ENABLED);

                // Resolved election-wide at publication time, so every ballot style for
                // this election carries the same value; look it up by area anyway in case
                // that ever stops being true.
                let area_ballot_style = ballot_styles
                    .get(&area_id)
                    .ok_or(Error::AreaConfigNotFound(area_id))?;

                // `None` means the style predates the encoding-mode field, so it can only
                // have been produced by the legacy layout. `create_ballot_style` always
                // writes `Some(..)`, so a new style never lands here.
                let multi_contest_encoding_mode = area_ballot_style
                    .multi_contest_encoding_mode()
                    .unwrap_or_default();

                let output_dir = PipeInputs::mcballots_path(
                    self.pipe_inputs
                        .cli
                        .output_dir
                        .join(PipeNameOutputDir::DecodeMCBallots.as_ref())
                        .as_path(),
                    &election_input.id,
                    &area_id,
                );
                remove_batch_files(&output_dir, OUTPUT_DECODED_BALLOTS_FILE)?;
                for contest in &contests {
                    let contest_uuid = Uuid::from_str(&contest.id).map_err(|e| {
                        Error::UnexpectedError(format!(
                            "Could not parse uuid for contest {}, {}",
                            contest.id, e
                        ))
                    })?;
                    remove_batch_files(
                        &PipeInputs::build_path(
                            self.pipe_inputs
                                .cli
                                .output_dir
                                .join(PipeNameOutputDir::DecodeBallots.as_ref())
                                .as_path(),
                            &election_input.id,
                            Some(&contest_uuid),
                            Some(&area_id),
                        ),
                        OUTPUT_DECODED_CONTEST_BALLOTS_FILE,
                    )?;
                }

                // One file, unless the area's ballots were split into weight
                // batches: then one per batch, each decoded on its own and
                // written under its batch's name for do_tally to count.
                let ballot_files = list_batch_files(&area_ballots_dir, BALLOTS_FILE)?;
                if ballot_files.is_empty() {
                    trace!(
                        "[{}] File not found: {} -- Not processed",
                        PipeName::DecodeMCBallots.as_ref(),
                        area_ballots_dir.join(BALLOTS_FILE).display()
                    );
                    areas_without_ballots += 1;
                    continue;
                }

                for (path_ballots, multiplier) in ballot_files {
                    let decoded_ballots = Self::decode_ballots(
                        path_ballots.as_path(),
                        &contests,
                        include_decline_to_vote,
                        include_blank_ballots,
                        multi_contest_encoding_mode,
                        &mut serial_number_counter,
                    )?;

                    // output multi contest ballots, will be read by mcballot_receipt pipe

                    fs::create_dir_all(&output_dir)?;
                    let output_path =
                        output_dir.join(batch_file_name(OUTPUT_DECODED_BALLOTS_FILE, multiplier));
                    let file = File::create(&output_path)
                        .map_err(|e| Error::FileAccess(output_path, e))?;

                    write_json(file, &decoded_ballots, JsonLayout::Compact)?;

                    // accumulate per-contest ballots

                    for dbc in decoded_ballots {
                        let decoded_contests =
                            map_decoded_ballot_choices_to_decoded_contests(dbc.clone(), &contests)
                                .map_err(|err| Error::UnexpectedError(err))?;

                        for decoded_contest in decoded_contests {
                            output_map
                                .entry((
                                    decoded_contest.contest_id.clone(),
                                    area_id.clone(),
                                    multiplier,
                                ))
                                .or_default()
                                .push(decoded_contest);
                        }
                    }
                }
            }

            if areas_without_ballots > 0 {
                info!(
                    "[{}] election {}: {} areas have no ballots file -- Not processed",
                    PipeName::DecodeMCBallots.as_ref(),
                    election_input.id,
                    areas_without_ballots
                );
            }

            // output ballots in the normal format to allow non adapted pipes to execute transparently

            for ((contest_id, area_id, multiplier), dvcs) in output_map {
                let contest_uuid = Uuid::from_str(&contest_id).map_err(|e| {
                    Error::UnexpectedError(format!(
                        "Could not parse uuid for contest {}, {}",
                        contest_id, e
                    ))
                })?;

                let mut output_path = PipeInputs::build_path(
                    self.pipe_inputs
                        .cli
                        .output_dir
                        // Important: we are outputing decoded votes to the folder where
                        // further pipes are expecting them, but this folder is normally written to
                        // by the decode_ballots pipe (as opposed to this pipe, decode_mcballots)
                        .join(PipeNameOutputDir::DecodeBallots.as_ref())
                        .as_path(),
                    &election_input.id,
                    Some(&contest_uuid),
                    Some(&area_id),
                );

                fs::create_dir_all(&output_path)?;
                output_path.push(batch_file_name(
                    OUTPUT_DECODED_CONTEST_BALLOTS_FILE,
                    multiplier,
                ));
                let file =
                    File::create(&output_path).map_err(|e| Error::FileAccess(output_path, e))?;

                write_json(file, &dvcs, JsonLayout::Compact)?;
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::ballot_styles::generate_ballot_style;
    use crate::fixtures::contests::get_contest_1;
    use crate::pipes::pipe_inputs::MALFORMED_PLAINTEXT_LINE;
    use sequent_core::ballot_codec::multi_ballot::{
        ContestChoice, ContestChoices, DecodedContestChoice,
    };
    use sequent_core::types::ceremonies::CountingAlgType;
    use std::io::Write;

    /// A value beyond the ballot layout and a line that is not a number are
    /// counted as implicitly invalid ballots in every contest. The ballots
    /// around them still decode and every ballot takes a serial number.
    #[test]
    fn decode_mcballots_counts_undecodable_lines_as_invalid() {
        let tenant_id = Uuid::new_v4();
        let election_event_id = Uuid::new_v4();
        let election_id = Uuid::new_v4();
        let mut contests = vec![
            get_contest_1(&tenant_id, &election_event_id, &election_id),
            get_contest_1(&tenant_id, &election_event_id, &election_id),
        ];
        contests.sort_by_key(|contest| contest.id.clone());
        let mode = MultiContestEncodingMode::default();

        let ballot = BallotChoices::new(
            false,
            false,
            contests
                .iter()
                .map(|contest| {
                    ContestChoices::new(
                        contest.id.clone(),
                        vec![ContestChoice::new(contest.candidates[0].id.clone(), 0)],
                        false,
                    )
                })
                .collect(),
            CountingAlgType::PluralityAtLarge,
        );
        let style = generate_ballot_style(
            &tenant_id,
            &election_event_id,
            &election_id,
            &Uuid::new_v4(),
            contests.clone(),
        );
        let encoded = ballot
            .encode_to_bigint(&style)
            .expect("ballot should encode");

        let context = MultiBallotCodecContext::new(&contests, false, false, mode)
            .expect("context should build");
        let capacity: BigUint = context
            .bases
            .iter()
            .map(|base| BigUint::from(*base))
            .product();

        let mut file = tempfile::NamedTempFile::new().expect("temp file");
        writeln!(
            file,
            "{encoded}\n{capacity}\n{MALFORMED_PLAINTEXT_LINE}\n\n{encoded}\n"
        )
        .expect("write ballots");
        let mut serial_number_counter = 1;

        let decoded = DecodeMCBallots::decode_ballots(
            file.path(),
            &contests,
            false,
            false,
            mode,
            &mut serial_number_counter,
        )
        .expect("ballots should decode");

        assert_eq!(decoded.len(), 4);
        assert_eq!(serial_number_counter, 5);
        for index in [0, 3] {
            for (contest, contest_choices) in contests.iter().zip(&decoded[index].choices) {
                assert!(contest_choices.invalid_errors.is_empty());
                assert_eq!(
                    contest_choices.choices,
                    vec![DecodedContestChoice(contest.candidates[0].id.clone())]
                );
            }
        }
        for index in [1, 2] {
            assert_eq!(
                decoded[index],
                context.undecodable_ballot(Some(&mut (index as u32 + 1)))
            );
            assert_eq!(decoded[index].choices.len(), contests.len());
            assert!(decoded[index]
                .choices
                .iter()
                .all(|contest_choices| contest_choices.choices.is_empty()
                    && !contest_choices.invalid_errors.is_empty()));
        }
    }
}
