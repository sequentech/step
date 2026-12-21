// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::ballot_codec::multi_ballot::{
    votable_contests, BallotChoices, DecodedBallotChoices,
    DecodedContestChoice, DecodedContestChoices,
};
use crate::ballot_codec::PlaintextCodec;
use crate::multi_ballot::AuditableMultiBallotContests;
use crate::types::ceremonies::CountingAlgType;
use crate::{ballot::*, multi_ballot::AuditableMultiBallot};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::collections::HashSet;

#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub enum InvalidPlaintextErrorType {
    Explicit,
    Implicit,
    EncodingError,
}

#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub enum PreferencialOrderErrorType {
    PreferenceOrderWithGaps,
    DuplicatedPosition,
}

#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct InvalidPlaintextError {
    pub error_type: InvalidPlaintextErrorType,
    pub candidate_id: Option<String>,
    pub message: Option<String>,
    pub message_map: HashMap<String, String>,
}

/// Message key of the encoding error for a plaintext that holds more than
/// its ballot layout can.
pub const BALLOT_TOO_LARGE_ERROR_MESSAGE: &str =
    "errors.encoding.ballotTooLarge";

impl InvalidPlaintextError {
    /// Encoding error for a plaintext that holds more than its ballot layout
    /// can.
    pub fn ballot_too_large() -> Self {
        InvalidPlaintextError {
            error_type: InvalidPlaintextErrorType::EncodingError,
            candidate_id: None,
            message: Some(BALLOT_TOO_LARGE_ERROR_MESSAGE.to_string()),
            message_map: HashMap::new(),
        }
    }
}

#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct DecodedVoteContest {
    pub contest_id: String,
    pub is_explicit_invalid: bool,
    /// Whether the Voter has declined to vote (can be true only for multi-contest ballots with decline to vote policy enabled).
    /// and will be the same for all contests in the ballot.
    pub is_decline_to_vote: bool,
    /// Whether every contest on the ballot was left blank (can be true only
    /// for multi-contest ballots with the blank ballots policy enabled),
    /// and will be the same for all contests in the ballot.
    #[serde(default)]
    pub is_blank_ballot: bool,
    pub invalid_errors: Vec<InvalidPlaintextError>,
    pub invalid_alerts: Vec<InvalidPlaintextError>,
    pub choices: Vec<DecodedVoteChoice>,
}

impl DecodedVoteContest {
    /// A contest plaintext that does not decode under the contest's ballot
    /// layout. It has no selections and counts as an implicitly invalid vote.
    pub fn undecodable(contest: &Contest) -> Self {
        DecodedVoteContest {
            contest_id: contest.id.clone(),
            is_explicit_invalid: false,
            is_decline_to_vote: false,
            is_blank_ballot: false,
            invalid_errors: vec![InvalidPlaintextError::ballot_too_large()],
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
        }
    }

    pub fn is_invalid(&self) -> bool {
        self.is_explicit_invalid || !self.invalid_errors.is_empty()
    }
    pub fn is_blank(&self) -> bool {
        !self.is_invalid()
            && self
                .choices
                .clone()
                .iter()
                .all(|choice| choice.selected < 0)
    }
    /// Get the value of is_decline_to_vote.
    #[must_use]
    pub fn is_decline_to_vote(&self) -> bool {
        self.is_decline_to_vote
    }

