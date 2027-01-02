// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::ballot::*;
use crate::ballot_codec::*;
use crate::plaintext::*;
use crate::types::ceremonies::CountingAlgType;
use num_traits::ToPrimitive;
use std::collections::HashMap;

#[derive(Debug, PartialEq, Eq)]
pub struct RawBallotContest {
    pub bases: Vec<u64>,
    pub choices: Vec<u64>,
}
impl RawBallotContest {
    // FIXME add validation (eg all values within range)
    // FIXME ensure this struct is always created with via RawBallotContest::new
    pub fn new(bases: Vec<u64>, choices: Vec<u64>) -> Self {
        RawBallotContest { bases, choices }
    }
}

pub trait RawBallotCodec {
    fn encode_to_raw_ballot(
        &self,
        plaintext: &DecodedVoteContest,
    ) -> Result<RawBallotContest, String>;

    fn decode_from_raw_ballot(
        &self,
        raw_ballot: &RawBallotContest,
    ) -> Result<DecodedVoteContest, String>;

    fn available_write_in_characters_estimate(
        &self,
        plaintext: &DecodedVoteContest,
    ) -> Result<i32, String>;
}

impl RawBallotCodec for Contest {
    fn available_write_in_characters_estimate(
        &self,
        plaintext: &DecodedVoteContest,
    ) -> Result<i32, String> {
        let raw_ballot = self.encode_to_raw_ballot(&plaintext)?;
        let used_bits = raw_ballot
            .bases
            .iter()
            .map(|el| (*el as f64).log2().ceil() as u64)
            .sum::<u64>() as i32;
        // we have a maximum of 29 bytes and each character takes 5 bits
        let remaining_bits: i32 = 29 * 8 - used_bits;

        let char_map = self.get_char_map();
        let base_bits = (char_map.base() as f64).log2().ceil() as i32;

        if remaining_bits > 0 {
            // div_ceil: round up for positive numbers
            Ok((remaining_bits as u32).div_ceil(base_bits as u32) as i32)
        } else {
            // div_floor: round toward negative infinity for negative numbers
            Ok((remaining_bits / base_bits)
                - if remaining_bits % base_bits != 0 {
                    1
                } else {
                    0
                })
        }
    }

    fn encode_to_raw_ballot(
        &self,
        plaintext: &DecodedVoteContest,
    ) -> Result<RawBallotContest, String> {
        let context = ContestCodecContext::new(self)?;
        let mut bases = context.single_contest_bases()?;
        let mut choices: Vec<u64> = vec![];

        let char_map = self.get_char_map();
        let explicit_blank_candidate = context.explicit_blank_candidate;

        let candidates_map = &context.candidates_by_id;

        // sort candidates by id
        let mut sorted_choices = plaintext.choices.clone();
        sorted_choices.sort_by_key(|q| q.id.clone());

        // Separate the candidates between:
        // - Invalid vote candidate (if any)
        // - Write-ins (if any)
        // - Valid candidates (normal candidates + write-ins if any)
        let is_explicit_invalid = plaintext.is_explicit_invalid
            || sorted_choices.iter().any(|choice| {
                choice.selected > -1
                    && candidates_map
                        .get(choice.id.as_str())
                        .map(|candidate| candidate.is_explicit_invalid())
                        .unwrap_or(false)
            });
        choices.push(u64::from(is_explicit_invalid));
        if let Some(candidate) = explicit_blank_candidate {
            let is_explicit_blank = sorted_choices
                .iter()
                .find(|choice| choice.id == candidate.id)
                .map(|choice| choice.selected > -1)
                .unwrap_or(false);
            choices.push(u64::from(is_explicit_blank));
        }

        for choice in sorted_choices.iter() {
            let candidate =
                candidates_map.get(choice.id.as_str()).ok_or_else(|| {
                    "choice id is not a valid candidate".to_string()
                })?;
            if candidate.is_explicit_invalid() || candidate.is_explicit_blank()
            {
                continue;
            }
            match self.get_counting_algorithm() {
                CountingAlgType::PluralityAtLarge => {
                    // We just flag if the candidate was selected or not with 1
                    // for selected and 0 otherwise
                    choices.push(u64::from(choice.selected > -1));
                }
                _ => {
                    // we add 1 because the counting starts with 1, as zero
                    // means this candidate was not voted /
                    // ranked (selected was -1). This should work for IRV and
                    // other preferencial counting algorithms
                    let value =
                        (choice.selected + 1).to_u64().ok_or_else(|| {
                            "selected value must be positive or zero"
                                .to_string()
                        })?;
                    choices.push(value);
                }
            }
        }
        // Populate the bases and the raw_ballot values with the write-ins
        // if there's any. We will through each write-in (if any), and then
        // encode the write-in candidate.text string with UTF-8 and use for
        // each byte a specific value with base 256 and end each write-in
        // with a \0 byte. Note that even write-ins.
        if self.allow_writeins() {
            for choice in sorted_choices.iter() {
                let candidate =
                    candidates_map.get(choice.id.as_str()).ok_or_else(
                        || "choice id is not a valid candidate".to_string(),
                    )?;
                let is_write_in = candidate.is_write_in();
                if choice.write_in_text.is_none() && is_write_in {
                    // we don't do a bases.push_back(256) as this is done in
                    // getBases() to end it with a zero
                    choices.push(0);
                }
                if choice.write_in_text.is_some() && is_write_in {
                    let text = choice.write_in_text.clone().unwrap();
                    if text.is_empty() {
                        // we don't do a bases.push_back(256) as this is done in
                        // getBases() to end it with a zero
                        choices.push(0);
                    } else {
                        // MAPPER
                        let base = char_map.base();
                        let bytes = char_map.to_bytes(&text)?;
                        for byte in bytes {
                            choices.push(byte as u64);
                            bases.push(base);
                        }

                        // End it with a zero. we don't do a
                        // bases.push_back(256) as this is
                        // done in getBases()
                        choices.push(0);
                    }
                }
            }
        }

        Ok(RawBallotContest { bases, choices })
    }

