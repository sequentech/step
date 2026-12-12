// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::ballot::*;
use crate::ballot::{
    sign_hashable_ballot_with_voter_signing_key, verify_ballot_signature,
};
use crate::ballot_codec::bigint::BigUIntCodec;
use crate::ballot_codec::multi_ballot::*;
use crate::ballot_codec::raw_ballot::RawBallotCodec;
use crate::ballot_receipt::{
    forget_voter_signing_key, keep_voter_signing_key, normalize_ballot_id,
    normalize_tracking_id, tracking_id,
    sign_cast_statement_with_kept_key, verify_cast_receipt,
    verify_received_ballot, CastReceipt, ReceivedBallot,
};
use crate::election_config::slates::coverage::slates_coverage;
use crate::election_config::slates::selection::apply_slate;
use crate::election_config::slates::{
    ballot_style_slates, canonicalize, check_annotation, Slate,
};
use crate::encrypt;
use crate::encrypt::*;
use crate::fixtures::ballot_codec::*;
use crate::interpret_plaintext::{
    check_is_blank, get_layout_properties, get_points,
};
use crate::multi_ballot::*;
use crate::plaintext::*;
use crate::serialization::deserialize_with_path::deserialize_value;
use crate::services::generate_urls::get_auth_url;
use crate::services::generate_urls::AuthAction;
use crate::types::ceremonies::CountingAlgType;
use crate::types::hasura::core as hasura;
use crate::util::locale::{
    iso_639_2t_to_bcp47, locale_to_internal_language_code,
};
use crate::util::normalize_vote::*;
use voting_crypto::signing::SigningKey;
use voting_crypto::RistrettoCtx;
use wasm_bindgen::prelude::*;
extern crate console_error_panic_hook;
use crate::util::voting_screen::{
    check_voting_error_dialog_util, check_voting_not_allowed_next_util,
};
use rand::seq::SliceRandom;
use rand::thread_rng;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_wasm_bindgen;
use serde_wasm_bindgen::Serializer;
use std::collections::HashMap;
use std::panic;
use strum::IntoEnumIterator;

// use base64;
// use borsh::{from_slice, to_vec, BorshDeserialize, BorshSerialize};

// // A wrapper for Base64-encoded data
// #[derive(Serialize, Deserialize, Debug)]
// struct JsonWrapper {
//     data: String,
// }

#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct ErrorStatus {
    pub error_type: BallotError,
    pub error_msg: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, JsonSchema, Clone, Eq)]
pub enum BallotError {
    PARSE_ERROR,
    DESERIALIZE_AUDITABLE_ERROR,
    DESERIALIZE_HASHABLE_ERROR,
    CONVERT_ERROR,
    SERIALIZE_ERROR,
    INVALID_BALLOT,
}

impl From<ErrorStatus> for JsValue {
    fn from(error: ErrorStatus) -> JsValue {
        serde_wasm_bindgen::to_value(&error).unwrap()
    }
}

pub trait IntoResult<T> {
    fn into_json(self) -> Result<T, JsValue>;
}

impl<T> IntoResult<T> for Result<T, String> {
    fn into_json(self) -> Result<T, JsValue> {
        self.map_err(|err| {
            serde_wasm_bindgen::to_value(&err).unwrap_or_else(|serde_err| {
                JsValue::from_str(&format!(
                    "Error converting error to JSON: {}",
                    serde_err
                ))
            })
        })
    }
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console)]
    fn log(s: &str);
    #[wasm_bindgen]
    fn postMessage(s: &str);
}

#[wasm_bindgen]
pub fn set_hooks() {
    panic::set_hook(Box::new(console_error_panic_hook::hook));
}

#[allow(clippy::all)]
#[wasm_bindgen]
pub fn to_hashable_ballot_js(
    auditable_ballot_json: JsValue,
) -> Result<JsValue, JsValue> {
    // Parse input
    let auditable_ballot_js: Value =
        serde_wasm_bindgen::from_value(auditable_ballot_json)
            .map_err(|err| format!("Failed to parse auditable ballot: {}", err))
            .into_json()?;
    let auditable_ballot: AuditableBallot =
        deserialize_value(auditable_ballot_js)
            .map_err(|err| format!("Failed to parse auditable ballot: {}", err))
            .into_json()?;

    // Test deserializing auditable ballot contests
    let _auditable_ballot_contests =
        auditable_ballot.deserialize_contests().map_err(|err| {
            JsValue::from(ErrorStatus {
                error_type: BallotError::DESERIALIZE_AUDITABLE_ERROR,
                error_msg: format!(
                    "Failed to deserialize auditable ballot contests: {}",
                    err
                ),
            })
        })?;

    // Convert auditable ballot to signed hashable ballot
    let deserialized_ballot: SignedHashableBallot =
        SignedHashableBallot::try_from(&auditable_ballot).map_err(|err| {
            JsValue::from(ErrorStatus {
                error_type: BallotError::CONVERT_ERROR,
                error_msg: format!(
                    "Failed to convert auditable ballot to hashable ballot: {}",
                    err
                ),
            })
        })?;

    // Test deserializing hashable ballot contests
    let _hashable_ballot_contests =
        deserialized_ballot.deserialize_contests().map_err(|err| {
            JsValue::from(ErrorStatus {
                error_type: BallotError::DESERIALIZE_HASHABLE_ERROR,
                error_msg: format!(
                    "Failed to deserialize hashable ballot contests: {}",
                    err
                ),
            })
        })?;

    // Serialize the hashable ballot
    let serializer = Serializer::json_compatible();
    deserialized_ballot.serialize(&serializer).map_err(|err| {
        JsValue::from(ErrorStatus {
            error_type: BallotError::SERIALIZE_ERROR,
            error_msg: format!("Failed to serialize hashable ballot: {}", err),
        })
    })
}

#[allow(clippy::all)]
#[wasm_bindgen]
pub fn to_hashable_multi_ballot_js(
    auditable_multi_ballot_json: JsValue,
) -> Result<JsValue, JsValue> {
    // Parse input
    let auditable_multi_ballot_js: Value =
        serde_wasm_bindgen::from_value(auditable_multi_ballot_json)
            .map_err(|err| {
                format!("Failed to parse auditable multi ballot: {}", err)
            })
            .into_json()?;
    let auditable_multi_ballot: AuditableMultiBallot =
        deserialize_value(auditable_multi_ballot_js)
            .map_err(|err| {
                format!("Failed to parse auditable multi ballot: {}", err)
            })
            .into_json()?;

    // Test deserializing auditable ballot contests
    let _auditable_ballot_contests = auditable_multi_ballot
        .deserialize_contests()
        .map_err(|err| {
            JsValue::from(ErrorStatus {
                error_type: BallotError::DESERIALIZE_AUDITABLE_ERROR,
                error_msg: format!(
                    "Failed to deserialize auditable multi ballot contests: {}",
                    err
                ),
            })
        })?;

    // Convert auditable ballot to hashable ballot
    let deserialized_ballot: SignedHashableMultiBallot =
        SignedHashableMultiBallot::try_from(&auditable_multi_ballot).map_err(
            |err| {
                JsValue::from(ErrorStatus {
                    error_type: BallotError::CONVERT_ERROR,
                    error_msg: format!(
                    "Failed to convert auditable multi ballot to hashable multi ballot: {}",
                    err
                ),
                })
            },
        )?;

    // Test deserializing hashable ballot contests
    let _hashable_ballot_contests =
        deserialized_ballot.deserialize_contests().map_err(|err| {
            JsValue::from(ErrorStatus {
                error_type: BallotError::DESERIALIZE_HASHABLE_ERROR,
                error_msg: format!(
                    "Failed to deserialize hashable multi ballot contests: {}",
                    err
                ),
            })
        })?;

    // Serialize the hashable ballot
    let serializer = Serializer::json_compatible();
    deserialized_ballot.serialize(&serializer).map_err(|err| {
        JsValue::from(ErrorStatus {
            error_type: BallotError::SERIALIZE_ERROR,
            error_msg: format!(
                "Failed to serialize hashable multi ballot: {}",
                err
            ),
        })
    })
}

#[allow(clippy::all)]
#[wasm_bindgen]
pub fn hash_auditable_ballot_js(
    auditable_ballot_json: JsValue,
) -> Result<JsValue, JsValue> {
    // parse input
    let auditable_ballot_js: serde_json::Value =
        serde_wasm_bindgen::from_value(auditable_ballot_json)
            .map_err(|err| {
                format!("Error deserializing auditable multi ballot into value: {err}",)
            })
            .into_json()?;
    let auditable_ballot: AuditableBallot =
        deserialize_value(auditable_ballot_js)
            .map_err(|err| {
                format!("Error deserializing auditable ballot: {err}",)
            })
            .into_json()?;
    let signed_hashable_ballot =
        SignedHashableBallot::try_from(&auditable_ballot).map_err(|err| {
            format!(
                "Error converting auditable ballot into hashable ballot: {err}",
            )
        })?;
    let hashable_ballot = HashableBallot::try_from(&signed_hashable_ballot)
        .map_err(|err| {
            format!(
                "Error converting auditable ballot into hashable ballot: {err}",
            )
        })?;

    // return hash
    let hash_string: String = hash_ballot(&hashable_ballot)
        .map_err(|err| format!("Error hashing ballot: {err}",))
        .into_json()?;
    serde_wasm_bindgen::to_value(&hash_string)
        .map_err(|err| format!("Error writing javascript string: {err}",))
        .into_json()
}