    /// Check the validity of the preference order.
    /// Note: PreferenceOrderWithGaps is returned as an error if there are gaps,
    /// but this is generally not considered invalid, so the caller can
    /// handle it depending on the policy or jurisdiction rules.
    /// Returns Ok if the order is valid after sorting it and if it is
    /// contiguous, e.g. 1,2,3,4 or 1,4,2,3.
    /// Returns Err with a Vec of all errors found (may contain multiple variants).
    pub fn validate_preferencial_order(
        &self,
    ) -> Result<(), Vec<PreferencialOrderErrorType>> {
        let mut errors: Vec<PreferencialOrderErrorType> = Vec::new();

        // Discard the unselected choices and sort the selected ones by their preference order
        let choices: Vec<i64> = self
            .choices
            .iter()
            .filter(|choice| choice.selected >= 0)
            .map(|choice| choice.selected)
            .collect();

        // After removing the unselected choices we check that there are no duplicates in
        // the preference order
        let choices_unique_set = choices.iter().collect::<HashSet<_>>();
        if choices.len() != choices_unique_set.len() {
            errors.push(PreferencialOrderErrorType::DuplicatedPosition);
        }

        // Check that there are no gaps in the ordered choices
        let mut ordered_choices = choices_unique_set
            .into_iter()
            .cloned()
            .collect::<Vec<i64>>();
        ordered_choices.sort();
        let expected_order: Vec<i64> =
            (0..ordered_choices.len() as i64).collect();

        if ordered_choices != expected_order {
            errors.push(PreferencialOrderErrorType::PreferenceOrderWithGaps);
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct DecodedVoteChoice {
    pub id: String,
    pub selected: i64,
    pub write_in_text: Option<String>,
}

impl DecodedVoteChoice {
    pub fn is_selected(&self) -> bool {
        self.selected >= 0
    }
}

/// Checks that a ballot names exactly the contests its ballot style encodes.
///
/// Acclaimed contests carry no ciphertext, so a ballot names exactly the
/// votable ones. Comparing the ids rather than just how many there are is
/// what detects a ballot style whose acclaimed set moved after the ballot was
/// cast: swapping one contest for another keeps the count identical, and the
/// acclaimed flag is deliberately outside the ballot style hash, so no
/// signature or hash check would notice.
fn check_ballot_contests_match_style(
    ballot_contest_ids: &[&str],
    config: &BallotStyle,
) -> Result<(), String> {
    let votable_contest_ids: HashSet<&str> = config
        .votable_contests()
        .map(|contest| contest.id.as_str())
        .collect();
    let named_contest_ids: HashSet<&str> =
        ballot_contest_ids.iter().copied().collect();

    if named_contest_ids.len() != ballot_contest_ids.len() {
        return Err("Ballot names the same contest more than once".to_string());
    }
    if named_contest_ids != votable_contest_ids {
        return Err(format!(
            "Ballot was cast over contests {:?}, but this ballot style \
             encodes {:?}. The ballot style's acclaimed contests changed \
             after the ballot was cast",
            sorted_ids(&named_contest_ids),
            sorted_ids(&votable_contest_ids),
        ));
    }
    Ok(())
}

fn sorted_ids<'a>(ids: &HashSet<&'a str>) -> Vec<&'a str> {
    let mut ids: Vec<_> = ids.iter().copied().collect();
    ids.sort_unstable();
    ids
}

fn verify_audit_openings<'a>(
    config: &BallotStyle,
    choices: impl Iterator<Item = &'a ReplicationChoice>,
) -> Result<(), String> {
    let mut choices = choices.peekable();
    if choices.peek().is_none() {
        return Ok(());
    }
    let public_key = crate::encrypt::parse_public_key(config)
        .map_err(|err| format!("Invalid audit public key: {err}"))?;
    let configuration_id = crate::encrypt::ballot_configuration_id(config)
        .map_err(|err| format!("Invalid audit configuration: {err}"))?;
    for choice in choices {
        crate::encrypt::recreate_encrypt_candidate(
            &public_key,
            configuration_id,
            choice,
        )
        .map_err(|err| format!("Invalid audit opening: {err}"))?;
    }
    Ok(())
}

pub fn map_to_decoded_contest(
    ballot: &AuditableBallot,
) -> Result<Vec<DecodedVoteContest>, String> {
    let mut decoded_contests = vec![];

    let ballot_contests = ballot.deserialize_contests().map_err(|err| {
        format!("Error deserializing auditable ballot contest {:?}", err)
    })?;
    let ballot_contest_ids: Vec<&str> = ballot_contests
        .iter()
        .map(|contest| contest.contest_id.as_str())
        .collect();
    check_ballot_contests_match_style(&ballot_contest_ids, &ballot.config)?;
    verify_audit_openings(
        &ballot.config,
        ballot_contests.iter().map(|contest| &contest.choice),
    )?;

    for contest in &ballot_contests {
        let found_contest = ballot
            .config
            .contests
            .iter()
            .find(|contest_el| contest_el.id == contest.contest_id)
            .ok_or_else(|| {
                format!(
                    "Can't find contest with id {} on ballot style",
                    contest.contest_id
                )
            })?;
        let replication_choice: &ReplicationChoice = &contest.choice;
        let decoded_plaintext = found_contest
            .decode_plaintext_contest(&replication_choice.plaintext)?;
        decoded_contests.push(decoded_plaintext);
    }
    Ok(decoded_contests)
}