    /**
     * Decodes a raw ballot
     */
    fn decode_from_raw_ballot(
        &self,
        raw_ballot: &RawBallotContest,
    ) -> Result<DecodedVoteContest, String> {
        // IMPORTANT: Do not return in the middle of the function if there's an
        // error. We want to collect ALL errors first, then return with as much
        // valid information (and a comprehensive error list) as possible at
        // the end of the function

        let context = ContestCodecContext::new(self)?;
        let choices = raw_ballot.choices.clone();
        let is_explicit_invalid: bool = !choices.is_empty() && (choices[0] > 0);
        let explicit_blank_candidate = context.explicit_blank_candidate;
        let mut index = 1usize;
        let is_explicit_blank = if explicit_blank_candidate.is_some() {
            let explicit_blank_flag =
                choices.get(index).copied().unwrap_or(0) > 0;
            index += 1;
            explicit_blank_flag
        } else {
            false
        };

        // Prepare the return value to pass it around, its values can still be
        // modified.
        let mut decoded_contest = DecodedVoteContest {
            contest_id: self.id.clone(),
            is_explicit_invalid,
            is_decline_to_vote: false, // only for multi-contest encryption
            is_blank_ballot: false,    // only for multi-contest encryption
            invalid_errors: vec![],
            invalid_alerts: vec![],
            choices: vec![],
        };
        let char_map = self.get_char_map();

        // 1. candidates sorted by id and segmented, precomputed once per
        //    contest in the codec context
        let sorted_candidates = &context.sorted_candidates;
        let write_in_candidates: Vec<&Candidate> = sorted_candidates
            .iter()
            .copied()
            .filter(|candidate| candidate.is_write_in())
            .collect();
        // 4. Do some verifications on the number of choices: Checking that the
        //    raw_ballot has as many choices as required
        let min_choices_len = context.sorted_normal_candidates.len()
            + 1
            + usize::from(explicit_blank_candidate.is_some());
        if choices.len() < min_choices_len {
            // Invalid Ballot: Not enough choices to decode
            decoded_contest.invalid_errors.push(InvalidPlaintextError {
                error_type: InvalidPlaintextErrorType::EncodingError,
                candidate_id: None,
                message: Some("errors.encoding.notEnoughChoices".to_string()),
                message_map: HashMap::new(),
            });
        }

        // 5. Populate the valid candidates. We asume they are in the same order
        //    as
        // in    raw_ballot["choices"]
        // we add 1 to the index because raw_ballot.choice[0] is just the
        // invalidVoteFlag
        for candidate in sorted_candidates
            .iter()
            .copied()
            .filter(|candidate| !candidate.is_explicit_invalid())
        {
            if candidate.is_explicit_blank() {
                decoded_contest.choices.push(DecodedVoteChoice {
                    id: candidate.id.clone(),
                    selected: if is_explicit_blank { 0 } else { -1 },
                    write_in_text: None,
                });
                continue;
            }
            if choices.len() <= index {
                break;
            }
            // TODO: here we do return an error, because it's difficult to
            // recover from this one
            let choice_value = choices[index]
                .clone()
                .to_i64()
                .ok_or_else(|| "choice out of range".to_string())?;

            decoded_contest.choices.push(DecodedVoteChoice {
                id: candidate.id.clone(),
                selected: choice_value - 1,
                write_in_text: None,
            });

            index += 1;
        }
        // 6. Decode the write-in texts into UTF-8 and split by the \0
        // character,    finally the text for the write-ins.
        let mut write_in_index = index;
        for candidate in &write_in_candidates {
            if write_in_index >= choices.len() {
                break;
            }
            // collect the string bytes
            let mut write_in_bytes: Vec<u8> = vec![];

            while write_in_index < choices.len() && choices[write_in_index] != 0
            {
                let value_res = choices[write_in_index]
                    .to_u8()
                    .ok_or_else(|| "Write-in choice out of range".to_string());

                if let Ok(new_value) = value_res {
                    write_in_bytes.push(new_value);
                } else {
                    decoded_contest.invalid_errors.push(
                        InvalidPlaintextError {
                            error_type:
                                InvalidPlaintextErrorType::EncodingError,
                            candidate_id: Some(candidate.id.clone()),
                            message: Some(
                                "errors.encoding.writeInChoiceOutOfRange"
                                    .to_string(),
                            ),
                            message_map: HashMap::from([(
                                "index".to_string(),
                                write_in_index.to_string(),
                            )]),
                        },
                    );
                }

                write_in_index += 1;
            }

            // check index is not out of bounds
            if write_in_index >= choices.len() {
                decoded_contest.invalid_errors.push(InvalidPlaintextError {
                    error_type: InvalidPlaintextErrorType::EncodingError,
                    candidate_id: Some(candidate.id.clone()),
                    message: Some(
                        "errors.encoding.writeInNotEndInZero".to_string(),
                    ),
                    message_map: HashMap::new(),
                });
            }
            // skip the 0 character
            else if choices[write_in_index] == 0 {
                write_in_index += 1;
            }

            // MAPPER
            let write_in_str_res = char_map.to_string(&write_in_bytes);

            if write_in_str_res.is_err() {
                decoded_contest.invalid_errors.push(InvalidPlaintextError {
                    error_type: InvalidPlaintextErrorType::EncodingError,
                    candidate_id: Some(candidate.id.clone()),
                    message: Some(
                        "errors.encoding.bytesToUtf8Conversion".to_string(),
                    ),
                    message_map: HashMap::from([(
                        "errorMessage".to_string(),
                        write_in_str_res.clone().unwrap_err(),
                    )]),
                });
            }

            let write_in_str = write_in_str_res.map(Some).unwrap_or(None);

            // add write_in to choice. An explicit invalid candidate has no
            // decoded choice, so its write-in text is consumed and dropped.
            if let Some(choice) = decoded_contest
                .choices
                .iter_mut()
                .find(|choice| choice.id == candidate.id)
            {
                choice.write_in_text = write_in_str;
            }
        }

        if write_in_index < choices.len() {
            decoded_contest
                .invalid_errors
                .push(InvalidPlaintextError::ballot_too_large());
        }

        // The explicit invalid marker is not among the decoded choices, so
        // it is checked through the invalid flag, as the multi-contest
        // decoder does.
        let disabled_selection_check = check_disabled_candidate_selections(
            decoded_contest
                .choices
                .iter()
                .filter(|choice| choice.selected > -1)
                .filter_map(|choice| {
                    context.candidates_by_id.get(choice.id.as_str()).copied()
                })
                .chain(
                    context
                        .explicit_invalid_candidate
                        .filter(|_| is_explicit_invalid),
                ),
        );
        decoded_contest.update(disabled_selection_check);

        let presentation = self.presentation.clone().unwrap_or_default();

        let invalid_vote_policy_errors =
            check_invalid_vote_policy(&presentation, is_explicit_invalid);
        decoded_contest.update(invalid_vote_policy_errors);

        // implicit invalid errors
        let num_selected_candidates = decoded_contest
            .choices
            .iter()
            .filter(|choice| {
                choice.selected > -1
                    && self
                        .candidates
                        .iter()
                        .find(|candidate| candidate.id == choice.id)
                        .map(|candidate| !candidate.is_explicit_blank())
                        .unwrap_or(true)
            })
            .count();

        let (max_votes, min_votes, maxmin_errors) =
            check_max_min_votes_policy(self.max_votes, self.min_votes);
        decoded_contest.update(maxmin_errors);

        // Explicit invalid and explicit blank flags count as selections
        // for the min_votes, max_votes and blank-vote rules. Only the
        // explicit invalid flag counts for the undervote rule, since a
        // selected explicit blank skips it.
        let num_selected_with_markers = num_selected_candidates
            + usize::from(is_explicit_invalid)
            + usize::from(is_explicit_blank);

        if let Some(max_votes) = max_votes.clone() {
            let overvote_check = check_over_vote_policy(
                &presentation,
                num_selected_with_markers,
                max_votes,
            );
            decoded_contest.update(overvote_check);
        }

        if let Some(min_votes) = min_votes.clone() {
            let min_check =
                check_min_vote_policy(num_selected_with_markers, min_votes);
            decoded_contest.update(min_check);
        }

        // A selected explicit blank is a deliberate choice, not an
        // undervote, so it skips the undervote check.
        if !is_explicit_blank {
            let under_vote_check = check_under_vote_policy(
                &presentation,
                num_selected_with_markers,
                max_votes.clone(),
                min_votes.clone(),
            );
            decoded_contest.update(under_vote_check);
        }

        // handle blank vote policy. A selected explicit blank or explicit
        // invalid marker counts as a selection, so it is not a blank vote.
        let blank_vote_check = check_blank_vote_policy(
            &presentation,
            num_selected_with_markers,
            is_explicit_invalid,
        );
        decoded_contest.update(blank_vote_check);

        if self.get_counting_algorithm().is_preferential() {
            match decoded_contest.validate_preferencial_order() {
                Ok(()) => {}
                Err(errors) => {
                    for error in errors {
                        match error {
                            PreferencialOrderErrorType::PreferenceOrderWithGaps => {
                                let check =
                                    check_preference_gaps_policy(&presentation);
                                decoded_contest.update(check);
                            }
                            PreferencialOrderErrorType::DuplicatedPosition => {
                                let check =
                                    check_duplicated_rank_policy(&presentation);
                                decoded_contest.update(check);
                            }
                        }
                    }
                }
            }
        }

        Ok(decoded_contest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raw_ballot::EUnderVotePolicy;

    use crate::ballot;
    use crate::ballot_codec::*;
    use crate::fixtures::ballot_codec::*;
    use crate::mixed_radix::encode;
    use crate::types::ceremonies::CountingAlgType;
    use std::cmp;

    #[test]
    fn test_contest_encode_to_raw_ballot() {
        let fixtures = get_fixtures();
        for fixture in fixtures {
            println!("fixture: {}", &fixture.title);
            let raw_ballot =
                fixture.contest.encode_to_raw_ballot(&fixture.plaintext);
            let expected_error =
                fixture.expected_errors.and_then(|expected_map| {
                    expected_map.get("contest_encode_to_raw_ballot").cloned()
                });

            if let Some(error) = expected_error {
                if error != *"disabled" {
                    assert_eq!(error, raw_ballot.expect_err("Expected error!"));
                }
            } else {
                assert_eq!(
                    fixture.raw_ballot,
                    raw_ballot.expect("Expected value but got error")
                );
            }
        }
    }

    #[test]
    fn test_contest_encode_raw_ballot() {
        let fixtures = get_fixtures();
        for fixture in fixtures {
            println!("fixture: {}", &fixture.title);
            let encoded_bigint =
                encode(&fixture.raw_ballot.choices, &fixture.raw_ballot.bases);

            let encoded_ballot = encoded_bigint
                .map(|value| encode_bigint_to_bytes(&value).unwrap());
            let encoded_byte_array = encoded_ballot
                .clone()
                .map(|value| encode_vec_to_array(&value).unwrap());

            let expected_error =
                fixture.expected_errors.and_then(|expected_map| {
                    expected_map.get("contest_encode_raw_ballot").cloned()
                });
            if expected_error.is_some() {
                assert_eq!(
                    expected_error.unwrap(),
                    encoded_ballot.expect_err("Expected error!")
                );
            } else {
                assert_eq!(
                    &fixture.encoded_ballot,
                    &encoded_byte_array.expect("Expected value")
                );
            }
        }
    }

    #[test]
    fn test_contest_decode_raw_ballot() {
        let fixtures = get_fixtures();
        for fixture in fixtures {
            println!("fixture: {}", &fixture.title);
            let decoded_ballot_res =
                fixture.contest.decode_from_raw_ballot(&fixture.raw_ballot);
            let expected_error =
                fixture.expected_errors.and_then(|expected_map| {
                    expected_map.get("contest_decode_raw_ballot").cloned()
                });
            if expected_error.is_some() {
                decoded_ballot_res.expect_err("Expected error");
            } else {
                let decoded_ballot =
                    decoded_ballot_res.expect("Expected ballot but got error");
                for idx in 0..decoded_ballot.choices.len() {
                    assert_eq!(
                        decoded_ballot.choices[idx].id,
                        fixture.plaintext.choices[idx].id
                    );
                    assert_eq!(
                        decoded_ballot.choices[idx].write_in_text,
                        fixture.plaintext.choices[idx].write_in_text
                    );
                    if fixture.contest.get_counting_algorithm()
                        == CountingAlgType::PluralityAtLarge
                    {
                        assert_eq!(
                            decoded_ballot.choices[idx].selected,
                            cmp::min(
                                fixture.plaintext.choices[idx].selected,
                                0
                            )
                        );
                    } else {
                        assert_eq!(
                            decoded_ballot.choices[idx].selected,
                            fixture.plaintext.choices[idx].selected
                        );
                    }
                }

                let num_selected_candidates = decoded_ballot
                    .choices
                    .iter()
                    .filter(|choice| choice.selected > -1)
                    .count();
                let max_votes = match usize::try_from(fixture.contest.max_votes)
                {
                    Ok(val) => Some(val),
                    Err(_) => None,
                };
                let min_votes = match usize::try_from(fixture.contest.min_votes)
                {
                    Ok(val) => Some(val),
                    Err(_) => None,
                };

                if let (Some(max_votes), Some(min_votes)) =
                    (max_votes, min_votes)
                {
                    // Test for undervote
                    if let Some(ballot::ContestPresentation {
                        under_vote_policy: Some(under_vote_policy),
                        ..
                    }) = fixture.contest.presentation
                    {
                        if num_selected_candidates < max_votes
                            && num_selected_candidates >= min_votes
                            && under_vote_policy != EUnderVotePolicy::ALLOWED
                        {
                            let has_under_vote_policy = decoded_ballot
                                .invalid_alerts
                                .iter()
                                .any(|alert| {
                                    alert.message
                                        == Some(
                                            "errors.implicit.underVote"
                                                .to_string(),
                                        )
                                });
                            assert!(
                                has_under_vote_policy,
                                "Expected undervote policy not found in invalid_alerts"
                            );
                        }
                    }
                    // Test for overvote
                    if num_selected_candidates > max_votes {
                        let has_max_vote_error =
                            decoded_ballot.invalid_errors.iter().any(|err| {
                                err.message
                                    == Some(
                                        "errors.implicit.selectedMax"
                                            .to_string(),
                                    )
                            });
                        assert!(has_max_vote_error, "Expected selected max overvote error not found in invalid_errors");
                    }
                }
            }
        }
    }

    #[test]
    fn test_irv_invalid_ballot() {
        let fixture = get_irv_fixture_invalid_ballot();

        // Encode the plaintext to raw ballot
        let encoded_raw_ballot = fixture
            .contest
            .encode_to_raw_ballot(&fixture.plaintext)
            .expect("Failed to encode plaintext to raw ballot");

        // Decode the raw ballot back to plaintext
        let decoded_plaintext = fixture
            .contest
            .decode_from_raw_ballot(&encoded_raw_ballot)
            .expect("Failed to decode raw ballot to plaintext");

        // Compare the selections of the choices
        assert_eq!(
            decoded_plaintext.is_invalid(),
            true,
            "Ballot should be invalid"
        );
    }

    #[test]
    fn test_irv_encode_decode() {
        let fixture = get_irv_fixture_valid_ballot();

        // Encode the plaintext to raw ballot
        let encoded_raw_ballot = fixture
            .contest
            .encode_to_raw_ballot(&fixture.plaintext)
            .expect("Failed to encode plaintext to raw ballot");

        // Decode the raw ballot back to plaintext
        let decoded_plaintext = fixture
            .contest
            .decode_from_raw_ballot(&encoded_raw_ballot)
            .expect("Failed to decode raw ballot to plaintext");

        // Compare the selections of the choices
        assert_eq!(
            fixture.plaintext.choices.len(),
            decoded_plaintext.choices.len(),
            "Number of choices should match"
        );

        for idx in 0..fixture.plaintext.choices.len() {
            assert_eq!(
                fixture.plaintext.choices[idx].id,
                decoded_plaintext.choices[idx].id,
                "Choice ID should match at index {}",
                idx
            );
            assert_eq!(
                fixture.plaintext.choices[idx].selected,
                decoded_plaintext.choices[idx].selected,
                "Choice selection should match at index {}",
                idx
            );
        }
    }

    fn explicit_blank_fixture(
    ) -> (Contest, DecodedVoteContest, DecodedVoteContest) {
        let mut contest = get_configurable_contest(
            1,
            3,
            CountingAlgType::PluralityAtLarge,
            false,
            None,
            false,
        );
        contest.candidates[2]
            .presentation
            .get_or_insert_with(ballot::CandidatePresentation::default)
            .is_explicit_blank = Some(true);
        contest.candidates[2].name = Some("Blank vote".to_string());

        let implicit_blank = DecodedVoteContest {
            contest_id: contest.id.clone(),
            is_explicit_invalid: false,
            is_decline_to_vote: false,
            is_blank_ballot: false,
            invalid_errors: vec![],
            invalid_alerts: vec![],
            choices: contest
                .candidates
                .iter()
                .map(|candidate| DecodedVoteChoice {
                    id: candidate.id.clone(),
                    selected: -1,
                    write_in_text: None,
                })
                .collect(),
        };
        let mut explicit_blank = implicit_blank.clone();
        explicit_blank.choices[2].selected = 0;

        (contest, implicit_blank, explicit_blank)
    }

    #[test]
    fn test_explicit_blank_uses_dedicated_raw_ballot_flag() {
        let (contest, implicit_blank, explicit_blank) =
            explicit_blank_fixture();

        let implicit_raw_ballot = contest
            .encode_to_raw_ballot(&implicit_blank)
            .expect("Expected implicit blank raw ballot");
        let explicit_raw_ballot = contest
            .encode_to_raw_ballot(&explicit_blank)
            .expect("Expected explicit blank raw ballot");

        assert_eq!(implicit_raw_ballot.bases, vec![2, 2, 2, 2]);
        assert_eq!(implicit_raw_ballot.choices, vec![0, 0, 0, 0]);
        assert_eq!(explicit_raw_ballot.bases, vec![2, 2, 2, 2]);
        assert_eq!(explicit_raw_ballot.choices, vec![0, 1, 0, 0]);
    }

    #[test]
    fn test_explicit_blank_round_trip_preserves_candidate_selection() {
        let (contest, _implicit_blank, explicit_blank) =
            explicit_blank_fixture();

        let raw_ballot = contest
            .encode_to_raw_ballot(&explicit_blank)
            .expect("Expected explicit blank raw ballot");
        let decoded = contest
            .decode_from_raw_ballot(&raw_ballot)
            .expect("Expected decoded contest");

        let explicit_blank_choice = decoded
            .choices
            .iter()
            .find(|choice| choice.id == contest.candidates[2].id)
            .expect("Expected explicit blank choice");

        assert_eq!(explicit_blank_choice.selected, 0);
        assert_eq!(
            decoded
                .choices
                .iter()
                .filter(|choice| choice.selected > -1)
                .count(),
            1
        );
    }

    #[test]
    fn test_explicit_blank_satisfies_min_vote_policy() {
        let (mut contest, implicit_blank, explicit_blank) =
            explicit_blank_fixture();
        contest.min_votes = 1;

        let has_selected_min = |plaintext: &DecodedVoteContest| {
            let raw_ballot = contest
                .encode_to_raw_ballot(plaintext)
                .expect("Expected raw ballot");
            let decoded = contest
                .decode_from_raw_ballot(&raw_ballot)
                .expect("Expected decoded contest");
            decoded.invalid_errors.iter().any(|error| {
                error.message.as_deref() == Some("errors.implicit.selectedMin")
            })
        };

        assert!(has_selected_min(&implicit_blank));
        assert!(!has_selected_min(&explicit_blank));
    }

    #[test]
    fn test_selected_explicit_invalid_candidate_sets_invalid_flag() {
        let mut contest = get_configurable_contest(
            1,
            3,
            CountingAlgType::PluralityAtLarge,
            false,
            None,
            false,
        );
        contest.candidates[0]
            .presentation
            .get_or_insert_with(ballot::CandidatePresentation::default)
            .is_explicit_invalid = Some(true);
        let invalid_id = contest.candidates[0].id.clone();

        let plaintext = DecodedVoteContest {
            contest_id: contest.id.clone(),
            is_explicit_invalid: false,
            is_decline_to_vote: false,
            is_blank_ballot: false,
            invalid_errors: vec![],
            invalid_alerts: vec![],
            choices: contest
                .candidates
                .iter()
                .map(|candidate| DecodedVoteChoice {
                    id: candidate.id.clone(),
                    selected: if candidate.id == invalid_id { 0 } else { -1 },
                    write_in_text: None,
                })
                .collect(),
        };

        let raw_ballot = contest
            .encode_to_raw_ballot(&plaintext)
            .expect("Expected raw ballot");

        assert_eq!(raw_ballot.bases, vec![2, 2, 2]);
        assert_eq!(raw_ballot.choices, vec![1, 0, 0]);

        let decoded = contest
            .decode_from_raw_ballot(&raw_ballot)
            .expect("Expected decoded contest");
        assert!(decoded.is_explicit_invalid);
    }

    #[test]
    fn test_explicit_blank_does_not_raise_under_vote_alert() {
        let (mut contest, _implicit_blank, explicit_blank) =
            explicit_blank_fixture();
        contest.min_votes = 1;
        contest.max_votes = 2;
        contest
            .presentation
            .get_or_insert_with(Default::default)
            .under_vote_policy = Some(EUnderVotePolicy::WARN);
        contest
            .presentation
            .get_or_insert_with(Default::default)
            .blank_vote_policy = Some(ballot::EBlankVotePolicy::WARN);

        let raw_ballot = contest
            .encode_to_raw_ballot(&explicit_blank)
            .expect("Expected raw ballot");
        let decoded = contest
            .decode_from_raw_ballot(&raw_ballot)
            .expect("Expected decoded contest");

        assert!(
            !decoded
                .invalid_alerts
                .iter()
                .any(|alert| alert.message.as_deref()
                    == Some("errors.implicit.underVote")),
            "Explicit blank should not raise an undervote alert"
        );
        assert!(
            !decoded
                .invalid_errors
                .iter()
                .any(|error| error.message.as_deref()
                    == Some("errors.implicit.selectedMin")),
            "Explicit blank should satisfy min_votes"
        );
        assert!(
            !decoded
                .invalid_alerts
                .iter()
                .chain(decoded.invalid_errors.iter())
                .any(|alert| alert.message.as_deref()
                    == Some("errors.implicit.blankVote")),
            "Explicit blank should not be reported as a blank vote"
        );
    }

    #[test]
    fn test_explicit_blank_counts_towards_max_votes() {
        let (mut contest, _implicit_blank, mut explicit_blank) =
            explicit_blank_fixture();
        contest.min_votes = 0;
        contest.max_votes = 1;
        // Select a normal candidate in addition to the explicit blank
        // marker: together they exceed max_votes.
        explicit_blank.choices[0].selected = 0;

        let raw_ballot = contest
            .encode_to_raw_ballot(&explicit_blank)
            .expect("Expected raw ballot");
        let decoded = contest
            .decode_from_raw_ballot(&raw_ballot)
            .expect("Expected decoded contest");

        assert!(
            decoded
                .invalid_errors
                .iter()
                .any(|error| error.message.as_deref()
                    == Some("errors.implicit.selectedMax")),
            "Explicit blank should count towards max_votes"
        );
    }

    #[test]
    fn test_explicit_invalid_counts_towards_under_vote_alert() {
        let mut contest = get_configurable_contest(
            2,
            3,
            CountingAlgType::PluralityAtLarge,
            false,
            None,
            false,
        );
        contest.min_votes = 1;
        contest.max_votes = 2;
        contest
            .presentation
            .get_or_insert_with(Default::default)
            .under_vote_policy = Some(EUnderVotePolicy::WARN);
        contest.candidates[0]
            .presentation
            .get_or_insert_with(ballot::CandidatePresentation::default)
            .is_explicit_invalid = Some(true);
        let invalid_id = contest.candidates[0].id.clone();

        let plaintext = DecodedVoteContest {
            contest_id: contest.id.clone(),
            is_explicit_invalid: false,
            is_decline_to_vote: false,
            is_blank_ballot: false,
            invalid_errors: vec![],
            invalid_alerts: vec![],
            choices: contest
                .candidates
                .iter()
                .map(|candidate| DecodedVoteChoice {
                    id: candidate.id.clone(),
                    selected: if candidate.id == invalid_id { 0 } else { -1 },
                    write_in_text: None,
                })
                .collect(),
        };

        let raw_ballot = contest
            .encode_to_raw_ballot(&plaintext)
            .expect("Expected raw ballot");
        let decoded = contest
            .decode_from_raw_ballot(&raw_ballot)
            .expect("Expected decoded contest");

        assert!(decoded.is_explicit_invalid);
        assert!(
            decoded
                .invalid_alerts
                .iter()
                .any(|alert| alert.message.as_deref()
                    == Some("errors.implicit.underVote")),
            "Expected undervote alert for explicit invalid selection"
        );
        assert!(
            !decoded
                .invalid_errors
                .iter()
                .any(|error| error.message.as_deref()
                    == Some("errors.implicit.selectedMin")),
            "Explicit invalid should satisfy min_votes"
        );
    }

    fn disabled_candidate_fixture(
        counting_algorithm: CountingAlgType,
    ) -> (Contest, String, String) {
        let mut contest = get_configurable_contest(
            2,
            3,
            counting_algorithm,
            false,
            None,
            false,
        );
        contest.candidates[1]
            .presentation
            .get_or_insert_with(ballot::CandidatePresentation::default)
            .is_disabled = Some(true);
        let enabled_id = contest.candidates[0].id.clone();
        let disabled_id = contest.candidates[1].id.clone();
        (contest, enabled_id, disabled_id)
    }

    fn decode_selection(
        contest: &Contest,
        selected_ids: &[&str],
    ) -> DecodedVoteContest {
        let plaintext = DecodedVoteContest {
            contest_id: contest.id.clone(),
            is_explicit_invalid: false,
            is_decline_to_vote: false,
            is_blank_ballot: false,
            invalid_errors: vec![],
            invalid_alerts: vec![],
            choices: contest
                .candidates
                .iter()
                .map(|candidate| DecodedVoteChoice {
                    id: candidate.id.clone(),
                    selected: selected_ids
                        .iter()
                        .position(|id| *id == candidate.id)
                        .map(|position| position as i64)
                        .unwrap_or(-1),
                    write_in_text: None,
                })
                .collect(),
        };
        let raw_ballot = contest
            .encode_to_raw_ballot(&plaintext)
            .expect("Expected raw ballot");
        contest
            .decode_from_raw_ballot(&raw_ballot)
            .expect("Expected decoded contest")
    }

    fn disabled_selection_errors(
        decoded: &DecodedVoteContest,
    ) -> Vec<Option<String>> {
        decoded
            .invalid_errors
            .iter()
            .filter(|error| {
                error.message.as_deref()
                    == Some(SELECTED_DISABLED_CANDIDATE_ERROR)
            })
            .map(|error| error.candidate_id.clone())
            .collect()
    }

    #[test]
    fn test_decode_rejects_selection_of_disabled_candidate() {
        for counting_algorithm in [
            CountingAlgType::PluralityAtLarge,
            CountingAlgType::InstantRunoff,
        ] {
            let (contest, enabled_id, disabled_id) =
                disabled_candidate_fixture(counting_algorithm);

            let decoded =
                decode_selection(&contest, &[&enabled_id, &disabled_id]);

            assert!(decoded.is_invalid());
            assert_eq!(
                disabled_selection_errors(&decoded),
                vec![Some(disabled_id)]
            );
            assert!(decoded.invalid_errors.iter().all(|error| {
                error.error_type == InvalidPlaintextErrorType::Implicit
            }));
        }
    }

    #[test]
    fn test_decode_reports_selected_disabled_explicit_invalid_marker() {
        let (mut contest, enabled_id, _disabled_id) =
            disabled_candidate_fixture(CountingAlgType::PluralityAtLarge);
        let marker = contest.candidates[0]
            .presentation
            .get_or_insert_with(ballot::CandidatePresentation::default);
        marker.is_explicit_invalid = Some(true);
        marker.is_disabled = Some(true);
        let marker_id = enabled_id;

        let decoded = decode_selection(&contest, &[&marker_id]);
        assert!(decoded.is_explicit_invalid);
        assert_eq!(disabled_selection_errors(&decoded), vec![Some(marker_id)]);

        let decoded = decode_selection(&contest, &[]);
        assert!(!decoded.is_explicit_invalid);
        assert!(disabled_selection_errors(&decoded).is_empty());
    }

    #[test]
    fn test_decode_accepts_unselected_disabled_candidate() {
        for counting_algorithm in [
            CountingAlgType::PluralityAtLarge,
            CountingAlgType::InstantRunoff,
        ] {
            let (contest, enabled_id, _disabled_id) =
                disabled_candidate_fixture(counting_algorithm);

            let decoded = decode_selection(&contest, &[&enabled_id]);

            assert!(!decoded.is_invalid());
            assert!(disabled_selection_errors(&decoded).is_empty());
        }
    }
}