#[allow(clippy::all)]
#[wasm_bindgen]
pub fn hash_auditable_multi_ballot_js(
    auditable_multi_ballot_json: JsValue,
) -> Result<JsValue, JsValue> {
    // parse input
    let auditable_multi_ballot_js: serde_json::Value =
        serde_wasm_bindgen::from_value(auditable_multi_ballot_json)
            .map_err(|err| {
                format!("Error deserializing auditable multi ballot into value: {err}",)
            })
            .into_json()?;
    let auditable_multi_ballot: AuditableMultiBallot =
        deserialize_value(auditable_multi_ballot_js)
            .map_err(|err| {
                format!("Error deserializing auditable multi ballot: {err}",)
            })
            .into_json()?;

    let hashable_multi_ballot =
        HashableMultiBallot::try_from(&auditable_multi_ballot).map_err(|err| {
            format!(
                "Error converting auditable ballot into hashable multi ballot: {err}",
            )
        })?;

    // return hash
    let hash_string: String = hash_multi_ballot(&hashable_multi_ballot)
        .map_err(|err| format!("Error hashing multi ballot: {err}",))
        .into_json()?;
    serde_wasm_bindgen::to_value(&hash_string)
        .map_err(|err| format!("Error writing javascript string: {err}",))
        .into_json()
}

#[allow(clippy::all)]
#[wasm_bindgen]
pub fn encrypt_decoded_contest_js(
    decoded_contests_json: JsValue,
    election_json: JsValue,
) -> Result<JsValue, JsValue> {
    // parse inputs
    let decoded_contests_js: Value =
        serde_wasm_bindgen::from_value(decoded_contests_json)
            .map_err(|err| format!("Error parsing decoded contests: {}", err))
            .into_json()?;
    let decoded_contests: Vec<DecodedVoteContest> =
        deserialize_value(decoded_contests_js)
            .map_err(|err| format!("Error parsing decoded contests: {}", err))
            .into_json()?;
    let election_js: Value = serde_wasm_bindgen::from_value(election_json)
        .map_err(|err| format!("Error parsing election: {}", err))
        .into_json()?;
    let election: BallotStyle = deserialize_value(election_js)
        .map_err(|err| format!("Error parsing election: {}", err))
        .into_json()?;
    // create context
    let ctx = RistrettoCtx;

    // encrypt ballot
    let auditable_ballot =
        encrypt_decoded_contest(&ctx, &decoded_contests, &election)
            .map_err(|err| {
                format!("Error encrypting decoded contests {:?}", err)
            })
            .into_json()?;

    // convert to json output
    let serializer = Serializer::json_compatible();
    auditable_ballot
        .serialize(&serializer)
        .map_err(|err| {
            format!("Error converting auditable ballot to json {:?}", err)
        })
        .into_json()
}

#[allow(clippy::all)]
#[wasm_bindgen]
pub fn encrypt_decoded_multi_contest_js(
    decoded_multi_contests_json: JsValue,
    election_json: JsValue,
) -> Result<JsValue, JsValue> {
    // parse inputs
    let decoded_multi_contests_js: Value =
        serde_wasm_bindgen::from_value(decoded_multi_contests_json)
            .map_err(|err| format!("Error parsing decoded contests: {}", err))
            .into_json()?;
    let decoded_multi_contests: Vec<DecodedVoteContest> =
        deserialize_value(decoded_multi_contests_js)
            .map_err(|err| format!("Error parsing decoded contests: {}", err))
            .into_json()?;
    let election_js: Value = serde_wasm_bindgen::from_value(election_json)
        .map_err(|err| format!("Error parsing election: {}", err))
        .into_json()?;
    let election: BallotStyle = deserialize_value(election_js)
        .map_err(|err| format!("Error parsing election: {}", err))
        .into_json()?;
    // create context
    let ctx = RistrettoCtx;

    // encrypt ballot
    let auditable_multi_ballot =
        encrypt_decoded_multi_contest(&ctx, &decoded_multi_contests, &election)
            .map_err(|err| {
                format!("Error encrypting decoded contests {:?}", err)
            })
            .into_json()?;

    // convert to json output
    let serializer = Serializer::json_compatible();
    auditable_multi_ballot
        .serialize(&serializer)
        .map_err(|err| {
            format!("Error converting auditable ballot to json {:?}", err)
        })
        .into_json()
}

// before: map_to_decoded_ballot
#[allow(clippy::all)]
#[wasm_bindgen]
pub fn decode_auditable_ballot_js(
    auditable_ballot_json: JsValue,
) -> Result<JsValue, JsValue> {
    let auditable_ballot_js: Value =
        serde_wasm_bindgen::from_value(auditable_ballot_json)
            .map_err(|err| {
                format!(
                    "Error parsing auditable ballot javascript string: {}",
                    err
                )
            })
            .into_json()?;
    let auditable_ballot: AuditableBallot =
        deserialize_value(auditable_ballot_js)
            .map_err(|err| {
                format!(
                    "Error parsing auditable ballot javascript string: {}",
                    err
                )
            })
            .into_json()?;
    let plaintext = map_to_decoded_contest(&auditable_ballot).into_json()?;
    // https://crates.io/crates/serde-wasm-bindgen
    let serializer = Serializer::json_compatible();
    plaintext
        .serialize(&serializer)
        .map_err(|err| {
            format!("Error converting decoded ballot to json {:?}", err)
        })
        .into_json()
}

// before: map_to_decoded_ballot
#[allow(clippy::all)]
#[wasm_bindgen]
pub fn decode_auditable_multi_ballot_js(
    auditable_multi_ballot_json: JsValue,
) -> Result<JsValue, JsValue> {
    let auditable_multi_ballot_js: Value =
        serde_wasm_bindgen::from_value(auditable_multi_ballot_json)
            .map_err(|err| {
                format!(
                    "Error parsing auditable ballot javascript string: {}",
                    err
                )
            })
            .into_json()?;
    let auditable_multi_ballot: AuditableMultiBallot =
        deserialize_value(auditable_multi_ballot_js)
            .map_err(|err| {
                format!(
                    "Error parsing auditable ballot javascript string: {}",
                    err
                )
            })
            .into_json()?;

    let plaintext =
        map_to_decoded_multi_contest(&auditable_multi_ballot).into_json()?;
    // https://crates.io/crates/serde-wasm-bindgen
    let serializer = Serializer::json_compatible();
    plaintext
        .serialize(&serializer)
        .map_err(|err| {
            format!("Error converting decoded multi ballot to json {:?}", err)
        })
        .into_json()
}

#[wasm_bindgen]
pub fn sort_candidates_list_js(
    all_candidates: JsValue,
    order: JsValue,
    apply_random: JsValue,
) -> Result<JsValue, JsValue> {
    let all_candidates_js: Value =
        serde_wasm_bindgen::from_value(all_candidates)
            .map_err(|err| format!("Error parsing candidates: {}", err))
            .into_json()?;
    let mut all_candidates: Vec<Candidate> =
        deserialize_value(all_candidates_js)
            .map_err(|err| format!("Error parsing candidates: {}", err))
            .into_json()?;
    let order_field: CandidatesOrder =
        serde_wasm_bindgen::from_value(order.clone())
            .unwrap_or(CandidatesOrder::default());

    let should_apply_random: bool =
        serde_wasm_bindgen::from_value(apply_random.clone()).unwrap_or(false);

    match order_field {
        CandidatesOrder::Alphabetical => {
            all_candidates.sort_by(|a, b| {
                let name_a = a
                    .alias
                    .as_ref()
                    .or(a.name.as_ref())
                    .unwrap_or(&String::new())
                    .to_lowercase();
                let name_b = b
                    .alias
                    .as_ref()
                    .or(b.name.as_ref())
                    .unwrap_or(&String::new())
                    .to_lowercase();
                name_a.cmp(&name_b)
            });
        }
        CandidatesOrder::Custom => {
            all_candidates.sort_by(|a, b| {
                let sort_order_a = a
                    .presentation
                    .as_ref()
                    .and_then(|p| p.sort_order)
                    .unwrap_or(-1);
                let sort_order_b = b
                    .presentation
                    .as_ref()
                    .and_then(|p| p.sort_order)
                    .unwrap_or(-1);
                sort_order_a.cmp(&sort_order_b)
            });
        }

        CandidatesOrder::Random => {
            if should_apply_random {
                let mut rng = thread_rng();
                all_candidates.shuffle(&mut rng);
            }
        }
    }

    let serializer = Serializer::json_compatible();
    Serialize::serialize(&all_candidates, &serializer)
        .map_err(|err| format!("Error converting array to json {:?}", err))
        .into_json()
}

