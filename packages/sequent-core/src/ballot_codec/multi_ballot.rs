use std::collections::{HashMap, HashSet};
use std::num::TryFromIntError;

// SPDX-FileCopyrightText: 2022 Felix Robles <felix@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::bigint;
use super::{vec, RawBallotContest};
use crate::ballot::{BallotStyle, Candidate, Contest, EUnderVotePolicy};
use crate::ballot_codec::{
    check_blank_vote_policy, check_disabled_candidate_selections,
    check_invalid_vote_policy, check_max_min_votes_policy,
    check_min_vote_policy, check_over_vote_policy, check_under_vote_policy,
};
use crate::mixed_radix;
use crate::plaintext::{
    map_decoded_ballot_choices_to_decoded_contests, DecodedVoteContest,
    InvalidPlaintextError, InvalidPlaintextErrorType,
};
use num_bigint::BigUint;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::encrypt::encode_to_plaintext_decoded_multi_contest;
use crate::util::normalize_vote::normalize_election;
use num_traits::{ToPrimitive, Zero};

const DUPLICATED_SELECTION_ERROR: &str = "errors.encoding.duplicatedSelection";

/// A multi contest ballot.
///
/// A multi contest ballot can be encoded in to a
/// 30 byte representation allowing encrypting
/// choices from multiple contests into a single ciphertext,
/// provided there is sufficient space.
///
/// An upper bound on the bytes needed to encode a multi contest ballot
/// can be computed with BallotChoices::maximum_size_bytes, given a list
/// of contests.
///
/// This ballot only supports plurality counting
/// algorithms. It does not support write-ins.
/// It does not support per-contest invalid flags.
#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct BallotChoices {
    pub is_explicit_invalid: bool,
    pub choices: Vec<ContestChoices>,
}
impl BallotChoices {
    pub fn new(
        is_explicit_invalid: bool,
        choices: Vec<ContestChoices>,
    ) -> Self {
        BallotChoices {
            is_explicit_invalid,
            choices,
        }
    }
}

/// The choices for a contest.
///
/// Does not support write-ins.
/// Does not support invalid flags.
#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct ContestChoices {
    pub contest_id: String,
    pub choices: Vec<ContestChoice>,
}
impl ContestChoices {
    pub fn new(contest_id: String, choices: Vec<ContestChoice>) -> Self {
        ContestChoices {
            contest_id,
            // is_explicit_invalid,
            choices,
        }
    }

    /// Return contest choices from a DecodedVoteContest
    ///
    /// Used in testing when generating ballots with the non-sparse
    /// encoding (non multi-contest ballots)
    pub fn from_decoded_vote_contest(dcv: &DecodedVoteContest) -> Self {
        let choices: Vec<ContestChoice> = dcv
            .choices
            .iter()
            // Only values > -1 are interpreted as set values
            // Values not present will be automatically interpreted as unset
            .filter(|dc| dc.selected > -1)
            .map(|dc| ContestChoice {
                candidate_id: dc.id.clone(),
                selected: dc.selected,
            })
            .collect();

        ContestChoices {
            contest_id: dcv.contest_id.clone(),
            choices,
        }
    }
}
#[derive(
    Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone, Hash,
)]

/// A single choice within a Contest.
///
/// Does not support write-ins.
pub struct ContestChoice {
    pub candidate_id: String,
    // This is could be eliminated until we are using some sort of score voting
    // Currently, a value of > -1 is interpreted as a selection, -1 is
    // interpreted as Unset.
    pub selected: i64,
}
impl ContestChoice {
    pub fn new(candidate_id: String, selected: i64) -> Self {
        ContestChoice {
            candidate_id,
            selected,
        }
    }
}

/// The choices for a contest returned when decoding.
#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct DecodedContestChoices {
    pub contest_id: String,
    pub choices: Vec<DecodedContestChoice>,
    pub invalid_errors: Vec<InvalidPlaintextError>,
    pub invalid_alerts: Vec<InvalidPlaintextError>,
}
impl DecodedContestChoices {
    pub fn new(
        contest_id: String,
        choices: Vec<DecodedContestChoice>,
        invalid_errors: Vec<InvalidPlaintextError>,
        invalid_alerts: Vec<InvalidPlaintextError>,
    ) -> Self {
        DecodedContestChoices {
            contest_id,
            choices,
            invalid_errors,
            invalid_alerts,
        }
    }
}
#[derive(
    Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone, Hash,
)]
/// A decoded contest choice contains the candidate_id as a String.
pub struct DecodedContestChoice(pub String);

/// The choices for the set of contests returned when decoding a multi-content
/// ballot.
#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct DecodedBallotChoices {
    pub is_explicit_invalid: bool,
    pub choices: Vec<DecodedContestChoices>,
    pub serial_number: Option<String>,
}

impl BallotChoices {
    /// Encode this ballot into a 30 byte representation
    ///
    /// The following steps take place:
    ///
    /// 1) BallotChoices -> RawBallotContest (this is a mixed-radix structure)
    /// 2) RawBallotContest -> BigUint
    /// 3) BigUint -> Vec<u8>
    /// 4) Vec<u8> -> [u8; 30]
    ///
    /// Returns a fixed-size array of 30 bytes encoding this ballot.
    pub fn encode_to_30_bytes(
        &self,
        config: &BallotStyle,
    ) -> Result<[u8; 30], String> {
        let raw_ballot = self.encode_to_raw_ballot(&config)?;

        let bigint =
            mixed_radix::encode(&raw_ballot.choices, &raw_ballot.bases)?;

        let bytes = bigint::encode_bigint_to_bytes(&bigint)?;

        vec::encode_vec_to_array(&bytes)
    }

