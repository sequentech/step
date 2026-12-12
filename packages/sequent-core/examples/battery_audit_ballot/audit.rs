// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Commands of the ballot audit example. Each one deserialises its request,
//! calls `sequent-core` and the platform's cryptography (`vsc`, imported as
//! `cryptography`; `voting-crypto`) and serialises what they return.
//!
//! Ballots are Naor-Yung ciphertexts under the wbraid ballot encryption
//! context, as `sequent_core::encrypt` writes them. `decrypt` opens them with
//! an ElGamal private key, independently of the voter's audit opening.

use anyhow::{anyhow, bail, Context as _, Result};
use base64::engine::general_purpose::STANDARD_NO_PAD;
use base64::Engine as _;
use cryptography::context::{Context, RistrettoCtx};
use cryptography::cryptosystem::elgamal;
use cryptography::groups::Ristretto255Group;
use cryptography::utils::serialization::{Deserializable, Serializable};
use sequent_core::ballot::{
    AuditableBallot, AuditableBallotContest, BallotStyle,
    ContestEncryptionPolicy, HashableBallot, ReplicationChoice,
    SignedHashableBallot, StringifiedPeriodDates,
};
use sequent_core::ballot_codec::multi_ballot::test_multi_contest_reencoding;
use sequent_core::ballot_style::create_ballot_style;
use sequent_core::encrypt::{
    encode_to_plaintext_decoded_multi_contest, encrypt_decoded_contest,
    encrypt_decoded_multi_contest, hash_ballot, hash_multi_ballot,
    verify_auditable_ballot_ciphertexts,
    verify_auditable_multi_ballot_ciphertext,
};
use sequent_core::error::BallotError;
use sequent_core::multi_ballot::{
    AuditableMultiBallot, AuditableMultiBallotContests, HashableMultiBallot,
};
use sequent_core::plaintext::{
    map_to_decoded_contest, map_to_decoded_multi_contest, DecodedVoteContest,
};
use sequent_core::types::hasura::core as hasura;
use sequent_core::util::voting_screen::{
    check_voting_error_dialog_util, check_voting_not_allowed_next_util,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::Read;

type Scalar = <RistrettoCtx as Context>::Scalar;

const SINGLE_CONTEST: &str = "single-contest";
const MULTIPLE_CONTESTS: &str = "multiple-contests";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    SingleContest,
    MultipleContests,
}

impl Layout {
    fn name(self) -> &'static str {
        match self {
            Layout::SingleContest => SINGLE_CONTEST,
            Layout::MultipleContests => MULTIPLE_CONTESTS,
        }
    }

    fn parse(value: &str) -> Result<Self> {
        match value {
            SINGLE_CONTEST => Ok(Layout::SingleContest),
            MULTIPLE_CONTESTS => Ok(Layout::MultipleContests),
            other => bail!("Unknown layout {other:?}"),
        }
    }

    /// The portal's rule (`VotingScreen.tsx`) and `step-cli load encrypt`'s.
    fn of_style(style: &BallotStyle) -> Self {
        let policy = style.election_event_presentation.as_ref().and_then(
            |presentation| presentation.contest_encryption_policy.clone(),
        );
        if policy == Some(ContestEncryptionPolicy::MULTIPLE_CONTESTS) {
            Layout::MultipleContests
        } else {
            Layout::SingleContest
        }
    }

    fn requested(requested: Option<&str>, style: &BallotStyle) -> Result<Self> {
        requested.map_or(Ok(Layout::of_style(style)), Layout::parse)
    }

    /// A downloaded single-contest ballot lists its contests; a packed one
    /// holds them in one string.
    fn of_file(ballot: &Value) -> Result<Self> {
        match ballot.get("contests") {
            Some(Value::Array(_)) => Ok(Layout::SingleContest),
            Some(Value::String(_)) => Ok(Layout::MultipleContests),
            _ => bail!("The auditable ballot has no contests"),
        }
    }
}

enum Ballot {
    Single(AuditableBallot),
    Multi(AuditableMultiBallot),
}

impl Ballot {
    fn parse(value: &Value) -> Result<Self> {
        Ok(match Layout::of_file(value)? {
            Layout::SingleContest => {
                Ballot::Single(serde_json::from_value(value.clone())?)
            }
            Layout::MultipleContests => {
                Ballot::Multi(serde_json::from_value(value.clone())?)
            }
        })
    }