#[wasm_bindgen]
pub fn sort_contests_list_js(
    contests_json: JsValue,
    order: JsValue,
    apply_random: JsValue,
) -> Result<JsValue, JsValue> {
    let contests_js: Value = serde_wasm_bindgen::from_value(contests_json)
        .map_err(|err| format!("Error parsing contests: {}", err))
        .into_json()?;
    let mut all_contests: Vec<Contest> = deserialize_value(contests_js)
        .map_err(|err| format!("Error parsing contests: {}", err))
        .into_json()?;
    let order_field: ContestsOrder =
        serde_wasm_bindgen::from_value(order.clone())
            .unwrap_or(ContestsOrder::default());

    let should_apply_random: bool =
        serde_wasm_bindgen::from_value(apply_random.clone()).unwrap_or(false);

    match order_field {
        ContestsOrder::Alphabetical => {
            all_contests.sort_by(|a, b| {
                let name_a = a
                    .alias
                    .as_ref()
                    .or(a.name.as_ref())
                    .unwrap_or(&String::new())
                    .to_lowercase();
                let name_b = b
                    .alias
                    .as_ref()
                    .or(b.name.as_ref())
                    .unwrap_or(&String::new())
                    .to_lowercase();
                name_a.cmp(&name_b)
            });
        }
        ContestsOrder::Custom => {
            all_contests.sort_by(|a, b| {
                let sort_order_a = a
                    .presentation
                    .as_ref()
                    .and_then(|p| p.sort_order)
                    .unwrap_or(-1);
                let sort_order_b = b
                    .presentation
                    .as_ref()
                    .and_then(|p| p.sort_order)
                    .unwrap_or(-1);
                sort_order_a.cmp(&sort_order_b)
            });
        }

        ContestsOrder::Random => {
            if should_apply_random {
                let mut rng = thread_rng();
                all_contests.shuffle(&mut rng);
            }
        }
    }

    let serializer = Serializer::json_compatible();
    Serialize::serialize(&all_contests, &serializer)
        .map_err(|err| format!("Error converting array to json {:?}", err))
        .into_json()
}

#[wasm_bindgen]
pub fn sort_elections_list_js(
    elections_json: JsValue,
    order: JsValue,
    apply_random: JsValue,
) -> Result<JsValue, JsValue> {
    let elections_js: Value = serde_wasm_bindgen::from_value(elections_json)
        .map_err(|err| format!("Error parsing elections: {}", err))
        .into_json()?;
    let mut all_elections: Vec<Election> = deserialize_value(elections_js)
        .map_err(|err| format!("Error parsing elections: {}", err))
        .into_json()?;
    let order_field: ElectionsOrder =
        serde_wasm_bindgen::from_value(order.clone())
            .unwrap_or(ElectionsOrder::default());

    let should_apply_random: bool =
        serde_wasm_bindgen::from_value(apply_random.clone()).unwrap_or(false);

    match order_field {
        ElectionsOrder::Alphabetical => {
            all_elections.sort_by(|a, b| {
                let name_a = a
                    .alias
                    .as_ref()
                    .or(a.name.as_ref())
                    .unwrap_or(&String::new())
                    .to_lowercase();
                let name_b = b
                    .alias
                    .as_ref()
                    .or(b.name.as_ref())
                    .unwrap_or(&String::new())
                    .to_lowercase();
                name_a.cmp(&name_b)
            });
        }
        ElectionsOrder::Custom => {
            all_elections.sort_by(|a, b| {
                let sort_order_a = a
                    .presentation
                    .as_ref()
                    .and_then(|p| p.sort_order)
                    .unwrap_or(-1);
                let sort_order_b = b
                    .presentation
                    .as_ref()
                    .and_then(|p| p.sort_order)
                    .unwrap_or(-1);
                sort_order_a.cmp(&sort_order_b)
            });
        }

        ElectionsOrder::Random => {
            if should_apply_random {
                let mut rng = thread_rng();
                all_elections.shuffle(&mut rng);
            }
        }
    }

    let serializer = Serializer::json_compatible();
    Serialize::serialize(&all_elections, &serializer)
        .map_err(|err| format!("Error converting array to json {:?}", err))
        .into_json()
}

#[wasm_bindgen]
pub fn get_layout_properties_from_contest_js(
    contest_json: JsValue,
) -> Result<JsValue, JsValue> {
    let contests_js: Value = serde_wasm_bindgen::from_value(contest_json)
        .map_err(|err| format!("Error parsing contest: {}", err))
        .into_json()?;
    let contest: Contest = deserialize_value(contests_js)
        .map_err(|err| format!("Error parsing contest: {}", err))
        .into_json()?;
    let properties = get_layout_properties(&contest);

    let serializer = Serializer::json_compatible();
    properties
        .serialize(&serializer)
        .map_err(|err| format!("{:?}", err))
        .into_json()
}

#[wasm_bindgen]
pub fn get_candidate_points_js(
    contest_json: JsValue,
    candidate_val: JsValue,
) -> Result<JsValue, JsValue> {
    let contests_js: Value = serde_wasm_bindgen::from_value(contest_json)
        .map_err(|err| format!("Error parsing contest: {}", err))
        .into_json()?;
    let contest: Contest = deserialize_value(contests_js)
        .map_err(|err| format!("Error parsing contest: {}", err))
        .into_json()?;
    let candidate: DecodedVoteChoice =
        serde_wasm_bindgen::from_value(candidate_val)
            .map_err(|err| format!("Error parsing vote choice: {}", err))
            .into_json()?;
    let points = get_points(&contest, &candidate);

    let serializer = Serializer::json_compatible();
    Serialize::serialize(&points, &serializer)
        .map_err(|err| format!("{:?}", err))
        .into_json()
}

/// Exposes the canonical acclaimed-candidate policy to browser consumers.
#[wasm_bindgen]
pub fn is_eligible_acclaimed_candidate_js(
    candidate_json: JsValue,
) -> Result<bool, JsValue> {
    let candidate: Candidate = serde_wasm_bindgen::from_value(candidate_json)
        .map_err(|err| format!("Error parsing candidate: {err}"))
        .into_json()?;
    Ok(candidate.is_acclamation_eligible())
}

#[wasm_bindgen]
pub fn is_preferential_js(
    counting_algorithm_js: JsValue,
) -> Result<JsValue, JsValue> {
    let counting_algorithm: CountingAlgType =
        serde_wasm_bindgen::from_value(counting_algorithm_js)
            .map_err(|err| format!("Error parsing counting algorithm: {}", err))
            .into_json()?;
    let is_pref = counting_algorithm.is_preferential();
    let serializer = Serializer::json_compatible();
    Serialize::serialize(&is_pref, &serializer)
        .map_err(|err| format!("{:?}", err))
        .into_json()
}

#[wasm_bindgen]
pub fn test_contest_reencoding_js(
    decoded_contest_json: JsValue,
    ballot_style_json: JsValue,
) -> Result<JsValue, JsValue> {
    // parse inputs
    let decoded_contest_js: Value =
        serde_wasm_bindgen::from_value(decoded_contest_json)
            .map_err(|err| format!("Error parsing decoded contest: {}", err))
            .into_json()?;
    let decoded_contest: DecodedVoteContest =
        deserialize_value(decoded_contest_js)
            .map_err(|err| format!("Error parsing decoded contest: {}", err))
            .into_json()?;
    let ballot_style_js: Value =
        serde_wasm_bindgen::from_value(ballot_style_json)
            .map_err(|err| format!("Error parsing election: {}", err))
            .into_json()?;
    let ballot_style: BallotStyle = deserialize_value(ballot_style_js)
        .map_err(|err| format!("Error parsing election: {}", err))
        .into_json()?;

    let contest = ballot_style
        .contests
        .iter()
        .find(|contest| contest.id == decoded_contest.contest_id)
        .ok_or_else(|| {
            format!(
                "Can't find contest with id {} on ballot style",
                decoded_contest.contest_id
            )
        })
        .into_json()?;

    // An acclaimed contest is never encoded, so there is no round trip to
    // check and no selection policy to report on: the voting portal gets back
    // exactly the (empty) selection it holds.
    if contest.is_acclaimed() {
        let serializer = Serializer::json_compatible();
        return decoded_contest
            .serialize(&serializer)
            .map_err(|err| {
                format!("Error converting decoded contest to json {:?}", err)
            })
            .into_json();
    }

    let bigint = contest
        .encode_plaintext_contest_bigint(&decoded_contest)
        .into_json()?;
    let modified_decoded_contest = contest
        .decode_plaintext_contest_bigint(&bigint)
        .into_json()?;

    let invalid_candidate_ids = contest.get_invalid_candidate_ids();

    let input_compare = normalize_vote_contest(
        &decoded_contest,
        contest.get_counting_algorithm(),
        true,
        &invalid_candidate_ids,
    );
    let output_compare = normalize_vote_contest(
        &modified_decoded_contest,
        contest.get_counting_algorithm(),
        true,
        &invalid_candidate_ids,
    );
    if input_compare != output_compare {
        return Err(format!(
            "Consistency check failed. Input =! Output, {:?} != {:?}",
            input_compare, output_compare
        ))
        .into_json();
    }

    let serializer = Serializer::json_compatible();
    modified_decoded_contest
        .serialize(&serializer)
        .map_err(|err| {
            format!("Error converting decoded contest to json {:?}", err)
        })
        .into_json()
}