/// Expands a decoded multi-contest ballot back into one entry per contest.
///
/// Acclaimed contests are skipped: they are never encoded, so the decoded
/// ballot has nothing to say about them.
pub fn map_decoded_ballot_choices_to_decoded_contests(
    decoded_ballot_choices: DecodedBallotChoices,
    contests: &Vec<Contest>,
) -> Result<Vec<DecodedVoteContest>, String> {
    let mut decoded_contests = vec![];

    for found_contest in votable_contests(contests) {
        let contest_id = found_contest.id.clone();
        let found_ballot_choices = decoded_ballot_choices
            .choices
            .iter()
            .find(|ballot_choice| ballot_choice.contest_id == contest_id)
            .ok_or_else(|| {
                format!(
                    "Can't find contest with id {} on ballot style",
                    contest_id
                )
            })?;

        let mut choices = vec![];

        for candidate in &found_contest.candidates {
            let selected = if found_ballot_choices
                .choices
                .iter()
                .find(|choice| choice.0 == candidate.id)
                .is_some()
            {
                0
            } else {
                -1
            };

            let decoded_vote_choice = DecodedVoteChoice {
                id: candidate.id.clone(),
                selected,
                write_in_text: None,
            };

            choices.push(decoded_vote_choice);
        }

        let decoded_contest = DecodedVoteContest {
            contest_id: contest_id,
            is_explicit_invalid: found_ballot_choices.is_explicit_invalid,
            is_decline_to_vote: decoded_ballot_choices.is_explicit_invalid,
            is_blank_ballot: decoded_ballot_choices.is_blank_ballot,
            invalid_errors: found_ballot_choices.invalid_errors.clone(),
            invalid_alerts: found_ballot_choices.invalid_alerts.clone(),
            choices,
        };

        decoded_contests.push(decoded_contest);
    }
    Ok(decoded_contests)
}

pub fn map_to_decoded_multi_contest(
    ballot: &AuditableMultiBallot,
) -> Result<Vec<DecodedVoteContest>, String> {
    let ballot_contests: AuditableMultiBallotContests =
        ballot.deserialize_contests().map_err(|err| {
            format!(
                "Error deserializing auditable multi ballot contest {:?}",
                err
            )
        })?;

    let ballot_contest_ids: Vec<&str> = ballot_contests
        .contest_ids
        .iter()
        .map(|contest_id| contest_id.as_str())
        .collect();
    check_ballot_contests_match_style(&ballot_contest_ids, &ballot.config)?;
    verify_audit_openings(
        &ballot.config,
        std::iter::once(&ballot_contests.choice),
    )?;

    let decoded_ballot_choices = BallotChoices::decode_from_30_bytes(
        &ballot_contests.choice.plaintext,
        &ballot.config,
    )
    .map_err(|err| {
        format!("Error decoding multi ballot plaintext {:?}", err)
    })?;

    let ballot_contests: AuditableMultiBallotContests =
        ballot.deserialize_contests().map_err(|err| {
            format!("Error deserializing auditable ballot contest {:?}", err)
        })?;

    let mapped_contests: Vec<Contest> = ballot_contests
        .contest_ids
        .clone()
        .into_iter()
        .map(|contest_id| -> Result<Contest, String> {
            ballot
                .config
                .contests
                .clone()
                .into_iter()
                .find(|contest_el| contest_el.id == contest_id)
                .ok_or_else(|| {
                    format!(
                        "Can't find contest with id {} on ballot style",
                        contest_id
                    )
                })
        })
        .collect::<Result<Vec<_>, String>>()?;
    map_decoded_ballot_choices_to_decoded_contests(
        decoded_ballot_choices,
        &mapped_contests,
    )
}

#[cfg(test)]
mod audit_opening_tests {
    use super::*;
    use crate::encrypt::{
        encrypt_decoded_contest, encrypt_decoded_multi_contest,
    };
    use crate::fixtures::ballot_codec::{
        get_test_contest, get_test_decoded_vote_contest,
        get_writein_ballot_style,
    };
    use cryptography::context::{Context, RistrettoCtx};

