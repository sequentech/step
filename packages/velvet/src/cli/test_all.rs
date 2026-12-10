// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::config::generate_reports::PipeConfigGenerateReports;
use crate::config::Config;
use crate::fixtures::ballot_styles::generate_ballot_style;
use crate::fixtures::TestFixture;
use crate::pipes::pipe_inputs::BALLOTS_FILE;
use crate::pipes::pipe_name::PipeName;
use anyhow::{Error, Result};
use sequent_core::ballot::*;
use sequent_core::ballot_codec::multi_ballot::{BallotChoices, ContestChoices};
use sequent_core::ballot_codec::BigUIntCodec;
use sequent_core::plaintext::{DecodedVoteChoice, DecodedVoteContest};
use sequent_core::types::ceremonies::CountingAlgType;
use sequent_core::types::hasura::core::TallySessionConfiguration;
use sequent_core::util::voting_screen::{
    check_voting_error_dialog_util, check_voting_not_allowed_next_util, get_contest_plurality,
    get_decoded_contest_plurality,
};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::str::FromStr;
use tracing::instrument;
use uuid::Uuid;

#[instrument(skip_all)]
pub fn generate_ballots(
    fixture: &TestFixture,
    election_num: u32,
    contest_num: u32,
    area_num: u32,
    ballots_num: u32,
) -> Result<()> {
    assert!(
        !(ballots_num > 0 && ballots_num < 20),
        "ballots_num should be at least 20"
    );

    let election_event_id = Uuid::new_v4();

    (0..election_num).try_for_each(|_| {
        let areas: Vec<Uuid> = (0..area_num).map(|_| Uuid::new_v4()).collect();
        let mut election = fixture.create_election_config(&election_event_id, areas)?;
        election.ballot_styles.clear();

        (0..contest_num).try_for_each(|_| {
            let contest = fixture.create_contest_config(
                &election.tenant_id,
                &election_event_id,
                &election.id,
            )?;
            (0..area_num).try_for_each(|index| {
                let area_config = fixture.create_area_config(
                    &election.tenant_id,
                    &election_event_id,
                    &election.id,
                    &Uuid::from_str(&contest.id).unwrap(),
                    100,
                    0,
                    None,
                    election
                        .areas
                        .get(index as usize)
                        .cloned()
                        .map(|val| val.id),
                )?;

                election.ballot_styles.push(generate_ballot_style(
                    &election.tenant_id,
                    &election.election_event_id,
                    &election.id,
                    &area_config.id,
                    vec![contest.clone()],
                ));

                let file = fixture
                    .input_dir_ballots
                    .join(format!("election__{}", &election.id))
                    .join(format!("contest__{}", &contest.id))
                    .join(format!("area__{}", area_config.id));

                if index == 1 {
                    // skip 1 ballot file
                    return Ok(());
                }

                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .append(true)
                    .create(true)
                    .open(file.join(BALLOTS_FILE))?;

                (0..ballots_num).try_for_each(|i| {
                    let mut choices = vec![
                        DecodedVoteChoice {
                            id: "0".to_owned(),
                            selected: -1,
                            write_in_text: None,
                        },
                        DecodedVoteChoice {
                            id: "1".to_owned(),
                            selected: -1,
                            write_in_text: None,
                        },
                        DecodedVoteChoice {
                            id: "2".to_owned(),
                            selected: -1,
                            write_in_text: None,
                        },
                        DecodedVoteChoice {
                            id: "3".to_owned(),
                            selected: -1,
                            write_in_text: None,
                        },
                        DecodedVoteChoice {
                            id: "4".to_owned(),
                            selected: -1,
                            write_in_text: None,
                        },
                    ];

                    let mut plaintext_prepare = DecodedVoteContest {
                        contest_id: contest.id.clone(),
                        is_explicit_invalid: false,
                        is_decline_to_vote: false,
                        is_blank_ballot: false,
                        invalid_errors: vec![],
                        invalid_alerts: vec![],
                        choices: vec![],
                    };

                    match i {
                        1 => choices[0].selected = 0,
                        2 => choices[1].selected = 0,
                        3 => choices[2].selected = 0,
                        4 => choices[3].selected = 0,
                        5 => choices[4].selected = 0,
                        6 => choices[0].selected = 0,
                        7 => choices[0].selected = 0,
                        8 => choices[3].selected = 0,
                        9 => choices[3].selected = 0,
                        10 => (),
                        11 => (),
                        12 => (),
                        14 => {
                            choices[2].selected = 0;
                            choices[3].selected = 42;
                        }
                        15 => {
                            choices[3].selected = 42;
                        }
                        _ => choices[1].selected = 0,
                    }

                    plaintext_prepare.choices = choices;

                    let plaintext = contest
                        .encode_plaintext_contest_bigint(&plaintext_prepare)
                        .unwrap();

                    writeln!(file, "{}", plaintext)?;

                    Ok::<(), Error>(())
                })?;

                Ok::<(), Error>(())
            })?;

            Ok::<(), Error>(())
        })?;

        Ok::<(), Error>(())
    })?;

    Ok(())
}

#[instrument(skip_all)]
pub fn generate_mcballots(
    fixture: &TestFixture,
    election_num: u32,
    contest_num: u32,
    area_num: u32,
    ballots_num: u32,
) -> Result<()> {
    generate_mcballots_with_blank(
        fixture,
        election_num,
        contest_num,
        area_num,
        ballots_num,
        false,
    )
}

/// Ballot indices generated fully blank in every contest by
/// `generate_mcballots_with_blank`'s inner loop below, when
/// `enable_blank_ballots` is set.
const BLANK_BALLOT_INDICES: [u32; 3] = [10, 11, 12];