#[wasm_bindgen]
pub fn test_multi_contest_reencoding_js(
    decoded_multi_contest_json: JsValue,
    ballot_style_json: JsValue,
) -> Result<JsValue, JsValue> {
    // parse inputs
    let decoded_multi_contest_js: Value =
        serde_wasm_bindgen::from_value(decoded_multi_contest_json)
            .map_err(|err| {
                format!("Error parsing decoded contest vec: {}", err)
            })
            .into_json()?;
    let decoded_multi_contests: Vec<DecodedVoteContest> =
        deserialize_value(decoded_multi_contest_js)
            .map_err(|err| {
                format!("Error parsing decoded contest vec: {}", err)
            })
            .into_json()?;
    let ballot_style_js: Value =
        serde_wasm_bindgen::from_value(ballot_style_json)
            .map_err(|err| format!("Error parsing election: {}", err))
            .into_json()?;
    let ballot_style: BallotStyle = deserialize_value(ballot_style_js)
        .map_err(|err| format!("Error parsing election: {}", err))
        .into_json()?;

    let output_decoded_contests =
        test_multi_contest_reencoding(&decoded_multi_contests, &ballot_style)
            .map_err(|err| JsValue::from_str(&err))?;

    let serializer = Serializer::json_compatible();
    output_decoded_contests
        .serialize(&serializer)
        .map_err(|err| {
            format!("Error converting decoded contest to json {:?}", err)
        })
        .into_json()
}

#[wasm_bindgen]
pub fn get_write_in_available_characters_js(
    decoded_contest_json: JsValue,
    ballot_style_json: JsValue,
) -> Result<JsValue, JsValue> {
    // parse inputs
    let decoded_contest_js: Value =
        serde_wasm_bindgen::from_value(decoded_contest_json)
            .map_err(|err| format!("Error parsing decoded contest: {}", err))
            .into_json()?;
    let decoded_contest: DecodedVoteContest =
        deserialize_value(decoded_contest_js)
            .map_err(|err| format!("Error parsing decoded contest: {}", err))
            .into_json()?;
    let ballot_style_js: Value =
        serde_wasm_bindgen::from_value(ballot_style_json)
            .map_err(|err| format!("Error parsing ballot style: {}", err))
            .into_json()?;
    let ballot_style: BallotStyle = deserialize_value(ballot_style_js)
        .map_err(|err| format!("Error parsing ballot style: {}", err))
        .into_json()?;

    let contest = ballot_style
        .contests
        .iter()
        .find(|contest| contest.id == decoded_contest.contest_id)
        .ok_or_else(|| {
            format!(
                "Can't find contest with id {} on ballot style",
                decoded_contest.contest_id
            )
        })
        .into_json()?;
    let num_available_chars = contest
        .available_write_in_characters(&decoded_contest)
        .into_json()?;

    serde_wasm_bindgen::to_value(&num_available_chars)
        .map_err(|err| {
            format!("Error converting decoded contest to json {:?}", err)
        })
        .into_json()
}

#[wasm_bindgen]
pub fn generate_sample_auditable_ballot_js() -> Result<JsValue, JsValue> {
    let ctx = RistrettoCtx;
    let ballot_style = get_writein_ballot_style();
    let decoded_contest = get_writein_plaintext();
    let auditable_ballot = encrypt::encrypt_decoded_contest(
        &ctx,
        &vec![decoded_contest.clone()],
        &ballot_style,
    )
    .unwrap();

    let serializer = Serializer::json_compatible();
    auditable_ballot
        .serialize(&serializer)
        .map_err(|err| {
            format!("Error converting auditable ballot to json {:?}", err)
        })
        .into_json()
}

#[wasm_bindgen]
pub fn check_is_blank_js(
    decoded_contest_json: JsValue,
) -> Result<JsValue, JsValue> {
    let decoded_contest: DecodedVoteContest =
        serde_wasm_bindgen::from_value(decoded_contest_json)
            .map_err(|err| format!("Error parsing decoded contest: {}", err))
            .into_json()?;
    let is_blank = check_is_blank(decoded_contest);

    serde_wasm_bindgen::to_value(&is_blank)
        .map_err(|err| {
            format!("Error converting boolean is_blank to json {:?}", err)
        })
        .into_json()
}

#[wasm_bindgen]
pub fn check_voting_not_allowed_next(
    contests: JsValue,
    decoded_contests: JsValue,
) -> Result<JsValue, JsValue> {
    let all_contests: Vec<Contest> = serde_wasm_bindgen::from_value(contests)
        .map_err(|err| {
        JsValue::from_str(&format!("Error parsing contests: {}", err))
    })?;
    let all_decoded_contests: HashMap<String, DecodedVoteContest> =
        serde_wasm_bindgen::from_value(decoded_contests).map_err(|err| {
            JsValue::from_str(&format!(
                "Error parsing decoded contests: {}",
                err
            ))
        })?;

    let voting_not_allowed =
        check_voting_not_allowed_next_util(all_contests, all_decoded_contests);

    Ok(JsValue::from_bool(voting_not_allowed))
}

#[wasm_bindgen]
pub fn check_voting_error_dialog(
    contests: JsValue,
    decoded_contests: JsValue,
) -> Result<JsValue, JsValue> {
    let all_contests: Vec<Contest> = serde_wasm_bindgen::from_value(contests)
        .map_err(|err| {
        JsValue::from_str(&format!("Error parsing contests: {}", err))
    })?;
    let all_decoded_contests: HashMap<String, DecodedVoteContest> =
        serde_wasm_bindgen::from_value(decoded_contests).map_err(|err| {
            JsValue::from_str(&format!(
                "Error parsing decoded contests: {}",
                err
            ))
        })?;

    let show_voting_alert =
        check_voting_error_dialog_util(all_contests, all_decoded_contests);

    Ok(JsValue::from_bool(show_voting_alert))
}

#[allow(clippy::all)]
#[wasm_bindgen]
pub fn get_auth_url_js(
    base_url_json: JsValue,
    tenant_id_json: JsValue,
    event_id_json: JsValue,
    auth_action_json: JsValue,
) -> Result<JsValue, JsValue> {
    // parse input
    let base_url: String = serde_wasm_bindgen::from_value(base_url_json)
        .map_err(|err| format!("Error deserializing base_url: {err}",))
        .into_json()?;
    let tenant_id: String = serde_wasm_bindgen::from_value(tenant_id_json)
        .map_err(|err| format!("Error deserializing tenant_id: {err}",))
        .into_json()?;
    let event_id: String = serde_wasm_bindgen::from_value(event_id_json)
        .map_err(|err| format!("Error deserializing event_id: {err}",))
        .into_json()?;
    let auth_action_str: String =
        serde_wasm_bindgen::from_value(auth_action_json)
            .map_err(|err| format!("Error deserializing auth_action: {err}",))
            .into_json()?;

    let auth_action = match auth_action_str.as_str() {
        "login" => AuthAction::Login,
        "enroll" => AuthAction::Enroll,
        _ => return Err(JsValue::from_str("Invalid auth action")),
    };

    // return result
    let auth_url: String =
        get_auth_url(&base_url, &tenant_id, &event_id, auth_action);
    serde_wasm_bindgen::to_value(&auth_url)
        .map_err(|err| format!("Error writing javascript string: {err}",))
        .into_json()
}