    #[derive(Clone)]
    enum Audit {
        Single(AuditableBallot),
        Combined(AuditableMultiBallot),
    }

    impl Audit {
        fn decode(&self) -> Result<Vec<DecodedVoteContest>, String> {
            match self {
                Self::Single(ballot) => map_to_decoded_contest(ballot),
                Self::Combined(ballot) => map_to_decoded_multi_contest(ballot),
            }
        }

        fn style(&mut self) -> &mut BallotStyle {
            match self {
                Self::Single(ballot) => &mut ballot.config,
                Self::Combined(ballot) => &mut ballot.config,
            }
        }

        fn change_opening(
            &mut self,
            change: impl FnOnce(&mut ReplicationChoice),
        ) {
            match self {
                Self::Single(ballot) => {
                    let mut contests = ballot.deserialize_contests().unwrap();
                    change(&mut contests[0].choice);
                    ballot.contests =
                        AuditableBallot::serialize_contests(&contests).unwrap();
                }
                Self::Combined(ballot) => {
                    let mut contests = ballot.deserialize_contests().unwrap();
                    change(&mut contests.choice);
                    ballot.contests =
                        AuditableMultiBallot::serialize_contests(&contests)
                            .unwrap();
                }
            }
        }
    }

    fn audits() -> [Audit; 2] {
        let mut style = get_writein_ballot_style();
        let first = get_test_contest();
        let mut second = first.clone();
        second.id = "22345678-1234-4234-9234-123456789abc".into();
        for candidate in &mut second.candidates {
            candidate.contest_id = second.id.clone();
        }
        let first_vote = get_test_decoded_vote_contest();
        let mut second_vote = first_vote.clone();
        second_vote.contest_id = second.id.clone();
        style.contests = vec![first, second];
        let votes = vec![first_vote, second_vote];
        [
            Audit::Single(
                encrypt_decoded_contest(&RistrettoCtx, &votes, &style).unwrap(),
            ),
            Audit::Combined(
                encrypt_decoded_multi_contest(&RistrettoCtx, &votes, &style)
                    .unwrap(),
            ),
        ]
    }

    #[test]
    fn audit_openings_accept_valid_single_and_combined_ballots() {
        for audit in audits() {
            assert_eq!(audit.decode().unwrap().len(), 2);
        }
    }

    #[test]
    fn audit_openings_reject_configuration_substitution() {
        for mut audit in audits() {
            audit.style().public_key.as_mut().unwrap().configuration_id =
                Some("18446744073709551616".into());
            assert!(
                audit.decode().is_err(),
                "a different encryption context must fail"
            );
        }
    }

    #[test]
    fn audit_openings_reject_randomness_substitution() {
        for mut audit in audits() {
            audit.change_opening(|choice| {
                choice.randomness = RistrettoCtx::random_scalar()
            });
            assert!(
                audit.decode().is_err(),
                "different revealed randomness must fail"
            );
        }
    }

    #[test]
    fn audit_openings_reject_plaintext_substitution() {
        for mut audit in audits() {
            audit.change_opening(|choice| choice.plaintext = [0; 30]);
            assert!(
                audit.decode().is_err(),
                "different revealed selections must fail"
            );
        }
    }

    #[test]
    fn audit_openings_reject_valid_ciphertext_with_another_opening() {
        for mut audit in audits() {
            let style = audit.style().clone();
            let key = crate::encrypt::parse_public_key(&style).unwrap();
            let id = crate::encrypt::ballot_configuration_id(&style).unwrap();
            audit.change_opening(|choice| {
                let (other, _) = voting_crypto::ballot::encrypt_payload(
                    id,
                    &key,
                    &choice.plaintext,
                )
                .unwrap();
                choice.ciphertext = other;
            });
            assert!(
                audit.decode().is_err(),
                "a valid proof cannot authenticate a different opening"
            );
        }
    }
}

#[cfg(test)]
mod acclaimed_contest_set_tests {
    use super::*;
    use crate::ballot::Contest;

    fn contest(id: &str, is_acclaimed: bool) -> Contest {
        Contest {
            id: id.to_string(),
            is_acclaimed: Some(is_acclaimed),
            ..Contest::default()
        }
    }