#[instrument(skip_all)]
pub fn generate_mcballots_with_blank(
    fixture: &TestFixture,
    election_num: u32,
    contest_num: u32,
    area_num: u32,
    ballots_num: u32,
    enable_blank_ballots: bool,
) -> Result<()> {
    assert!(
        !(ballots_num > 0 && ballots_num < 20),
        "ballots_num should be at least 20"
    );

    if enable_blank_ballots {
        // The "generate-reports" pipe only surfaces ballot-level policies
        // like blank ballots when it believes the election encrypts whole
        // ballots together; wire that into the fixture's shared pipe
        // config, mirroring how a real tally session configuration does.
        let config_str = fs::read_to_string(&fixture.config_path)?;
        let mut config: Config = serde_json::from_str(&config_str)?;
        for stage in config.stages.stages_def.values_mut() {
            for pipe_config in &mut stage.pipeline {
                if pipe_config.pipe == PipeName::GenerateReports {
                    let gen_reports_config = PipeConfigGenerateReports {
                        tally_session_configuration: Some(TallySessionConfiguration {
                            contest_encryption_policy: Some(
                                ContestEncryptionPolicy::MULTIPLE_CONTESTS,
                            ),
                            ..Default::default()
                        }),
                        ..Default::default()
                    };
                    pipe_config.config = Some(serde_json::to_value(gen_reports_config)?);
                }
            }
        }
        fs::write(&fixture.config_path, serde_json::to_string(&config)?)?;
    }

    let election_event_id = Uuid::new_v4();

    (0..election_num).try_for_each(|_| {
        let areas: Vec<Uuid> = (0..area_num).map(|_| Uuid::new_v4()).collect();
        let mut election = fixture.create_election_config(&election_event_id, areas)?;

        if enable_blank_ballots {
            election.presentation = Some(ElectionPresentation {
                blank_ballots_policy: Some(BlankBallotsPolicy::ENABLED),
                ..Default::default()
            });
            let config_path = fixture
                .input_dir_configs
                .join(format!("election__{}", election.id))
                .join("election-config.json");
            fs::write(&config_path, serde_json::to_string(&election)?)?;
        }

        election.ballot_styles.clear();

        let mut dvcs_by_area: HashMap<(String, u32), Vec<DecodedVoteContest>> = HashMap::new();
        let mut contests: Vec<Contest> = vec![];

        (0..contest_num).try_for_each(|_| {
            let contest = fixture.create_contest_config(
                &election.tenant_id,
                &election_event_id,
                &election.id,
            )?;
            contests.push(contest.clone());

            (0..area_num).try_for_each(|index| {
                let area_config = fixture.create_area_config(
                    &election.tenant_id,
                    &election_event_id,
                    &election.id,
                    &Uuid::from_str(&contest.id).unwrap(),
                    100,
                    0,
                    None,
                    election
                        .areas
                        .get(index as usize)
                        .cloned()
                        .map(|val| val.id),
                )?;

                // create the directory for multi-ballots
                let file = fixture
                    .input_dir_ballots
                    .join(format!("election__{}", &election.id))
                    .join(format!("area__{}", area_config.id));
                fs::create_dir_all(&file)?;

                election.ballot_styles.push(generate_ballot_style(
                    &election.tenant_id,
                    &election.election_event_id,
                    &election.id,
                    &area_config.id,
                    vec![contest.clone()],
                ));

                let file = fixture
                    .input_dir_ballots
                    .join(format!("election__{}", &election.id))
                    .join(format!("contest__{}", &contest.id))
                    .join(format!("area__{}", area_config.id));

                if index == 1 {
                    // skip 1 ballot file
                    return Ok(());
                }

                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .append(true)
                    .create(true)
                    .open(file.join(BALLOTS_FILE))?;

                (0..ballots_num).try_for_each(|i| {
                    // (0..2).try_for_each(|i| {
                    let mut choices = vec![
                        DecodedVoteChoice {
                            id: "0".to_owned(),
                            selected: -1,
                            write_in_text: None,
                        },
                        DecodedVoteChoice {
                            id: "1".to_owned(),
                            selected: -1,
                            write_in_text: None,
                        },
                        DecodedVoteChoice {
                            id: "2".to_owned(),
                            selected: -1,
                            write_in_text: None,
                        },
                        DecodedVoteChoice {
                            id: "3".to_owned(),
                            selected: -1,
                            write_in_text: None,
                        },
                        DecodedVoteChoice {
                            id: "4".to_owned(),
                            selected: -1,
                            write_in_text: None,
                        },
                    ];

                    let mut plaintext_prepare = DecodedVoteContest {
                        contest_id: contest.id.clone(),
                        is_explicit_invalid: false,
                        is_decline_to_vote: false,
                        is_blank_ballot: false,
                        invalid_errors: vec![],
                        invalid_alerts: vec![],
                        choices: vec![],
                    };

                    match i {
                        1 => choices[0].selected = 0,
                        2 => choices[1].selected = 0,
                        3 => choices[2].selected = 0,
                        4 => choices[3].selected = 0,
                        5 => choices[4].selected = 0,
                        6 => choices[0].selected = 0,
                        7 => choices[0].selected = 0,
                        8 => choices[3].selected = 0,
                        9 => choices[3].selected = 0,
                        10 => (),
                        11 => (),
                        12 => (),
                        14 => {
                            choices[2].selected = 0;
                            // We are not yet testing errors due to more than max allowed votes
                            // choices[3].selected = 42;
                        }
                        15 => {
                            choices[3].selected = 42;
                        }
                        _ => choices[1].selected = 0,
                    }

                    plaintext_prepare.choices = choices;

                    let area_id = area_config.id.to_string();
                    let key = (area_id, i);
                    if let Some(dvcs) = dvcs_by_area.get_mut(&key) {
                        dvcs.push(plaintext_prepare.clone());
                    } else {
                        dvcs_by_area.insert(key, vec![plaintext_prepare.clone()]);
                    }

                    let plaintext = contest
                        .encode_plaintext_contest_bigint(&plaintext_prepare)
                        .unwrap();

                    writeln!(file, "{}", plaintext)?;

                    Ok::<(), Error>(())
                })?;

                Ok::<(), Error>(())
            })?;

            Ok::<(), Error>(())
        })?;

        let mut ballots = vec![];
        for (key, choices) in dvcs_by_area {
            let is_blank_ballot = enable_blank_ballots && BLANK_BALLOT_INDICES.contains(&key.1);
            let contest_choices = choices
                .iter()
                .map(ContestChoices::from_decoded_vote_contest)
                .collect();
            let ballot = BallotChoices::new(
                false,
                is_blank_ballot,
                contest_choices,
                CountingAlgType::PluralityAtLarge,
            );

            let mut ballot_style = generate_ballot_style(
                &election.tenant_id,
                &election.election_event_id,
                &election.id,
                &Uuid::from_str(&key.0).unwrap(),
                contests.clone(),
            );
            if enable_blank_ballots {
                ballot_style.election_presentation = Some(ElectionPresentation {
                    blank_ballots_policy: Some(BlankBallotsPolicy::ENABLED),
                    ..Default::default()
                });
            }

            let bigint = ballot.encode_to_bigint(&ballot_style).unwrap();

            ballots.push((key, bigint));
        }

        // This step is not essential, but it makes easier to maintain the order
        // of the ballots in the file to match the generated order
        ballots.sort_by(|a, b| a.0 .1.cmp(&b.0 .1));

        for (key, bigint) in ballots {
            let file = fixture
                .input_dir_ballots
                .join(format!("election__{}", &election.id))
                .join(format!("area__{}", key.0));

            let mut file = fs::OpenOptions::new()
                .write(true)
                .append(true)
                .create(true)
                .open(file.join(BALLOTS_FILE))?;

            writeln!(file, "{}", bigint)?;
        }

        Ok::<(), Error>(())
    })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::state::State;
    use crate::cli::CliRun;
    use crate::config::ballot_images_config::PipeConfigBallotImages;
    use crate::fixtures::ballot_styles::generate_ballot_style;
    use crate::fixtures::TestFixture;
    use crate::pipes::ballot_images::BALLOT_IMAGES_OUTPUT_FILE_HTML;
    use crate::pipes::decode_ballots::decode_mcballots;
    use crate::pipes::decode_ballots::OUTPUT_DECODED_BALLOTS_FILE;
    use crate::pipes::do_tally::{ContestResult, OUTPUT_CONTEST_RESULT_FILE};
    use crate::pipes::generate_reports::{ReportDataComputed, TemplateData};
    use crate::pipes::mark_winners::OUTPUT_WINNERS;
    use crate::pipes::pipe_inputs::{
        AreaConfig, ElectionConfig, MALFORMED_PLAINTEXT_LINE, PREFIX_AREA, PREFIX_CONTEST,
        PREFIX_ELECTION,
    };
    use crate::pipes::pipe_name::PipeNameOutputDir;
    use anyhow::{Error, Result};
    use num_bigint::BigUint;
    use sequent_core::ballot_codec::multi_ballot::DecodedBallotChoices;
    use sequent_core::ballot_codec::BigUIntCodec;
    use sequent_core::plaintext::{DecodedVoteChoice, DecodedVoteContest};
    use sequent_core::serialization::deserialize_with_path::deserialize_str;
    use sequent_core::types::ceremonies::CountingAlgType;
    use sequent_core::types::participation::{ParticipationChannel, VotesByChannel};
    use sequent_core::types::tally_sheets::VotingChannel;
    use sequent_core::util::init_log;
    use std::fs;
    use std::io::Read;
    use std::io::Write;
    use std::str::FromStr;
    use uuid::Uuid;
    use walkdir::WalkDir;

    fn get_blank_decoded_contest_plurality(contest: &Contest) -> DecodedVoteContest {
        DecodedVoteContest {
            contest_id: contest.id.clone(),
            is_explicit_invalid: false,
            is_decline_to_vote: false,
            is_blank_ballot: false,
            invalid_alerts: vec![],
            invalid_errors: vec![],
            choices: contest
                .candidates
                .iter()
                .map(|candidate| DecodedVoteChoice {
                    id: candidate.id.clone(),
                    selected: -1,
                    write_in_text: None,
                })
                .collect(),
        }
    }

    #[test]
    fn test_create_configs() -> Result<()> {
        let fixture = TestFixture::new()?;

        let election_event_id = Uuid::new_v4();
        let areas: Vec<Uuid> = vec![Uuid::new_v4()];
        let election = fixture.create_election_config(&election_event_id, areas)?;
        let contest =
            fixture.create_contest_config(&election.tenant_id, &election_event_id, &election.id)?;

        let entries = fs::read_dir(&fixture.input_dir_configs)?;
        let count = entries.count();
        assert_eq!(count, 1);

        let entries = fs::read_dir(
            fixture
                .input_dir_configs
                .join(format!("election__{}", election.id)),
        )?;
        let count = entries.count();
        assert_eq!(count, 2);

        let entries = fs::read_dir(
            fixture
                .input_dir_configs
                .join(format!("election__{}", election.id))
                .join(format!("contest__{}", contest.id)),
        )?;
        let count = entries.count();
        assert_eq!(count, 1);

        Ok(())
    }

    #[test]
    fn test_create_ballots() -> Result<()> {
        let fixture = TestFixture::new()?;

        generate_ballots(&fixture, 5, 10, 3, 20)?;

        // count elections
        let entries = fs::read_dir(&fixture.input_dir_ballots)?;
        let count = entries.count();
        assert_eq!(count, 5);

        // count contests
        let mut entries = fs::read_dir(&fixture.input_dir_ballots)?;
        let entry = entries.next().unwrap()?;
        let contest_path = entry.path();
        let election_uuid = contest_path.components().last().unwrap();
        let entries = fs::read_dir(&contest_path)?;
        let count = entries.count();
        assert_eq!(count, 10);

        // count count areas
        let mut entries = fs::read_dir(fixture.input_dir_ballots.join(election_uuid))?;
        let entry = entries.next().unwrap()?;
        let contest_path = entry.path();
        let entries = fs::read_dir(contest_path)?;
        let count = entries.count();

        assert_eq!(count, 3);

        Ok(())
    }

    #[test]
    fn test_create_multi_ballots() -> Result<()> {
        let fixture = TestFixture::new()?;

        generate_mcballots(&fixture, 5, 10, 3, 20)?;

        // count elections
        let entries = fs::read_dir(&fixture.input_dir_ballots)?;
        let count = entries.count();
        assert_eq!(count, 5);

        // count contests
        let mut entries = fs::read_dir(&fixture.input_dir_ballots)?;
        let entry = entries.next().unwrap()?;
        let contest_path = entry.path();
        let election_uuid = contest_path.components().last().unwrap();
        let entries = fs::read_dir(&contest_path)?;
        let count = entries.count();
        // 13 = 10 contests + 3 areas (with multi contest ballots)
        assert_eq!(count, 13);

        Ok(())
    }

    #[test]
    fn test_pipes_exec_mcballots() -> Result<()> {
        //sequent_core::util::init_log::init_log(true);

        let election_num = 5;
        let contest_num = 10;
        let area_num = 3;
        let ballot_num = 20;

        let fixture = TestFixture::new_mc()?;

        generate_mcballots(&fixture, election_num, contest_num, area_num, ballot_num)?;

        let cli = CliRun {
            stage: "main".to_string(),
            pipe_id: "decode-ballots".to_string(),
            config: fixture.config_path.clone(),
            input_dir: fixture.root_dir.join("tests").join("input-dir"),
            output_dir: fixture.root_dir.join("tests").join("output-dir"),
        };

        let config = cli.validate()?;
        let mut state = State::new(&cli, &config)?;

        // DecodeBallots
        state.exec_next()?;

        // DecodeMCBallots
        state.exec_next()?;

        // Currently DecodeMCBallots outputs to both PipeNameOutputDir::DecodeBallots and
        // PipeNameOutputDir::DecodeMCBallots
        // So we do both checks here
        let output_dir = cli
            .output_dir
            .join(PipeNameOutputDir::DecodeBallots.as_ref());

        assert!(output_dir.exists());

        assert_eq!(
            WalkDir::new(output_dir.as_path())
                .into_iter()
                .filter_map(Result::ok)
                .filter(|e| {
                    e.path()
                        .file_name()
                        .map_or(false, |f| f == OUTPUT_DECODED_BALLOTS_FILE)
                })
                .count() as u32,
            election_num * contest_num * (area_num - 1)
        );

        let output_dir = cli
            .output_dir
            .join(PipeNameOutputDir::DecodeMCBallots.as_ref());

        assert!(output_dir.exists());

        assert_eq!(
            WalkDir::new(output_dir.as_path())
                .into_iter()
                .filter_map(Result::ok)
                .filter(|e| {
                    e.path().file_name().map_or(false, |f| {
                        f == decode_mcballots::OUTPUT_DECODED_BALLOTS_FILE
                    })
                })
                .count() as u32,
            election_num * (area_num - 1)
        );

        // BallotImages
        state.exec_next()?;

        // MultiBallotReceipts
        state.exec_next()?;

        // DoTally
        state.exec_next()?;

        assert_eq!(
            WalkDir::new(cli.output_dir.as_path())
                .into_iter()
                .filter_map(Result::ok)
                .filter(|e| {
                    e.path()
                        .file_name()
                        .map_or(false, |f| f == OUTPUT_CONTEST_RESULT_FILE)
                })
                .count() as u32,
            election_num * contest_num * area_num + election_num * contest_num
        );

        // MarkWinners
        state.exec_next()?;

        assert_eq!(
            WalkDir::new(cli.output_dir.as_path())
                .into_iter()
                .filter_map(Result::ok)
                .filter(|e| { e.path().file_name().map_or(false, |f| f == OUTPUT_WINNERS) })
                .count() as u32,
            election_num * contest_num * area_num + election_num * contest_num
        );

        // Generate reports
        state.exec_next()?;

        // Generate database
        state.exec_next()?;

        Ok(())
    }

    #[test]
    fn test_blank_ballots_are_counted_across_the_full_pipeline() -> Result<()> {
        let election_num = 1;
        let contest_num = 2;
        let area_num = 1;
        let ballot_num = 20;

        let fixture = TestFixture::new_mc()?;

        generate_mcballots_with_blank(
            &fixture,
            election_num,
            contest_num,
            area_num,
            ballot_num,
            true,
        )?;

        let cli = CliRun {
            stage: "main".to_string(),
            pipe_id: "decode-ballots".to_string(),
            config: fixture.config_path.clone(),
            input_dir: fixture.root_dir.join("tests").join("input-dir"),
            output_dir: fixture.root_dir.join("tests").join("output-dir"),
        };

        let config = cli.validate()?;
        let mut state = State::new(&cli, &config)?;

        state.exec_next()?; // DecodeBallots
        state.exec_next()?; // DecodeMCBallots
        state.exec_next()?; // BallotImages
        state.exec_next()?; // MultiBallotReceipts
        state.exec_next()?; // DoTally
        state.exec_next()?; // MarkWinners
        state.exec_next()?; // GenerateReports
        state.exec_next()?; // GenerateDatabase

        let mut entries = fs::read_dir(&fixture.input_dir_ballots)?;
        let election_entry = entries.next().unwrap()?;

        let mut path = cli.output_dir.clone();
        path.push("velvet-generate-reports");
        path.push(election_entry.file_name());
        path.push("report.json");

        let f = fs::File::open(&path)?;
        let reports: TemplateData = serde_json::from_reader(f)?;

        let summary = reports
            .reports
            .iter()
            .find(|r| r.election_results.is_some())
            .expect("summary election report should be present");
        let election_results = summary.election_results.clone().unwrap();

        // 3 of the 20 ballots generated per (contest, area) are fully blank
        // (indices 10, 11, 12 in generate_mcballots_with_blank); this is a
        // whole-ballot count, established once per election regardless of
        // contest_num, not multiplied by the number of contests.
        assert_eq!(election_results.total_blank_ballots, Some(3));
        assert!(election_results.percentage_total_blank_ballots.is_some());

        Ok(())
    }

    #[test]
    fn test_pipes_exec() -> Result<()> {
        sequent_core::util::init_log::init_log(true);

        let election_num = 5;
        let contest_num = 10;
        let area_num = 3;
        let ballot_num = 20;

        let fixture = TestFixture::new()?;

        generate_ballots(&fixture, election_num, contest_num, area_num, ballot_num)?;

        let cli = CliRun {
            stage: "main".to_string(),
            pipe_id: "decode-ballots".to_string(),
            config: fixture.config_path.clone(),
            input_dir: fixture.root_dir.join("tests").join("input-dir"),
            output_dir: fixture.root_dir.join("tests").join("output-dir"),
        };

        let config = cli.validate()?;
        let mut state = State::new(&cli, &config)?;

        // DecodeBallots
        state.exec_next()?;

        assert!(cli
            .output_dir
            .join(PipeNameOutputDir::DecodeBallots.as_ref())
            .exists());

        assert_eq!(
            WalkDir::new(cli.output_dir.as_path())
                .into_iter()
                .filter_map(Result::ok)
                .filter(|e| {
                    e.path()
                        .file_name()
                        .map_or(false, |f| f == OUTPUT_DECODED_BALLOTS_FILE)
                })
                .count() as u32,
            election_num * contest_num * (area_num - 1)
        );

        // BallotImages
        state.exec_next()?;

        // DoTally
        state.exec_next()?;

        assert_eq!(
            WalkDir::new(cli.output_dir.as_path())
                .into_iter()
                .filter_map(Result::ok)
                .filter(|e| {
                    e.path()
                        .file_name()
                        .map_or(false, |f| f == OUTPUT_CONTEST_RESULT_FILE)
                })
                .count() as u32,
            election_num * contest_num * area_num + election_num * contest_num
        );

        // MarkWinners
        state.exec_next()?;

        assert_eq!(
            WalkDir::new(cli.output_dir.as_path())
                .into_iter()
                .filter_map(Result::ok)
                .filter(|e| { e.path().file_name().map_or(false, |f| f == OUTPUT_WINNERS) })
                .count() as u32,
            election_num * contest_num * area_num + election_num * contest_num
        );

        Ok(())
    }

    #[test]
    fn test_generate_reports_normal() -> Result<()> {
        let fixture = TestFixture::new()?;

        generate_ballots(&fixture, 1, 2, 1, 50)?;

        let cli = CliRun {
            stage: "main".to_string(),
            pipe_id: "decode-ballots".to_string(),
            config: fixture.config_path.clone(),
            input_dir: fixture.root_dir.join("tests").join("input-dir"),
            output_dir: fixture.root_dir.join("tests").join("output-dir"),
        };

        let config = cli.validate()?;
        let mut state = State::new(&cli, &config)?;

        // DecodeBallots
        state.exec_next()?;

        // BallotImages
        state.exec_next()?;

        // DoTally
        state.exec_next()?;

        // MarkWinners
        state.exec_next()?;

        // Generate reports
        state.exec_next()?;

        // Generate database
        state.exec_next()?;

        Ok(())
    }

    #[test]
    fn test_generate_reports_without_ballots() -> Result<()> {
        // sequent_core::util::init_log::init_log(true);

        let fixture = TestFixture::new()?;

        generate_ballots(&fixture, 1, 2, 1, 0)?;

        let cli = CliRun {
            stage: "main".to_string(),
            pipe_id: "decode-ballots".to_string(),
            config: fixture.config_path.clone(),
            input_dir: fixture.root_dir.join("tests").join("input-dir"),
            output_dir: fixture.root_dir.join("tests").join("output-dir"),
        };

        let config = cli.validate()?;
        let mut state = State::new(&cli, &config)?;

        // DecodeBallots
        state.exec_next()?;

        // BallotImages
        state.exec_next()?;

        // DoTally
        state.exec_next()?;

        // MarkWinners
        state.exec_next()?;

        // Generate reports
        state.exec_next()?;

        // Generate database
        state.exec_next()?;

        Ok(())
    }

    #[test]
    fn test_results() -> Result<()> {
        let fixture = TestFixture::new()?;

        let election_event_id = Uuid::new_v4();
        let areas: Vec<Uuid> = vec![Uuid::new_v4(), Uuid::new_v4()];

        let mut election = fixture.create_election_config(&election_event_id, areas)?;
        election.ballot_styles.clear();

        // First ballot style
        let contest =
            fixture.create_contest_config(&election.tenant_id, &election_event_id, &election.id)?;
        let first_contest_id = contest.id.clone();

        // first area
        let area_config = fixture.create_area_config(
            &election.tenant_id,
            &election_event_id,
            &election.id,
            &Uuid::from_str(&contest.id).unwrap(),
            100,
            0,
            None,
            election.areas.first().cloned().map(|val| val.id),
        )?;
        let first_area_id = area_config.id;

        election.ballot_styles.push(generate_ballot_style(
            &election.tenant_id,
            &election.election_event_id,
            &election.id,
            &area_config.id,
            vec![contest.clone()],
        ));

        let ballot_file = fixture
            .input_dir_ballots
            .join(format!("election__{}", &election.id))
            .join(format!("contest__{}", &contest.id))
            .join(format!("area__{}", area_config.id));

        let mut file = fs::OpenOptions::new()
            .write(true)
            .append(true)
            .create(true)
            .open(ballot_file.join("ballots.csv"))?;

        (0..100).try_for_each(|i| {
            let mut choices = vec![
                DecodedVoteChoice {
                    id: "0".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "1".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "2".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "3".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "4".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
            ];

            let mut plaintext_prepare = DecodedVoteContest {
                contest_id: contest.id.clone(),
                is_explicit_invalid: false,
                is_decline_to_vote: false,
                is_blank_ballot: false,
                invalid_errors: vec![],
                invalid_alerts: vec![],
                choices: vec![],
            };

            match i {
                1 => choices[0].selected = 0,
                2 => choices[1].selected = 0,
                3 => choices[2].selected = 0,
                4 => choices[3].selected = 0,
                5 => choices[4].selected = 0,
                6 => choices[0].selected = 0,
                7 => choices[0].selected = 0,
                8 => choices[3].selected = 0,
                9 => choices[3].selected = 0,
                10 => (),
                11 => (),
                12 => (),
                14 => {
                    choices[2].selected = 0;
                    choices[3].selected = 42;
                }
                15 => {
                    choices[3].selected = 42;
                }
                _ => choices[1].selected = 0,
            }

            plaintext_prepare.choices = choices;

            let plaintext = contest
                .encode_plaintext_contest_bigint(&plaintext_prepare)
                .unwrap();

            writeln!(file, "{}", plaintext)?;

            Ok::<(), Error>(())
        })?;

        // second area
        let area_config = fixture.create_area_config(
            &election.tenant_id,
            &election_event_id,
            &election.id,
            &Uuid::from_str(&contest.id).unwrap(),
            100,
            0,
            None,
            election.areas.get(1).cloned().map(|val| val.id),
        )?;
        election.ballot_styles.push(generate_ballot_style(
            &election.tenant_id,
            &election.election_event_id,
            &election.id,
            &area_config.id,
            vec![contest.clone()],
        ));

        let ballot_file = fixture
            .input_dir_ballots
            .join(format!("election__{}", &election.id))
            .join(format!("contest__{}", &contest.id))
            .join(format!("area__{}", &area_config.id));

        let mut file = fs::OpenOptions::new()
            .write(true)
            .append(true)
            .create(true)
            .open(ballot_file.join("ballots.csv"))?;

        (0..42).try_for_each(|i| {
            let mut choices = vec![
                DecodedVoteChoice {
                    id: "0".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "1".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "2".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "3".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "4".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
            ];

            let mut plaintext_prepare = DecodedVoteContest {
                contest_id: contest.id.clone(),
                is_explicit_invalid: false,
                is_decline_to_vote: false,
                is_blank_ballot: false,
                invalid_errors: vec![],
                invalid_alerts: vec![],
                choices: vec![],
            };

            match i {
                1 => choices[0].selected = 0,
                2 => choices[1].selected = 0,
                3 => choices[2].selected = 0,
                4 => choices[3].selected = 0,
                5 => choices[4].selected = 0,
                6 => choices[0].selected = 0,
                7 => choices[0].selected = 0,
                8 => choices[3].selected = 0,
                9 => choices[3].selected = 0,
                10 => (),
                11 => (),
                12 => (),
                14 => {
                    choices[2].selected = 0;
                    choices[3].selected = 42;
                }
                15 => {
                    choices[3].selected = 42;
                }
                _ => choices[1].selected = 0,
            }

            plaintext_prepare.choices = choices;

            let plaintext = contest
                .encode_plaintext_contest_bigint(&plaintext_prepare)
                .unwrap();

            writeln!(file, "{}", plaintext)?;

            Ok::<(), Error>(())
        })?;

        // Second ballot style
        let contest =
            fixture.create_contest_config(&election.tenant_id, &election_event_id, &election.id)?;
        let second_contest_id = contest.id.clone();

        let area_config = fixture.create_area_config(
            &election.tenant_id,
            &election_event_id,
            &election.id,
            &Uuid::from_str(&contest.id).unwrap(),
            100,
            0,
            None,
            election.areas.first().cloned().map(|val| val.id),
        )?;

        election.ballot_styles.push(generate_ballot_style(
            &election.tenant_id,
            &election.election_event_id,
            &election.id,
            &area_config.id,
            vec![contest.clone()],
        ));

        let ballot_file = fixture
            .input_dir_ballots
            .join(format!("election__{}", &election.id))
            .join(format!("contest__{}", &contest.id))
            .join(format!("area__{}", area_config.id));

        let mut file = fs::OpenOptions::new()
            .write(true)
            .append(true)
            .create(true)
            .open(ballot_file.join("ballots.csv"))?;

        (0..20).try_for_each(|i| {
            let mut choices = vec![
                DecodedVoteChoice {
                    id: "0".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "1".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "2".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "3".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "4".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
            ];

            let mut plaintext_prepare = DecodedVoteContest {
                contest_id: contest.id.clone(),
                is_explicit_invalid: false,
                is_decline_to_vote: false,
                is_blank_ballot: false,
                invalid_errors: vec![],
                invalid_alerts: vec![],
                choices: vec![],
            };

            match i {
                1 => choices[0].selected = 0,
                2 => choices[1].selected = 0,
                3 => choices[2].selected = 0,
                4 => choices[3].selected = 0,
                5 => choices[4].selected = 0,
                6 => choices[0].selected = 0,
                7 => choices[0].selected = 0,
                8 => choices[3].selected = 0,
                9 => choices[3].selected = 0,
                10 => (),
                11 => (),
                12 => (),
                14 => {
                    choices[2].selected = 0;
                    choices[3].selected = 42;
                }
                15 => {
                    choices[3].selected = 42;
                }
                _ => choices[1].selected = 0,
            }

            plaintext_prepare.choices = choices;

            let plaintext = contest
                .encode_plaintext_contest_bigint(&plaintext_prepare)
                .unwrap();

            writeln!(file, "{}", plaintext)?;

            Ok::<(), Error>(())
        })?;

        let cli = CliRun {
            stage: "main".to_string(),
            pipe_id: "decode-ballots".to_string(),
            config: fixture.config_path.clone(),
            input_dir: fixture.root_dir.join("tests").join("input-dir"),
            output_dir: fixture.root_dir.join("tests").join("output-dir"),
        };
        println!("cli config: {:?}", cli);

        let config = cli.validate()?;
        let mut state = State::new(&cli, &config)?;

        // DecodeBallots
        state.exec_next()?;

        // BallotImages
        state.exec_next()?;

        // DoTally
        state.exec_next()?;

        // MarkWinners
        state.exec_next()?;

        // Generate reports
        state.exec_next()?;

        // Generate database
        state.exec_next()?;

        // test first contest
        let mut path = cli.output_dir.clone();
        path.push("velvet-generate-reports");
        path.push(format!("{}{}", PREFIX_ELECTION, &election.id));
        path.push(format!("{}{}", PREFIX_CONTEST, &first_contest_id));
        path.push("report.json");

        let f = fs::File::open(&path)?;

        let reports: TemplateData = serde_json::from_reader(f)?;
        let report = &reports.reports[0];
        let contest_result = report.contest_result.clone().unwrap_or_default();

        assert_eq!(contest_result.total_votes, 142, "total_votes");
        assert_eq!(contest_result.total_invalid_votes, 2, "total_invalid_votes");
        assert_eq!(contest_result.auditable_votes, 0, "auditable_votes");
        assert_eq!(contest_result.total_valid_votes, 140, "total_valid_votes");
        assert_eq!(contest_result.total_blank_votes, 6, "total_blank_votes");
        assert_eq!(contest_result.census, 200, "census");
        assert_eq!(
            report
                .candidate_result
                .iter()
                .map(|cr| cr.total_count)
                .sum::<u64>(),
            134,
            "sum candidates"
        );

        let mut path = cli.output_dir.clone();
        path.push("velvet-generate-reports");
        path.push(format!("{}{}", PREFIX_ELECTION, &election.id));
        path.push(format!("{}{}", PREFIX_CONTEST, &first_contest_id));
        path.push(format!("{}{}", PREFIX_AREA, &first_area_id));
        path.push("report.json");

        let f = fs::File::open(&path)?;

        let reports: TemplateData = serde_json::from_reader(f)?;
        let report = &reports.reports[0];
        let contest_result = report.contest_result.clone().unwrap_or_default();

        assert_eq!(contest_result.total_votes, 100);
        assert_eq!(contest_result.total_invalid_votes, 1, "total_invalid_votes");
        assert_eq!(contest_result.total_valid_votes, 99);
        assert_eq!(contest_result.total_blank_votes, 3);
        assert_eq!(contest_result.census, 100);
        assert_eq!(
            report
                .candidate_result
                .iter()
                .map(|cr| cr.total_count)
                .sum::<u64>(),
            96
        );

        // test second contest

        let mut path = cli.output_dir.clone();
        path.push("velvet-generate-reports");
        path.push(format!("{}{}", PREFIX_ELECTION, &election.id));
        path.push(format!("{}{}", PREFIX_CONTEST, &second_contest_id));
        path.push("report.json");

        let f = fs::File::open(&path)?;

        let reports: TemplateData = serde_json::from_reader(f)?;
        let report = &reports.reports[0];
        let contest_result = report.contest_result.clone().unwrap_or_default();

        assert_eq!(contest_result.total_votes, 20);
        assert_eq!(contest_result.total_valid_votes, 19);
        assert_eq!(contest_result.total_blank_votes, 3);
        assert_eq!(contest_result.total_invalid_votes, 1);
        assert_eq!(contest_result.census, 100);
        assert_eq!(
            report
                .candidate_result
                .iter()
                .map(|cr| cr.total_count)
                .sum::<u64>(),
            16
        );

        Ok(())
    }

    #[test]
    fn test_0_ballots() -> Result<()> {
        let fixture = TestFixture::new()?;

        let election_event_id = Uuid::new_v4();
        let areas: Vec<Uuid> = vec![Uuid::new_v4()];

        let mut election = fixture.create_election_config(&election_event_id, areas)?;
        election.ballot_styles.clear();

        // First ballot style
        let contest =
            fixture.create_contest_config(&election.tenant_id, &election_event_id, &election.id)?;

        // first area
        let area_config = fixture.create_area_config(
            &election.tenant_id,
            &election_event_id,
            &election.id,
            &Uuid::from_str(&contest.id).unwrap(),
            100,
            0,
            None,
            election.areas.first().cloned().map(|val| val.id),
        )?;
        election.ballot_styles.push(generate_ballot_style(
            &election.tenant_id,
            &election.election_event_id,
            &election.id,
            &area_config.id,
            vec![contest.clone()],
        ));

        let ballot_file = fixture
            .input_dir_ballots
            .join(format!("election__{}", &election.id))
            .join(format!("contest__{}", &contest.id))
            .join(format!("area__{}", area_config.id));

        let mut file = fs::OpenOptions::new()
            .write(true)
            .append(true)
            .create(true)
            .open(ballot_file.join("ballots.csv"))?;

        writeln!(file)?;

        let cli = CliRun {
            stage: "main".to_string(),
            pipe_id: "decode-ballots".to_string(),
            config: fixture.config_path.clone(),
            input_dir: fixture.root_dir.join("tests").join("input-dir"),
            output_dir: fixture.root_dir.join("tests").join("output-dir"),
        };

        let config = cli.validate()?;
        let mut state = State::new(&cli, &config)?;

        // DecodeBallots
        state.exec_next()?;

        // BallotImages
        state.exec_next()?;

        // DoTally
        state.exec_next()?;

        // MarkWinners
        state.exec_next()?;

        // Generate reports
        state.exec_next()?;

        // Generate database
        state.exec_next()?;

        let mut path = cli.output_dir.clone();
        path.push("velvet-generate-reports");
        path.push(format!("{}{}", PREFIX_ELECTION, &election.id));
        path.push(format!("{}{}", PREFIX_CONTEST, &contest.id));
        path.push(format!("{}{}", PREFIX_AREA, &area_config.id));
        path.push("report.json");

        let mut f = fs::File::open(&path)?;
        let mut buffer = String::new();
        f.read_to_string(&mut buffer)?;
        println!("{}", buffer);

        let reports: TemplateData = deserialize_str(&buffer)?;
        let report = &reports.reports[0];
        let contest_result = report.contest_result.clone().unwrap_or_default();

        assert_eq!(contest_result.total_votes, 0);
        assert_eq!(contest_result.census, 100);
        assert_eq!(
            report
                .candidate_result
                .iter()
                .map(|cr| cr.total_count)
                .sum::<u64>(),
            0
        );

        Ok(())
    }

    #[test]
    fn test_blank_votes() -> Result<()> {
        let fixture = TestFixture::new()?;

        let election_event_id = Uuid::new_v4();
        let areas: Vec<Uuid> = vec![Uuid::new_v4()];

        let mut election = fixture.create_election_config(&election_event_id, areas)?;
        election.ballot_styles.clear();

        // First ballot style
        let contest =
            fixture.create_contest_config(&election.tenant_id, &election_event_id, &election.id)?;

        // first area
        let area_config = fixture.create_area_config(
            &election.tenant_id,
            &election_event_id,
            &election.id,
            &Uuid::from_str(&contest.id).unwrap(),
            100,
            0,
            None,
            election.areas.first().cloned().map(|val| val.id),
        )?;

        election.ballot_styles.push(generate_ballot_style(
            &election.tenant_id,
            &election.election_event_id,
            &election.id,
            &area_config.id,
            vec![contest.clone()],
        ));

        let ballot_file = fixture
            .input_dir_ballots
            .join(format!("election__{}", &election.id))
            .join(format!("contest__{}", &contest.id))
            .join(format!("area__{}", area_config.id));

        let mut file = fs::OpenOptions::new()
            .write(true)
            .append(true)
            .create(true)
            .open(ballot_file.join("ballots.csv"))?;

        for i in 0..10 {
            let mut choices = vec![
                DecodedVoteChoice {
                    id: "0".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "1".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "2".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "3".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "4".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
            ];

            let mut plaintext_prepare = DecodedVoteContest {
                contest_id: contest.id.clone(),
                is_explicit_invalid: false,
                is_decline_to_vote: false,
                is_blank_ballot: false,
                invalid_errors: vec![],
                invalid_alerts: vec![],
                choices: vec![],
            };

            if i < 5 {
                choices[0].selected = 0;
            }

            plaintext_prepare.choices = choices;

            let plaintext = contest
                .encode_plaintext_contest_bigint(&plaintext_prepare)
                .unwrap();

            writeln!(file, "{}", plaintext)?;
        }

        let cli = CliRun {
            stage: "main".to_string(),
            pipe_id: "decode-ballots".to_string(),
            config: fixture.config_path.clone(),
            input_dir: fixture.root_dir.join("tests").join("input-dir"),
            output_dir: fixture.root_dir.join("tests").join("output-dir"),
        };

        let config = cli.validate()?;
        let mut state = State::new(&cli, &config)?;

        // DecodeBallots
        state.exec_next()?;

        // BallotImages
        state.exec_next()?;

        // DoTally
        state.exec_next()?;

        // MarkWinners
        state.exec_next()?;

        // Generate reports
        state.exec_next()?;

        // Generate database
        state.exec_next()?;

        let mut path = cli.output_dir.clone();
        path.push("velvet-generate-reports");
        path.push(format!("{}{}", PREFIX_ELECTION, &election.id));
        path.push(format!("{}{}", PREFIX_CONTEST, &contest.id));
        path.push(format!("{}{}", PREFIX_AREA, &area_config.id));
        path.push("report.json");

        let f = fs::File::open(&path)?;

        let reports: TemplateData = serde_json::from_reader(f)?;
        let report = &reports.reports[0];
        let contest_result = report.contest_result.clone().unwrap_or_default();

        assert_eq!(contest_result.total_votes, 10);
        assert_eq!(contest_result.census, 100);
        assert_eq!(
            report
                .candidate_result
                .iter()
                .map(|cr| cr.total_count)
                .sum::<u64>(),
            5
        );

        assert_eq!(contest_result.total_blank_votes, 5);
        assert_eq!(contest_result.total_valid_votes, 10);
        assert_eq!(contest_result.total_invalid_votes, 0);

        Ok(())
    }

    /// An election with one plurality contest and `area_num` leaf areas,
    /// each with 10 electronic ballots: 5 for the first candidate and 5 blank.
    fn tally_sheet_election(
        fixture: &TestFixture,
        area_num: usize,
    ) -> Result<(ElectionConfig, Contest, Vec<AreaConfig>)> {
        disable_ballot_images_pdfs(fixture)?;
        let election_event_id = Uuid::new_v4();
        let area_ids: Vec<Uuid> = (0..area_num).map(|_| Uuid::new_v4()).collect();
        let mut election = fixture.create_election_config(&election_event_id, area_ids)?;
        election.ballot_styles.clear();
        let contest =
            fixture.create_contest_config(&election.tenant_id, &election_event_id, &election.id)?;
        let mut areas = vec![];
        for area in election.areas.clone() {
            let area_config = fixture.create_area_config(
                &election.tenant_id,
                &election_event_id,
                &election.id,
                &Uuid::from_str(&contest.id).unwrap(),
                100,
                0,
                None,
                Some(area.id),
            )?;
            election.ballot_styles.push(generate_ballot_style(
                &election.tenant_id,
                &election.election_event_id,
                &election.id,
                &area_config.id,
                vec![contest.clone()],
            ));
            let ballot_file = fixture
                .input_dir_ballots
                .join(format!("{PREFIX_ELECTION}{}", &election.id))
                .join(format!("{PREFIX_CONTEST}{}", &contest.id))
                .join(format!("{PREFIX_AREA}{}", area_config.id))
                .join("ballots.csv");
            let mut file = fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(ballot_file)?;
            for i in 0..10 {
                let mut plaintext = get_blank_decoded_contest_plurality(&contest);
                if i < 5 {
                    plaintext.choices[0].selected = 0;
                }
                writeln!(
                    file,
                    "{}",
                    contest.encode_plaintext_contest_bigint(&plaintext).unwrap()
                )?;
            }
            areas.push(area_config);
        }
        Ok((election, contest, areas))
    }

    /// Writes an approved tally sheet for `area` with the given candidate
    /// votes, blank votes and explicit invalid votes.
    #[allow(clippy::too_many_arguments)]
    fn write_tally_sheet(
        fixture: &TestFixture,
        election: &ElectionConfig,
        contest: &Contest,
        area: &AreaConfig,
        channel: VotingChannel,
        candidate_votes: &[u64],
        blank: u64,
        invalid: u64,
    ) -> Result<()> {
        use crate::pipes::do_tally::INPUT_TALLY_SHEET_FILE;
        use sequent_core::types::hasura::core::TallySheet;
        use sequent_core::types::tally_sheets::{
            AreaContestResults, CandidateResults, InvalidVotes, TallySheetStatus,
        };

        let valid = candidate_votes.iter().sum::<u64>() + blank;
        let tally_sheet = TallySheet {
            id: Uuid::new_v4().to_string(),
            tenant_id: election.tenant_id.to_string(),
            election_event_id: election.election_event_id.to_string(),
            election_id: election.id.to_string(),
            contest_id: contest.id.clone(),
            area_id: area.id.to_string(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            reviewed_at: None,
            reviewed_by_user_id: None,
            content: Some(AreaContestResults {
                area_id: area.id.to_string(),
                contest_id: contest.id.clone(),
                total_votes: Some(valid + invalid),
                total_valid_votes: Some(valid),
                invalid_votes: Some(InvalidVotes {
                    total_invalid: Some(invalid),
                    implicit_invalid: Some(0),
                    explicit_invalid: Some(invalid),
                }),
                total_blank_votes: Some(blank),
                blank_ballots: None,
                census: Some(valid + invalid),
                candidate_results: contest
                    .candidates
                    .iter()
                    .zip(candidate_votes)
                    .map(|(candidate, votes)| {
                        (
                            candidate.id.clone(),
                            CandidateResults {
                                candidate_id: candidate.id.clone(),
                                total_votes: Some(*votes),
                            },
                        )
                    })
                    .collect(),
                annotations: None,
            }),
            channel: Some(channel.to_string()),
            deleted_at: None,
            created_by_user_id: "user".to_string(),
            status: TallySheetStatus::APPROVED,
            version: 1,
            import_id: None,
        };
        let tally_sheet_dir = fixture
            .root_dir
            .join("tests")
            .join("input-dir")
            .join("default")
            .join("tally_sheets")
            .join(format!("{PREFIX_ELECTION}{}", &election.id))
            .join(format!("{PREFIX_CONTEST}{}", &contest.id))
            .join(format!("{PREFIX_AREA}{}", area.id))
            .join(format!("tally_sheet__{}", tally_sheet.id));
        fs::create_dir_all(&tally_sheet_dir)?;
        fs::write(
            tally_sheet_dir.join(INPUT_TALLY_SHEET_FILE),
            serde_json::to_string(&tally_sheet)?,
        )?;
        Ok(())
    }

    fn tally_sheet_cli(fixture: &TestFixture) -> CliRun {
        CliRun {
            stage: "main".to_string(),
            pipe_id: "decode-ballots".to_string(),
            config: fixture.config_path.clone(),
            input_dir: fixture.root_dir.join("tests").join("input-dir"),
            output_dir: fixture.root_dir.join("tests").join("output-dir"),
        }
    }

    fn do_tally_result_file(
        cli: &CliRun,
        election: &ElectionConfig,
        contest: &Contest,
        area: Option<&AreaConfig>,
    ) -> std::path::PathBuf {
        let mut path = cli
            .output_dir
            .join(PipeNameOutputDir::DoTally.as_ref())
            .join(format!("{PREFIX_ELECTION}{}", &election.id))
            .join(format!("{PREFIX_CONTEST}{}", &contest.id));
        if let Some(area) = area {
            path = path.join(format!("{PREFIX_AREA}{}", area.id));
        }
        path.join(OUTPUT_CONTEST_RESULT_FILE)
    }

    #[test]
    fn test_tally_sheet_is_added_to_the_electronic_results_across_the_full_pipeline() -> Result<()>
    {
        let fixture = TestFixture::new()?;
        let (election, contest, areas) = tally_sheet_election(&fixture, 1)?;
        let area = &areas[0];
        // Paper: 3 + 2 candidate votes, 1 blank and 1 explicit invalid vote.
        write_tally_sheet(
            &fixture,
            &election,
            &contest,
            area,
            VotingChannel::PAPER,
            &[3, 2],
            1,
            1,
        )?;

        let cli = tally_sheet_cli(&fixture);
        let config = cli.validate()?;
        let mut state = State::new(&cli, &config)?;
        state.exec_next()?; // DecodeBallots
        state.exec_next()?; // BallotImages
        state.exec_next()?; // DoTally
        state.exec_next()?; // MarkWinners
        state.exec_next()?; // GenerateReports
        state.exec_next()?; // GenerateDatabase

        let path = cli
            .output_dir
            .join("velvet-generate-reports")
            .join(format!("{PREFIX_ELECTION}{}", &election.id))
            .join(format!("{PREFIX_CONTEST}{}", &contest.id))
            .join(format!("{PREFIX_AREA}{}", &area.id))
            .join("report.json");
        let reports: TemplateData = serde_json::from_reader(fs::File::open(&path)?)?;
        let report = &reports.reports[0];
        let contest_result = report.contest_result.clone().unwrap_or_default();
        let count_of = |candidate_id: &str| {
            report
                .candidate_result
                .iter()
                .find(|candidate_result| candidate_result.candidate.id == candidate_id)
                .map(|candidate_result| candidate_result.total_count)
        };

        // Electronic: 5 + 0 candidate votes and 5 blank.
        assert_eq!(contest_result.total_votes, 17);
        assert_eq!(contest_result.total_valid_votes, 16);
        assert_eq!(contest_result.total_blank_votes, 6);
        assert_eq!(contest_result.total_invalid_votes, 1);
        assert_eq!(count_of(&contest.candidates[0].id), Some(8));
        assert_eq!(count_of(&contest.candidates[1].id), Some(2));

        Ok(())
    }

    #[test]
    fn test_tally_sheets_overflowing_an_area_stop_the_tally() -> Result<()> {
        let fixture = TestFixture::new()?;
        let (election, contest, areas) = tally_sheet_election(&fixture, 1)?;
        let area = &areas[0];
        // Each sheet fits a counter; together they do not.
        let half = 1u64 << 63;
        write_tally_sheet(
            &fixture,
            &election,
            &contest,
            area,
            VotingChannel::PAPER,
            &[half, 0],
            0,
            0,
        )?;
        write_tally_sheet(
            &fixture,
            &election,
            &contest,
            area,
            VotingChannel::POSTAL,
            &[half, 0],
            0,
            0,
        )?;

        let cli = tally_sheet_cli(&fixture);
        let config = cli.validate()?;
        let mut state = State::new(&cli, &config)?;
        state.exec_next()?; // DecodeBallots
        state.exec_next()?; // BallotImages
        let error = state
            .exec_next()
            .expect_err("DoTally should refuse the counts");

        assert!(format!("{error:?}").contains("overflow"), "{error:?}");
        assert!(!do_tally_result_file(&cli, &election, &contest, Some(area)).exists());

        Ok(())
    }

    #[test]
    fn test_tally_sheets_overflowing_a_contest_across_areas_stop_the_tally() -> Result<()> {
        let fixture = TestFixture::new()?;
        let (election, contest, areas) = tally_sheet_election(&fixture, 2)?;
        // Each area fits a counter; the contest total does not.
        let half = 1u64 << 63;
        write_tally_sheet(
            &fixture,
            &election,
            &contest,
            &areas[0],
            VotingChannel::PAPER,
            &[half, 0],
            0,
            0,
        )?;
        write_tally_sheet(
            &fixture,
            &election,
            &contest,
            &areas[1],
            VotingChannel::POSTAL,
            &[half, 0],
            0,
            0,
        )?;

        let cli = tally_sheet_cli(&fixture);
        let config = cli.validate()?;
        let mut state = State::new(&cli, &config)?;
        state.exec_next()?; // DecodeBallots
        state.exec_next()?; // BallotImages
        let error = state
            .exec_next()
            .expect_err("DoTally should refuse the counts");

        assert!(format!("{error:?}").contains("overflow"), "{error:?}");
        assert!(!do_tally_result_file(&cli, &election, &contest, None).exists());

        Ok(())
    }

    #[test]
    fn test_explicit_blank_votes() -> Result<()> {
        let fixture = TestFixture::new()?;

        let election_event_id = Uuid::new_v4();
        let areas: Vec<Uuid> = vec![Uuid::new_v4()];

        let mut election = fixture.create_election_config(&election_event_id, areas)?;
        election.ballot_styles.clear();

        let mut contest =
            fixture.create_contest_config(&election.tenant_id, &election_event_id, &election.id)?;
        contest.candidates[4]
            .presentation
            .get_or_insert_with(Default::default)
            .is_explicit_blank = Some(true);
        contest.candidates[4].name = Some("Blank vote".to_string());
        let contest_config_path = fixture
            .input_dir_configs
            .join(format!("election__{}", &election.id))
            .join(format!("contest__{}", &contest.id))
            .join("contest-config.json");
        fs::write(&contest_config_path, serde_json::to_string(&contest)?)?;

        let area_config = fixture.create_area_config(
            &election.tenant_id,
            &election_event_id,
            &election.id,
            &Uuid::from_str(&contest.id).unwrap(),
            100,
            0,
            None,
            election.areas.first().cloned().map(|val| val.id),
        )?;

        election.ballot_styles.push(generate_ballot_style(
            &election.tenant_id,
            &election.election_event_id,
            &election.id,
            &area_config.id,
            vec![contest.clone()],
        ));

        let ballot_file = fixture
            .input_dir_ballots
            .join(format!("election__{}", &election.id))
            .join(format!("contest__{}", &contest.id))
            .join(format!("area__{}", area_config.id));

        let mut file = fs::OpenOptions::new()
            .write(true)
            .append(true)
            .create(true)
            .open(ballot_file.join("ballots.csv"))?;

        for i in 0..10 {
            let mut choices = vec![
                DecodedVoteChoice {
                    id: "0".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "1".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "2".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "3".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "4".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
            ];

            let mut plaintext_prepare = DecodedVoteContest {
                contest_id: contest.id.clone(),
                is_explicit_invalid: false,
                is_decline_to_vote: false,
                is_blank_ballot: false,
                invalid_errors: vec![],
                invalid_alerts: vec![],
                choices: vec![],
            };

            if i < 5 {
                choices[0].selected = 0;
            } else if i < 8 {
                choices[4].selected = 0;
            }

            plaintext_prepare.choices = choices;

            let plaintext = contest
                .encode_plaintext_contest_bigint(&plaintext_prepare)
                .unwrap();

            writeln!(file, "{}", plaintext)?;
        }

        let cli = CliRun {
            stage: "main".to_string(),
            pipe_id: "decode-ballots".to_string(),
            config: fixture.config_path.clone(),
            input_dir: fixture.root_dir.join("tests").join("input-dir"),
            output_dir: fixture.root_dir.join("tests").join("output-dir"),
        };

        let config = cli.validate()?;
        let mut state = State::new(&cli, &config)?;

        state.exec_next()?;
        state.exec_next()?;
        state.exec_next()?;
        state.exec_next()?;
        state.exec_next()?;
        state.exec_next()?;

        let mut path = cli.output_dir.clone();
        path.push("velvet-generate-reports");
        path.push(format!("{}{}", PREFIX_ELECTION, &election.id));
        path.push(format!("{}{}", PREFIX_CONTEST, &contest.id));
        path.push(format!("{}{}", PREFIX_AREA, &area_config.id));
        path.push("report.json");

        let f = fs::File::open(&path)?;
        let reports: TemplateData = serde_json::from_reader(f)?;
        let report = &reports.reports[0];
        let contest_result = report.contest_result.clone().unwrap_or_default();
        let explicit_blank_result = report
            .candidate_result
            .iter()
            .find(|candidate_result| candidate_result.candidate.id == "4")
            .cloned()
            .unwrap();

        assert_eq!(contest_result.total_votes, 10);
        assert_eq!(contest_result.total_blank_votes, 5);
        assert_eq!(contest_result.blank_votes.explicit, 3);
        assert_eq!(contest_result.blank_votes.implicit, 2);
        assert_eq!(contest_result.total_valid_votes, 10);
        assert_eq!(contest_result.total_invalid_votes, 0);
        assert_eq!(explicit_blank_result.total_count, 3);

        Ok(())
    }

    #[test]
    fn test_blank_votes_implicit_invalid() -> Result<()> {
        let fixture = TestFixture::new()?;

        let election_event_id = Uuid::new_v4();
        let areas: Vec<Uuid> = vec![Uuid::new_v4()];

        let mut election = fixture.create_election_config(&election_event_id, areas)?;
        election.ballot_styles.clear();

        // First ballot style
        let contest = fixture.create_contest_config_with_min_max_votes(
            &election.tenant_id,
            &election_event_id,
            &election.id,
            1,
            1,
        )?;

        // first area
        let area_config = fixture.create_area_config(
            &election.tenant_id,
            &election_event_id,
            &election.id,
            &Uuid::from_str(&contest.id).unwrap(),
            100,
            0,
            None,
            election.areas.first().cloned().map(|val| val.id),
        )?;

        election.ballot_styles.push(generate_ballot_style(
            &election.tenant_id,
            &election.election_event_id,
            &election.id,
            &area_config.id,
            vec![contest.clone()],
        ));

        let ballot_file = fixture
            .input_dir_ballots
            .join(format!("election__{}", &election.id))
            .join(format!("contest__{}", &contest.id))
            .join(format!("area__{}", area_config.id));

        let mut file = fs::OpenOptions::new()
            .write(true)
            .append(true)
            .create(true)
            .open(ballot_file.join("ballots.csv"))?;

        for i in 0..10 {
            let mut choices = vec![
                DecodedVoteChoice {
                    id: "0".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "1".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "2".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "3".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "4".to_owned(),
                    selected: -1,
                    write_in_text: None,
                },
            ];

            let mut plaintext_prepare = DecodedVoteContest {
                contest_id: contest.id.clone(),
                is_explicit_invalid: false,
                is_decline_to_vote: false,
                is_blank_ballot: false,
                invalid_errors: vec![],
                invalid_alerts: vec![],
                choices: vec![],
            };

            if i < 5 {
                choices[0].selected = 0;
            } // else we don't select any => blank vote

            plaintext_prepare.choices = choices;

            let plaintext = contest
                .encode_plaintext_contest_bigint(&plaintext_prepare)
                .unwrap();

            writeln!(file, "{}", plaintext)?;
        }

        let cli = CliRun {
            stage: "main".to_string(),
            pipe_id: "decode-ballots".to_string(),
            config: fixture.config_path.clone(),
            input_dir: fixture.root_dir.join("tests").join("input-dir"),
            output_dir: fixture.root_dir.join("tests").join("output-dir"),
        };

        let config = cli.validate()?;
        let mut state = State::new(&cli, &config)?;

        // DecodeBallots
        state.exec_next()?;

        // BallotImages
        state.exec_next()?;

        // DoTally
        state.exec_next()?;

        // MarkWinners
        state.exec_next()?;

        // Generate reports
        state.exec_next()?;

        // Generate database
        state.exec_next()?;

        let mut path = cli.output_dir.clone();
        path.push("velvet-generate-reports");
        path.push(format!("{}{}", PREFIX_ELECTION, &election.id));
        path.push(format!("{}{}", PREFIX_CONTEST, &contest.id));
        path.push(format!("{}{}", PREFIX_AREA, &area_config.id));
        path.push("report.json");

        let f = fs::File::open(&path)?;

        let reports: TemplateData = serde_json::from_reader(f)?;
        let report = &reports.reports[0];
        let contest_result = report.contest_result.clone().unwrap_or_default();

        assert_eq!(contest_result.census, 100);
        assert_eq!(
            report
                .candidate_result
                .iter()
                .map(|cr| cr.total_count)
                .sum::<u64>(),
            5
        );

        assert_eq!(contest_result.total_votes, 10);
        assert_eq!(contest_result.total_blank_votes, 0);
        assert_eq!(contest_result.total_valid_votes, 5);
        assert_eq!(contest_result.total_invalid_votes, 5);

        Ok(())
    }

    fn read_area_contest_result(
        output_dir: &std::path::Path,
        election_id: &str,
        contest_id: &str,
        area_id: &str,
    ) -> Result<ContestResult> {
        let path = output_dir
            .join(PipeNameOutputDir::DoTally.as_ref())
            .join(format!("{PREFIX_ELECTION}{election_id}"))
            .join(format!("{PREFIX_CONTEST}{contest_id}"))
            .join(format!("{PREFIX_AREA}{area_id}"))
            .join(OUTPUT_CONTEST_RESULT_FILE);

        Ok(serde_json::from_reader(fs::File::open(path)?)?)
    }

    /// Keeps the ballot images pipe from rendering PDFs, which needs a browser
    /// that the unit test environment does not provide.
    fn disable_ballot_images_pdfs(fixture: &TestFixture) -> Result<()> {
        let config_str = fs::read_to_string(&fixture.config_path)?;
        let mut config: Config = serde_json::from_str(&config_str)?;
        for stage in config.stages.stages_def.values_mut() {
            for pipe_config in &mut stage.pipeline {
                if pipe_config.pipe == PipeName::BallotImages {
                    let mut images_config = PipeConfigBallotImages::new();
                    images_config.enable_pdfs = false;
                    pipe_config.config = Some(serde_json::to_value(images_config)?);
                }
            }
        }
        fs::write(&fixture.config_path, serde_json::to_string(&config)?)?;

        Ok(())
    }

    /// Renders the multi-ballot receipts with the template that shows a blank
    /// vote box and a null vote box for every ballot.
    fn use_null_and_blank_receipt_template(fixture: &TestFixture) -> Result<()> {
        let config_str = fs::read_to_string(&fixture.config_path)?;
        let mut config: Config = serde_json::from_str(&config_str)?;
        for stage in config.stages.stages_def.values_mut() {
            for pipe_config in &mut stage.pipeline {
                if pipe_config.pipe != PipeName::MCBallotReceipts {
                    continue;
                }
                if let Some(value) = pipe_config.config.as_mut() {
                    let mut images_config: PipeConfigBallotImages =
                        serde_json::from_value(value.clone())?;
                    images_config.template =
                        include_str!("../resources/mcballot_receipts.hbs").to_string();
                    *value = serde_json::to_value(images_config)?;
                }
            }
        }
        fs::write(&fixture.config_path, serde_json::to_string(&config)?)?;

        Ok(())
    }

    /// Counts the receipts whose box next to `label` is checked.
    fn count_checked_boxes(html: &str, label: &str) -> usize {
        let marker = format!("{label}</span>");
        html.split(&marker)
            .skip(1)
            .filter(|rest| {
                rest.find("<input")
                    .and_then(|start| {
                        rest[start..]
                            .find("/>")
                            .map(|end| &rest[start..start + end])
                    })
                    .is_some_and(|input| input.contains("checked"))
            })
            .count()
    }

    /// A plaintext that does not decode is counted as an implicitly invalid
    /// vote, so the tally finishes and its totals match the channel counts.
    #[test]
    fn test_malformed_plaintext_counts_as_implicit_invalid_vote() -> Result<()> {
        let fixture = TestFixture::new()?;
        disable_ballot_images_pdfs(&fixture)?;

        let election_event_id = Uuid::new_v4();
        let election = fixture.create_election_config(&election_event_id, vec![Uuid::new_v4()])?;
        let contest =
            fixture.create_contest_config(&election.tenant_id, &election_event_id, &election.id)?;
        let mut area_config = fixture.create_area_config(
            &election.tenant_id,
            &election_event_id,
            &election.id,
            &Uuid::from_str(&contest.id)?,
            100,
            0,
            None,
            election.areas.first().cloned().map(|val| val.id),
        )?;

        area_config.votes_by_channel = Some(VotesByChannel::from([(
            ParticipationChannel::CastVote(VotingStatusChannel::ONLINE),
            6,
        )]));
        let area_config_path = fixture
            .input_dir_configs
            .join(format!("{PREFIX_ELECTION}{}", election.id))
            .join(format!("{PREFIX_CONTEST}{}", contest.id))
            .join(format!("{PREFIX_AREA}{}", area_config.id))
            .join("area-config.json");
        fs::write(area_config_path, serde_json::to_string(&area_config)?)?;

        let mut vote = get_blank_decoded_contest_plurality(&contest);
        vote.choices[0].selected = 0;
        let encoded = contest
            .encode_plaintext_contest_bigint(&vote)
            .map_err(Error::msg)?;
        let ballots_path = fixture
            .input_dir_ballots
            .join(format!("{PREFIX_ELECTION}{}", election.id))
            .join(format!("{PREFIX_CONTEST}{}", contest.id))
            .join(format!("{PREFIX_AREA}{}", area_config.id))
            .join(BALLOTS_FILE);
        let mut file = fs::File::create(ballots_path)?;
        for _ in 0..5 {
            writeln!(file, "{encoded}")?;
        }
        writeln!(file, "{MALFORMED_PLAINTEXT_LINE}")?;

        let cli = CliRun {
            stage: "main".to_string(),
            pipe_id: "decode-ballots".to_string(),
            config: fixture.config_path.clone(),
            input_dir: fixture.root_dir.join("tests").join("input-dir"),
            output_dir: fixture.root_dir.join("tests").join("output-dir"),
        };
        let config = cli.validate()?;
        let mut state = State::new(&cli, &config)?;

        state.exec_next()?; // DecodeBallots
        state.exec_next()?; // BallotImages
        state.exec_next()?; // DoTally

        let contest_result = read_area_contest_result(
            &cli.output_dir,
            &election.id.to_string(),
            &contest.id,
            &area_config.id.to_string(),
        )?;

        assert_eq!(contest_result.total_votes, 6);
        assert_eq!(contest_result.total_valid_votes, 5);
        assert_eq!(contest_result.total_invalid_votes, 1);
        assert_eq!(contest_result.invalid_votes.implicit, 1);

        // Every valid ballot marks a candidate and the one that did not decode
        // is not shown as a blank vote.
        let receipts = fs::read_to_string(
            cli.output_dir
                .join(PipeNameOutputDir::BallotImages.as_ref())
                .join(format!("{PREFIX_ELECTION}{}", election.id))
                .join(format!("{PREFIX_CONTEST}{}", contest.id))
                .join(format!("{PREFIX_AREA}{}", area_config.id))
                .join(BALLOT_IMAGES_OUTPUT_FILE_HTML),
        )?;
        assert_eq!(receipts.matches("<strong>ABSTENTION</strong>").count(), 0);

        Ok(())
    }

    /// A value beyond the layout of the ballot style is counted as an
    /// implicitly invalid vote in every contest of a multi-contest tally.
    #[test]
    fn test_undecodable_mcballot_counts_as_implicit_invalid_vote() -> Result<()> {
        let ballot_num = 20;
        let fixture = TestFixture::new_mc()?;
        use_null_and_blank_receipt_template(&fixture)?;

        generate_mcballots(&fixture, 1, 2, 1, ballot_num)?;

        let election_dir = fs::read_dir(&fixture.input_dir_ballots)?
            .next()
            .ok_or_else(|| Error::msg("election ballots directory"))??
            .path();
        let area_dir = fs::read_dir(&election_dir)?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .find(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(PREFIX_AREA))
            })
            .ok_or_else(|| Error::msg("area ballots directory"))?;
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(area_dir.join(BALLOTS_FILE))?;
        let beyond_every_layout = (BigUint::from(1u8) << 232u32) - 1u8;
        writeln!(file, "{beyond_every_layout}")?;

        let cli = CliRun {
            stage: "main".to_string(),
            pipe_id: "decode-ballots".to_string(),
            config: fixture.config_path.clone(),
            input_dir: fixture.root_dir.join("tests").join("input-dir"),
            output_dir: fixture.root_dir.join("tests").join("output-dir"),
        };
        let config = cli.validate()?;
        let mut state = State::new(&cli, &config)?;

        state.exec_next()?; // DecodeBallots
        state.exec_next()?; // DecodeMCBallots
        state.exec_next()?; // BallotImages
        state.exec_next()?; // MultiBallotReceipts
        state.exec_next()?; // DoTally

        let election_id = election_dir
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix(PREFIX_ELECTION))
            .ok_or_else(|| Error::msg("election id"))?
            .to_string();
        let area_id = area_dir
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix(PREFIX_AREA))
            .ok_or_else(|| Error::msg("area id"))?
            .to_string();
        let contest_ids: Vec<String> = fs::read_dir(&election_dir)?
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .and_then(|name| name.strip_prefix(PREFIX_CONTEST))
                    .map(str::to_string)
            })
            .collect();
        assert_eq!(contest_ids.len(), 2);

        for contest_id in contest_ids {
            let contest_result =
                read_area_contest_result(&cli.output_dir, &election_id, &contest_id, &area_id)?;

            assert_eq!(contest_result.total_votes, u64::from(ballot_num) + 1);
            assert_eq!(contest_result.invalid_votes.implicit, 1);
        }

        // The receipt of the ballot that did not decode is a null vote, not a
        // blank one.
        let mut receipts = String::new();
        for entry in WalkDir::new(
            cli.output_dir
                .join(PipeNameOutputDir::MCBallotImages.as_ref()),
        )
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "html"))
        {
            receipts.push_str(&fs::read_to_string(entry.path())?);
        }
        let decoded_mcballots_path = cli
            .output_dir
            .join(PipeNameOutputDir::DecodeMCBallots.as_ref())
            .join(format!("{PREFIX_ELECTION}{election_id}"))
            .join(format!("{PREFIX_AREA}{area_id}"))
            .join(decode_mcballots::OUTPUT_DECODED_BALLOTS_FILE);
        let decoded_mcballots: Vec<DecodedBallotChoices> =
            serde_json::from_reader(fs::File::open(decoded_mcballots_path)?)?;
        let blank_ballots = decoded_mcballots
            .iter()
            .filter(|ballot| {
                ballot
                    .choices
                    .iter()
                    .all(|contest| contest.choices.is_empty() && contest.invalid_errors.is_empty())
            })
            .count();
        assert_eq!(decoded_mcballots.len(), ballot_num as usize + 1);
        assert_eq!(count_checked_boxes(&receipts, "Null Vote"), 1);
        assert_eq!(count_checked_boxes(&receipts, "Blank vote"), blank_ballots);

        Ok(())
    }

    #[test]
    fn test_hierarchical_area_aggregation() -> Result<()> {
        // Step 1: Creating Election event, election, contest, 2 areas with
        // parent-child relation and connect contest to parent area
        let fixture = TestFixture::new()?;

        let election_event_id = Uuid::new_v4();
        let parent_area_id = Uuid::new_v4();
        let child_area_id = Uuid::new_v4();
        let area_ids: Vec<Uuid> = vec![parent_area_id.clone(), child_area_id.clone()];

        let mut election = fixture.create_election_config_2(
            &election_event_id,
            vec![
                (child_area_id, Some(parent_area_id)),
                (parent_area_id, None),
            ],
        )?;
        election.ballot_styles.clear();

        let contest =
            fixture.create_contest_config(&election.tenant_id, &election_event_id, &election.id)?;

        // Create hierarchical area structure and associate parent area with the
        // contest
        let parent_area_config = fixture
            .create_area_config(
                &election.tenant_id,
                &election_event_id,
                &election.id,
                &Uuid::from_str(&contest.id).unwrap(),
                150,
                0,
                None,
                Some(parent_area_id.to_string()),
            )
            .unwrap();
        let child_area_config = fixture
            .create_area_config(
                &election.tenant_id,
                &election_event_id,
                &election.id,
                &Uuid::from_str(&contest.id).unwrap(),
                100,
                0,
                Some(parent_area_id.clone()),
                Some(child_area_id.to_string()),
            )
            .unwrap();
        let areas_config = vec![parent_area_config.clone(), child_area_config.clone()];

        // TODO: what's the use of this?
        election.ballot_styles.push(generate_ballot_style(
            &election.tenant_id,
            &election.election_event_id,
            &election.id,
            &parent_area_config.id,
            vec![contest.clone()],
        ));
        election.ballot_styles.push(generate_ballot_style(
            &election.tenant_id,
            &election.election_event_id,
            &election.id,
            &child_area_config.id,
            vec![contest.clone()],
        ));

        // Step 2: Create 10 votes for each area
        for i in 0..2 {
            println!(
                " ----- i {} Area {} Contest {}",
                i, areas_config[i].id, contest.id
            );
            let ballots_path = fixture
                .input_dir_ballots
                .join(format!("election__{}", &election.id))
                .join(format!("contest__{}", contest.id))
                .join(format!("area__{}", areas_config[i].id))
                .join("ballots.csv");
            println!("ballots_path={ballots_path:?}");

            let mut ballots_csv_file = fs::OpenOptions::new()
                .write(true)
                .append(true)
                .create(true)
                .open(ballots_path)?;

            (0..10).try_for_each(|ballot_num| {
                let choices = vec![
                    DecodedVoteChoice {
                        id: "0".to_owned(),
                        selected: if ballot_num % 5 == 0 { 0 } else { -1 },
                        write_in_text: None,
                    },
                    DecodedVoteChoice {
                        id: "1".to_owned(),
                        selected: if ballot_num % 5 == 1 { 0 } else { -1 },
                        write_in_text: None,
                    },
                    DecodedVoteChoice {
                        id: "2".to_owned(),
                        selected: if ballot_num % 5 == 2 { 0 } else { -1 },
                        write_in_text: None,
                    },
                    DecodedVoteChoice {
                        id: "3".to_owned(),
                        selected: if ballot_num % 5 == 3 { 0 } else { -1 },
                        write_in_text: None,
                    },
                    DecodedVoteChoice {
                        id: "4".to_owned(),
                        selected: if ballot_num % 5 == 4 { 0 } else { -1 },
                        write_in_text: None,
                    },
                ];

                let plaintext_prepare = DecodedVoteContest {
                    contest_id: contest.id.clone(),
                    is_explicit_invalid: false,
                    is_decline_to_vote: false,
                    is_blank_ballot: false,
                    invalid_errors: vec![],
                    invalid_alerts: vec![],
                    choices: choices,
                };

                let plaintext = contest
                    .encode_plaintext_contest_bigint(&plaintext_prepare)
                    .unwrap();
                writeln!(ballots_csv_file, "{}", plaintext)?;

                Ok::<(), Error>(())
            })?;
        }

        // Step 3: Generate tallies and test expected results
        // Set up CLI configuration
        let cli = CliRun {
            stage: "main".to_string(),
            pipe_id: "decode-ballots".to_string(),
            config: fixture.config_path.clone(),
            input_dir: fixture.root_dir.join("tests").join("input-dir"),
            output_dir: fixture.root_dir.join("tests").join("output-dir"),
        };

        let config = cli.validate()?;
        let mut state = State::new(&cli, &config)?;

        // Execute pipeline stages
        state.exec_next()?; // DecodeBallots
        state.exec_next()?; // BallotImages
        state.exec_next()?; // DoTally
        state.exec_next()?; // MarkWinners
        state.exec_next()?; // Generate reports

        // Verify results for the contest
        // Results would be just of voters that were directly assigned the area
        for (index, area_config) in areas_config.into_iter().enumerate() {
            let area_path = cli
                .output_dir
                .join("velvet-generate-reports")
                .join(format!("{}{}", PREFIX_ELECTION, &election.id))
                .join(format!("{}{}", PREFIX_CONTEST, &contest.id))
                .join(format!("{}{}", PREFIX_AREA, &area_config.id));

            // check total_votes in non-aggregated report
            let report_path = area_path.join("report.json");
            let f = fs::File::open(&report_path)?;
            let reports: TemplateData = serde_json::from_reader(f)?;
            let report = &reports.reports[0];
            let contest_result = report.contest_result.clone().unwrap_or_default();

            assert_eq!(
                contest_result.total_votes, 10,
                "testing 10 votes expected in the contest for the area"
            );

            // the parent area config has no parent, but should have an
            // aggregate report
            if area_config.parent_id.is_none() {
                let aggregate_report_path = area_path.join("aggregate").join("report.json");
                println!("aggregate_report_path = {aggregate_report_path:?}");
                let f = fs::File::open(&aggregate_report_path)?;
                let reports: TemplateData = serde_json::from_reader(f)?;
                let report = &reports.reports[0];
                let contest_result = report.contest_result.clone().unwrap_or_default();
                assert_eq!(
                    contest_result.total_votes,
                    // in parent, aggregate is 20: 10 from the children + 10
                    // itself
                    20,
                    "testing total_votes in aggregate result"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn test_check_voting_not_allowed_next() {
        // Case 1: InvalidVotePolicy::NOT_ALLOWED but there aren't any invalid_errors -> false
        let contest1 = get_contest_plurality(
            EOverVotePolicy::ALLOWED,
            EBlankVotePolicy::ALLOWED,
            InvalidVotePolicy::NOT_ALLOWED,
            None,
        );
        let mut decoded_contests1: HashMap<String, DecodedVoteContest> = HashMap::new();
        let decoded_contest = get_decoded_contest_plurality(&contest1);
        decoded_contests1.insert(contest1.id.clone(), decoded_contest);

        let result = check_voting_not_allowed_next_util(vec![contest1], decoded_contests1);
        assert_eq!(result, false);

        // Case 2: EBlankVotePolicy::NOT_ALLOWED and there aren't any votes cast -> true
        let contest2: Contest = get_contest_plurality(
            EOverVotePolicy::ALLOWED,
            EBlankVotePolicy::NOT_ALLOWED,
            InvalidVotePolicy::ALLOWED,
            None,
        );
        let mut decoded_contests2: HashMap<String, DecodedVoteContest> = HashMap::new();
        let decoded_contest = get_blank_decoded_contest_plurality(&contest2);
        decoded_contests2.insert(contest2.id.clone(), decoded_contest);

        let result = check_voting_not_allowed_next_util(vec![contest2], decoded_contests2);
        assert_eq!(result, true);

        // Case 3: EBlankVotePolicy::NOT_ALLOWED still blocks blank votes when minVotes = 0
        let contest3 = get_contest_plurality(
            EOverVotePolicy::ALLOWED,
            EBlankVotePolicy::NOT_ALLOWED,
            InvalidVotePolicy::NOT_ALLOWED,
            Some(0),
        );
        let mut decoded_contests3: HashMap<String, DecodedVoteContest> = HashMap::new();
        let decoded_contest = get_blank_decoded_contest_plurality(&contest3);
        decoded_contests3.insert(contest3.id.clone(), decoded_contest);

        let result = check_voting_not_allowed_next_util(vec![contest3], decoded_contests3);
        assert_eq!(result, true);

        // Case 4: EBlankVotePolicy::NOT_ALLOWED blocks blank votes when InvalidVotePolicy is NOT_ALLOWED
        let contest4 = get_contest_plurality(
            EOverVotePolicy::ALLOWED,
            EBlankVotePolicy::NOT_ALLOWED,
            InvalidVotePolicy::NOT_ALLOWED,
            None,
        );
        let mut decoded_contests4: HashMap<String, DecodedVoteContest> = HashMap::new();
        let decoded_contest = get_blank_decoded_contest_plurality(&contest4);
        decoded_contests4.insert(contest4.id.clone(), decoded_contest);

        let result = check_voting_not_allowed_next_util(vec![contest4], decoded_contests4);
        assert_eq!(result, true);

        // Case 5: Missing decoded state means validation is not ready, so fail closed
        let contest5 = get_contest_plurality(
            EOverVotePolicy::ALLOWED,
            EBlankVotePolicy::ALLOWED,
            InvalidVotePolicy::NOT_ALLOWED,
            None,
        );

        let result = check_voting_not_allowed_next_util(vec![contest5], HashMap::new());
        assert_eq!(result, true);
    }

    #[test]
    fn test_check_voting_error_dialog() {
        // Case 1: InvalidVotePolicy::WARN_INVALID_IMPLICIT_AND_EXPLICIT and is_explicit_invalid = true -> true
        let contest1 = get_contest_plurality(
            EOverVotePolicy::ALLOWED,
            EBlankVotePolicy::ALLOWED,
            InvalidVotePolicy::WARN_INVALID_IMPLICIT_AND_EXPLICIT,
            None,
        );
        let mut decoded_contests1: HashMap<String, DecodedVoteContest> = HashMap::new();
        let decoded_contest = get_decoded_contest_plurality(&contest1);
        decoded_contests1.insert(contest1.id.clone(), decoded_contest);

        let result = check_voting_error_dialog_util(vec![contest1], decoded_contests1);
        assert_eq!(result, true);

        // Case 2: EBlankVotePolicy::WARN and choices_selected = 0 -> true
        let contest2 = get_contest_plurality(
            EOverVotePolicy::ALLOWED,
            EBlankVotePolicy::WARN,
            InvalidVotePolicy::ALLOWED,
            None,
        );
        let mut decoded_contests2: HashMap<String, DecodedVoteContest> = HashMap::new();
        let decoded_contest = get_blank_decoded_contest_plurality(&contest2);
        decoded_contests2.insert(contest2.id.clone(), decoded_contest);

        let result = check_voting_error_dialog_util(vec![contest2], decoded_contests2);
        assert_eq!(result, true);

        // Case 3: EBlankVotePolicy::ALLOWED and minVotes = 0 and InvalidVotePolicy::NOT_ALLOWED -> false
        let contest3 = get_contest_plurality(
            EOverVotePolicy::ALLOWED,
            EBlankVotePolicy::ALLOWED,
            InvalidVotePolicy::NOT_ALLOWED,
            Some(0),
        );
        let mut decoded_contests3: HashMap<String, DecodedVoteContest> = HashMap::new();
        let decoded_contest = get_blank_decoded_contest_plurality(&contest3);
        decoded_contests3.insert(contest3.id.clone(), decoded_contest);

        let result = check_voting_error_dialog_util(vec![contest3], decoded_contests3);
        assert_eq!(result, false);
    }
}