#[wasm_bindgen]
pub fn sign_hashable_ballot_with_ephemeral_voter_signing_key_js(
    ballot_id: JsValue,
    election_id: JsValue,
    content: JsValue,
) -> Result<JsValue, JsValue> {
    // Deserialize inputs
    let ballot_id: String = serde_wasm_bindgen::from_value(ballot_id)
        .map_err(|err| format!("Error deserializing ballot_id: {err}"))
        .into_json()?;
    let election_id: String = serde_wasm_bindgen::from_value(election_id)
        .map_err(|err| format!("Error deserializing election_id: {err}"))
        .into_json()?;
    let auditable_ballot_js: Value = serde_wasm_bindgen::from_value(content)
        .map_err(|err| {
            format!("Failed to parse auditable multi ballot: {}", err)
        })
        .into_json()?;
    let auditable_ballot: AuditableBallot =
        deserialize_value(auditable_ballot_js)
            .map_err(|err| {
                format!("Error deserializing auditable multi ballot: {err}",)
            })
            .into_json()?;

    let signed_hashable_ballot =
        SignedHashableBallot::try_from(&auditable_ballot).map_err(|err| {
            format!(
                "Error converting auditable ballot into hashable multi ballot: {err}",
            )
        })?;

    let hashable_ballot =
        HashableBallot::try_from(&signed_hashable_ballot).map_err(|err| {
            format!(
                "Error converting auditable ballot into hashable multi ballot: {err}",
            )
        })?;

    // Generates ephemeral voter signing key and signs the ballot
    let voter_sk = SigningKey::generate()
        .map_err(|err| format!("Error generating secret key: {err}"))?;
    let signed_content = sign_hashable_ballot_with_voter_signing_key(
        &voter_sk,
        &ballot_id,
        &election_id,
        &hashable_ballot,
    )
    .map_err(|err| format!("Error signing the ballot signature: {err}"))?;
    keep_voter_signing_key(&election_id, voter_sk);
    serde_wasm_bindgen::to_value(&signed_content)
        .map_err(|err| format!("Error writing javascript string: {err}",))
        .into_json()
}

#[wasm_bindgen]
pub fn sign_hashable_multi_ballot_with_ephemeral_voter_signing_key_js(
    ballot_id: JsValue,
    election_id: JsValue,
    auditable_multi_ballot_json: JsValue,
) -> Result<JsValue, JsValue> {
    // Deserialize inputs
    let ballot_id: String = serde_wasm_bindgen::from_value(ballot_id)
        .map_err(|err| format!("Error deserializing ballot_id: {err}"))
        .into_json()?;
    let election_id: String = serde_wasm_bindgen::from_value(election_id)
        .map_err(|err| format!("Error deserializing election_id: {err}"))
        .into_json()?;
    let auditable_multi_ballot_js: Value =
        serde_wasm_bindgen::from_value(auditable_multi_ballot_json)
            .map_err(|err| {
                format!(
                    "Error parsing auditable ballot javascript string: {}",
                    err
                )
            })
            .into_json()?;
    let auditable_multi_ballot: AuditableMultiBallot =
        deserialize_value(auditable_multi_ballot_js)
            .map_err(|err| {
                format!("Error deserializing auditable multi ballot: {err}",)
            })
            .into_json()?;

    let hashable_multi_ballot =
        HashableMultiBallot::try_from(&auditable_multi_ballot).map_err(|err| {
            format!(
                "Error converting auditable ballot into hashable multi ballot: {err}",
            )
        })
        .into_json()?;

    // Generates ephemeral voter signing key and signs the ballot
    let voter_sk = SigningKey::generate()
        .map_err(|err| format!("Error generating secret key: {err}"))
        .into_json()?;
    let signed_content = sign_hashable_multi_ballot_with_voter_signing_key(
        &voter_sk,
        &ballot_id,
        &election_id,
        &hashable_multi_ballot,
    )
    .map_err(|err| format!("Error signing the ballot: {err}"))
    .into_json()?;
    keep_voter_signing_key(&election_id, voter_sk);
    serde_wasm_bindgen::to_value(&signed_content)
        .map_err(|err| format!("Error writing javascript string: {err}",))
        .into_json()
}

#[wasm_bindgen]
pub fn get_default_duplicated_rank_policy_js() -> Result<JsValue, JsValue> {
    let policy = EDuplicatedRankPolicy::default();
    serde_wasm_bindgen::to_value(&policy).map_err(|err| {
        JsValue::from_str(&format!(
            "Error serializing default duplicated rank policy: {err}"
        ))
    })
}

#[wasm_bindgen]
pub fn get_default_preference_gaps_policy_js() -> Result<JsValue, JsValue> {
    let policy = EPreferenceGapsPolicy::default();
    serde_wasm_bindgen::to_value(&policy).map_err(|err| {
        JsValue::from_str(&format!(
            "Error serializing default preference gaps policy: {err}"
        ))
    })
}

// returns true/false if verified/no-signature, error if the signature can't be
// verified
#[wasm_bindgen]
pub fn verify_ballot_signature_js(
    ballot_id: JsValue,
    election_id: JsValue,
    content: JsValue,
) -> Result<JsValue, JsValue> {
    // Deserialize inputs
    let ballot_id: String = serde_wasm_bindgen::from_value(ballot_id)
        .map_err(|err| format!("Error deserializing ballot_id: {err}"))
        .into_json()?;
    let election_id: String = serde_wasm_bindgen::from_value(election_id)
        .map_err(|err| format!("Error deserializing election_id: {err}"))
        .into_json()?;
    let auditable_ballot_js: Value = serde_wasm_bindgen::from_value(content)
        .map_err(|err| {
            format!("Failed to parse auditable multi ballot: {}", err)
        })
        .into_json()?;
    let auditable_ballot: AuditableBallot =
        deserialize_value(auditable_ballot_js)
            .map_err(|err| {
                format!("Error deserializing auditable multi ballot: {err}",)
            })
            .into_json()?;

    let signed_hashable_ballot =
        SignedHashableBallot::try_from(&auditable_ballot).map_err(|err| {
            format!(
                "Error converting auditable ballot into hashable multi ballot: {err}",
            )
        })?;

    // Verifies the ballot signature
    let result = verify_ballot_signature(
        &ballot_id,
        &election_id,
        &signed_hashable_ballot,
    )
    .map_err(|err| format!("Error verifying the ballot: {err}"))?;

    serde_wasm_bindgen::to_value(&result.is_some())
        .map_err(|err| format!("Error writing javascript string: {err}",))
        .into_json()
}

/// Returns `true` when every ciphertext in the auditable ballot is the
/// encryption of the plaintext and randomness the ballot carries. Returns
/// `false` on a mismatch and fails on any ballot that cannot be checked, so
/// callers fail closed either way.
#[wasm_bindgen]
pub fn verify_auditable_ballot_ciphertext_js(
    auditable_ballot_json: JsValue,
) -> Result<JsValue, JsValue> {
    let auditable_ballot_js: Value =
        serde_wasm_bindgen::from_value(auditable_ballot_json)
            .map_err(|err| {
                format!(
                    "Error parsing auditable ballot javascript string: {}",
                    err
                )
            })
            .into_json()?;
    let auditable_ballot: AuditableBallot =
        deserialize_value(auditable_ballot_js)
            .map_err(|err| {
                format!("Error deserializing auditable ballot: {err}")
            })
            .into_json()?;

    let is_consistent = ciphertext_check_result(
        verify_auditable_ballot_ciphertexts(&RistrettoCtx, &auditable_ballot),
    )?;

    serde_wasm_bindgen::to_value(&is_consistent)
        .map_err(|err| format!("Error writing javascript string: {err}"))
        .into_json()
}

/// Multi-contest counterpart of [`verify_auditable_ballot_ciphertext_js`].
#[wasm_bindgen]
pub fn verify_auditable_multi_ballot_ciphertext_js(
    auditable_multi_ballot_json: JsValue,
) -> Result<JsValue, JsValue> {
    let auditable_multi_ballot_js: Value =
        serde_wasm_bindgen::from_value(auditable_multi_ballot_json)
            .map_err(|err| {
                format!("Error parsing auditable multi ballot: {}", err)
            })
            .into_json()?;
    let auditable_multi_ballot: AuditableMultiBallot =
        deserialize_value(auditable_multi_ballot_js)
            .map_err(|err| {
                format!("Error deserializing auditable multi ballot: {err}")
            })
            .into_json()?;

    let is_consistent =
        ciphertext_check_result(verify_auditable_multi_ballot_ciphertext(
            &RistrettoCtx,
            &auditable_multi_ballot,
        ))?;

    serde_wasm_bindgen::to_value(&is_consistent)
        .map_err(|err| format!("Error writing javascript string: {err}"))
        .into_json()
}

/// A ciphertext mismatch is a verification verdict (`false`); anything else
/// means the ballot could not be checked at all and is reported as an error.
fn ciphertext_check_result(
    result: Result<(), crate::error::BallotError>,
) -> Result<bool, JsValue> {
    match result {
        Ok(()) => Ok(true),
        Err(crate::error::BallotError::CryptographicCheck(_)) => Ok(false),
        Err(err) => {
            Err::<bool, String>(format!("Error checking the ballot: {err}"))
                .into_json()
        }
    }
}