    fn layout(&self) -> Layout {
        match self {
            Ballot::Single(_) => Layout::SingleContest,
            Ballot::Multi(_) => Layout::MultipleContests,
        }
    }

    fn config(&self) -> &BallotStyle {
        match self {
            Ballot::Single(ballot) => &ballot.config,
            Ballot::Multi(ballot) => &ballot.config,
        }
    }

    fn file_hash(&self) -> &str {
        match self {
            Ballot::Single(ballot) => &ballot.ballot_hash,
            Ballot::Multi(ballot) => &ballot.ballot_hash,
        }
    }

    fn to_json(&self) -> Result<Value> {
        Ok(match self {
            Ballot::Single(ballot) => serde_json::to_value(ballot)?,
            Ballot::Multi(ballot) => serde_json::to_value(ballot)?,
        })
    }

    fn hash(&self) -> Result<String, BallotError> {
        match self {
            Ballot::Single(ballot) => {
                let signed = SignedHashableBallot::try_from(ballot)?;
                hash_ballot(&HashableBallot::try_from(&signed)?)
            }
            Ballot::Multi(ballot) => {
                hash_multi_ballot(&HashableMultiBallot::try_from(ballot)?)
            }
        }
    }

    fn verify(&self) -> Result<(), BallotError> {
        match self {
            Ballot::Single(ballot) => {
                verify_auditable_ballot_ciphertexts(&RistrettoCtx, ballot)
            }
            Ballot::Multi(ballot) => {
                verify_auditable_multi_ballot_ciphertext(&RistrettoCtx, ballot)
            }
        }
    }

    fn decode(&self) -> Result<Vec<DecodedVoteContest>, String> {
        match self {
            Ballot::Single(ballot) => map_to_decoded_contest(ballot),
            Ballot::Multi(ballot) => map_to_decoded_multi_contest(ballot),
        }
    }

    /// Applies `change` to every revealed choice, then stores the result.
    fn map_choices(
        &mut self,
        mut change: impl FnMut(&mut ReplicationChoice) -> Result<()>,
    ) -> Result<()> {
        match self {
            Ballot::Single(ballot) => {
                let mut contests: Vec<AuditableBallotContest> =
                    ballot.deserialize_contests()?;
                for contest in contests.iter_mut() {
                    change(&mut contest.choice)?;
                }
                ballot.contests =
                    AuditableBallot::serialize_contests(&contests)?;
            }
            Ballot::Multi(ballot) => {
                let mut contests: AuditableMultiBallotContests =
                    ballot.deserialize_contests()?;
                change(&mut contests.choice)?;
                ballot.contests =
                    AuditableMultiBallot::serialize_contests(&contests)?;
            }
        }
        Ok(())
    }
}

/// What a decoded contest means, in the terms an election manager uses.
fn describe(contest: &DecodedVoteContest) -> Value {
    let mut selected: Vec<&str> = contest
        .choices
        .iter()
        .filter(|choice| choice.selected >= 0)
        .map(|choice| choice.id.as_str())
        .collect();
    selected.sort_unstable();
    let ranks: BTreeMap<&str, i64> = contest
        .choices
        .iter()
        .filter(|choice| choice.selected >= 0)
        .map(|choice| (choice.id.as_str(), choice.selected))
        .collect();
    let write_ins: BTreeMap<&str, &str> = contest
        .choices
        .iter()
        .filter_map(|choice| {
            choice
                .write_in_text
                .as_deref()
                .filter(|text| !text.is_empty())
                .map(|text| (choice.id.as_str(), text))
        })
        .collect();
    let messages =
        |errors: &[sequent_core::plaintext::InvalidPlaintextError]| {
            errors
                .iter()
                .map(|error| error.message.clone().unwrap_or_default())
                .collect::<Vec<String>>()
        };
    json!({
        "contest_id": contest.contest_id,
        "selected_candidate_ids": selected,
        "ranks": ranks,
        "write_ins": write_ins,
        "is_explicit_invalid": contest.is_explicit_invalid,
        "is_decline_to_vote": contest.is_decline_to_vote,
        "is_blank_ballot": contest.is_blank_ballot,
        "invalid_errors": messages(&contest.invalid_errors),
        "invalid_alerts": messages(&contest.invalid_alerts),
    })
}

fn describe_all(contests: &[DecodedVoteContest]) -> Value {
    Value::Array(contests.iter().map(describe).collect())
}

