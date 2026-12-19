// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Robot battery runner: deserialises JSON, calls sequent-core and writes
//! one JSON document to `--out FILE`. Stdout and stderr are diagnostics only.
//! Build: cargo build --locked -p sequent-core --features default_features --example battery_rules
//!
//! `publish DOCUMENT` builds every ballot style of an election event import
//! document with `create_ballot_style`, as windmill does on publication.
//! `interpret STYLE SELECTION` takes a ballot style and the voter's
//! `DecodedVoteContest` list, re-encodes each contest as the voting portal
//! does, evaluates the voting screen rules and encrypts the ballot.
//! `apply-slate STYLE SLATE SELECTION` chooses a slate on a selection.
//! `decode STYLES BALLOTS` takes the published ballot styles and many voters'
//! ballots, each `{"area_id", "selection"}`, and returns for each ballot what
//! `interpret` returns for the voting screen and the decoded contests, without
//! encrypting: the generated elections of the battery count many ballots.

use anyhow::{anyhow, bail, Context, Result};
use sequent_core::ballot::{
    BallotStyle, ContestEncryptionPolicy, StringifiedPeriodDates,
};
use sequent_core::ballot_codec::BigUIntCodec;
use sequent_core::ballot_style::create_ballot_style;
use sequent_core::encrypt::{
    default_public_key_ristretto, encrypt_decoded_contest,
    encrypt_decoded_multi_contest,
};
use sequent_core::plaintext::DecodedVoteContest;
use sequent_core::slates::ballot_style_slates;
use sequent_core::slates::selection::apply_slate;
use sequent_core::types::hasura::core::{
    Area, Candidate, Contest, Election, ElectionEvent,
};
use sequent_core::util::voting_screen::{
    check_voting_error_dialog_util, check_voting_not_allowed_next_util,
};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use strand::backend::ristretto::RistrettoCtx;

fn read(path: &str) -> Result<Value> {
    let text = std::fs::read_to_string(Path::new(path))
        .with_context(|| format!("reading {path}"))?;
    serde_json::from_str(&text).with_context(|| format!("parsing {path}"))
}

fn records<T: serde::de::DeserializeOwned>(
    document: &Value,
    key: &str,
) -> Result<Vec<T>> {
    let items = document.get(key).cloned().unwrap_or(Value::Array(vec![]));
    serde_json::from_value(items)
        .with_context(|| format!("reading `{key}` records"))
}

fn error_chain(error: &anyhow::Error) -> String {
    error
        .chain()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(": ")
}

fn publish(document: &Value) -> Result<Value> {
    if std::env::var("DEMO_PUBLIC_KEY").is_err() {
        std::env::set_var("DEMO_PUBLIC_KEY", default_public_key_ristretto().0);
    }
    let event: ElectionEvent = serde_json::from_value(
        document
            .get("election_event")
            .cloned()
            .ok_or_else(|| anyhow!("no election_event"))?,
    )
    .context("reading the election event")?;
    let elections: Vec<Election> = records(document, "elections")?;
    let contests: Vec<Contest> = records(document, "contests")?;
    let candidates: Vec<Candidate> = records(document, "candidates")?;
    let areas: Vec<Area> = records(document, "areas")?;
    let area_contests: Vec<Value> = records(document, "area_contests")?;

    let mut styles = vec![];
    for election in &elections {
        let election_contests: Vec<Contest> = contests
            .iter()
            .filter(|c| c.election_id == election.id)
            .cloned()
            .collect();
        for area in &areas {
            let in_area: BTreeSet<&str> = area_contests
                .iter()
                .filter(|link| {
                    link["area_id"].as_str() == Some(area.id.as_str())
                })
                .filter_map(|link| link["contest_id"].as_str())
                .collect();
            let area_election_contests: Vec<Contest> = election_contests
                .iter()
                .filter(|c| in_area.contains(c.id.as_str()))
                .cloned()
                .collect();
            if area_election_contests.is_empty() {
                continue;
            }
            let style = create_ballot_style(
                format!("{}-{}", election.id, area.id),
                area.clone(),
                event.clone(),
                election.clone(),
                area_election_contests,
                &election_contests,
                candidates.clone(),
                StringifiedPeriodDates::default(),
                None,
            );
            match style {
                Ok(style) => styles.push(serde_json::to_value(style)?),
                Err(error) => {
                    return Ok(json!({ "refused": error_chain(&error) }))
                }
            }
        }
    }
    Ok(json!({ "styles": styles }))
}