#[wasm_bindgen]
pub fn verify_multi_ballot_signature_js(
    ballot_id: JsValue,
    election_id: JsValue,
    auditable_multi_ballot_json: JsValue,
) -> Result<JsValue, JsValue> {
    // Deserialize inputs
    let ballot_id: String = serde_wasm_bindgen::from_value(ballot_id)
        .map_err(|err| format!("Error deserializing ballot_id: {err}"))
        .into_json()?;
    let election_id: String = serde_wasm_bindgen::from_value(election_id)
        .map_err(|err| format!("Error deserializing election_id: {err}"))
        .into_json()?;
    let auditable_multi_ballot_js: Value =
        serde_wasm_bindgen::from_value(auditable_multi_ballot_json)
            .map_err(|err| {
                format!(
                    "Error parsing auditable ballot javascript string: {}",
                    err
                )
            })
            .into_json()?;
    let auditable_multi_ballot: AuditableMultiBallot =
        deserialize_value(auditable_multi_ballot_js)
            .map_err(|err| {
                format!("Error deserializing auditable multi ballot: {err}",)
            })
            .into_json()?;

    let signed_hashable_multi_ballot =
        SignedHashableMultiBallot::try_from(&auditable_multi_ballot).map_err(|err| {
            format!(
                "Error converting auditable ballot into hashable multi ballot: {err}",
            )
        })
        .into_json()?;

    // Verifies the ballot signature
    let result = verify_multi_ballot_signature(
        &ballot_id,
        &election_id,
        &signed_hashable_multi_ballot,
    )
    .map_err(|err| format!("Error verifying the ballot signature: {err}"))
    .into_json()?;

    serde_wasm_bindgen::to_value(&result.is_some())
        .map_err(|err| format!("Error writing javascript string: {err}",))
        .into_json()
}

// returns the Ballot ID if the published ballot box key signed the receipt,
// error otherwise
#[wasm_bindgen]
pub fn verify_received_ballot_js(
    ballot_box_key: JsValue,
    received_ballot: JsValue,
) -> Result<JsValue, JsValue> {
    let ballot_box_key: BallotBoxKey =
        serde_wasm_bindgen::from_value(ballot_box_key)
            .map_err(|err| format!("Error deserializing ballot box key: {err}"))
            .into_json()?;
    let received_ballot: ReceivedBallot =
        serde_wasm_bindgen::from_value(received_ballot)
            .map_err(|err| {
                format!("Error deserializing received ballot: {err}")
            })
            .into_json()?;

    let ballot_id = verify_received_ballot(&ballot_box_key, &received_ballot)
        .map_err(|err| format!("Error verifying the received ballot: {err}"))
        .into_json()?;

    serde_wasm_bindgen::to_value(&ballot_id)
        .map_err(|err| format!("Error writing javascript string: {err}",))
        .into_json()
}

// returns the voter's signature over "cast this Ballot ID", made with the key
// that signed the election's ballot at review; error when that key is gone
#[wasm_bindgen]
pub fn sign_ballot_cast_js(
    election_id: JsValue,
    voter_signing_pk: JsValue,
    ballot_id: JsValue,
) -> Result<JsValue, JsValue> {
    let election_id: String = serde_wasm_bindgen::from_value(election_id)
        .map_err(|err| format!("Error deserializing election_id: {err}"))
        .into_json()?;
    let voter_signing_pk: String =
        serde_wasm_bindgen::from_value(voter_signing_pk)
            .map_err(|err| format!("Error deserializing voter key: {err}"))
            .into_json()?;
    let ballot_id: String = serde_wasm_bindgen::from_value(ballot_id)
        .map_err(|err| format!("Error deserializing ballot_id: {err}"))
        .into_json()?;

    let cast_signature = sign_cast_statement_with_kept_key(
        &election_id,
        &voter_signing_pk,
        &ballot_id,
    )
    .map_err(|err| format!("Error signing the cast: {err}"))
    .into_json()?;

    serde_wasm_bindgen::to_value(&cast_signature)
        .map_err(|err| format!("Error writing javascript string: {err}",))
        .into_json()
}

// drops the key that signed the election's ballot, once it is cast
#[wasm_bindgen]
pub fn forget_voter_signing_key_js(
    election_id: JsValue,
) -> Result<(), JsValue> {
    let election_id: String = serde_wasm_bindgen::from_value(election_id)
        .map_err(|err| format!("Error deserializing election_id: {err}"))
        .into_json()?;
    forget_voter_signing_key(&election_id);
    Ok(())
}

// returns true if the published ballot box key signed the cast receipt, error
// otherwise
#[wasm_bindgen]
pub fn verify_cast_receipt_js(
    ballot_box_key: JsValue,
    cast_receipt: JsValue,
) -> Result<JsValue, JsValue> {
    let ballot_box_key: BallotBoxKey =
        serde_wasm_bindgen::from_value(ballot_box_key)
            .map_err(|err| format!("Error deserializing ballot box key: {err}"))
            .into_json()?;
    let cast_receipt: CastReceipt =
        serde_wasm_bindgen::from_value(cast_receipt)
            .map_err(|err| format!("Error deserializing cast receipt: {err}"))
            .into_json()?;

    verify_cast_receipt(&ballot_box_key, &cast_receipt)
        .map_err(|err| format!("Error verifying the cast receipt: {err}"))
        .into_json()?;

    serde_wasm_bindgen::to_value(&true)
        .map_err(|err| format!("Error writing javascript string: {err}",))
        .into_json()
}

// returns the Ballot ID as the ballot box writes it, or null when the typed
// text cannot be a Ballot ID
#[wasm_bindgen]
pub fn normalize_ballot_id_js(typed: JsValue) -> Result<JsValue, JsValue> {
    let typed: String = serde_wasm_bindgen::from_value(typed)
        .map_err(|err| format!("Error deserializing ballot id: {err}"))
        .into_json()?;

    serde_wasm_bindgen::to_value(&normalize_ballot_id(&typed))
        .map_err(|err| format!("Error writing javascript string: {err}",))
        .into_json()
}

// returns the full Tracking ID of a ballot (`FTBE-MHRX-...`, 52 characters in
// groups of four) from its hash and the voter's public key, or from the hash
// alone when the voter does not sign
#[wasm_bindgen]
pub fn tracking_id_js(
    ballot_hash: JsValue,
    voter_signing_pk: JsValue,
) -> Result<JsValue, JsValue> {
    let ballot_hash: String = serde_wasm_bindgen::from_value(ballot_hash)
        .map_err(|err| format!("Error deserializing ballot hash: {err}"))
        .into_json()?;
    let voter_signing_pk: Option<String> =
        serde_wasm_bindgen::from_value(voter_signing_pk)
            .map_err(|err| {
                format!("Error deserializing voter signing key: {err}")
            })
            .into_json()?;

    let id = tracking_id(&ballot_hash, voter_signing_pk.as_deref())
        .map_err(|err| format!("Error computing the Tracking ID: {err}"))
        .into_json()?;
    serde_wasm_bindgen::to_value(&id)
        .map_err(|err| format!("Error writing javascript string: {err}",))
        .into_json()
}

// returns a typed Tracking ID, or its first 4 or 8 characters, in groups of
// four, or null when the typed text cannot be one: a voter pseudonym
// (`FTBE:MHRX`) is not
#[wasm_bindgen]
pub fn normalize_tracking_id_js(typed: JsValue) -> Result<JsValue, JsValue> {
    let typed: String = serde_wasm_bindgen::from_value(typed)
        .map_err(|err| format!("Error deserializing tracking id: {err}"))
        .into_json()?;

    serde_wasm_bindgen::to_value(&normalize_tracking_id(&typed))
        .map_err(|err| format!("Error writing javascript string: {err}",))
        .into_json()
}

#[wasm_bindgen]
pub fn get_default_consolidated_report_policy_js() -> Result<JsValue, JsValue> {
    let policy: ConsolidatedReportPolicy = ConsolidatedReportPolicy::default();
    serde_wasm_bindgen::to_value(&policy).map_err(|err| {
        JsValue::from_str(&format!(
            "Error serializing default consolidated report policy: {err}"
        ))
    })
}

#[wasm_bindgen]
pub fn get_default_language_detection_policy_js() -> Result<JsValue, JsValue> {
    let policy: LanguageDetectionPolicy = LanguageDetectionPolicy::default();
    serde_wasm_bindgen::to_value(&policy).map_err(|err| {
        JsValue::from_str(&format!(
            "Error serializing default language detection policy: {err}"
        ))
    })
}

#[wasm_bindgen]
pub fn iso_639_2t_to_bcp47_js(lang: &str) -> String {
    iso_639_2t_to_bcp47(lang).to_string()
}

#[wasm_bindgen]
pub fn locale_to_internal_language_code_js(lang: &str) -> String {
    locale_to_internal_language_code(lang)
}

#[wasm_bindgen]
/// Returns the default decline to vote policy
pub fn get_default_decline_to_vote_policy_js() -> Result<JsValue, JsValue> {
    let policy: DeclineToVotePolicy = DeclineToVotePolicy::default();
    serde_wasm_bindgen::to_value(&policy).map_err(|err| {
        JsValue::from_str(&format!(
            "Error serializing default decline to vote policy: {err}"
        ))
    })
}

#[wasm_bindgen]
/// Returns the default blank ballots policy
pub fn get_default_blank_ballots_policy_js() -> Result<JsValue, JsValue> {
    let policy: BlankBallotsPolicy = BlankBallotsPolicy::default();
    serde_wasm_bindgen::to_value(&policy).map_err(|err| {
        JsValue::from_str(&format!(
            "Error serializing default blank ballots policy: {err}"
        ))
    })
}