    /// Encode this multi-ballot into a mixed radix representation
    ///
    /// The following conditions will return an error:
    ///
    /// * The plaintexts for a given contest were not found.
    /// * The length of a contest choice vector was greater than
    ///   contest.max_votes.
    /// * The length of a contest choice vector was smaller than
    ///   contest.min_votes.
    /// * The set choices (!=0) for a contest had duplicates.
    /// * The number of set choices (!= 0) for a given contest choice vector was
    ///   smaller than contest.min_votes.
    /// * A choice id in a given contest choice vector was invalid.
    ///
    /// The resulting encoded choice vector is a
    /// contiguous list of contest choices groups, each of
    /// size contest.max_votes. An alternative implementation
    /// could add explicit separators between contest choice
    /// groups.
    ///
    /// Returns the encoded ballot, with n sets of contest choices
    /// each of size contest.max_votes, plus one invalid flag.
    /// The total number of choices is given by the following:
    /// contests.iter().fold(0, |a, b| a + b.max_votes) + 1
    fn encode_to_raw_ballot(
        &self,
        config: &BallotStyle,
    ) -> Result<RawBallotContest, String> {
        let contests = self.get_contests(config)?;

        let bases = Self::get_bases(&contests).map_err(|e| e.to_string())?;
        let mut choices: Vec<u64> = vec![];

        // Construct a map of plaintexts, this will allow us to
        // handle calls in which passed in contests and plaintexts
        // may not be in the same [parallel] order. We will
        // obtain plaintexts from this map using the contest_id.
        let plaintexts_map = self
            .choices
            .iter()
            .map(|plaintext| (plaintext.contest_id.clone(), plaintext))
            .collect::<HashMap<String, &ContestChoices>>();

        // The order of the contests is computed sorting by id.
        // The selections must be encoded to and decoded from a ballot
        // following this order, given by contest.id.
        let mut sorted_contests = contests.clone();
        sorted_contests.sort_by_key(|c| c.id.clone());

        let invalid_vote: u64 = if self.is_explicit_invalid { 1 } else { 0 };
        choices.push(invalid_vote);

        // Iterate in contest order
        for contest in sorted_contests {
            let plaintext = plaintexts_map.get(&contest.id).ok_or(format!(
                "Could not find plaintexts for contest {:?}",
                contest
            ))?;

            let contest_choices = Self::encode_contest(&contest, &plaintext)?;

            // Accumulate the choices for each contest
            choices.extend(contest_choices);
        }

        Ok(RawBallotContest { bases, choices })
    }

    /// Encodes one contest in the ballot
    ///
    /// Returns a choice vector of length contest.max_votes,
    /// which the caller will append to the overall ballot choice vector.
    fn encode_contest(
        contest: &Contest,
        plaintext: &ContestChoices,
    ) -> Result<Vec<u64>, String> {
        // A choice of a candidate is represented as that candidate's
        // position in the candidate list, sorted by id. The
        // same sorting order must be used to interpret
        // choices when decoding.
        let mut sorted_candidates: Vec<Candidate> = contest
            .candidates
            .clone()
            .into_iter()
            .filter(|candidate| !candidate.is_explicit_invalid())
            .collect();
        sorted_candidates.sort_by_key(|c| c.id.clone());

        // Note how the position for the candidate is mapped to the first
        // element in the tuple. This position will be used below when
        // marking choices.
        let candidates_map = sorted_candidates
            .iter()
            .enumerate()
            .map(|c| (c.1.id.clone(), (c.0, c.1)))
            .collect::<HashMap<String, (usize, &Candidate)>>();

        let max_votes: usize = contest
            .max_votes
            .try_into()
            .map_err(|_| format!("u64 conversion on contest max_votes"))?;
        let min_votes: usize = contest
            .min_votes
            .try_into()
            .map_err(|_| format!("u64 conversion on contest min_votes"))?;

        if plaintext.choices.len() < min_votes {
            return Err(format!(
                "Plaintext vector contained fewer than min_votes elements ({} > {})", plaintext.choices.len(), min_votes
            ));
        }
        if plaintext.choices.len() > max_votes {
            return Err(format!(
                "Plaintext vector contained more than max_votes elements ({} > {})", plaintext.choices.len(), max_votes
            ));
        }

        // We set all values as unset (0) by default
        let mut contest_choices = vec![0u64; max_votes];
        let mut marked = 0;
        for p in &plaintext.choices {
            let (position, _candidate) =
                candidates_map.get(&p.candidate_id).ok_or_else(|| {
                    "choice id is not a valid candidate".to_string()
                })?;

            // The slot's base is
            //
            // number of candidates + 1, such that
            //
            // 0    = unset
            // >0   = the chosen candidate, with an offset of +1.
            //
            // A choice of a candidate is represented as that
            // candidate's position in the candidate
            // list, sorted by id. The same sorting order must be used
            // to interpret choices when decoding.
            let mark = if p.selected > -1 {
                (position + 1).try_into().map_err(|_| {
                    format!("u64 conversion on candidate position")
                })?
            } else {
                // unset
                0
            };

            contest_choices[marked] = mark;
            marked += 1;

            if marked == max_votes {
                break;
            }
        }

        // There can be no duplicates among the set values (!= 0)
        let set_values: Vec<u64> = contest_choices
            .iter()
            .cloned()
            .filter(|v| *v != 0)
            .collect();
        let unique: HashSet<u64> =
            HashSet::from_iter(set_values.iter().cloned());
        if unique.len() != set_values.len() {
            return Err(format!("Plaintext vector contained duplicate values"));
        }

        if marked < min_votes {
            return Err(format!(
                "Plaintext vector contained fewer than min_votes marks"
            ));
        }

        Ok(contest_choices)
    }

    /// Decodes a multi-ballot from 30 bytes.
    ///
    /// The following steps take place:
    ///
    /// 1) [u8; 30] -> Vec<u8>
    /// 2) Vec<u8> -> BigUint
    /// 3) BigUint -> RawBallotContest (this is a mixed-radix structure)
    /// 4) RawBallotContest -> DecodedBallotChoices
    ///
    /// The following conditions will return an error.
    ///
    /// =================================
    /// FIXME
    /// In the current implementation these errors short
    /// circuit the operation.
    ///
    /// * choices.len() != expected_choices + 1
    /// * let Some(candidate) = candidate else {
    /// return Err(format!(
    ///    "Candidate selection out of range {} (length: {})",
    ///    next,
    ///    sorted_candidates.len()
    /// ));};
    /// * let next = usize::try_from(next).map_err(|_| { format!("u64 -> usize
    ///   conversion on plaintext choice") })?;
    /// * is_explicit_invalid && !self.allow_explicit_invalid() {
    /// * max_votes: Option<usize> = match usize::try_from(self.max_votes)
    /// * min_votes: Option<usize> = match usize::try_from(self.min_votes)
    /// * decoded_contest = handle_over_vote_policy(
    /// * num_distinct_selected_candidates < min_votes
    /// * under_vote_policy != EUnderVotePolicy::ALLOWED &&
    ///   num_distinct_selected_candidates < max_votes && num_distinct_selected_candidates >=
    ///   min_votes
    /// * if let Some(blank_vote_policy) = presentation.blank_vote_policy { if
    ///   num_distinct_selected_candidates == 0
    /// =================================
    ///
    /// * The number of overall choices does not match the expected value
    /// * A contest choice is out of range (larger than the number of
    ///   candidates)
    /// * There are fewer contest choices than contest.min_votes
    /// * There is an i64 -> u64 conversion error on
    /// * contest.min_votes
    /// * contest.max_votes
    /// * There is a u64 -> usize conversion error on a choice
    ///
    /// The decoding processes the choices vector as a
    /// contiguous list of contest choices groups, each of
    /// size contest.max_votes. An alternative implementation
    /// could add explicit separators between contest choice
    /// groups.
    ///
    /// Returns the decoded ballot. Because this is a multi
    /// contest ballot, it will have n ContestChoices and
    /// an overall invalid flag.
    pub fn decode_from_30_bytes(
        bytes: &[u8; 30],
        style: &BallotStyle,
    ) -> Result<DecodedBallotChoices, String> {
        let bytes = vec::decode_array_to_vec(&bytes)?;
        let bigint = bigint::decode_bigint_from_bytes(&bytes)?;

        Self::decode_from_bigint(&bigint, &style.contests, None)
    }