    fn style(contests: Vec<Contest>) -> BallotStyle {
        BallotStyle {
            id: String::new(),
            tenant_id: String::new(),
            election_event_id: String::new(),
            election_id: String::new(),
            num_allowed_revotes: None,
            description: None,
            public_key: None,
            area_id: String::new(),
            area_presentation: None,
            contests,
            election_event_presentation: None,
            election_presentation: None,
            election_dates: None,
            election_event_annotations: None,
            election_annotations: None,
            area_annotations: None,
            multi_contest_encoding_mode: None,
            ballot_box_key: None,
            voter_credential_issuer: None,
        }
    }

    /// The acclaimed flag is outside the ballot style hash, so a style whose
    /// acclaimed set moved after a ballot was cast still passes every
    /// signature and hash check. Swapping one contest for another keeps the
    /// contest count identical while shifting every mixed-radix base, so only
    /// comparing the ids catches it.
    #[test]
    fn moved_acclaimed_set_is_rejected_even_though_the_count_matches() {
        let cast_over = ["a", "b"];
        let moved_style = style(vec![
            contest("a", true),
            contest("b", false),
            contest("c", false),
        ]);

        assert_eq!(moved_style.votable_contests().count(), cast_over.len());

        let error = check_ballot_contests_match_style(&cast_over, &moved_style)
            .expect_err("a moved acclaimed set must be rejected");
        assert!(
            error.contains("acclaimed contests changed"),
            "the error must name the cause, got: {error}"
        );
    }

    #[test]
    fn ballot_naming_the_style_s_votable_contests_is_accepted() {
        let unchanged_style = style(vec![
            contest("a", false),
            contest("b", false),
            contest("c", true),
        ]);

        assert!(check_ballot_contests_match_style(
            &["a", "b"],
            &unchanged_style
        )
        .is_ok());
    }

    /// Ballots cast before the flag existed deserialize with `is_acclaimed`
    /// absent, so every contest is votable and the check must pass.
    #[test]
    fn legacy_ballot_without_the_flag_is_accepted() {
        let legacy_style = style(vec![
            Contest {
                id: "a".to_string(),
                ..Contest::default()
            },
            Contest {
                id: "b".to_string(),
                ..Contest::default()
            },
        ]);

        assert!(
            check_ballot_contests_match_style(&["a", "b"], &legacy_style)
                .is_ok()
        );
    }

    #[test]
    fn ballot_naming_a_contest_twice_is_rejected() {
        let one_contest_style = style(vec![contest("a", false)]);

        let error =
            check_ballot_contests_match_style(&["a", "a"], &one_contest_style)
                .expect_err("a repeated contest must be rejected");
        assert!(error.contains("more than once"), "got: {error}");
    }
}

#[cfg(test)]
mod undecodable_contest_tests {
    use super::*;
    use crate::ballot_codec::BigUIntCodec;
    use crate::fixtures::ballot_codec::get_fixtures;

    /// For every contest layout of the codec fixtures, the placeholder for a
    /// plaintext that does not decode is an implicitly invalid vote without
    /// selections, and it still encodes like any other vote.
    #[test]
    fn undecodable_contest_is_implicitly_invalid_and_encodes() {
        for fixture in get_fixtures() {
            let contest = &fixture.contest;
            if contest
                .encode_plaintext_contest_bigint(&fixture.plaintext)
                .is_err()
            {
                continue;
            }

            let decoded = DecodedVoteContest::undecodable(contest);

            assert_eq!(decoded.contest_id, contest.id, "{}", fixture.title);
            assert!(decoded.is_invalid(), "{}", fixture.title);
            assert!(!decoded.is_explicit_invalid, "{}", fixture.title);
            assert_eq!(
                decoded.invalid_errors,
                vec![InvalidPlaintextError::ballot_too_large()],
                "{}",
                fixture.title
            );
            assert_eq!(
                decoded.choices.len(),
                contest.candidates.len(),
                "{}",
                fixture.title
            );
            assert!(
                decoded.choices.iter().all(|choice| !choice.is_selected()),
                "{}",
                fixture.title
            );
            assert!(
                contest.encode_plaintext_contest_bigint(&decoded).is_ok(),
                "{}",
                fixture.title
            );
        }
    }
}