#[wasm_bindgen(typescript_custom_section)]
const IVOTING_SCREEN_BACK_POLICY: &'static str = r#"
type IVotingScreenBackPolicy = "election-selection-screen" | "start-screen";
"#;

#[wasm_bindgen]
/// Returns the default voting screen back policy
pub fn get_default_voting_screen_back_policy_js() -> Result<JsValue, JsValue> {
    let policy: VotingScreenBackPolicy = VotingScreenBackPolicy::default();
    serde_wasm_bindgen::to_value(&policy).map_err(|err| {
        JsValue::from_str(&format!(
            "Error serializing default voting screen back policy: {err}"
        ))
    })
}

#[wasm_bindgen]
/// Returns all the voting screen back policy values
pub fn get_voting_screen_back_policy_values_js() -> Result<JsValue, JsValue> {
    let values: Vec<VotingScreenBackPolicy> =
        VotingScreenBackPolicy::iter().collect();
    serde_wasm_bindgen::to_value(&values).map_err(|err| {
        JsValue::from_str(&format!(
            "Error serializing voting screen back policy values: {err}"
        ))
    })
}

#[wasm_bindgen]
/// Returns the slates the ballot style carries, or null when its election
/// has none. Throws the list of problems of an invalid configuration.
pub fn get_ballot_style_slates_js(
    ballot_style_json: JsValue,
) -> Result<JsValue, JsValue> {
    let ballot_style: BallotStyle =
        serde_wasm_bindgen::from_value(ballot_style_json)
            .map_err(|err| format!("Error parsing ballot style: {}", err))
            .into_json()?;
    let serializer = Serializer::json_compatible();

    match ballot_style_slates(&ballot_style) {
        Ok(slates) => slates
            .serialize(&serializer)
            .map_err(|err| format!("Error serializing slates: {:?}", err))
            .into_json(),
        Err(problems) => {
            Err(problems.serialize(&serializer).map_err(|err| {
                JsValue::from_str(&format!(
                    "Error serializing slate problems: {:?}",
                    err
                ))
            })?)
        }
    }
}

#[wasm_bindgen]
/// Returns what each slate covers of the ballot style's contests, in the
/// configured order and without the slates that have no candidate in them.
/// Returns null when the election has no slates. Throws the list of problems
/// of an invalid configuration.
pub fn get_ballot_style_slates_coverage_js(
    ballot_style_json: JsValue,
) -> Result<JsValue, JsValue> {
    let ballot_style: BallotStyle =
        serde_wasm_bindgen::from_value(ballot_style_json)
            .map_err(|err| format!("Error parsing ballot style: {}", err))
            .into_json()?;
    let serializer = Serializer::json_compatible();

    match ballot_style_slates(&ballot_style) {
        Ok(slates) => slates
            .map(|config| slates_coverage(&config, &ballot_style.contests))
            .serialize(&serializer)
            .map_err(|err| {
                format!("Error serializing slates coverage: {:?}", err)
            })
            .into_json(),
        Err(problems) => {
            Err(problems.serialize(&serializer).map_err(|err| {
                JsValue::from_str(&format!(
                    "Error serializing slate problems: {:?}",
                    err
                ))
            })?)
        }
    }
}

#[wasm_bindgen]
/// Returns the selection that choosing a slate produces from the current one,
/// and what it changes. Throws the list of problems of a slate that cannot be
/// applied.
pub fn apply_slate_js(
    slate_json: JsValue,
    contests_json: JsValue,
    current_json: JsValue,
) -> Result<JsValue, JsValue> {
    let slate: Slate = serde_wasm_bindgen::from_value(slate_json)
        .map_err(|err| format!("Error parsing slate: {}", err))
        .into_json()?;
    let contests: Vec<Contest> = serde_wasm_bindgen::from_value(contests_json)
        .map_err(|err| format!("Error parsing contests: {}", err))
        .into_json()?;
    let current: Vec<DecodedVoteContest> =
        serde_wasm_bindgen::from_value(current_json)
            .map_err(|err| format!("Error parsing ballot selection: {}", err))
            .into_json()?;
    let serializer = Serializer::json_compatible();

    match apply_slate(&slate, &contests, &current) {
        Ok(choices) => choices
            .serialize(&serializer)
            .map_err(|err| {
                format!("Error serializing slate choices: {:?}", err)
            })
            .into_json(),
        Err(problems) => {
            Err(problems.serialize(&serializer).map_err(|err| {
                JsValue::from_str(&format!(
                    "Error serializing slate problems: {:?}",
                    err
                ))
            })?)
        }
    }
}

const SLATES_PROBLEM_PATH: &str = "sequent.slates";

#[wasm_bindgen]
/// Checks a slate configuration against the contests and candidates of its
/// election, given as JSON arrays of rows. Returns the list of problems,
/// empty when the configuration can be published.
pub fn check_election_slates_js(
    annotation: &str,
    default_language: &str,
    contests_json: &str,
    candidates_json: &str,
) -> Result<JsValue, JsValue> {
    let contests: Vec<hasura::Contest> = serde_json::from_str(contests_json)
        .map_err(|err| format!("Error parsing contests: {}", err))
        .into_json()?;
    let candidates: Vec<hasura::Candidate> =
        serde_json::from_str(candidates_json)
            .map_err(|err| format!("Error parsing candidates: {}", err))
            .into_json()?;

    check_annotation(
        annotation,
        default_language,
        &contests,
        &candidates,
        SLATES_PROBLEM_PATH,
    )
    .serialize(&Serializer::json_compatible())
    .map_err(|err| format!("Error serializing slate problems: {:?}", err))
    .into_json()
}

#[wasm_bindgen]
/// Returns the slate configuration in the form it is stored and published.
/// Throws the list of problems of a configuration that cannot be read.
pub fn canonicalize_slates_js(annotation: &str) -> Result<String, JsValue> {
    canonicalize(annotation, SLATES_PROBLEM_PATH).map_err(|problems| {
        problems
            .serialize(&Serializer::json_compatible())
            .unwrap_or_else(|err| {
                JsValue::from_str(&format!(
                    "Error serializing slate problems: {:?}",
                    err
                ))
            })
    })
}

/// Run the canonical four-step check with independently published trusted keys.
#[wasm_bindgen]
pub fn verify_ballot_log_proof_js(
    trusted: JsValue,
    proof: JsValue,
) -> Result<JsValue, JsValue> {
    let trusted: crate::ballot_privacy::BallotPrivacyTrust =
        serde_wasm_bindgen::from_value(trusted)
            .map_err(|_| "Invalid trusted ballot-log context".to_string())
            .into_json()?;
    let proof: crate::ballot_privacy::BallotPrivacyProof =
        serde_wasm_bindgen::from_value(proof)
            .map_err(|_| "Invalid ballot-log proof".to_string())
            .into_json()?;
    serde_wasm_bindgen::to_value(
        &crate::ballot_privacy::verify_ballot_log_proof(&trusted, &proof),
    )
    .map_err(|_| "Cannot serialize ballot-log verification".to_string())
    .into_json()
}

// ---------------------------------------------------------------------------
// v43: audit seed (one seed derives every ciphertext's randomness) and the
// second-device opening of an audited ballot's public part.
// ---------------------------------------------------------------------------

fn parse_seed_js(seed: JsValue) -> Result<[u8; 32], JsValue> {
    let seed: String = serde_wasm_bindgen::from_value(seed)
        .map_err(|err| format!("Error deserializing the seed: {err}"))
        .into_json()?;
    hex::decode(seed.trim())
        .map_err(|err| format!("The seed is not hex: {err}"))
        .and_then(|bytes| {
            <[u8; 32]>::try_from(bytes)
                .map_err(|_| "A seed has 32 bytes".to_string())
        })
        .into_json()
}

/// A JSON value given either as text or as an object.
fn parse_json_js(value: JsValue, what: &str) -> Result<Value, JsValue> {
    let value: Value = serde_wasm_bindgen::from_value(value)
        .map_err(|err| format!("Error parsing {what}: {err}"))
        .into_json()?;
    match value {
        Value::String(text) => serde_json::from_str(&text)
            .map_err(|err| format!("Error parsing {what}: {err}"))
            .into_json(),
        value => Ok(value),
    }
}

fn to_json_js<T: Serialize>(value: &T, what: &str) -> Result<JsValue, JsValue> {
    let serializer = Serializer::json_compatible();
    value
        .serialize(&serializer)
        .map_err(|err| format!("Error converting {what} to json {err:?}"))
        .into_json()
}

/// What opening an audited ballot with its seed gives: the ballot's hash, the
/// auditable ballot rebuilt from the seed and the decoded choices.
#[derive(Serialize)]
struct OpenedBallot<A: Serialize> {
    ballot_hash: String,
    auditable_ballot: A,
    decoded_contests: Vec<DecodedVoteContest>,
}