    /// Returns a decoded ballot from a BigUint
    ///
    /// Convenience method.
    pub fn decode_from_bigint(
        bigint: &BigUint,
        contests: &Vec<Contest>,
        serial_number_counter: Option<&mut u32>,
    ) -> Result<DecodedBallotChoices, String> {
        let raw_ballot = Self::bigint_to_raw_ballot(&bigint, contests)?;

        Self::decode(&raw_ballot, contests, serial_number_counter)
    }

    /// Decode a mixed radix representation of the ballot.
    pub fn decode(
        raw_ballot: &RawBallotContest,
        contests: &[Contest],
        serial_number_counter: Option<&mut u32>,
    ) -> Result<DecodedBallotChoices, String> {
        let mut contest_choices: Vec<DecodedContestChoices> = vec![];
        let choices = raw_ballot.choices.clone();

        // Each contest contributes max_votes slots
        let expected_choices = contests.iter().fold(0, |a, b| a + b.max_votes);
        let expected_choices: usize =
            expected_choices.try_into().map_err(|_| {
                format!("i64 -> usize conversion on contest max_votes")
            })?;

        // The first slot is used for explicit invalid ballot, so + 1
        if choices.len() != expected_choices + 1 {
            return Err(format!(
                "Unexpected number of choices {} != {}",
                choices.len(),
                expected_choices
            ));
        }

        // The order of the contests is computed sorting by id.
        // The selections must be encoded to and decoded from a ballot
        // following this order, given by contest.id.
        let mut sorted_contests = contests.to_vec();
        sorted_contests.sort_by_key(|c| c.id.clone());

        // This explicit invalid flag is at the ballot level
        let is_explicit_invalid: bool = !choices.is_empty() && (choices[0] > 0);
        // Skip past the explicit invalid slot
        let mut choice_index = 1;

        for contest in sorted_contests {
            let max_votes: usize =
                contest.max_votes.try_into().map_err(|_| {
                    format!("i64 -> usize conversion on contest max_votes")
                })?;
            let next = Self::decode_contest(
                &contest,
                &choices[choice_index..],
                is_explicit_invalid,
            )?;
            choice_index += max_votes;
            contest_choices.push(next);
        }

        let serial_number = match serial_number_counter {
            Some(serial_number) => {
                let sn = Some(format!("{:09}", *serial_number));
                *serial_number += 1;
                sn
            }
            None => None,
        };

        let ret = DecodedBallotChoices {
            is_explicit_invalid,
            choices: contest_choices,
            serial_number,
        };

        Ok(ret)
    }

    /// A ballot whose plaintext does not fit the layout of the given
    /// contests. It has no selections and counts as an implicitly invalid
    /// vote in every contest. Like any decoded ballot, it takes the next
    /// serial number.
    pub fn undecodable_ballot(
        contests: &[Contest],
        serial_number_counter: Option<&mut u32>,
    ) -> DecodedBallotChoices {
        let mut sorted_contests: Vec<&Contest> = contests.iter().collect();
        sorted_contests.sort_by_key(|c| c.id.clone());

        let choices = sorted_contests
            .iter()
            .map(|contest| {
                DecodedContestChoices::new(
                    contest.id.clone(),
                    vec![],
                    vec![InvalidPlaintextError::ballot_too_large()],
                    vec![],
                )
            })
            .collect();

        let serial_number = serial_number_counter.map(|counter| {
            let serial_number = format!("{:09}", *counter);
            *counter += 1;
            serial_number
        });

        DecodedBallotChoices {
            is_explicit_invalid: false,
            choices,
            serial_number,
        }
    }

    /// Decodes one contest in the ballot
    ///
    /// Returns a ContestChoice for the choices slice argument,
    /// which will be read up to position contest.max_votes. This
    /// ContestChoice will be added to the overall DecodedBallotChoices.
    /// Values set to 0 (unset) will not return a ContestChoice.
    /// It is the responsibility of the caller to advance the choice slice
    /// as choices are decoded.
    fn decode_contest(
        contest: &Contest,
        choices: &[u64],
        is_explicit_invalid: bool,
    ) -> Result<DecodedContestChoices, String> {
        let mut decoded_contest = DecodedContestChoices::new(
            contest.id.clone(),
            vec![],
            vec![],
            vec![],
        );
        // A choice of a candidate is represented as that candidate's
        // position in the candidate list, sorted by id.
        let mut sorted_candidates: Vec<Candidate> = contest
            .candidates
            .clone()
            .into_iter()
            .filter(|candidate| !candidate.is_explicit_invalid())
            .collect();

        sorted_candidates.sort_by_key(|c| c.id.clone());

        let max_votes: usize = contest.max_votes.try_into().map_err(|_| {
            format!("i64 -> usize conversion on contest max_votes")
        })?;
        let min_votes: usize = contest.min_votes.try_into().map_err(|_| {
            format!("i64 -> usize conversion on contest min_votes")
        })?;

        let mut next_choices = vec![];
        let mut seen_candidate_ids: HashSet<&str> = HashSet::new();
        let mut has_repeated_candidate = false;
        for i in 0..max_votes {
            let next = choices[i];
            let next = usize::try_from(next).map_err(|_| {
                format!("u64 -> usize conversion on plaintext choice")
            })?;
            // Unset
            if next == 0 {
                continue;
            }
            // choices are offset by 1 to allow for the unset value at 0
            let next = next - 1;

            // A choice of a candidate is represented as that
            // candidate's position in the candidate
            // list, sorted by id. The same sorting order must be used
            // to interpret choices when encoding.
            let candidate = sorted_candidates.get(next);
            let Some(candidate) = candidate else {
                return Err(format!(
                    "Candidate selection out of range {} (length: {})",
                    next,
                    sorted_candidates.len()
                ));
            };

            if seen_candidate_ids.insert(candidate.id.as_str()) {
                next_choices.push(DecodedContestChoice(candidate.id.clone()));
            } else {
                has_repeated_candidate = true;
            }
        }

        // A candidate counts once towards the selection rules no matter how
        // many slots repeat it.
        let num_distinct_selected_candidates = next_choices.len();
        decoded_contest.choices = next_choices;

        // `decoded_contest.choices` holds selections only: unset vote slots
        // (0) are skipped above, so a disabled candidate that was not
        // selected is never checked. `DecodedContestChoice` has no selection
        // state to filter on, unlike the single-contest `DecodedVoteChoice`.
        let disabled_selection_check = check_disabled_candidate_selections(
            decoded_contest.choices.iter().filter_map(|choice| {
                sorted_candidates
                    .iter()
                    .find(|candidate| candidate.id == choice.0)
            }),
        );
        decoded_contest.update(disabled_selection_check);

        if has_repeated_candidate {
            // A repeated slot is a content error of this contest, not a
            // decode failure: the contest is counted as invalid and the rest
            // of the ballot keeps decoding.
            decoded_contest.invalid_errors.push(InvalidPlaintextError {
                error_type: InvalidPlaintextErrorType::EncodingError,
                candidate_id: None,
                message: Some(DUPLICATED_SELECTION_ERROR.to_string()),
                message_map: HashMap::new(),
            });
        }

        // This can happen with unset (= 0) values
        // The opposite is impossible due to the above
        // loop's range 0..max_votes
        if !has_repeated_candidate
            && num_distinct_selected_candidates < min_votes
        {
            return Err(format!(
                "Raw ballot vector contained fewer than min_votes choices"
            ));
        }

        let presentation = contest.presentation.clone().unwrap_or_default();

        let invalid_vote_policy_check =
            check_invalid_vote_policy(&presentation, is_explicit_invalid);
        decoded_contest.update(invalid_vote_policy_check);

        let (max_votes_opt, min_votes_opt, maxmin_errors) =
            check_max_min_votes_policy(contest.max_votes, contest.min_votes);
        decoded_contest.update(maxmin_errors);

        if let Some(max_votes_val) = max_votes_opt.clone() {
            let overvote_check = check_over_vote_policy(
                &presentation,
                num_distinct_selected_candidates,
                max_votes_val,
            );
            decoded_contest.update(overvote_check);
        }
        if let Some(min_votes_val) = min_votes_opt.clone() {
            let min_check = check_min_vote_policy(
                num_distinct_selected_candidates,
                min_votes_val,
            );
            decoded_contest.update(min_check);
        }

        let under_vote_check = check_under_vote_policy(
            &presentation,
            num_distinct_selected_candidates,
            max_votes_opt.clone(),
            min_votes_opt.clone(),
        );
        decoded_contest.update(under_vote_check);

        // handle blank vote policy
        let blank_vote_check = check_blank_vote_policy(
            &presentation,
            num_distinct_selected_candidates,
            is_explicit_invalid,
        );
        decoded_contest.update(blank_vote_check);

        Ok(decoded_contest)
    }