fn field<T: for<'de> Deserialize<'de>>(
    request: &Value,
    name: &str,
) -> Result<T> {
    let value = request
        .get(name)
        .cloned()
        .ok_or_else(|| anyhow!("Missing field {name:?}"))?;
    serde_json::from_value(value).with_context(|| format!("Field {name:?}"))
}

fn optional<T: for<'de> Deserialize<'de>>(
    request: &Value,
    name: &str,
) -> Result<Option<T>> {
    match request.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => field(request, name).map(Some),
    }
}

fn verify(request: &Value) -> Result<Value> {
    let ballot = Ballot::parse(&field::<Value>(request, "auditable_ballot")?)?;
    let published: Option<BallotStyle> = optional(request, "ballot_style")?;
    let expected_id: Option<String> = optional(request, "expected_ballot_id")?;

    let (verified, verification_error) = match ballot.verify() {
        Ok(()) => (true, None),
        Err(error) => (false, Some(format!("{error:?}"))),
    };
    let ballot_id = ballot.hash().map_err(|error| anyhow!("{error:?}"))?;
    let (contests, decode_error) = match ballot.decode() {
        Ok(contests) => (describe_all(&contests), None),
        Err(error) => (Value::Array(vec![]), Some(error)),
    };
    Ok(json!({
        "layout": ballot.layout().name(),
        "ciphertext_verified": verified,
        "verification_error": verification_error,
        "ballot_id": ballot_id,
        "ballot_id_in_file": ballot.file_hash(),
        "ballot_id_matches_file": ballot_id == ballot.file_hash(),
        "ballot_id_matches_expected": expected_id.map(|id| id == ballot_id),
        "ballot_style_matches": published.map(|style| &style == ballot.config()),
        "contests": contests,
        "decode_error": decode_error,
    }))
}

fn encrypt(request: &Value) -> Result<Value> {
    let style: BallotStyle = field(request, "ballot_style")?;
    let selections: Vec<DecodedVoteContest> = field(request, "selections")?;
    let layout = Layout::requested(
        optional::<String>(request, "layout")?.as_deref(),
        &style,
    )?;
    let encrypted = match layout {
        Layout::SingleContest => {
            encrypt_decoded_contest(&RistrettoCtx, &selections, &style)
                .map(Ballot::Single)
        }
        Layout::MultipleContests => {
            encrypt_decoded_multi_contest(&RistrettoCtx, &selections, &style)
                .map(Ballot::Multi)
        }
    };
    Ok(match encrypted {
        Ok(ballot) => json!({
            "layout": layout.name(),
            "encrypted": true,
            "refusal": null,
            "ballot_id": ballot.file_hash(),
            "auditable_ballot": ballot.to_json()?,
        }),
        Err(error) => json!({
            "layout": layout.name(),
            "encrypted": false,
            "refusal": format!("{error:?}"),
        }),
    })
}

fn tamper(request: &Value) -> Result<Value> {
    let mut ballot =
        Ballot::parse(&field::<Value>(request, "auditable_ballot")?)?;
    let part: String = field(request, "part")?;
    let mut first = true;
    ballot.map_choices(|choice| {
        if !first {
            return Ok(());
        }
        first = false;
        match part.as_str() {
            "plaintext" => choice.plaintext[0] ^= 0x01,
            "randomness" => choice.randomness = RistrettoCtx::random_scalar(),
            // Valid group elements in the wrong places, so the file still
            // parses and only verification (`voting_crypto::ballot::
            // verify_opening`: the proof, then the components) can refuse it.
            "ciphertext" => {
                let ciphertext = &mut choice.ciphertext;
                std::mem::swap(&mut ciphertext.u_b, &mut ciphertext.v_b)
            }
            "second-ciphertext" => {
                let ciphertext = &mut choice.ciphertext;
                std::mem::swap(&mut ciphertext.u_a, &mut ciphertext.u_b)
            }
            "proof" => choice.ciphertext.proof.big_a.swap(0, 1),
            other => bail!("Unknown part {other:?}"),
        }
        Ok(())
    })?;
    Ok(json!({ "auditable_ballot": ballot.to_json()? }))
}

/// A fresh ElGamal key pair in the encodings the platform publishes: the
/// public key as `PublicKeyConfig.public_key` (unpadded standard base64 of the
/// canonical element, `encrypt::parse_public_key`), the private key as the
/// canonical scalar in the same base64.
fn keygen() -> Result<Value> {
    let pair = elgamal::KeyPair::<RistrettoCtx>::generate();
    Ok(json!({
        "public_key": STANDARD_NO_PAD.encode(pair.pkey.y.ser()),
        "private_key": STANDARD_NO_PAD.encode(pair.skey.ser()),
    }))
}