// As encrypt_decoded_contest_js; the ciphertext at index i (contest order of
// the hashable ballot) takes the randomness the 32-byte hex seed derives for i
#[allow(clippy::all)]
#[wasm_bindgen]
pub fn encrypt_decoded_contest_with_seed_js(
    decoded_contests_json: JsValue,
    election_json: JsValue,
    seed_hex: JsValue,
) -> Result<JsValue, JsValue> {
    let decoded_contests: Vec<DecodedVoteContest> = deserialize_value(
        parse_json_js(decoded_contests_json, "decoded contests")?,
    )
    .map_err(|err| format!("Error parsing decoded contests: {}", err))
    .into_json()?;
    let election: BallotStyle =
        deserialize_value(parse_json_js(election_json, "election")?)
            .map_err(|err| format!("Error parsing election: {}", err))
            .into_json()?;
    let seed = parse_seed_js(seed_hex)?;
    let auditable_ballot = encrypt_decoded_contest_with_seed(
        &RistrettoCtx,
        &decoded_contests,
        &election,
        Some(&seed),
    )
    .map_err(|err| format!("Error encrypting decoded contests {:?}", err))
    .into_json()?;
    to_json_js(&auditable_ballot, "auditable ballot")
}

// As encrypt_decoded_multi_contest_js; the ballot's one ciphertext takes the
// randomness the seed derives for index 0
#[allow(clippy::all)]
#[wasm_bindgen]
pub fn encrypt_decoded_multi_contest_with_seed_js(
    decoded_multi_contests_json: JsValue,
    election_json: JsValue,
    seed_hex: JsValue,
) -> Result<JsValue, JsValue> {
    let decoded_contests: Vec<DecodedVoteContest> = deserialize_value(
        parse_json_js(decoded_multi_contests_json, "decoded contests")?,
    )
    .map_err(|err| format!("Error parsing decoded contests: {}", err))
    .into_json()?;
    let election: BallotStyle =
        deserialize_value(parse_json_js(election_json, "election")?)
            .map_err(|err| format!("Error parsing election: {}", err))
            .into_json()?;
    let seed = parse_seed_js(seed_hex)?;
    let auditable_ballot = encrypt_decoded_multi_contest_with_seed(
        &RistrettoCtx,
        &decoded_contests,
        &election,
        Some(&seed),
    )
    .map_err(|err| format!("Error encrypting decoded contests {:?}", err))
    .into_json()?;
    to_json_js(&auditable_ballot, "auditable multi ballot")
}

fn hashable_ballot_js(value: JsValue) -> Result<HashableBallot, JsValue> {
    let signed: SignedHashableBallot =
        deserialize_value(parse_json_js(value, "hashable ballot")?)
            .map_err(|err| format!("Error parsing hashable ballot: {err}"))
            .into_json()?;
    HashableBallot::try_from(&signed)
        .map_err(|err| format!("Error reading hashable ballot: {err:?}"))
        .into_json()
}

fn hashable_multi_ballot_js(
    value: JsValue,
) -> Result<HashableMultiBallot, JsValue> {
    let signed: SignedHashableMultiBallot =
        deserialize_value(parse_json_js(value, "hashable multi ballot")?)
            .map_err(|err| {
                format!("Error parsing hashable multi ballot: {err}")
            })
            .into_json()?;
    HashableMultiBallot::try_from(&signed)
        .map_err(|err| format!("Error reading hashable multi ballot: {err:?}"))
        .into_json()
}

// Opens an audited single-contest ballot's public part (the hashable ballot as
// signed, signature removed, text or object) with the ballot style and the
// audit seed, with no secret key. Returns { ballot_hash, auditable_ballot,
// decoded_contests }; error when the seed doesn't open every ciphertext
#[allow(clippy::all)]
#[wasm_bindgen]
pub fn open_hashable_ballot_with_seed_js(
    hashable_ballot_json: JsValue,
    ballot_style_json: JsValue,
    seed_hex: JsValue,
) -> Result<JsValue, JsValue> {
    let hashable = hashable_ballot_js(hashable_ballot_json)?;
    let style: BallotStyle =
        deserialize_value(parse_json_js(ballot_style_json, "ballot style")?)
            .map_err(|err| format!("Error parsing ballot style: {err}"))
            .into_json()?;
    let seed = parse_seed_js(seed_hex)?;
    let opened = open_hashable_ballot_with_seed(&hashable, &style, &seed)
        .map_err(|err| format!("The seed does not open this ballot: {err:?}"))
        .into_json()?;
    let decoded_contests = map_to_decoded_contest(&opened).into_json()?;
    to_json_js(
        &OpenedBallot {
            ballot_hash: opened.ballot_hash.clone(),
            auditable_ballot: opened,
            decoded_contests,
        },
        "opened ballot",
    )
}

// As open_hashable_ballot_with_seed_js, for a multi-contest ballot
#[allow(clippy::all)]
#[wasm_bindgen]
pub fn open_hashable_multi_ballot_with_seed_js(
    hashable_ballot_json: JsValue,
    ballot_style_json: JsValue,
    seed_hex: JsValue,
) -> Result<JsValue, JsValue> {
    let hashable = hashable_multi_ballot_js(hashable_ballot_json)?;
    let style: BallotStyle =
        deserialize_value(parse_json_js(ballot_style_json, "ballot style")?)
            .map_err(|err| format!("Error parsing ballot style: {err}"))
            .into_json()?;
    let seed = parse_seed_js(seed_hex)?;
    let opened = open_hashable_multi_ballot_with_seed(&hashable, &style, &seed)
        .map_err(|err| format!("The seed does not open this ballot: {err:?}"))
        .into_json()?;
    let decoded_contests = map_to_decoded_multi_contest(&opened).into_json()?;
    to_json_js(
        &OpenedBallot {
            ballot_hash: opened.ballot_hash.clone(),
            auditable_ballot: opened,
            decoded_contests,
        },
        "opened multi ballot",
    )
}

// The hash (hex) of a single-contest hashable ballot, given as signed (the
// signature may be absent), as text or object
#[wasm_bindgen]
pub fn hash_hashable_ballot_js(
    hashable_ballot_json: JsValue,
) -> Result<JsValue, JsValue> {
    let hashable = hashable_ballot_js(hashable_ballot_json)?;
    let hash = hash_ballot(&hashable)
        .map_err(|err| format!("Error hashing ballot: {err:?}"))
        .into_json()?;
    to_json_js(&hash, "ballot hash")
}

// As hash_hashable_ballot_js, for a multi-contest ballot
#[wasm_bindgen]
pub fn hash_hashable_multi_ballot_js(
    hashable_ballot_json: JsValue,
) -> Result<JsValue, JsValue> {
    let hashable = hashable_multi_ballot_js(hashable_ballot_json)?;
    let hash = hash_multi_ballot(&hashable)
        .map_err(|err| format!("Error hashing ballot: {err:?}"))
        .into_json()?;
    to_json_js(&hash, "ballot hash")
}

// c of Tracking ID v3 (hex), suite 1: from the event and election ids, the
// ballot hash (hex), the voter's base64 key (or null), head0's size (decimal
// string) and root (hex). The portal uses @vitrine/verify; this is for tests
// and the ballot verifier
#[wasm_bindgen]
pub fn commit_v3_js(
    election_event_id: JsValue,
    election_id: JsValue,
    ballot_hash: JsValue,
    voter_signing_pk: JsValue,
    head_size: JsValue,
    head_root: JsValue,
) -> Result<JsValue, JsValue> {
    let text = |value: JsValue, what: &str| -> Result<String, JsValue> {
        serde_wasm_bindgen::from_value(value)
            .map_err(|err| format!("Error deserializing {what}: {err}"))
            .into_json()
    };
    let event = text(election_event_id, "election_event_id")?;
    let election = text(election_id, "election_id")?;
    let hash = text(ballot_hash, "ballot_hash")?;
    let voter: Option<String> = serde_wasm_bindgen::from_value(voter_signing_pk)
        .map_err(|err| format!("Error deserializing voter key: {err}"))
        .into_json()?;
    let size: u64 = text(head_size, "head_size")?
        .parse()
        .map_err(|err| format!("head_size: {err}"))
        .into_json()?;
    let root: [u8; 32] = hex::decode(text(head_root, "head_root")?)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| "head_root has 32 hex bytes".to_string())
        .into_json()?;
    let digest = crate::vrf::suite1_digest(&hash)
        .map_err(|err| err.to_string())
        .into_json()?;
    let voter_key =
        crate::ballot_receipt::voter_key_der(voter.as_deref())
            .map_err(|err| err.to_string())
            .into_json()?;
    let c = crate::vrf::commit_v3(&crate::vrf::CommitInput {
        event_id: &event,
        election_id: &election,
        suite: crate::vrf::SUITE_1,
        digest: &digest,
        voter_key: &voter_key,
        head_size: size,
        head_root: &root,
    })
    .map_err(|err| err.to_string())
    .into_json()?;
    to_json_js(&hex::encode(c), "commit")
}