    // We are using a "sparse" mixed radix encoding of
    // selections, as opposed to the "dense" encoding
    // used in the single-contest implementation (which has
    // one boolean slot per candidate).
    //
    // In this sparse encoding the number of bases and
    // choices is equal to the maximum number of votes, contest.max_votes.
    // Each of these will optionally contain a selected
    // candidate. The slot's base is
    //
    // number of candidates + 1, such that
    //
    // 0    = unset
    // >0   = the chosen candidate, with an offset of 1.
    //
    // A choice of a candidate is represented as that candidate's
    // position in the candidate list, sorted by id.
    //
    // In addition to sparsity, this implementation supports
    // multi contest ballots. The bases and choices for
    // each contest will be laid out contiguously,
    // in order per contest.id.
    //
    // This encoding only supports plurality, so the
    // order in which selections will be put in the
    // slots has no meaning. This implementation does not
    // support contest level invalid flags.
    //
    // Returns the vector of bases for the mixed radix
    // representation of this ballot (including a explicit invalid base = 2).
    pub fn get_bases(contests: &[Contest]) -> Result<Vec<u64>, String> {
        // the base for explicit invalid ballot slot is 2:
        // 0: not invalid, 1: explicit invalid
        let mut bases: Vec<u64> = vec![2];

        // The set of bases for each contest
        // will be placed in order, for example
        //
        //   contest 0    contest 1     contest 2
        // [a, b, c, d,   e, f, g,     h, i, j, k]
        //
        // The order of the contests is computed
        // sorting by id.
        // The selections must be encoded to and decoded from a ballot
        // following this order, given by contest.id.
        let mut sorted_contests = contests.to_vec();
        sorted_contests.sort_by_key(|c| c.id.clone());

        for contest in sorted_contests {
            // Compact encoding only supports plurality
            if contest.get_counting_algorithm().as_str() != "plurality-at-large"
            {
                return Err(format!("get_bases: multi ballot encoding only supports plurality at large, received {}", contest.get_counting_algorithm()));
            }

            let num_valid_candidates: Result<u64, TryFromIntError> = contest
                .candidates
                .iter()
                .filter(|candidate| !candidate.is_explicit_invalid())
                .count()
                .try_into();

            let num_valid_candidates =
                num_valid_candidates.map_err(|e| e.to_string())?;

            let max_selections = contest.max_votes;
            for _ in 1..=max_selections {
                // + 1: include a per-ballot invalid flag
                bases.push(u64::from(num_valid_candidates + 1));
            }
        }

        Ok(bases)
    }

    /// Returns the contests corresponding to the choices in this ballot
    /// from the given ballot style.
    pub(crate) fn get_contests(
        &self,
        style: &BallotStyle,
    ) -> Result<Vec<Contest>, String> {
        self.choices
            .clone()
            .into_iter()
            .map(|choices| {
                let contest = style
                    .contests
                    .iter()
                    .find(|contest| contest.id == choices.contest_id)
                    .ok_or_else(|| {
                        format!(
                            "Can't find contest with id {} on ballot style",
                            choices.contest_id
                        )
                    })?;

                Ok(contest.clone())
            })
            .collect()
    }

    /// Decodes a bigint into a raw ballot (mixed radix representation).
    pub fn bigint_to_raw_ballot(
        bigint: &BigUint,
        contests: &Vec<Contest>,
    ) -> Result<RawBallotContest, String> {
        let bases = Self::get_bases(contests).map_err(|e| e.to_string())?;

        let choices = Self::decode_mixed_radix(&bases, &bigint)?;

        Ok(RawBallotContest { bases, choices })
    }

    /// Decode the choices in the given mixed radix bigint
    ///
    /// This function is adapted from mixed_radix::decode
    /// to remove its write-in functionality.
    pub fn decode_mixed_radix(
        bases: &Vec<u64>,
        encoded_value: &BigUint,
    ) -> Result<Vec<u64>, String> {
        if bases.contains(&0) {
            return Err("Mixed-radix bases must be positive".to_string());
        }
        let mut values: Vec<u64> = vec![];
        let mut accumulator: BigUint = encoded_value.clone();
        let mut index = 0usize;

        while accumulator > Zero::zero() {
            // A valid envelope can still contain a value larger than this
            // ballot's layout. Reject it before indexing beyond the last slot.
            let base = bases.get(index).ok_or_else(|| {
                "Encoded value exceeds the mixed-radix ballot capacity"
                    .to_string()
            })?;
            let base = BigUint::from(*base);

            let remainder = &accumulator % &base;
            values.push(remainder.to_u64().ok_or_else(|| {
                format!("Error converting to u64 remainder={remainder}")
            })?);

            accumulator = (&accumulator - &remainder) / &base;
            index += 1;
        }

        // If we didn't run all the bases, fill the rest with zeros
        while index < bases.len() {
            values.push(0);
            index += 1;
        }

        Ok(values)
    }