fn messages(
    errors: &[sequent_core::plaintext::InvalidPlaintextError],
) -> Vec<String> {
    errors
        .iter()
        .filter_map(|error| error.message.clone())
        .collect()
}

fn interpret(
    style: &BallotStyle,
    selection: &[DecodedVoteContest],
) -> Result<Value> {
    let mut results = vec![];
    let mut decoded_by_contest = HashMap::new();
    for plaintext in selection {
        let contest = style
            .contests
            .iter()
            .find(|contest| contest.id == plaintext.contest_id)
            .ok_or_else(|| {
                anyhow!(
                    "contest {} is not on the ballot style",
                    plaintext.contest_id
                )
            })?;
        if contest.is_acclaimed() {
            decoded_by_contest.insert(contest.id.clone(), plaintext.clone());
            results
                .push(json!({ "contest_id": contest.id, "acclaimed": true }));
            continue;
        }
        let decoded =
            contest.encode_plaintext_contest_bigint(plaintext).and_then(
                |bigint| contest.decode_plaintext_contest_bigint(&bigint),
            );
        match decoded {
            Ok(decoded) => {
                results.push(json!({
                    "contest_id": contest.id,
                    "encoded": true,
                    "errors": messages(&decoded.invalid_errors),
                    "alerts": messages(&decoded.invalid_alerts),
                    "invalid": decoded.is_invalid(),
                    "blank": decoded.is_blank(),
                    "explicit_invalid": decoded.is_explicit_invalid,
                    "choices": decoded.choices,
                }));
                decoded_by_contest.insert(contest.id.clone(), decoded);
            }
            Err(error) => results.push(json!({
                "contest_id": contest.id,
                "encoded": false,
                "encoding_error": error,
            })),
        }
    }
    let ctx = RistrettoCtx;
    let multi =
        style
            .election_event_presentation
            .as_ref()
            .and_then(|presentation| {
                presentation.contest_encryption_policy.clone()
            })
            == Some(ContestEncryptionPolicy::MULTIPLE_CONTESTS);
    let encryption = if multi {
        encrypt_decoded_multi_contest(&ctx, &selection.to_vec(), style)
            .map(|_| ())
    } else {
        encrypt_decoded_contest(&ctx, &selection.to_vec(), style).map(|_| ())
    };
    let complete = decoded_by_contest.len() == style.contests.len();
    Ok(json!({
        "contests": results,
        "blocks_next": complete
            && check_voting_not_allowed_next_util(style.contests.clone(), decoded_by_contest.clone()),
        "warns_at_next": complete
            && check_voting_error_dialog_util(style.contests.clone(), decoded_by_contest),
        "encryption": match encryption {
            Ok(()) => json!({ "accepted": true }),
            Err(error) => json!({ "accepted": false, "error": format!("{error:?}") }),
        },
    }))
}

fn choose_slate(
    style: &BallotStyle,
    slate_id: &str,
    selection: &[DecodedVoteContest],
) -> Result<Value> {
    let config = match ballot_style_slates(style) {
        Ok(Some(config)) => config,
        Ok(None) => {
            return Ok(
                json!({ "problems": ["the ballot style has no slates"] }),
            )
        }
        Err(problems) => return Ok(json!({ "problems": problems })),
    };
    let slate = config
        .slates
        .iter()
        .find(|slate| slate.id == slate_id)
        .ok_or_else(|| anyhow!("no slate {slate_id}"))?;
    Ok(match apply_slate(slate, &style.contests, selection) {
        Ok(choices) => json!({
            "config": config,
            "selection": choices.selection,
            "changes": choices.changes,
            "removes_choices": choices.removes_choices(),
        }),
        Err(problems) => json!({ "problems": problems }),
    })
}

#[derive(serde::Deserialize)]
struct AreaBallot {
    area_id: String,
    selection: Vec<DecodedVoteContest>,
}