/// Opens one Naor-Yung ciphertext with the private key: ElGamal decryption of
/// its `(u_b, v_b)` pair, then the 30-byte payload decoding the ballot codec
/// uses (`voting_crypto::ballot::encrypt_payload_with_randomness`).
fn open(choice: &ReplicationChoice, private_key: &Scalar) -> Result<[u8; 30]> {
    let [element] = elgamal::decrypt::<RistrettoCtx, 1>(
        &choice.ciphertext.u_b,
        &choice.ciphertext.v_b,
        private_key,
    );
    Ristretto255Group::decode_30_bytes(&element)
        .map_err(|error| anyhow!("decoding the decrypted payload: {error}"))
}

fn decrypt(request: &Value) -> Result<Value> {
    let mut ballot =
        Ballot::parse(&field::<Value>(request, "auditable_ballot")?)?;
    let encoded: String = field(request, "private_key")?;
    let bytes = STANDARD_NO_PAD
        .decode(encoded.trim_end_matches('='))
        .context("The private key is not base64")?;
    let private_key = Scalar::deser(&bytes)
        .map_err(|error| anyhow!("The private key is not a scalar: {error}"))?;
    let mut plaintexts_match = true;
    ballot.map_choices(|choice| {
        let decrypted = open(choice, &private_key)?;
        plaintexts_match &= decrypted == choice.plaintext;
        choice.plaintext = decrypted;
        Ok(())
    })?;
    let (contests, decode_error) = match ballot.decode() {
        Ok(contests) => (describe_all(&contests), None),
        Err(error) => (Value::Array(vec![]), Some(error)),
    };
    Ok(json!({
        "layout": ballot.layout().name(),
        "plaintexts_match": plaintexts_match,
        "contests": contests,
        "decode_error": decode_error,
    }))
}

/// A ballot style under a supplied public key. The key is bound to the
/// trustees' encryption context by the election's `keys_ceremony_id` or, as
/// windmill sets it from the DKG board, by an optional `configuration_id`.
fn publish(request: &Value) -> Result<Value> {
    let contests: Vec<hasura::Contest> = field(request, "contests")?;
    let configuration_id: Option<String> =
        optional(request, "configuration_id")?;
    let style = create_ballot_style(
        field(request, "style_id")?,
        field(request, "area")?,
        field(request, "election_event")?,
        field(request, "election")?,
        contests.clone(),
        &contests,
        field(request, "candidates")?,
        StringifiedPeriodDates::default(),
        Some(field(request, "public_key")?),
        None,
    );
    Ok(match style {
        Ok(mut style) => {
            if let Some(key) = style.public_key.as_mut() {
                key.configuration_id = configuration_id;
            }
            json!({ "ballot_style": style, "refusal": null })
        }
        Err(error) => {
            json!({ "ballot_style": null, "refusal": format!("{error:#}") })
        }
    })
}

/// Single-contest selections go through the native path a ballot
/// takes (`encrypt_decoded_contest`, then `map_to_decoded_contest`) on a
/// disposable challenge. The portal re-encodes in the wasm binding instead
/// (`test_contest_reencoding_js`); that binding is not called here.
fn decode_single(
    selections: &Vec<DecodedVoteContest>,
    style: &BallotStyle,
) -> Result<Vec<DecodedVoteContest>, String> {
    let ballot = encrypt_decoded_contest(&RistrettoCtx, selections, style)
        .map_err(|error| format!("{error:?}"))?;
    map_to_decoded_contest(&ballot)
}

/// Whether the packed plaintexts of two inputs are equal. Only the
/// verdict leaves this function.
fn packed_plaintexts_equal(request: &Value) -> Result<Value> {
    let encode = |name: &str| -> Result<Result<[u8; 30], String>> {
        let input: Value = field(request, name)?;
        let style: BallotStyle = field(&input, "ballot_style")?;
        let selections: Vec<DecodedVoteContest> = field(&input, "selections")?;
        Ok(
            encode_to_plaintext_decoded_multi_contest(&selections, &style)
                .map(|(plaintext, _)| plaintext)
                .map_err(|error| format!("{error:?}")),
        )
    };
    Ok(match (encode("first")?, encode("second")?) {
        (Ok(first), Ok(second)) => {
            json!({ "equal": first == second, "refusal": null })
        }
        (Err(error), _) | (_, Err(error)) => {
            json!({ "equal": null, "refusal": error })
        }
    })
}