    /// Compute an upper bound on the number of bytes needed
    /// to encode a multi contest ballot with given contests.
    ///
    /// Returns a conservative upper bound, choosing the maximum
    /// value possible for each base. This value will be greater
    /// than any valid ballot
    pub fn maximum_size_bytes(
        contests: &Vec<Contest>,
    ) -> Result<usize, String> {
        let bases = Self::get_bases(contests)?;

        let choices: Vec<u64> = bases.iter().map(|b| b - 1).collect();

        let max = RawBallotContest::new(bases, choices);

        let bigint = mixed_radix::encode(&max.choices, &max.bases)?;
        let bytes = bigint::encode_bigint_to_bytes(&bigint)?;

        Ok(bytes.len())
    }

    /// Returns a vector of contest ids for this ballot
    ///
    /// Convenience method.
    pub fn get_contest_ids(&self) -> Vec<String> {
        self.choices.iter().map(|c| c.contest_id.clone()).collect()
    }

    /// Returns a bigint representation of this ballot
    ///
    /// Convenience method used in velvet test.
    pub fn encode_to_bigint(
        &self,
        config: &BallotStyle,
    ) -> Result<BigUint, String> {
        let raw_ballot = self.encode_to_raw_ballot(&config)?;

        mixed_radix::encode(&raw_ballot.choices, &raw_ballot.bases)
    }
}