fn decode(styles: &[BallotStyle], ballots: &[AreaBallot]) -> Result<Value> {
    let by_area: HashMap<&str, &BallotStyle> = styles
        .iter()
        .map(|style| (style.area_id.as_str(), style))
        .collect();
    let mut results = vec![];
    for ballot in ballots {
        let style = by_area.get(ballot.area_id.as_str()).ok_or_else(|| {
            anyhow!("no ballot style for area {}", ballot.area_id)
        })?;
        let mut contests = vec![];
        let mut decoded_by_contest = HashMap::new();
        for plaintext in &ballot.selection {
            let contest = style
                .contests
                .iter()
                .find(|contest| contest.id == plaintext.contest_id)
                .ok_or_else(|| {
                    anyhow!(
                        "contest {} is not on the ballot style",
                        plaintext.contest_id
                    )
                })?;
            // The plaintext integer is what windmill writes to velvet's
            // ballots.csv after decryption; the core lane hands it to
            // velvet's own decode stage.
            let decoded = contest
                .encode_plaintext_contest_bigint(plaintext)
                .and_then(|bigint| {
                    contest
                        .decode_plaintext_contest_bigint(&bigint)
                        .map(|decoded| (bigint, decoded))
                });
            match decoded {
                Ok((bigint, decoded)) => {
                    contests.push(json!({
                        "contest_id": contest.id,
                        "encoded": true,
                        "plaintext": bigint.to_str_radix(10),
                        "decoded": decoded,
                    }));
                    decoded_by_contest.insert(contest.id.clone(), decoded);
                }
                Err(error) => contests.push(json!({
                    "contest_id": contest.id,
                    "encoded": false,
                    "encoding_error": error,
                })),
            }
        }
        let complete = decoded_by_contest.len() == style.contests.len();
        results.push(json!({
            "contests": contests,
            "blocks_next": !complete
                || check_voting_not_allowed_next_util(style.contests.clone(), decoded_by_contest),
        }));
    }
    Ok(json!({ "ballots": results }))
}

fn run(args: &[String]) -> Result<Value> {
    let style = |path: &str| -> Result<BallotStyle> {
        serde_json::from_value(read(path)?).context("reading the ballot style")
    };
    let selection = |path: &str| -> Result<Vec<DecodedVoteContest>> {
        serde_json::from_value(read(path)?).context("reading the selection")
    };
    match args {
        [command, document] if command == "publish" => publish(&read(document)?),
        [command, style_path, selection_path] if command == "interpret" => {
            interpret(&style(style_path)?, &selection(selection_path)?)
        }
        [command, style_path, slate, selection_path] if command == "apply-slate" => {
            choose_slate(&style(style_path)?, slate, &selection(selection_path)?)
        }
        [command, styles_path, ballots_path] if command == "decode" => {
            let styles: Vec<BallotStyle> =
                serde_json::from_value(read(styles_path)?)
                    .context("reading the ballot styles")?;
            let ballots: Vec<AreaBallot> =
                serde_json::from_value(read(ballots_path)?)
                    .context("reading the ballots")?;
            decode(&styles, &ballots)
        }
        _ => bail!(
            "usage: battery_rules --out FILE publish DOCUMENT | interpret STYLE SELECTION | apply-slate STYLE SLATE SELECTION | decode STYLES BALLOTS"
        ),
    }
}

fn write_result(out: &str, document: &Value) -> bool {
    match std::fs::write(out, document.to_string()) {
        Ok(()) => true,
        Err(error) => {
            eprintln!("cannot write {out}: {error}");
            false
        }
    }
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let Some(position) = args.iter().position(|arg| arg == "--out") else {
        eprintln!("usage: battery_rules --out FILE COMMAND ...");
        std::process::exit(2);
    };
    if position + 1 >= args.len() {
        eprintln!("--out needs a file");
        std::process::exit(2);
    }
    let out = args.remove(position + 1);
    args.remove(position);
    let (document, success) = match run(&args) {
        Ok(result) => (json!({ "ok": true, "result": result }), true),
        Err(error) => {
            let message = error_chain(&error);
            eprintln!("{message}");
            (json!({ "ok": false, "error": message }), false)
        }
    };
    if !(write_result(&out, &document) && success) {
        std::process::exit(1);
    }
}
