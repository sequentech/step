// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::pipes::error::{Error, Result};
use crate::pipes::pipe_inputs::{write_json, JsonLayout, PipeInputs, BALLOTS_FILE};
use crate::pipes::Pipe;
use num_bigint::BigUint;
use sequent_core::ballot::Contest;
use sequent_core::ballot_codec::BigUIntCodec;
use sequent_core::plaintext::DecodedVoteContest;

use std::fs::{self, File};
use std::io::BufRead;
use std::path::Path;

use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use tracing::{info, instrument, trace, warn};

use rayon::prelude::*;

use crate::pipes::pipe_name::{PipeName, PipeNameOutputDir};

pub const OUTPUT_DECODED_BALLOTS_FILE: &str = "decoded_ballots.json";

pub struct DecodeBallots {
    pub pipe_inputs: PipeInputs,
}

impl DecodeBallots {
    #[instrument(skip_all, name = "DecodeBallots::new")]
    pub fn new(pipe_inputs: PipeInputs) -> Self {
        Self { pipe_inputs }
    }
}

impl DecodeBallots {
    #[instrument(err, skip(contest))]
    fn decode_ballots(path: &Path, contest: &Contest) -> Result<Vec<DecodedVoteContest>> {
        let file = fs::File::open(path).map_err(|e| Error::FileAccess(path.to_path_buf(), e))?;
        let reader = std::io::BufReader::new(file);
        let mut decoded_ballots: Vec<DecodedVoteContest> = vec![];

        for line in reader.lines() {
            let line = line?;

            let plaintext = BigUint::from_str(&line);

            if let Err(error) = &plaintext {
                if error.to_string() == "cannot parse integer from empty string" {
                    continue;
                }
            }

            let decoded_vote = match plaintext {
                Ok(plaintext) => contest
                    .decode_plaintext_contest_bigint(&plaintext)
                    .map_err(|_| Error::UnexpectedError("Wrong ballot format".into()))?,
                // A line that is not a number, such as MALFORMED_PLAINTEXT_LINE,
                // stands for a plaintext that did not decode.
                Err(_) => {
                    warn!(
                        "Counting an undecodable ballot of contest {} as invalid",
                        contest.id
                    );
                    DecodedVoteContest::undecodable(contest)
                }
            };

            decoded_ballots.push(decoded_vote);
        }

        Ok(decoded_ballots)
    }
}

impl Pipe for DecodeBallots {
    #[instrument(err, skip_all, name = "DecodeBallots::exec")]
    fn exec(&self) -> Result<()> {
        let tasks: Vec<_> = self
            .pipe_inputs
            .election_list
            .iter()
            .flat_map(|election_input| {
                election_input
                    .contest_list
                    .iter()
                    .flat_map(move |contest_input| {
                        contest_input
                            .area_list
                            .iter()
                            .map(move |area_input| (election_input, contest_input, area_input))
                    })
            })
            .collect();

        let areas_without_ballots = AtomicUsize::new(0);
        tasks.par_iter().try_for_each(
            |(election_input, contest_input, area_input)| -> Result<()> {
                let path_ballots = PipeInputs::build_path(
                    self.pipe_inputs.root_path_ballots.as_path(),
                    &election_input.id,
                    Some(&contest_input.id),
                    Some(&area_input.id),
                )
                .join(BALLOTS_FILE);

                let has_ballots = path_ballots
                    .try_exists()
                    .map_err(|e| Error::FileAccess(path_ballots.clone(), e))?;
                if !has_ballots {
                    areas_without_ballots.fetch_add(1, Ordering::Relaxed);
                    trace!(
                        "[{}] File not found: {} -- Not processed",
                        PipeName::DecodeBallots.as_ref(),
                        path_ballots.display()
                    );
                    return Ok(());
                }

                let decoded_ballots =
                    DecodeBallots::decode_ballots(path_ballots.as_path(), &contest_input.contest)?;

                let mut output_path = PipeInputs::build_path(
                    self.pipe_inputs
                        .cli
                        .output_dir
                        .join(PipeNameOutputDir::DecodeBallots.as_ref())
                        .as_path(),
                    &election_input.id,
                    Some(&contest_input.id),
                    Some(&area_input.id),
                );

                fs::create_dir_all(&output_path)?;
                output_path.push(OUTPUT_DECODED_BALLOTS_FILE);
                let file = File::create(&output_path)
                    .map_err(|e| Error::FileAccess(output_path.clone(), e))?;

                write_json(file, &decoded_ballots, JsonLayout::Compact)
            },
        )?;

        let areas_without_ballots = areas_without_ballots.into_inner();
        if areas_without_ballots > 0 {
            info!(
                "[{}] {} of {} area-contests have no ballots file -- Not processed",
                PipeName::DecodeBallots.as_ref(),
                areas_without_ballots,
                tasks.len()
            );
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::contests::get_contest_1;
    use crate::pipes::pipe_inputs::MALFORMED_PLAINTEXT_LINE;
    use sequent_core::plaintext::DecodedVoteChoice;
    use std::io::Write;
    use uuid::Uuid;

    /// A line that does not decode into a ballot is counted as an implicitly
    /// invalid ballot, and the lines around it still decode.
    #[test]
    fn decode_ballots_counts_malformed_line_as_invalid() {
        let contest = get_contest_1(&Uuid::new_v4(), &Uuid::new_v4(), &Uuid::new_v4());
        let vote = DecodedVoteContest {
            contest_id: contest.id.clone(),
            is_explicit_invalid: false,
            is_decline_to_vote: false,
            is_blank_ballot: false,
            invalid_errors: vec![],
            invalid_alerts: vec![],
            choices: contest
                .candidates
                .iter()
                .enumerate()
                .map(|(index, candidate)| DecodedVoteChoice {
                    id: candidate.id.clone(),
                    selected: if index == 0 { 0 } else { -1 },
                    write_in_text: None,
                })
                .collect(),
        };
        let encoded = contest
            .encode_plaintext_contest_bigint(&vote)
            .expect("vote should encode");
        let mut file = tempfile::NamedTempFile::new().expect("temp file");
        writeln!(
            file,
            "{encoded}\n{MALFORMED_PLAINTEXT_LINE}\nnot-a-number\n{encoded}\n"
        )
        .expect("write ballots");

        let decoded =
            DecodeBallots::decode_ballots(file.path(), &contest).expect("ballots should decode");

        assert_eq!(decoded.len(), 4);
        for index in [0, 3] {
            assert!(!decoded[index].is_invalid());
            assert!(decoded[index]
                .choices
                .iter()
                .any(|choice| choice.id == contest.candidates[0].id && choice.is_selected()));
        }
        for index in [1, 2] {
            assert!(decoded[index].is_invalid());
            assert!(!decoded[index].is_explicit_invalid);
            assert_eq!(decoded[index], DecodedVoteContest::undecodable(&contest));
        }
    }
}