/// Test multi-contest reencoding functionality
pub fn test_multi_contest_reencoding(
    decoded_multi_contests: &Vec<DecodedVoteContest>,
    ballot_style: &BallotStyle,
) -> Result<Vec<DecodedVoteContest>, String> {
    // encode ballot
    let (plaintext, _ballot_choices) =
        encode_to_plaintext_decoded_multi_contest(
            decoded_multi_contests,
            ballot_style,
        )
        .map_err(|err| format!("Error encoded decoded contests {:?}", err))?;

    let decoded_ballot_choices =
        BallotChoices::decode_from_30_bytes(&plaintext, ballot_style).map_err(
            |err| format!("Error decoding ballot choices {:?}", err),
        )?;

    let output_decoded_contests =
        map_decoded_ballot_choices_to_decoded_contests(
            decoded_ballot_choices,
            &ballot_style.contests,
        )
        .map_err(|err| format!("Error mapping decoded contests {:?}", err))?;

    let input_compare =
        normalize_election(decoded_multi_contests, ballot_style, true)
            .map_err(|err| format!("Error normalizing input {:?}", err))?;

    let output_compare =
        normalize_election(&output_decoded_contests, ballot_style, true)
            .map_err(|err| format!("Error normalizing output {:?}", err))?;

    if input_compare != output_compare {
        return Err(format!(
            "Consistency check failed. Input != Output, {:?} != {:?}",
            input_compare, output_compare
        ));
    }

    Ok(output_decoded_contests)
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::ballot::{BallotStyle, Candidate, Contest};
    use crate::serialization::deserialize_with_path::deserialize_value;
    use rand::{seq::SliceRandom, Rng};
    use serde_json::json;

    #[test]
    fn test_multi_contest_reencoding_with_explicit_invalid() {
        // Create test data matching the scenario with explicit invalid
        // candidates
        let ballot_selection_json = json!([{
            "contest_id": "bb08a9eb-49c9-44d7-a25e-b2e142e17b0a",
            "is_explicit_invalid": true,
            "invalid_errors": [],
            "invalid_alerts": [],
            "choices": [
                {
                    "id": "05614f41-720a-4fd5-842f-58355c0bbdc0",
                    "selected": -1
                },
                {
                    "id": "dfc5a43d-2276-4859-8f76-b0f18f859e59",
                    "selected": -1
                }
            ]
        }]);

        // Create a minimal ballot style for testing
        let election_json = json!({
            "id": "b48da6fd-f7e5-4868-9abb-e23452f373ad",
            "tenant_id": "90505c8a-23a9-4cdf-a26b-4e19f6a097d5",
            "election_event_id": "a6de87ab-6f00-4349-b8e3-7d0471e4a211",
            "election_id": "15d8c59d-762e-4f43-b03f-e0c31f24d076",
            "public_key": {
                "public_key": "xEH1M/iIdDkZg1ENaP7yPZWtaOcnYLTmK+sFYmuDJVk",
                "is_demo": false
            },
            "area_id": "dcaf94aa-e2f8-460b-8da6-2a7907c04664",
            "contests": [{
                "id": "bb08a9eb-49c9-44d7-a25e-b2e142e17b0a",
                "tenant_id": "90505c8a-23a9-4cdf-a26b-4e19f6a097d5",
                "election_event_id": "a6de87ab-6f00-4349-b8e3-7d0471e4a211",
                "election_id": "15d8c59d-762e-4f43-b03f-e0c31f24d076",
                "name": "Contest",
                "max_votes": 1,
                "min_votes": 0,
                "winning_candidates_num": 1,
                "voting_type": "non-preferential",
                "counting_algorithm": "plurality-at-large",
                "is_encrypted": true,
                "candidates": [
                    {
                        "id": "05614f41-720a-4fd5-842f-58355c0bbdc0",
                        "tenant_id": "90505c8a-23a9-4cdf-a26b-4e19f6a097d5",
                        "election_event_id": "a6de87ab-6f00-4349-b8e3-7d0471e4a211",
                        "election_id": "15d8c59d-762e-4f43-b03f-e0c31f24d076",
                        "contest_id": "bb08a9eb-49c9-44d7-a25e-b2e142e17b0a",
                        "name": "Null",
                        "presentation": {
                            "is_explicit_invalid": true
                        }
                    },
                    {
                        "id": "dfc5a43d-2276-4859-8f76-b0f18f859e59",
                        "tenant_id": "90505c8a-23a9-4cdf-a26b-4e19f6a097d5",
                        "election_event_id": "a6de87ab-6f00-4349-b8e3-7d0471e4a211",
                        "election_id": "15d8c59d-762e-4f43-b03f-e0c31f24d076",
                        "contest_id": "bb08a9eb-49c9-44d7-a25e-b2e142e17b0a",
                        "name": "A"
                    }
                ]
            }],
            "election_event_presentation": {
                "contest_encryption_policy": "multiple-contests"
            }
        });

        let decoded_multi_contests: Vec<DecodedVoteContest> =
            deserialize_value(ballot_selection_json)
                .expect("Failed to parse ballot selection");
        let ballot_style: BallotStyle =
            deserialize_value(election_json).expect("Failed to parse election");

        // This test should pass now with the fix for explicit invalid
        // candidates
        let result = test_multi_contest_reencoding(
            &decoded_multi_contests,
            &ballot_style,
        );

        assert!(
            result.is_ok(),
            "Multi-contest reencoding with explicit invalid candidate failed: {:?}",
            result.err()
        );

        // Verify the output maintains the explicit invalid flag
        let output_contests = result.unwrap();
        assert_eq!(output_contests.len(), 1);
        assert_eq!(output_contests[0].is_explicit_invalid, true);
    }

    #[test]
    fn test_roundtrip() {
        let (ballot, style) = random_ballot(5);
        println!("{:?}", ballot);

        let max_bytes =
            BallotChoices::maximum_size_bytes(&style.contests).unwrap();
        assert!(max_bytes <= 30);

        println!("max bytes: {:?}", max_bytes);

        let bytes = ballot.encode_to_30_bytes(&style).unwrap();
        println!("bytes {:?}", bytes);

        let back = BallotChoices::decode_from_30_bytes(&bytes, &style).unwrap();

        let mut in_choices = ballot.choices.clone();
        in_choices.sort_by_key(|c| c.contest_id.clone());

        let mut out_choices = back.choices.clone();
        out_choices.sort_by_key(|c| c.contest_id.clone());

        assert_eq!(in_choices.len(), out_choices.len());

        for (i, inc) in in_choices.iter().enumerate() {
            let outc = out_choices[i].clone();

            assert_eq!(inc.contest_id, outc.contest_id);
            assert_eq!(inc.choices.len(), outc.choices.len());

            let mut inc = inc.choices.clone();
            inc.sort_by_key(|c| c.candidate_id.clone());

            let mut outc = outc.choices.clone();
            outc.sort_by_key(|c| c.clone().0);

            for (j, ic) in inc.iter().enumerate() {
                let oc = outc[j].clone();

                assert_eq!(ic.candidate_id, oc.0);
            }
        }
    }

    #[test]
    fn test_mixed_radix_encode() {
        let (ballot, style) = random_ballot(5);

        let mixed_radix = ballot.encode_to_raw_ballot(&style).unwrap();

        let mut sorted_choices = ballot.choices.clone();
        sorted_choices.sort_by_key(|c| c.contest_id.clone());

        let mut index: usize = 1;

        for choices in sorted_choices.iter() {
            let contest = style
                .contests
                .iter()
                .find(|c| c.id == choices.contest_id)
                .unwrap();
            let mut candidate_ids: Vec<String> =
                contest.candidates.iter().map(|c| c.id.clone()).collect();
            candidate_ids.sort();

            for choice in choices.choices.iter() {
                if choice.selected < -1 {
                    assert_eq!(mixed_radix.choices[index], 0);
                    index += 1;
                    continue;
                }

                let mut value;
                // skip past unset values
                loop {
                    value = mixed_radix.choices[index] as usize;
                    if value == 0 {
                        index += 1;
                    } else {
                        break;
                    }
                }

                assert_eq!(choice.candidate_id, candidate_ids[value - 1]);

                index += 1;
            }
        }
    }

    /// The largest value the bases can hold decodes, and the first value
    /// beyond them is rejected.
    #[test]
    fn test_decode_mixed_radix_rejects_value_beyond_bases() {
        let bases = vec![2, 3];

        assert_eq!(
            BallotChoices::decode_mixed_radix(&bases, &BigUint::from(5u32)),
            Ok(vec![1, 2])
        );
        assert!(BallotChoices::decode_mixed_radix(
            &bases,
            &BigUint::from(6u32)
        )
        .is_err());
    }

    /// Slots of base one carry no information, so they cannot absorb a value
    /// beyond the layout.
    #[test]
    fn test_decode_mixed_radix_rejects_value_beyond_unit_bases() {
        assert!(BallotChoices::decode_mixed_radix(
            &vec![2, 1, 1],
            &BigUint::from(4u32)
        )
        .is_err());
    }

    #[test]
    fn test_decode_mixed_radix_rejects_zero_base() {
        assert!(BallotChoices::decode_mixed_radix(
            &vec![2, 0],
            &BigUint::from(3u32)
        )
        .is_err());
    }

    /// The last value inside the capacity of a ballot style fills its slots,
    /// the first value past it is rejected, and a rejected value does not
    /// take a serial number.
    #[test]
    fn test_decode_from_bigint_rejects_value_beyond_bases() {
        let contests = vec![
            decoding_test_contest("a", 2, 1),
            decoding_test_contest("b", 3, 2),
        ];
        let bases =
            BallotChoices::get_bases(&contests).expect("bases should build");
        let capacity: BigUint =
            bases.iter().map(|base| BigUint::from(*base)).product();
        let mut serial_number_counter = 1;

        assert!(
            BallotChoices::decode_mixed_radix(&bases, &(&capacity - 1u8))
                .is_ok()
        );
        assert!(BallotChoices::decode_from_bigint(
            &BigUint::from(0u8),
            &contests,
            Some(&mut serial_number_counter),
        )
        .is_ok());
        assert_eq!(serial_number_counter, 2);
        assert!(BallotChoices::decode_from_bigint(
            &capacity,
            &contests,
            Some(&mut serial_number_counter),
        )
        .is_err());
        assert_eq!(serial_number_counter, 2);
    }

    #[test]
    fn test_decode_from_30_bytes_rejects_out_of_range_length() {
        let style = random_ballot_style(vec![decoding_test_contest("a", 2, 1)]);

        for length in [30u8, 255u8] {
            let mut bytes = [0u8; 30];
            bytes[0] = length;

            assert!(
                BallotChoices::decode_from_30_bytes(&bytes, &style).is_err()
            );
        }
    }

    /// An undecodable ballot is invalid without selections in every contest of
    /// the layout, and takes a serial number only when it is given a counter.
    #[test]
    fn test_undecodable_ballot_is_invalid_in_every_contest() {
        let contests = vec![
            decoding_test_contest("b", 3, 2),
            decoding_test_contest("a", 2, 1),
        ];
        let mut serial_number_counter = 7;

        let ballot = BallotChoices::undecodable_ballot(
            &contests,
            Some(&mut serial_number_counter),
        );

        assert_eq!(serial_number_counter, 8);
        assert_eq!(ballot.serial_number, Some("000000007".to_string()));
        assert!(!ballot.is_explicit_invalid);
        assert_eq!(
            ballot
                .choices
                .iter()
                .map(|contest_choices| contest_choices.contest_id.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "b"]
        );
        for contest_choices in &ballot.choices {
            assert!(contest_choices.choices.is_empty());
            assert_eq!(
                contest_choices.invalid_errors,
                vec![InvalidPlaintextError::ballot_too_large()]
            );
        }

        let decoded_contests =
            map_decoded_ballot_choices_to_decoded_contests(ballot, &contests)
                .expect("undecodable ballot should map to every contest");
        assert_eq!(decoded_contests.len(), 2);
        assert!(decoded_contests.iter().all(
            |contest| contest.is_invalid() && !contest.is_explicit_invalid
        ));

        assert_eq!(
            BallotChoices::undecodable_ballot(&contests, None).serial_number,
            None
        );
    }

    fn decode_raw_choices(
        contests: &[Contest],
        choices: Vec<u64>,
    ) -> DecodedBallotChoices {
        let bases = BallotChoices::get_bases(contests)
            .expect("get_bases should succeed");
        let raw_ballot = RawBallotContest::new(bases, choices);

        BallotChoices::decode(&raw_ballot, contests, None)
            .expect("decode should report content errors, not fail")
    }

    fn three_candidate_contest(
        id: &str,
        min_votes: i64,
        max_votes: i64,
    ) -> Contest {
        random_contest(
            id.to_string(),
            vec![
                random_candidate("a".to_string(), id.to_string()),
                random_candidate("b".to_string(), id.to_string()),
                random_candidate("c".to_string(), id.to_string()),
            ],
            min_votes,
            max_votes,
        )
    }

    fn has_invalid_error(contest: &DecodedVoteContest, message: &str) -> bool {
        contest
            .invalid_errors
            .iter()
            .any(|error| error.message.as_deref() == Some(message))
    }

    #[test]
    fn test_decode_reports_candidate_repeated_across_slots() {
        let contests = vec![three_candidate_contest("1", 3, 3)];
        // [invalid flag, three vote slots all holding candidate "a"]
        let decoded = decode_raw_choices(&contests, vec![0, 1, 1, 1]);

        assert_eq!(
            decoded.choices[0].choices,
            vec![DecodedContestChoice("a".to_string())]
        );

        let mapped =
            map_decoded_ballot_choices_to_decoded_contests(decoded, &contests)
                .expect("mapping should succeed");
        assert!(mapped[0].is_invalid());
        assert!(has_invalid_error(&mapped[0], DUPLICATED_SELECTION_ERROR));
        let min_error = mapped[0]
            .invalid_errors
            .iter()
            .find(|error| {
                error.message.as_deref() == Some("errors.implicit.selectedMin")
            })
            .expect("a repeated candidate counts as one selection");
        assert_eq!(
            min_error.message_map.get("numSelected").map(String::as_str),
            Some("1")
        );
    }

    #[test]
    fn test_decode_repeated_slot_invalidates_only_its_contest() {
        let contests = vec![
            three_candidate_contest("1", 0, 2),
            three_candidate_contest("2", 0, 2),
        ];
        // [invalid flag, contest 1: "a" twice, contest 2: "b" and "c"]
        let decoded = decode_raw_choices(&contests, vec![0, 1, 1, 2, 3]);

        let mapped =
            map_decoded_ballot_choices_to_decoded_contests(decoded, &contests)
                .expect("mapping should succeed");
        assert!(mapped[0].is_invalid());
        assert!(!mapped[1].is_invalid());
        let selected: Vec<&str> = mapped[1]
            .choices
            .iter()
            .filter(|choice| choice.selected >= 0)
            .map(|choice| choice.id.as_str())
            .collect();
        assert_eq!(selected, vec!["b", "c"]);
    }

    #[test]
    fn test_decode_keeps_distinct_selections_in_slot_order() {
        let contests = vec![three_candidate_contest("1", 2, 3)];
        // [invalid flag, slots holding "c", "a" and unset]
        let decoded = decode_raw_choices(&contests, vec![0, 3, 1, 0]);

        assert_eq!(
            decoded.choices[0].choices,
            vec![
                DecodedContestChoice("c".to_string()),
                DecodedContestChoice("a".to_string())
            ]
        );
        assert!(decoded.choices[0].invalid_errors.is_empty());
    }

    #[test]
    fn test_decode_still_rejects_fewer_than_min_votes_without_repeats() {
        let contests = vec![three_candidate_contest("1", 3, 3)];
        let bases = BallotChoices::get_bases(&contests)
            .expect("get_bases should succeed");
        let raw_ballot = RawBallotContest::new(bases, vec![0, 1, 2, 0]);

        assert!(BallotChoices::decode(&raw_ballot, &contests, None).is_err());
    }

    fn decoding_test_contest(
        id: &str,
        num_candidates: usize,
        max_votes: i64,
    ) -> Contest {
        let candidates: Vec<Candidate> = (0..num_candidates)
            .map(|i| random_candidate(i.to_string(), id.to_string()))
            .collect();

        random_contest(id.to_string(), candidates, 0, max_votes)
    }

    fn random_ballot(contests: usize) -> (BallotChoices, BallotStyle) {
        let mut rng = rand::thread_rng();
        let contests: Vec<Contest> = (0..contests)
            .map(|i| {
                let contest_id = i.to_string();

                let min_votes = rng.gen_range(1..5);
                let max_votes = rng.gen_range(min_votes..(min_votes + 5));

                let candidates = rng.gen_range(max_votes..max_votes + 20);

                let candidates: Vec<Candidate> = (0..candidates)
                    .map(|j| {
                        random_candidate(j.to_string(), contest_id.clone())
                    })
                    .collect();

                random_contest(contest_id, candidates, min_votes, max_votes)
            })
            .collect();

        let choices: Vec<ContestChoices> = contests
            .iter()
            .map(|c| random_contest_choices(&c))
            .collect();

        let ballot_style = random_ballot_style(contests);

        let ballot = BallotChoices::new(false, choices);

        (ballot, ballot_style)
    }

    fn random_choice(id: String) -> ContestChoice {
        let mut rng = rand::thread_rng();
        // we do not include -1 here as an unset choice will cause the test to
        // fail due to
        // 1) mismatched number of choices (an unset value does not produce a
        //    choice when decoding)
        // 2) number of choices below min_votes
        ContestChoice::new(id, rng.gen_range(0..10) as i64)
    }

    fn random_contest_choices(contest: &Contest) -> ContestChoices {
        let mut rng = rand::thread_rng();
        let count = rng.gen_range(contest.min_votes..=contest.max_votes);

        let mut cs = contest.candidates.clone();
        cs.shuffle(&mut rng);
        let choices = cs
            .iter()
            .take(count as usize)
            .map(|c| random_choice(c.id.clone()))
            .collect();

        ContestChoices::new(contest.id.clone(), choices)
    }

    fn random_contest(
        id: String,
        candidates: Vec<Candidate>,
        min_votes: i64,
        max_votes: i64,
    ) -> Contest {
        Contest {
            id,
            tenant_id: s(),
            election_event_id: s(),
            election_id: s(),
            name: None,
            name_i18n: None,
            description: None,
            description_i18n: None,
            alias: None,
            alias_i18n: None,
            // set
            max_votes,
            // set
            min_votes,
            winning_candidates_num: 0,
            voting_type: None,
            counting_algorithm: Some("plurality-at-large".to_string()),
            is_encrypted: true,
            candidates,
            presentation: None,
            created_at: None,
            annotations: None,
        }
    }

    fn random_candidate(id: String, contest_id: String) -> Candidate {
        Candidate {
            id,
            tenant_id: s(),
            election_event_id: s(),
            election_id: s(),
            contest_id: contest_id,
            name: None,
            name_i18n: None,
            description: None,
            description_i18n: None,
            alias: None,
            alias_i18n: None,
            candidate_type: None,
            presentation: None,
            annotations: None,
        }
    }

    fn random_ballot_style(contests: Vec<Contest>) -> BallotStyle {
        BallotStyle {
            id: s(),
            tenant_id: s(),
            election_event_id: s(),
            election_id: s(),
            num_allowed_revotes: None,
            description: None,
            // Set this
            public_key: None,
            area_id: s(),
            contests,
            election_event_presentation: None,
            election_presentation: None,
            election_dates: None,
            election_event_annotations: None,
            election_annotations: None,
        }
    }

    use ptree::item::TreeItem;
    use ptree::style::Style;
    use ptree::write_tree;
    use std::borrow::Cow;
    use std::fmt::Display;
    use std::fmt::Formatter;
    use std::io;

    impl TreeItem for ContestChoice {
        type Child = ContestChoice;
        fn write_self<W: io::Write>(
            &self,
            f: &mut W,
            style: &Style,
        ) -> io::Result<()> {
            write!(
                f,
                "{}",
                style.paint(format!(
                    "candidate-{} (selected = {})",
                    self.candidate_id, self.selected
                ))
            )
        }
        fn children(&self) -> Cow<[Self::Child]> {
            Cow::from(vec![])
        }
    }

    impl TreeItem for BallotChoices {
        type Child = ContestChoices;
        fn write_self<W: io::Write>(
            &self,
            f: &mut W,
            style: &Style,
        ) -> io::Result<()> {
            write!(f, "{}", style.paint(format!("ballot")))
        }
        fn children(&self) -> Cow<[Self::Child]> {
            Cow::from(self.choices.clone())
        }
    }

    impl TreeItem for ContestChoices {
        type Child = ContestChoice;
        fn write_self<W: io::Write>(
            &self,
            f: &mut W,
            style: &Style,
        ) -> io::Result<()> {
            write!(f, "{}", style.paint(format!("{}/choices", self.contest_id)))
        }
        fn children(&self) -> Cow<[Self::Child]> {
            Cow::from(self.choices.clone())
        }
    }

    impl TreeItem for Contest {
        type Child = Candidate;
        fn write_self<W: io::Write>(
            &self,
            f: &mut W,
            style: &Style,
        ) -> io::Result<()> {
            write!(f, "{}", style.paint(format!("contest-{}", self.id)))
        }
        fn children(&self) -> Cow<[Self::Child]> {
            Cow::from(self.candidates.clone())
        }
    }

    impl TreeItem for BallotStyle {
        type Child = Contest;
        fn write_self<W: io::Write>(
            &self,
            f: &mut W,
            style: &Style,
        ) -> io::Result<()> {
            write!(f, "{}", style.paint("ballot-style"))
        }
        fn children(&self) -> Cow<[Self::Child]> {
            Cow::from(self.contests.clone())
        }
    }

    impl TreeItem for Candidate {
        type Child = Self;

        fn write_self<W: io::Write>(
            &self,
            f: &mut W,
            style: &Style,
        ) -> io::Result<()> {
            write!(
                f,
                "{}",
                style.paint(format!(
                    "contest-{}/candidate-{}",
                    self.contest_id, self.id
                ))
            )
        }

        fn children(&self) -> Cow<[Self::Child]> {
            Cow::from(vec![])
        }
    }

    fn s() -> String {
        "foo".to_string()
    }

    impl Display for BallotChoices {
        fn fmt(&self, f: &mut Formatter<'_>) -> Result<(), std::fmt::Error> {
            let mut buffer = vec![];
            write_tree(self, &mut buffer).unwrap();
            let s = String::from_utf8(buffer).expect("Invalid UTF-8 sequence");

            write!(f, "{}", s)
        }
    }

    #[test]
    fn test_multi_contest_decode_rejects_selection_of_disabled_candidate() {
        use crate::ballot::CandidatePresentation;
        use crate::ballot_codec::SELECTED_DISABLED_CANDIDATE_ERROR;

        let mut candidates: Vec<Candidate> = (0..3)
            .map(|i| random_candidate(i.to_string(), "c".to_string()))
            .collect();
        candidates[1].presentation = Some(CandidatePresentation {
            is_disabled: Some(true),
            ..CandidatePresentation::default()
        });
        let contest = random_contest("c".to_string(), candidates, 0, 2);
        let style = random_ballot_style(vec![contest.clone()]);

        let decode = |selected_ids: &[&str]| -> DecodedVoteContest {
            let ballot = BallotChoices::new(
                false,
                vec![ContestChoices::new(
                    contest.id.clone(),
                    selected_ids
                        .iter()
                        .map(|id| ContestChoice::new(id.to_string(), 0))
                        .collect(),
                )],
            );
            let bytes = ballot
                .encode_to_30_bytes(&style)
                .expect("ballot should encode");
            let decoded = BallotChoices::decode_from_30_bytes(&bytes, &style)
                .expect("ballot should decode");
            let mut contests = map_decoded_ballot_choices_to_decoded_contests(
                decoded,
                &style.contests,
            )
            .expect("decoded ballot should map to the contest");
            assert_eq!(contests.len(), 1);
            contests.remove(0)
        };
        let disabled_errors = |contest: &DecodedVoteContest| {
            contest
                .invalid_errors
                .iter()
                .filter(|error| {
                    error.message.as_deref()
                        == Some(SELECTED_DISABLED_CANDIDATE_ERROR)
                })
                .cloned()
                .collect::<Vec<InvalidPlaintextError>>()
        };

        let result = decode(&["0", "1"]);
        assert!(result.is_invalid());
        let errors = disabled_errors(&result);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].candidate_id, Some("1".to_string()));
        assert_eq!(errors[0].error_type, InvalidPlaintextErrorType::Implicit);

        let result = decode(&["0"]);
        assert!(!result.is_invalid());
        assert!(disabled_errors(&result).is_empty());
    }
}