fn screen(request: &Value) -> Result<Value> {
    let style: BallotStyle = field(request, "ballot_style")?;
    let selections: Vec<DecodedVoteContest> = field(request, "selections")?;
    let layout = Layout::requested(
        optional::<String>(request, "layout")?.as_deref(),
        &style,
    )?;
    let reencoded = match layout {
        Layout::SingleContest => decode_single(&selections, &style),
        Layout::MultipleContests => {
            test_multi_contest_reencoding(&selections, &style)
        }
    };
    let decoded = match reencoded {
        Ok(decoded) => decoded,
        Err(error) => {
            return Ok(json!({
                "layout": layout.name(),
                "refusal": error,
                "next_refused": null,
                "warning_dialog": null,
                "contests": [],
            }))
        }
    };
    let by_contest: HashMap<String, DecodedVoteContest> = decoded
        .iter()
        .map(|contest| (contest.contest_id.clone(), contest.clone()))
        .collect();
    Ok(json!({
        "layout": layout.name(),
        "refusal": null,
        "next_refused": check_voting_not_allowed_next_util(style.contests.clone(), by_contest.clone()),
        "warning_dialog": check_voting_error_dialog_util(style.contests.clone(), by_contest),
        "contests": describe_all(&decoded),
    }))
}

/// Reproduce the legacy tracker of a synthetic unsigned ballot for the
/// compatibility tests. Only the tracker format changes, never the choices.
fn legacy_tracker(request: &Value) -> Result<Value> {
    let mut ballot: SignedHashableBallot = field(request, "ballot")?;
    if ballot.voter_signing_pk.is_some()
        || ballot.voter_ballot_signature.is_some()
        || ballot.voter_credential.is_some()
    {
        bail!("The legacy compatibility fixture needs an unsigned ballot");
    }
    ballot.version = sequent_core::ballot::LEGACY_TYPES_VERSION;
    let hashable = HashableBallot::try_from(&ballot)?;
    let tracker = hash_ballot(&hashable)?;
    Ok(json!({"ballot": ballot, "tracker": tracker}))
}

pub fn run(command: &str, request: &Value) -> Result<Value> {
    match command {
        "legacy_tracker" => legacy_tracker(request),
        "verify" => verify(request),
        "encrypt" => encrypt(request),
        "tamper" => tamper(request),
        "keygen" => keygen(),
        "decrypt" => decrypt(request),
        "publish" => publish(request),
        "screen" => screen(request),
        "packed_plaintexts_equal" => packed_plaintexts_equal(request),
        other => bail!("Unknown command {other:?}"),
    }
}

struct Arguments {
    command: String,
    input: Option<String>,
    out: String,
}

fn arguments() -> Result<Arguments> {
    let mut args = std::env::args().skip(1);
    let command = args.next().ok_or_else(|| anyhow!("Missing command"))?;
    let (mut input, mut out) = (None, None);
    while let Some(flag) = args.next() {
        let value =
            args.next().ok_or_else(|| anyhow!("{flag} needs a value"))?;
        match flag.as_str() {
            "--in" => input = Some(value),
            "--out" => out = Some(value),
            other => bail!("Unknown option {other:?}"),
        }
    }
    let out = out.ok_or_else(|| anyhow!("Missing --out <file>"))?;
    Ok(Arguments {
        command,
        input,
        out,
    })
}

fn request(input: Option<&str>) -> Result<Value> {
    let text = match input {
        Some(path) => std::fs::read_to_string(path)
            .with_context(|| format!("Reading {path}"))?,
        None => {
            let mut text = String::new();
            std::io::stdin().read_to_string(&mut text)?;
            text
        }
    };
    serde_json::from_str(&text).context("The request is not JSON")
}

pub fn main() {
    let arguments = match arguments() {
        Ok(arguments) => arguments,
        Err(error) => {
            eprintln!("{error:#}");
            std::process::exit(2);
        }
    };
    let response = request(arguments.input.as_deref())
        .and_then(|request| run(&arguments.command, &request));
    let (document, status) = match response {
        Ok(result) => (json!({ "ok": true, "result": result }), 0),
        Err(error) => {
            (json!({ "ok": false, "error": format!("{error:#}") }), 1)
        }
    };
    if let Err(error) = std::fs::write(&arguments.out, document.to_string()) {
        eprintln!("Writing {}: {error}", arguments.out);
        std::process::exit(2);
    }
    std::process::exit(status);
}
