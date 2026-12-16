// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Whether a bundle can be imported, and whether it should be.
//!
//! Pure: no database, no IO, no clock. That is what lets the same code answer in
//! a browser before an upload and on the server before a transaction, and it is
//! the constraint to keep in mind when adding a rule. Anything needing the
//! database — does this tenant exist, is this area name already taken — belongs
//! in windmill on top of this pass, not here.
//!
//! The rules come from two places: what the importer rejects, and what janitor
//! learned the hard way. The second kind matters most. A bundle can satisfy every
//! type in the schema and still be wrong in a way nobody notices until election
//! day — a contest on no ballot, rankings counted by plurality, an election
//! scoped to a permission label that no administrator holds. Those import
//! cleanly and fail silently, so they are checked here.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use strum::VariantNames;

use super::problem::{Code, Problem, Report};
use super::schema::ImportElectionEventSchema;
use crate::signing::{MAX_EXPIRES_MINUTES, MAX_SIGNATURES};
use crate::types::ceremonies::CountingAlgType;

/// Every value `CountingAlgType` accepts, from the enum itself.
pub const COUNTING_ALGORITHMS: &[&str] = CountingAlgType::VARIANTS;

/// The algorithms a wizard offers, which is fewer than the platform accepts.
///
/// [`COUNTING_ALGORITHMS`] is the whole value space and stays that way: a plan
/// written by hand or by another tool may name any of them, and validation must keep
/// accepting it. This is a narrower list, for a dropdown.
///
/// What is left out, and why — because "we only show six" is the kind of decision
/// that gets quietly reversed by whoever next adds an algorithm:
///
/// - `borda-mas-madrid`, `desborda`, `desborda2`, `desborda3` — one family, written
///   for a specific Spanish municipal process and its quota rules. Offering four
///   near-identical names to somebody choosing a counting method for a union
///   election is four chances to pick the wrong one, and the difference between
///   `desborda2` and `desborda3` is not something a label can carry. A client whose
///   rules genuinely name one still gets it: the plan accepts the value, `step-cli`
///   builds it, and the wizard shows it when a plan already carries it.
///
/// Everything else is offered. `cumulative` and `pairwise-beta` are unusual but
/// each answers a question a client can ask in one sentence.
pub const OFFERED_COUNTING_ALGORITHMS: &[&str] = &[
    "plurality-at-large",
    "instant-runoff",
    "borda",
    "borda-nauru",
    "pairwise-beta",
    "cumulative",
];

/// The algorithms `CountingAlgType::is_preferential` returns true for.
///
/// The split is load-bearing rather than cosmetic: ballot encoding follows the
/// algorithm, so a preferential contest counted by plurality imports cleanly and
/// then reads the rankings a voter entered as unordered selections.
///
/// Spelled out because the browser is handed a `&'static [&'static str]` and
/// `is_preferential` is not a const fn. `the_preferential_list_matches_the_enum`
/// fails if the two disagree.
pub const PREFERENTIAL_ALGORITHMS: &[&str] = &[
    "instant-runoff",
    "borda",
    "borda-nauru",
    "borda-mas-madrid",
    "pairwise-beta",
    "desborda",
    "desborda2",
    "desborda3",
];

/// A contest whose ballot carries an order.
pub const PREFERENTIAL: &str = "preferential";

/// A contest whose ballot carries a set of marks.
pub const NON_PREFERENTIAL: &str = "non-preferential";

/// `IVotingType` in the Admin Portal. Rust carries `voting_type` as a free-form
/// `String`, so the portal's enum is the only authority on what it may hold.
pub const VOTING_TYPES: &[&str] = &[PREFERENTIAL, NON_PREFERENTIAL];

/// `ContestsOrder` and `CandidatesOrder` — one value space, three places.
///
/// The event's `elections_order`, an election's `contests_order` and a contest's
/// `candidates_order` all take these, and `ui-core`'s `sortContestList` and
/// `sortCandidatesInContest` are the same function twice over.
pub const ORDERINGS: &[&str] = &["custom", "alphabetical", "random"];

/// `EShowCastVoteLogsPolicy` — whether a voter can look up a ballot they cast.
pub const CAST_VOTE_LOGS: &[&str] = &["show-logs-tab", "hide-logs-tab"];
/// Who signs an event's electoral log (`ElectoralLogSignerPolicy`).
pub const ELECTORAL_LOG_SIGNERS: &[&str] = &["software", "external"];

/// Which language a voter starts in, before they choose one.
///
/// `LanguageDetectionPolicy` in `ballot.rs`, whose `#[default]` is
/// `browser-detect`. Two values and no more: the platform either reads the
/// browser's own preference or ignores it and uses the event's default language.
pub const LANGUAGE_DETECTION_POLICIES: &[&str] =
    &["browser-detect", "force-default"];

/// `ITieBreakingPolicy` in `ui-core`.
///
/// Two values, and the difference matters: `random` settles the tie inside the
/// tally, and `external-procedure` leaves it in the result for whoever runs the
/// election to settle under their own rules.
pub const TIE_BREAKING_POLICIES: &[&str] = &["random", "external-procedure"];

/// `ECollapsibleLists`, for a contest whose candidates are grouped into lists.
pub const COLLAPSIBLE_LISTS: &[&str] =
    &["disabled", "enabled-expanded", "enabled-collapsed"];

/// `EEnableCheckableLists` — what a voter may tick when candidates are grouped.
pub const CHECKABLE_LISTS: &[&str] = &[
    "disabled",
    "allow-selecting-candidates",
    "allow-selecting-lists",
    "allow-selecting-candidates-and-lists",
];

/// `crate::ballot::EarlyVotingPolicy`, by its serde rename. An area's half of the
/// event's `early_voting` channel.
pub const ALLOW_EARLY_VOTING: &str = "allow_early_voting";
/// The other half. `area.hbs`'s default, and every area that did not ask.
pub const NO_EARLY_VOTING: &str = "no_early_voting";
/// Both, for checking a value that came from somewhere other than the wizard.
pub const EARLY_VOTING_POLICIES: &[&str] =
    &[ALLOW_EARLY_VOTING, NO_EARLY_VOTING];

/// The channels a bundle may name, and the only ones anything reads.
///
/// `hasura_core::VotingChannels` has a fifth, `paper`, with no
/// `VotingStatusChannel` variant, no status block, no Publish control and no
/// label — see [`super::architect::VotingChannelSet`]. A bundle carrying it is not
/// refused, because it does no harm; it just does nothing, and
/// `check_voting_channels` says so rather than leaving somebody to find out.
pub const VOTING_CHANNELS: &[&str] =
    &["online", "kiosk", "telephone", "early_voting"];

/// Check a bundle and report everything wrong with it.
///
/// Never stops at the first problem: fixing a configuration one error per run is
/// miserable, and the caller usually wants the whole list at once.
pub fn validate(bundle: &ImportElectionEventSchema) -> Report {
    let mut report = Report::default();

    check_identity(bundle, &mut report);
    check_references(bundle, &mut report);
    check_area_tree(bundle, &mut report);
    check_contests(bundle, &mut report);
    check_ballot_coverage(bundle, &mut report);
    check_how_voting_works(bundle, &mut report);
    check_voting_channels(bundle, &mut report);
    check_ivr_prompts(bundle, &mut report);
    check_slates(bundle, &mut report);
    check_images(bundle, &mut report);
    check_support_materials(bundle, &mut report);
    check_event_presentation(bundle, &mut report);
    check_ballot_identity(bundle, &mut report);
    check_permission_labels(bundle, &mut report);
    check_unique_ids(bundle, &mut report);
    check_signing(bundle, &mut report);

    report
}

/// Whether the event's signing rules can be saved as written: one rule per
/// action, between one and [`MAX_SIGNATURES`] signatures, and an expiry of
/// a minute to [`MAX_EXPIRES_MINUTES`] or none. Refused here, the bundle
/// never reaches the database, and the browser preview says why.
fn check_signing(bundle: &ImportElectionEventSchema, report: &mut Report) {
    if let Some(rules) = bundle.signing_rules.as_ref() {
        check_signing_rules(rules, "signing_rules", report);
    }
}

/// [`check_signing`]'s rules, at `prefix` (`signing_rules` in a bundle,
/// `signing.rules` in a plan), so the wizard reports the same problems, with
/// the same ids, on the plan before anything is compiled.
pub(crate) fn check_signing_rules<Action: std::fmt::Display + Copy>(
    rules: &[crate::signing::SigningRule<Action>],
    prefix: &str,
    report: &mut Report,
) {
    let mut seen = std::collections::BTreeSet::new();
    for (index, rule) in rules.iter().enumerate() {
        let at = format!("{prefix}[{index}]");
        if !seen.insert(rule.action.to_string()) {
            report.push(
                Problem::error(
                    Code::DuplicateId,
                    format!("{at}.action"),
                    format!(
                        "{} has more than one signing rule; keep one",
                        rule.action
                    ),
                )
                .id("signing.duplicate-action")
                .detail("action", rule.action),
            );
        }
        if !(1..=MAX_SIGNATURES).contains(&rule.signatures) {
            report.push(
                Problem::error(
                    Code::InvalidValue,
                    format!("{at}.signatures"),
                    format!(
                        "a signing rule needs between 1 and {MAX_SIGNATURES} \
                         signatures, not {}",
                        rule.signatures
                    ),
                )
                .id("signing.signatures-out-of-range")
                .detail("action", rule.action)
                .detail("min", 1)
                .detail("max", MAX_SIGNATURES),
            );
        }
        if rule.expires_minutes.is_some_and(|minutes| {
            !(1..=MAX_EXPIRES_MINUTES).contains(&minutes)
        }) {
            report.push(
                Problem::error(
                    Code::InvalidValue,
                    format!("{at}.expires_minutes"),
                    format!(
                        "a signing request expires after 1 to \
                         {MAX_EXPIRES_MINUTES} minutes, or never (null)"
                    ),
                )
                .id("signing.expiry-out-of-range")
                .detail("action", rule.action),
            );
        }
    }
}

/// Whether the telephone call the event describes can be placed at all.
///
/// The IVR checks this at the start of every call and refuses the call when an
/// announcement has no words in one of the event's spoken languages. Refusing the
/// import instead means the failure reaches the person who can fix it, rather than
/// a voter on election day. The rule is [`super::ivr`]'s; the Election Architect
/// asks the same question of a plan.
fn check_ivr_prompts(bundle: &ImportElectionEventSchema, report: &mut Report) {
    let event = &bundle.election_event;
    let telephone = event
        .voting_channels
        .as_ref()
        .and_then(|channels| channels.get("telephone"))
        .and_then(serde_json::Value::as_bool)
        == Some(true);
    if !telephone {
        return;
    }
    let annotation = |key: &str| {
        event
            .annotations
            .as_ref()
            .and_then(|annotations| annotations.get(key))
            .and_then(serde_json::Value::as_str)
    };
    let languages: Vec<String> = event
        .presentation
        .as_ref()
        .and_then(|presentation| presentation.get("language_conf"))
        .and_then(|conf| conf.get("enabled_language_codes"))
        .and_then(serde_json::Value::as_array)
        .map(|codes| {
            codes
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    for missing in super::ivr::missing_in_annotations(
        annotation("ivr:config"),
        annotation("ivr:prompts"),
        &languages,
    ) {
        report.push(missing.problem("election_event.annotations.ivr:prompts"));
    }
}

/// Whether each election's slates name candidates the bundle actually has.
///
/// The importer regenerates every identifier in the bundle, the ones inside
/// the slate configuration included, so slates that resolve here still resolve
/// once imported. Ones that do not would only fail later, at publication.
fn check_slates(bundle: &ImportElectionEventSchema, report: &mut Report) {
    for (index, election) in bundle.elections.iter().enumerate() {
        for problem in super::slates::check_election(
            election,
            &bundle.contests,
            &bundle.candidates,
            &format!(
                "elections[{index}].annotations.{}",
                super::slates::SLATES_ANNOTATION
            ),
        ) {
            report.push(problem.about(election.external_id.as_deref()));
        }
    }
}

/// Whether the event's identity mode is one the platform knows, and whether a
/// pseudonymous event has what the platform requires of one.
///
/// Both are errors, and neither refuses a bundle the platform would have
/// imported: the database already refuses each of them when the event is
/// inserted (`check_ballot_privacy_identity` in the
/// `1792400000000_vote_privacy_identity` migration, and the channel triggers
/// of `1792400000300_vote_privacy_channels`). An unknown mode is
/// `Invalid ballot identity mode` there. A pseudonymous event without signed
/// ballot-box receipts and voter signatures, with external voter
/// reconciliation (`datafix:id`), or with the telephone channel on for the
/// event or any election is refused too. Said here, the author hears it in
/// Architect or step-cli, and an import stops before it creates the event's
/// realm, rather than at the insert.
fn check_ballot_identity(
    bundle: &ImportElectionEventSchema,
    report: &mut Report,
) {
    use crate::types::vote_privacy::BallotIdentity;
    const AT: &str = "election_event.presentation.ballot_identity";
    let event = &bundle.election_event;
    let Some(presentation) = event
        .presentation
        .as_ref()
        .and_then(|value| value.as_object())
    else {
        return;
    };
    let Some(value) = presentation
        .get("ballot_identity")
        .filter(|value| !value.is_null())
    else {
        return;
    };
    let mode = match serde_json::from_value::<BallotIdentity>(value.clone()) {
        Ok(mode) => mode,
        Err(_) => {
            report.push(
                Problem::error(
                    Code::InvalidValue,
                    AT,
                    format!(
                        "{value} is not a valid ballot_identity; expected one \
                         of voter-id, pseudonym"
                    ),
                )
                .id("event.ballot-identity-unknown")
                .detail("value", &value.to_string()),
            );
            return;
        }
    };
    if mode != BallotIdentity::Pseudonym {
        return;
    }
    let receipts = presentation
        .get("receipts")
        .and_then(|receipts| receipts.get("policy"))
        .and_then(serde_json::Value::as_str);
    let signing = presentation
        .get("voter_signing_policy")
        .and_then(serde_json::Value::as_str);
    // `true` or `"true"`, as windmill's publication check reads it as text.
    let telephone = |channels: &Option<serde_json::Value>| match channels
        .as_ref()
        .and_then(|channels| channels.get("telephone"))
    {
        Some(serde_json::Value::Bool(on)) => *on,
        Some(serde_json::Value::String(text)) => text.trim() == "true",
        _ => false,
    };
    let mut refuse = |why: &str| {
        report.push(
            Problem::error(
                Code::InvalidValue,
                AT,
                format!(
                    "a pseudonymous event {why}; the platform refuses to \
                     import it"
                ),
            )
            .id("event.pseudonym-incompatible")
            .detail("reason", why),
        );
    };
    if receipts != Some("signed-by-ballot-box") {
        refuse("needs receipts.policy signed-by-ballot-box");
    }
    if !matches!(signing, Some("with-signature" | "with-credential")) {
        refuse("needs voter_signing_policy with-signature or with-credential");
    }
    if telephone(&event.voting_channels)
        || bundle
            .elections
            .iter()
            .any(|election| telephone(&election.voting_channels))
    {
        refuse("cannot take telephone votes, which carry no voter signature");
    }
    if event
        .annotations
        .as_ref()
        .and_then(|annotations| annotations.get("datafix:id"))
        .is_some()
    {
        refuse("cannot be reconciled with an external voter list (datafix:id)");
    }
}

/// The event-level presentation values that reach a voter.
///
/// One loop over the string-valued ones, because there were two single-purpose
/// functions after the second was added and the third would have made three.
fn check_event_presentation(
    bundle: &ImportElectionEventSchema,
    report: &mut Report,
) {
    let Some(presentation) = bundle
        .election_event
        .presentation
        .as_ref()
        .and_then(|value| value.as_object())
    else {
        return;
    };

    for (key, allowed) in [
        ("elections_order", ORDERINGS),
        ("show_cast_vote_logs", CAST_VOTE_LOGS),
        ("electoral_log_signer_policy", ELECTORAL_LOG_SIGNERS),
        (
            crate::ballot::SCREEN_CAPTURE_POLICY_KEY,
            crate::ballot::ScreenCapturePolicy::VARIANTS,
        ),
    ] {
        let Some(value) = presentation.get(key) else {
            continue;
        };
        if value.is_null() {
            continue;
        }
        match value.as_str() {
            Some(text) if allowed.contains(&text) => {}
            other => report.push(
                Problem::error(
                    Code::InvalidValue,
                    format!("election_event.presentation.{key}"),
                    format!(
                        "{} is not a valid {key}; expected one of {}",
                        other
                            .map(|v| format!("'{v}'"))
                            .unwrap_or("a non-string".into()),
                        allowed.join(", ")
                    ),
                )
                .id("event.setting-unknown")
                .detail("key", key)
                .detail("value", other.unwrap_or(""))
                .detail("allowed", allowed.join(", ")),
            ),
        }
    }

    if let Err(error) = crate::ballot::checks_period_from_presentation(
        bundle.election_event.presentation.as_ref(),
        chrono::Utc::now(),
    ) {
        report.push(
            Problem::error(
                Code::InvalidValue,
                format!(
                    "election_event.presentation.{}",
                    crate::ballot::RECEIPTS_PRESENTATION_KEY
                ),
                format!(
                    "the period for checking ballots is not valid: {error}"
                ),
            )
            .id("event.checks-period-invalid")
            .detail("reason", error.to_string()),
        );
    }
}

/// An image's two references, which have to agree with each other.
///
/// Images **do** travel inside the archive, and the mechanism is worth setting out
/// because an earlier version of this file claimed the opposite and shipped a
/// warning saying so.
///
/// A candidate's photograph is three things:
///
/// | | |
/// | --- | --- |
/// | `image_document_id` | the document's identifier. What the Admin Portal's candidate form looks the file up by afterwards. |
/// | `presentation.urls[]` | `{url, is_image: true}`, url = `tenant-<tenant>/document-<document>/<file name>`, appended to the environment's `PUBLIC_BUCKET_URL`. What a voter's ballot renders, via `ui-core`'s `getImageUrl`. |
/// | a zip entry `images/document_<document>_<file name>` | the bytes. |
///
/// Import holds those together rather than breaking them. `replace_ids` returns the
/// `old uuid -> new uuid` map that `replace_uuids` built while rewriting the JSON,
/// and the `images/` branch of `import_election_event` hands that same map to
/// `process_s3_file`, which pulls the old identifier out of the entry name with
/// `document_([0-9a-f-]{36})`, looks it up, and creates the document **with the new
/// identifier**. So `image_document_id`, the identifier inside the url, and the
/// uploaded file all move together. The `images/` branch passes `is_public: true`,
/// which is what lets `PUBLIC_BUCKET_URL` serve it.
///
/// What that leaves is a consistency requirement, and it is not a soft one:
/// `process_s3_file` does `replacement_map.get(document_uuid).ok_or_else(…)`, so an
/// entry naming an identifier that appears nowhere in the JSON **fails the whole
/// import** — not just the picture. And the url's last segment has to be the entry's
/// file name, or the document is stored under one name and the ballot asks for
/// another.
///
/// This pass sees the JSON and not the zip, so it checks the half it can: that the
/// two references inside the document agree.
/// The rows against the event, and each row against the tab that shows it.
///
/// The failure worth catching here is not in this file's usual style — it is not a
/// bundle that imports into something wrong, it is a bundle that *fails to import at
/// all*, with a message nobody can act on. `process_s3_file` looks each archived
/// document's identifier up in a replacement map built by scanning the JSON, so a
/// material carrying no `document_id` while its file sits in the archive aborts the
/// whole import saying "Error finding document UUID in replacement map".
///
/// The pairing is enforced where it can be explained instead.
fn check_support_materials(
    bundle: &ImportElectionEventSchema,
    report: &mut Report,
) {
    let Some(materials) = bundle.support_materials.as_ref() else {
        return;
    };

    for (index, material) in materials.iter().enumerate() {
        let at = format!("support_materials[{index}]");

        if material.election_event_id != bundle.election_event.id {
            report.push(
                Problem::error(
                    Code::DanglingReference,
                    format!("{at}.election_event_id"),
                    "this support material belongs to a different election event",
                )
                .id("material.wrong-event"),
            );
        }

        if material
            .document_id
            .as_deref()
            .is_some_and(|id| id.trim().is_empty())
        {
            report.push(
                Problem::error(
                    Code::MissingField,
                    format!("{at}.document_id"),
                    "a support material with an empty document identifier imports \
                     as a link to nothing. Leave it out entirely for a material \
                     that has no file.",
                )
                .id("material.empty-document"),
            );
        }
    }

    // A tab nobody will see, holding documents somebody uploaded. Not an error —
    // it imports, and turning the tab on afterwards is one switch — but it is
    // almost never what was meant.
    let activated = bundle
        .election_event
        .presentation
        .as_ref()
        .and_then(|value| value.get("materials"))
        .and_then(|value| value.get("activated"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);

    if !materials.is_empty() && !activated {
        report.push(
            Problem::warning(
                Code::BallotCoverage,
                "election_event.presentation.materials.activated",
                format!(
                    "{} support material(s) are in this bundle and the tab that \
                     shows them is switched off, so voters would never see them.",
                    materials.len()
                ),
            )
            .id("material.tab-off")
            .detail("count", materials.len()),
        );
    }
}

fn check_images(bundle: &ImportElectionEventSchema, report: &mut Report) {
    let image_url = |presentation: Option<&serde_json::Value>| {
        presentation
            .and_then(|value| value.get("urls"))
            .and_then(serde_json::Value::as_array)
            .and_then(|urls| {
                urls.iter()
                    .find(|url| {
                        url.get("is_image").and_then(serde_json::Value::as_bool)
                            == Some(true)
                    })
                    .and_then(|url| url.get("url"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            })
    };

    for (index, candidate) in bundle.candidates.iter().enumerate() {
        let path = |field: &str| format!("candidates[{index}].{field}");
        let about = candidate.external_id.as_deref();
        let url = image_url(candidate.presentation.as_ref());
        let document = candidate
            .image_document_id
            .as_deref()
            .filter(|id| !id.is_empty());

        match (document, url.as_deref()) {
            // A url and no `image_document_id`. The ballot works — that is the
            // reference a voter's ballot reads — and the Admin Portal cannot then
            // show, replace or delete the picture, because that is what it looks
            // the file up by. Worth saying, not worth refusing.
            (None, Some(_)) => report.push(
                Problem::warning(
                    Code::MissingField,
                    path("image_document_id"),
                    "a picture is on the ballot and nothing records which \
                     document it is, so it cannot be changed or removed on the \
                     platform afterwards"
                        .to_string(),
                )
                .id("candidate.picture-unrecorded")
                .about(about),
            ),
            // The other way round is worse: nothing renders `image_document_id`,
            // so the picture is in the archive, uploaded, and on no ballot.
            (Some(_), None) => report.push(
                Problem::warning(
                    Code::MissingField,
                    path("presentation.urls"),
                    "a document is named and no ballot entry points at it, so \
                     the picture would be uploaded and never shown"
                        .to_string(),
                )
                .id("candidate.picture-not-shown")
                .about(about),
            ),
            (Some(document), Some(url)) => {
                // The identifier has to appear in the url, because that is what
                // ties the two together once import has renamed both: they are
                // rewritten by the same map only if they are the same string to
                // begin with.
                if !url.contains(document) {
                    report.push(
                        Problem::error(
                            Code::ConflictingColumns,
                            path("presentation.urls"),
                            format!(
                                "the ballot points at '{url}', which does not \
                                 name the document '{document}' beside it — after \
                                 import the two would point at different files"
                            ),
                        ).id("candidate.picture-mismatch").detail("url", url).detail("document", document)
                        .about(about),
                    );
                }
            }
            (None, None) => {}
        }
    }
}

/// The ways of voting, and whether anything is behind each one.
///
/// Every channel is a precondition rather than a switch, so this check is mostly
/// about pairs: a channel on with its other half missing produces a start button
/// in the Admin Portal that opens a period nobody can vote in. That fails on
/// election day, to somebody who cannot fix it, which is why these are errors and
/// not notes in a guide.
fn check_voting_channels(
    bundle: &ImportElectionEventSchema,
    report: &mut Report,
) {
    let channels = bundle
        .election_event
        .voting_channels
        .as_ref()
        .and_then(|value| value.as_object());

    // Absent is not the same as empty: `election_event.hbs` always writes the
    // block, and a bundle from somewhere else may not. Nothing to check against.
    let Some(channels) = channels else {
        return;
    };

    let on = |name: &str| {
        channels.get(name).and_then(serde_json::Value::as_bool) == Some(true)
    };

    // A channel the platform does not read. Not refused — it does no harm sitting
    // in the JSON — but a bundle that names it was written by somebody who thinks
    // they arranged something.
    for name in channels.keys() {
        if !VOTING_CHANNELS.contains(&name.as_str()) {
            report.push(
                Problem::warning(
                    Code::InvalidValue,
                    format!("election_event.voting_channels.{name}"),
                    format!(
                    "nothing reads '{name}'; the ways of voting the platform \
                     acts on are {}",
                    VOTING_CHANNELS.join(", ")
                ),
                )
                .id("channels.unknown")
                .detail("name", name)
                .detail("allowed", VOTING_CHANNELS.join(", ")),
            );
        }
    }

    if !VOTING_CHANNELS.iter().any(|name| on(name)) {
        report.push(
            Problem::error(
                Code::InvalidValue,
                "election_event.voting_channels",
                "no way of voting is open, so nobody can vote".to_string(),
            )
            .id("channels.none-open"),
        );
    }

    // -- early voting, which takes two halves ------------------------------

    // Areas are matched by their own `presentation`, because that is where the
    // Voting Portal reads it from — the ballot it hands a voter carries
    // `area_presentation`, and `isEarlyVotingOpen` tests that copy.
    let mut allowing: Vec<String> = Vec::new();
    for (index, area) in bundle.areas.iter().enumerate() {
        let allows = area
            .presentation
            .as_ref()
            .and_then(|value| value.get("allow_early_voting"))
            .and_then(serde_json::Value::as_str);

        match allows {
            // By name, because that is what somebody reading the message calls the
            // area — and what a voter's `area_name` is matched against on import.
            Some(ALLOW_EARLY_VOTING) => allowing.push(
                area.name
                    .clone()
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| format!("areas[{index}]")),
            ),
            None | Some(NO_EARLY_VOTING) => {}
            Some(other) => report.push(
                Problem::error(
                    Code::InvalidValue,
                    format!("areas[{index}].presentation.allow_early_voting"),
                    format!(
                    "'{other}' is not a valid allow_early_voting; expected one \
                     of {}",
                    EARLY_VOTING_POLICIES.join(", ")
                ),
                )
                .id("area.early-voting-unknown")
                .detail("value", other)
                .detail("allowed", EARLY_VOTING_POLICIES.join(", ")),
            ),
        }
    }

    if on("early_voting") && allowing.is_empty() {
        report.push(Problem::error(
            Code::InvalidValue,
            "election_event.voting_channels.early_voting",
            "early voting is open and no area allows it, so the early period \
             would have no voters in it"
                .to_string(),
        ).id("channels.early-voting-no-area"));
    }

    // The reverse. The Admin Portal will not even show an area's early-voting
    // field while the event's channel is off, so a bundle in this state cannot
    // have been made there — and the area's setting does nothing.
    if !on("early_voting") && !allowing.is_empty() {
        report.push(
            Problem::error(
                Code::InvalidValue,
                "election_event.voting_channels.early_voting",
                format!(
                    "{} allow{} early voting and the event does not open that \
                 channel, so the setting does nothing",
                    allowing.join(", "),
                    if allowing.len() == 1 { "s" } else { "" }
                ),
            )
            .id("channels.early-voting-closed")
            .detail("areas", allowing.join(", "))
            .detail("count", allowing.len()),
        );
    }

    // -- the two channels whose other half is not in the bundle ------------

    // Both are warnings rather than errors: the missing half lives in the
    // environment, which this pass cannot see. Silence would be worse than a
    // warning somebody dismisses, because the failure is a voter who cannot vote.
    if on("kiosk") {
        report.push(
            Problem::warning(
                Code::InvalidValue,
                "election_event.voting_channels.kiosk",
                "kiosk voting needs an authentication client named after the \
             ordinary one with '-kiosk' on the end, which this bundle does not \
             create"
                    .to_string(),
            )
            .id("channels.kiosk-client"),
        );
    }

    if on("telephone") {
        // Only when the bundle carries none of it. That warning was
        // unconditional and is now sometimes false: a plan with an `ivr` section
        // writes the flow, the prompts and the number into the event's
        // annotations, so telling somebody to go and configure it by hand would
        // send them to undo what they had just described.
        let configured = bundle
            .election_event
            .annotations
            .as_ref()
            .and_then(|value| value.as_object())
            .is_some_and(|annotations| {
                ["ivr:config", "ivr:prompts", "ivr:phone-number"]
                    .iter()
                    .any(|key| {
                        annotations
                            .get(*key)
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(|text| !text.trim().is_empty())
                    })
            });

        if !configured {
            report.push(Problem::warning(
                Code::InvalidValue,
                "election_event.voting_channels.telephone",
                "telephone voting is configured on the event's IVR tab after \
                 import; none of it is in this bundle"
                    .to_string(),
            ).id("channels.telephone-elsewhere"));
        }
    }

    // -- the election's own copy of the same block -------------------------

    // Both levels carry it, and the Admin Portal's Publish screen reads it off
    // whichever record it is showing — `useRecordContext<ElectionEvent |
    // Election>`. So a difference is not redundancy, it is a start control that
    // exists at one level and not the other, and nothing else would say so: there
    // is no per-election channel editor anywhere in the platform, which is why a
    // bundle in this state was written by hand.
    //
    // Compared by whether each channel is *on*, not by which keys are present:
    // `election_event.hbs` names three channels and `election.hbs` names four, so
    // an absent key and an explicit `false` have to count as the same answer or
    // every ordinary build would report a difference about `telephone`.
    for (index, election) in bundle.elections.iter().enumerate() {
        let Some(theirs) = election
            .voting_channels
            .as_ref()
            .and_then(|value| value.as_object())
        else {
            continue;
        };

        let differing: Vec<&str> = VOTING_CHANNELS
            .iter()
            .copied()
            .filter(|name| {
                let mine = on(name);
                let theirs =
                    theirs.get(*name).and_then(serde_json::Value::as_bool)
                        == Some(true);
                mine != theirs
            })
            .collect();

        if !differing.is_empty() {
            report.push(
                Problem::warning(
                    Code::ConflictingColumns,
                    format!("elections[{index}].voting_channels"),
                    format!(
                        "{} differs from the event's, so the start controls for \
                         it would not match",
                        differing.join(", ")
                    ),
                ).id("election.channels-differ").detail("channels", differing.join(", "))
                .about(election.external_id.as_deref()),
            );
        }
    }
}

fn check_identity(bundle: &ImportElectionEventSchema, report: &mut Report) {
    // The schema carries tenant_id as a String so the module stays WASM-safe;
    // this is where the format check it lost comes back, as a readable problem
    // rather than an opaque serde error.
    if bundle.tenant_id.trim().is_empty() {
        report.push(
            Problem::error(
                Code::MissingField,
                "tenant_id",
                "the bundle has no tenant id",
            )
            .id("bundle.no-tenant"),
        );
    } else if !looks_like_uuid(&bundle.tenant_id) {
        report.push(
            Problem::error(
                Code::InvalidValue,
                "tenant_id",
                format!("'{}' is not a UUID", bundle.tenant_id),
            )
            .id("bundle.tenant-not-uuid")
            .detail("value", &bundle.tenant_id),
        );
    }

    let event = &bundle.election_event;
    if event.id.trim().is_empty() {
        report.push(
            Problem::error(
                Code::MissingField,
                "election_event.id",
                "the election event has no id",
            )
            .id("bundle.event-no-id"),
        );
    }
    if event.encryption_protocol.trim().is_empty() {
        report.push(
            Problem::error(
                Code::MissingField,
                "election_event.encryption_protocol",
                "the election event has no encryption protocol",
            )
            .id("bundle.event-no-encryption"),
        );
    }

    if bundle.elections.is_empty() {
        report.push(
            Problem::error(
                Code::MissingField,
                "elections",
                "an election event needs at least one election",
            )
            .id("bundle.no-elections"),
        );
    }
    // A warning rather than a refusal, for the reason the ballot-coverage rules below
    // are: the bundle is consistent and the platform imports it, it just means no
    // voter can be given a ballot yet. An event still being configured looks like
    // this, and so does the platform's own export of one.
    if bundle.areas.is_empty() {
        report.push(Problem::warning(
            Code::BallotCoverage,
            "areas",
            "the event has no areas, so no voter can be given a ballot until one exists",
        ).id("bundle.no-areas"));
    }
}

fn check_references(bundle: &ImportElectionEventSchema, report: &mut Report) {
    let election_ids: HashSet<&str> =
        bundle.elections.iter().map(|e| e.id.as_str()).collect();
    let contest_ids: HashSet<&str> =
        bundle.contests.iter().map(|c| c.id.as_str()).collect();
    let area_ids: HashSet<&str> =
        bundle.areas.iter().map(|a| a.id.as_str()).collect();

    for (index, contest) in bundle.contests.iter().enumerate() {
        if !election_ids.contains(contest.election_id.as_str()) {
            report.push(
                Problem::error(
                    Code::DanglingReference,
                    format!("contests[{index}].election_id"),
                    "points at an election that is not in the bundle",
                )
                .id("contest.election-missing")
                .about(contest.external_id.as_deref()),
            );
        }
    }

    for (index, candidate) in bundle.candidates.iter().enumerate() {
        match candidate.contest_id.as_deref() {
            None => report.push(
                Problem::error(
                    Code::MissingField,
                    format!("candidates[{index}].contest_id"),
                    "a candidate must belong to a contest",
                )
                .id("candidate.no-contest")
                .about(candidate.external_id.as_deref()),
            ),
            Some(id) if !contest_ids.contains(id) => report.push(
                Problem::error(
                    Code::DanglingReference,
                    format!("candidates[{index}].contest_id"),
                    "points at a contest that is not in the bundle",
                )
                .id("candidate.contest-missing")
                .about(candidate.external_id.as_deref()),
            ),
            Some(_) => {}
        }
    }

    for (index, link) in bundle.area_contests.iter().enumerate() {
        if !area_ids.contains(link.area_id.as_str()) {
            report.push(
                Problem::error(
                    Code::DanglingReference,
                    format!("area_contests[{index}].area_id"),
                    "points at an area that is not in the bundle",
                )
                .id("link.area-missing"),
            );
        }
        if !contest_ids.contains(link.contest_id.as_str()) {
            report.push(
                Problem::error(
                    Code::DanglingReference,
                    format!("area_contests[{index}].contest_id"),
                    "points at a contest that is not in the bundle",
                )
                .id("link.contest-missing"),
            );
        }
    }
}

fn check_area_tree(bundle: &ImportElectionEventSchema, report: &mut Report) {
    let parents: HashMap<&str, Option<&str>> = bundle
        .areas
        .iter()
        .map(|area| (area.id.as_str(), area.parent_id.as_deref()))
        .collect();

    for (index, area) in bundle.areas.iter().enumerate() {
        let Some(parent) = area.parent_id.as_deref() else {
            continue;
        };

        if !parents.contains_key(parent) {
            report.push(
                Problem::error(
                    Code::DanglingReference,
                    format!("areas[{index}].parent_id"),
                    "points at a parent area that is not in the bundle",
                )
                .id("area.parent-missing"),
            );
            continue;
        }

        // An infinite tree hangs the Admin Portal rather than failing the import.
        let mut seen: HashSet<&str> = HashSet::from([area.id.as_str()]);
        let mut cursor = Some(parent);
        while let Some(current) = cursor {
            if !seen.insert(current) {
                report.push(
                    Problem::error(
                        Code::AreaCycle,
                        format!("areas[{index}].parent_id"),
                        format!(
                            "area '{}' is part of a parent cycle",
                            area.name.as_deref().unwrap_or(&area.id)
                        ),
                    )
                    .id("area.cycle")
                    .detail("area", area.name.as_deref().unwrap_or(&area.id)),
                );
                break;
            }
            cursor = parents.get(current).copied().flatten();
        }
    }
}

fn check_contests(bundle: &ImportElectionEventSchema, report: &mut Report) {
    let mut candidates_per_contest: HashMap<&str, usize> = HashMap::new();
    // Counted apart, because a write-in slot is not somebody standing: the
    // arithmetic rules below ask whether enough candidates are available to fill
    // the seats, and blank lines are not.
    let mut write_in_candidates_per_contest: HashMap<&str, usize> =
        HashMap::new();
    for candidate in &bundle.candidates {
        if let Some(contest_id) = candidate.contest_id.as_deref() {
            let write_in = candidate
                .presentation
                .as_ref()
                .and_then(|value| value.as_object())
                .and_then(|presentation| presentation.get("is_write_in"))
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            if write_in {
                *write_in_candidates_per_contest
                    .entry(contest_id)
                    .or_insert(0) += 1;
            } else {
                *candidates_per_contest.entry(contest_id).or_insert(0) += 1;
            }
        }
    }

    for (index, contest) in bundle.contests.iter().enumerate() {
        let path = |field: &str| format!("contests[{index}].{field}");
        let about = contest.external_id.as_deref();

        let min_votes = contest.min_votes;
        let max_votes = contest.max_votes;
        let winners = contest.winning_candidates_num;

        // Present, and not below zero. The fields are signed and every other rule
        // about them is relational — `min > max`, `winners > available` — which a
        // negative value satisfies, so the floor has to be stated.
        for (field, value) in [
            ("min_votes", min_votes),
            ("max_votes", max_votes),
            ("winning_candidates_num", winners),
        ] {
            match value {
                None => report.push(
                    Problem::error(
                        Code::MissingField,
                        path(field),
                        format!("a contest needs {field}"),
                    ).id("contest.count-missing").detail("field", field)
                    .about(about),
                ),
                Some(number) if number < 0 => report.push(
                    Problem::error(
                        Code::InvalidValue,
                        path(field),
                        format!("{field} is {number}, and a count cannot be negative"),
                    ).id("contest.count-negative").detail("field", field).detail("value", number)
                    .about(about),
                ),
                Some(_) => {}
            }
        }

        if let (Some(min), Some(max)) = (min_votes, max_votes) {
            if min > max {
                report.push(
                    Problem::error(
                        Code::ContestArithmetic,
                        path("min_votes"),
                        format!("min_votes {min} is above max_votes {max}"),
                    )
                    .id("contest.min-above-max")
                    .detail("min", min)
                    .detail("max", max)
                    .about(about),
                );
            }
        }

        let voting_type = contest.voting_type.as_deref();
        match voting_type {
            Some(value) if VOTING_TYPES.contains(&value) => {}
            other => report.push(
                Problem::error(
                    Code::InvalidValue,
                    path("voting_type"),
                    format!(
                        "{} is not a voting type; expected one of {}",
                        other
                            .map(|v| format!("'{v}'"))
                            .unwrap_or("nothing".into()),
                        VOTING_TYPES.join(", ")
                    ),
                )
                .id("contest.voting-type-unknown")
                .detail("value", other.unwrap_or(""))
                .detail("allowed", VOTING_TYPES.join(", "))
                .about(about),
            ),
        }

        let algorithm = contest.counting_algorithm.as_deref();
        match algorithm {
            // Matched exactly, then parsed: `CountingAlgType::from_str` is
            // `ascii_case_insensitive` and would accept `Borda`, which
            // `ICountingAlgorithm` in `ui-core` compares by value and would miss.
            Some(value) if COUNTING_ALGORITHMS.contains(&value) => {
                let preferential = CountingAlgType::from_str(value)
                    .map(|algorithm| algorithm.is_preferential())
                    .unwrap_or(false);
                match voting_type {
                    Some(PREFERENTIAL) if !preferential => report.push(
                        Problem::error(
                            Code::TallyMismatch,
                            path("counting_algorithm"),
                            format!(
                                "a preferential contest counted by '{value}', which \
                                 ignores rankings"
                            ),
                        ).id("contest.ranked-counted-unranked").detail("algorithm", value)
                        .about(about),
                    ),
                    Some(NON_PREFERENTIAL) if preferential => report.push(
                        Problem::error(
                            Code::TallyMismatch,
                            path("counting_algorithm"),
                            format!(
                                "a non-preferential contest counted by '{value}', \
                                 which needs ranked ballots"
                            ),
                        ).id("contest.unranked-counted-ranked").detail("algorithm", value)
                        .about(about),
                    ),
                    _ => {}
                }
            }
            other => report.push(
                Problem::error(
                    Code::InvalidValue,
                    path("counting_algorithm"),
                    format!(
                        "{} is not a counting algorithm; expected one of {}",
                        other
                            .map(|v| format!("'{v}'"))
                            .unwrap_or("nothing".into()),
                        COUNTING_ALGORITHMS.join(", ")
                    ),
                )
                .id("contest.algorithm-unknown")
                .detail("value", other.unwrap_or(""))
                .detail("allowed", COUNTING_ALGORITHMS.join(", "))
                .about(about),
            ),
        }

        check_presentation_policies(contest, &path, about, report);
        check_tie_breaking(contest, &path, about, report);
        check_write_ins(
            contest,
            write_in_candidates_per_contest
                .get(contest.id.as_str())
                .copied()
                .unwrap_or(0),
            &path,
            about,
            report,
        );
        check_layout(contest, &path, about, report);

        let available = candidates_per_contest
            .get(contest.id.as_str())
            .copied()
            .unwrap_or(0);
        if available == 0 {
            report.push(
                Problem::warning(
                    Code::BallotCoverage,
                    path("id"),
                    "the contest has no candidates, so nobody can vote in it",
                )
                .id("contest.no-candidates-in-bundle")
                .about(about),
            );
        } else {
            if let Some(winners) = winners {
                if winners > available as i64 {
                    report.push(
                        Problem::error(
                            Code::ContestArithmetic,
                            path("winning_candidates_num"),
                            format!(
                                "elects {winners} of {available} candidates"
                            ),
                        )
                        .id("contest.elects-more-than-available")
                        .detail("winners", winners)
                        .detail("available", available)
                        .about(about),
                    );
                }
            }
            if let Some(max) = max_votes {
                if max > available as i64 {
                    report.push(
                        Problem::error(
                            Code::ContestArithmetic,
                            path("max_votes"),
                            format!("allows {max} selections among {available} candidates"),
                        ).id("contest.chooses-more-than-available").detail("max", max).detail("available", available)
                        .about(about),
                    );
                }
            }
        }
    }
}

/// Every `presentation.*_policy` against the values the platform has.
///
/// A policy the Admin Portal does not know imports without complaint and then
/// behaves as whatever the voting portal falls back to — which is a ballot
/// behaving in a way nobody chose, discovered by a voter. Both hand-written
/// mappings that fed this format got at least one of them wrong, so it is worth
/// checking the bundle rather than trusting whoever produced it.
/// Write-ins, which are a pair and have to agree.
///
/// Both halves are provable from the ballot codec rather than guessed.
/// `contest_context::bases` reserves an encoding slot per candidate marked
/// `is_write_in`, and only when `allow_writeins` is on; `raw_ballot::encode`
/// packs the typed text into those slots. So:
///
///   - the switch on with no such candidate reserves nothing, and a voter is
///     offered a feature with nowhere to put it;
///   - a marked candidate with the switch off gets no slot either, and appears on
///     the ballot as an ordinary option with a name nobody chose.
///
/// Neither is refused anywhere downstream. Both import cleanly and are found by a
/// voter.
fn check_write_ins(
    contest: &crate::types::hasura::core::Contest,
    write_ins: usize,
    path: &impl Fn(&str) -> String,
    about: Option<&str>,
    report: &mut Report,
) {
    let allowed = contest
        .presentation
        .as_ref()
        .and_then(|value| value.as_object())
        .and_then(|presentation| presentation.get("allow_writeins"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);

    if allowed && write_ins == 0 {
        report.push(
            Problem::error(
                Code::ContestArithmetic,
                path("presentation.allow_writeins"),
                "write-ins are allowed and the contest has no write-in slot, so \
                 a voter has nowhere to type a name"
                    .to_string(),
            ).id("contest.write-ins-no-slot")
            .about(about),
        );
    }
    if !allowed && write_ins > 0 {
        report.push(
            Problem::error(
                Code::ContestArithmetic,
                path("presentation.allow_writeins"),
                format!(
                    "{write_ins} write-in slot(s) on a contest that does not \
                     allow write-ins, which puts unnamed options on the ballot"
                ),
            )
            .id("contest.write-in-slots-not-allowed")
            .detail("count", write_ins)
            .about(about),
        );
    }
}

/// The tie-breaking policy, which lives under `tally_configuration`.
///
/// Not in `check_presentation_policies` because it is not on the presentation:
/// how a tie is settled is a counting decision, and the Admin Portal keeps it in
/// the same place.
fn check_tie_breaking(
    contest: &crate::types::hasura::core::Contest,
    path: &impl Fn(&str) -> String,
    about: Option<&str>,
    report: &mut Report,
) {
    let Some(value) = contest
        .tally_configuration
        .as_ref()
        .and_then(|configuration| configuration.as_object())
        .and_then(|configuration| configuration.get("tie_breaking_policy"))
    else {
        return;
    };
    if value.is_null() {
        return;
    }
    match value.as_str() {
        Some(text) if TIE_BREAKING_POLICIES.contains(&text) => {}
        other => report.push(
            Problem::error(
                Code::InvalidValue,
                path("tally_configuration.tie_breaking_policy"),
                format!(
                    "{} is not a tie-breaking policy; expected one of {}",
                    other
                        .map(|v| format!("'{v}'"))
                        .unwrap_or("a non-string".into()),
                    TIE_BREAKING_POLICIES.join(", ")
                ),
            )
            .id("contest.tie-breaking-unknown")
            .detail("value", other.unwrap_or(""))
            .detail("allowed", TIE_BREAKING_POLICIES.join(", "))
            .about(about),
        ),
    }
}

/// The numbers that describe how a ballot is laid out.
///
/// Nothing here changes what a vote *means*, which is why these are warnings
/// rather than errors where a value is merely strange, and errors only where the
/// portal would have nothing sensible to draw.
fn check_layout(
    contest: &crate::types::hasura::core::Contest,
    path: &impl Fn(&str) -> String,
    about: Option<&str>,
    report: &mut Report,
) {
    let Some(presentation) = contest
        .presentation
        .as_ref()
        .and_then(|value| value.as_object())
    else {
        return;
    };

    if let Some(columns) = presentation
        .get("columns")
        .and_then(serde_json::Value::as_i64)
    {
        // Zero columns is a contest nothing can be drawn in; the portal falls
        // back, but to something nobody chose. Above four is legal and unusable
        // on a phone, which is where most voters are.
        if columns < 1 {
            report.push(
                Problem::error(
                    Code::InvalidValue,
                    path("presentation.columns"),
                    format!("{columns} columns is not a layout"),
                )
                .id("contest.columns-invalid")
                .detail("columns", columns)
                .about(about),
            );
        } else if columns > 4 {
            report.push(
                Problem::warning(
                    Code::InvalidValue,
                    path("presentation.columns"),
                    format!(
                        "{columns} columns will be unreadable on a phone, which \
                         is how most voters vote"
                    ),
                ).id("contest.columns-too-many").detail("columns", columns)
                .about(about),
            );
        }
    }

    if let Some(cap) = presentation
        .get("max_selections_per_type")
        .and_then(serde_json::Value::as_i64)
    {
        if cap < 0 {
            report.push(
                Problem::error(
                    Code::InvalidValue,
                    path("presentation.max_selections_per_type"),
                    format!("{cap} is not a number of selections"),
                )
                .id("contest.cap-invalid")
                .detail("cap", cap)
                .about(about),
            );
        } else if cap > 0 && contest.max_votes.is_some_and(|max| cap > max) {
            // A per-type cap above the contest's own maximum can never bind, so
            // somebody who set it believes a limit is in force that is not.
            report.push(
                Problem::warning(
                    Code::ContestArithmetic,
                    path("presentation.max_selections_per_type"),
                    format!(
                        "a cap of {cap} per type never applies in a contest \
                         where a voter may choose {} in total",
                        contest.max_votes.unwrap_or(0)
                    ),
                )
                .id("contest.cap-never-applies")
                .detail("cap", cap)
                .detail("max", contest.max_votes.unwrap_or(0))
                .about(about),
            );
        }
    }
}

fn check_presentation_policies(
    contest: &crate::types::hasura::core::Contest,
    path: &impl Fn(&str) -> String,
    about: Option<&str>,
    report: &mut Report,
) {
    use crate::election_config::policy::{
        BlankVote, CandidatesOrder, DuplicatedRank, InvalidVote, OverVote,
        PolicyValue, PreferenceGaps, UnderVote,
    };
    use strum::IntoEnumIterator;

    let Some(presentation) = contest
        .presentation
        .as_ref()
        .and_then(|value| value.as_object())
    else {
        return;
    };

    fn known<T: PolicyValue + IntoEnumIterator>() -> Vec<&'static str> {
        T::iter().map(PolicyValue::as_str).collect()
    }

    let checks: Vec<(&str, Vec<&'static str>)> = vec![
        ("over_vote_policy", known::<OverVote>()),
        ("blank_vote_policy", known::<BlankVote>()),
        ("under_vote_policy", known::<UnderVote>()),
        ("invalid_vote_policy", known::<InvalidVote>()),
        ("duplicated_rank_policy", known::<DuplicatedRank>()),
        ("preference_gaps_policy", known::<PreferenceGaps>()),
        ("candidates_order", known::<CandidatesOrder>()),
        // Not enums in this crate — their value space belongs to the platform
        // and lives in `ui-core`, so it is a list here rather than a third copy
        // of a type. Checked all the same: an unrecognised one imports and then
        // renders as whatever the portal's fallback is.
        ("collapsible_lists", COLLAPSIBLE_LISTS.to_vec()),
        ("enable_checkable_lists", CHECKABLE_LISTS.to_vec()),
    ];

    for (key, allowed) in checks {
        // Absent is fine: the platform has its own default for each of these,
        // and a bundle is not obliged to state one.
        let Some(value) = presentation.get(key) else {
            continue;
        };
        if value.is_null() {
            continue;
        }
        let Some(text) = value.as_str() else {
            report.push(
                Problem::error(
                    Code::InvalidValue,
                    path(&format!("presentation.{key}")),
                    format!("{key} should be text, and is {value}"),
                )
                .id("contest.policy-not-text")
                .detail("key", key)
                .detail("value", value)
                .about(about),
            );
            continue;
        };
        if !allowed.contains(&text) {
            report.push(
                Problem::error(
                    Code::InvalidValue,
                    path(&format!("presentation.{key}")),
                    format!(
                        "'{text}' is not a valid {key}; expected one of {}",
                        allowed.join(", ")
                    ),
                )
                .id("contest.policy-unknown")
                .detail("key", key)
                .detail("value", text)
                .detail("allowed", allowed.join(", "))
                .about(about),
            );
        }
    }
}

fn check_ballot_coverage(
    bundle: &ImportElectionEventSchema,
    report: &mut Report,
) {
    // Neither of these breaks the import. Both mean somebody's vote is missing on
    // election day, which is the most expensive time to find out.
    let linked_contests: HashSet<&str> = bundle
        .area_contests
        .iter()
        .map(|link| link.contest_id.as_str())
        .collect();
    let directly_linked: HashSet<&str> = bundle
        .area_contests
        .iter()
        .map(|link| link.area_id.as_str())
        .collect();
    let parents: HashSet<&str> = bundle
        .areas
        .iter()
        .filter_map(|area| area.parent_id.as_deref())
        .collect();

    // An area also votes on everything its ancestors do. That is the platform's
    // rule, not an assumption: when a ballot publication is generated, windmill
    // walks the path from the root down to each area and gathers every
    // `area_contest` on the way — see
    // `crate::ballot_style::elections_contests_for_area`, which is that walk and
    // is what the Election Architect's preview calls.
    //
    // This check used to look only at direct links, and so warned that a child
    // area's voters "would see an empty ballot" when in fact they get every
    // contest assigned to their parent. It was found by previewing a two-area
    // plan and seeing two ballots next to a warning saying there would be one.
    let mut parent_of: HashMap<&str, &str> = HashMap::new();
    for area in &bundle.areas {
        if let Some(parent) = area.parent_id.as_deref() {
            parent_of.insert(area.id.as_str(), parent);
        }
    }
    let inherits_a_contest = |area_id: &str| -> bool {
        let mut at = area_id;
        // Bounded by the number of areas, so a cycle cannot spin here. A cycle is
        // its own error, reported by `check_area_tree`.
        for _ in 0..bundle.areas.len() {
            if directly_linked.contains(at) {
                return true;
            }
            match parent_of.get(at) {
                Some(parent) => at = parent,
                None => return false,
            }
        }
        false
    };

    for (index, contest) in bundle.contests.iter().enumerate() {
        if !linked_contests.contains(contest.id.as_str()) {
            report.push(
                Problem::warning(
                    Code::BallotCoverage,
                    format!("contests[{index}]"),
                    "appears on no area's ballot, so nobody can vote in it",
                )
                .id("contest.on-no-ballot")
                .about(contest.external_id.as_deref()),
            );
        }
    }

    for (index, area) in bundle.areas.iter().enumerate() {
        // A parent area is a grouping; only leaf areas carry a ballot.
        if parents.contains(area.id.as_str())
            || inherits_a_contest(area.id.as_str())
        {
            continue;
        }
        report.push(Problem::warning(
            Code::BallotCoverage,
            format!("areas[{index}]"),
            format!(
                "area '{}' votes on no contest — not its own and none inherited \
                 from an area it sits inside — so its voters would see an empty \
                 ballot",
                area.name.as_deref().unwrap_or(&area.id)
            ),
        ).id("area.empty-ballot").detail("area", area.name.as_deref().unwrap_or(&area.id)));
    }
}

/// `EGracePeriodPolicy`. A grace period lets somebody who opened the ballot
/// before the close finish casting it.
pub const GRACE_PERIOD_POLICIES: &[&str] =
    &["no-grace-period", "grace-period-without-alert"];

/// `EStartScreenTitlePolicy` — which name titles the voting screen.
pub const START_SCREEN_TITLE_POLICIES: &[&str] =
    &["election", "election-event"];

/// The election-level settings about how voting itself works.
///
/// Every one of these reaches a voter. None of them was checkable before, because
/// no plan could set them and a hand-written bundle got no scrutiny.
fn check_how_voting_works(
    bundle: &ImportElectionEventSchema,
    report: &mut Report,
) {
    for (index, election) in bundle.elections.iter().enumerate() {
        let path = |field: &str| format!("elections[{index}].{field}");
        let about = election.external_id.as_deref();

        // The field's name says re-votes and the number is *casts*. The Voting
        // Portal is the authority and it is unambiguous: `castVotes.length <
        // num_allowed_revotes`, with a special case above it — "If
        // num_allowed_revotes is 0, allow voting" — so zero means **unlimited**,
        // one means cast once and final, two means one change.
        //
        // Worth spelling out because the obvious reading of the name is the
        // opposite, and a first version of this check refused zero as "an
        // election nobody can vote in". An existing build fixture caught it.
        if let Some(revotes) = election.num_allowed_revotes {
            if revotes < 0 {
                report.push(
                    Problem::error(
                        Code::InvalidValue,
                        path("num_allowed_revotes"),
                        format!("{revotes} is not a number of votes"),
                    )
                    .id("election.revotes-negative")
                    .detail("value", revotes)
                    .about(about),
                );
            }
        }

        // Spoiling a cast ballot only means something if there is another cast to
        // make. Exactly one — not zero, which is unlimited — leaves the voter
        // having discarded their only vote with no way to replace it.
        if election.spoil_ballot_option == Some(true)
            && election.num_allowed_revotes == Some(1)
        {
            report.push(
                Problem::warning(
                    Code::InvalidValue,
                    path("spoil_ballot_option"),
                    "a voter may throw a cast ballot away and has no second \
                     attempt to replace it"
                        .to_string(),
                )
                .id("election.spoil-without-revote")
                .about(about),
            );
        }

        let Some(presentation) = election
            .presentation
            .as_ref()
            .and_then(|value| value.as_object())
        else {
            continue;
        };

        for (key, allowed) in [
            ("grace_period_policy", GRACE_PERIOD_POLICIES),
            ("start_screen_title_policy", START_SCREEN_TITLE_POLICIES),
            // The same three as a contest's `candidates_order` — the portal sorts
            // both through one WASM helper, so a fourth value here would be
            // ignored rather than refused.
            ("contests_order", ORDERINGS),
        ] {
            let Some(value) = presentation.get(key) else {
                continue;
            };
            if value.is_null() {
                continue;
            }
            match value.as_str() {
                Some(text) if allowed.contains(&text) => {}
                other => report.push(
                    Problem::error(
                        Code::InvalidValue,
                        path(&format!("presentation.{key}")),
                        format!(
                            "{} is not a valid {key}; expected one of {}",
                            other
                                .map(|v| format!("'{v}'"))
                                .unwrap_or("a non-string".into()),
                            allowed.join(", ")
                        ),
                    )
                    .id("election.setting-unknown")
                    .detail("key", key)
                    .detail("value", other.unwrap_or(""))
                    .detail("allowed", allowed.join(", "))
                    .about(about),
                ),
            }
        }

        let seconds = presentation
            .get("grace_period_secs")
            .and_then(serde_json::Value::as_i64);
        let policy = presentation
            .get("grace_period_policy")
            .and_then(serde_json::Value::as_str);

        if seconds.is_some_and(|value| value < 0) {
            report.push(
                Problem::error(
                    Code::InvalidValue,
                    path("presentation.grace_period_secs"),
                    format!("{} is not a length of time", seconds.unwrap_or(0)),
                )
                .id("election.grace-negative")
                .detail("value", seconds.unwrap_or(0))
                .about(about),
            );
        }

        // The pair, both ways round. A length with no policy does nothing, and a
        // policy with no length is a grace period of zero — either way somebody
        // believes voting stays open a little longer than it does, which is the
        // sort of thing found by a voter at one minute past the close.
        match (policy, seconds) {
            (Some("grace-period-without-alert"), Some(0) | None) => report.push(
                Problem::warning(
                    Code::InvalidValue,
                    path("presentation.grace_period_secs"),
                    "a grace period of no seconds is no grace period".to_string(),
                ).id("election.grace-zero")
                .about(about),
            ),
            (Some("no-grace-period") | None, Some(value)) if value > 0 => report
                .push(
                    Problem::warning(
                        Code::InvalidValue,
                        path("presentation.grace_period_policy"),
                        format!(
                            "{value} seconds of grace are set and no grace \
                             period is allowed, so voting closes on the deadline"
                        ),
                    ).id("election.grace-disallowed").detail("seconds", value)
                    .about(about),
                ),
            _ => {}
        }
    }
}

fn check_permission_labels(
    bundle: &ImportElectionEventSchema,
    report: &mut Report,
) {
    // Hasura filters election and report on
    //   permission_label IS NULL OR permission_label IN X-Hasura-Permission-Labels
    // so an entity carrying a label is invisible to every administrator who does
    // not hold it — including whoever runs the import. The bundle cannot know who
    // holds what, so this is a warning naming the label rather than a refusal.
    // Per collection: `Problem::path` is where the entity is, and a front end turns
    // it into a wizard step or a spreadsheet cell.
    let mut from_elections: Vec<String> = Vec::new();
    let mut from_reports: Vec<String> = Vec::new();

    for election in &bundle.elections {
        if let Some(label) = election.permission_label.as_deref() {
            if !label.trim().is_empty()
                && !from_elections.iter().any(|seen| seen == label)
            {
                from_elections.push(label.to_string());
            }
        }
    }
    for report_definition in &bundle.reports {
        for label in report_definition.permission_label.iter().flatten() {
            if !label.trim().is_empty()
                && !from_reports.iter().any(|seen| seen == label)
            {
                from_reports.push(label.clone());
            }
        }
    }

    for (path, labels) in [
        ("elections[].permission_label", &from_elections),
        ("reports[].permission_label", &from_reports),
    ] {
        if labels.is_empty() {
            continue;
        }
        report.push(Problem::warning(
            Code::PermissionLabel,
            path,
            format!(
                "permission labels in use: {}. Verify the target account has a \
                 matching 'permission_labels' value for each election or report \
                 it needs to see. Entities with no matching label are hidden \
                 from that account. This is an access reminder, not a failed \
                 import; the event bundle cannot verify the signed-in account.",
                labels.join(", ")
            ),
        ).id("labels.in-use").detail("labels", labels.join(", ")));
    }
}

fn check_unique_ids(bundle: &ImportElectionEventSchema, report: &mut Report) {
    // Two entities sharing an id means one silently overwrites the other. The ids
    // are checked across every collection at once, not per collection: a contest
    // and an area sharing one collides just as badly.
    let groups: [(&str, Vec<&str>); 5] = [
        (
            "elections",
            bundle.elections.iter().map(|e| e.id.as_str()).collect(),
        ),
        (
            "contests",
            bundle.contests.iter().map(|c| c.id.as_str()).collect(),
        ),
        (
            "candidates",
            bundle.candidates.iter().map(|c| c.id.as_str()).collect(),
        ),
        (
            "areas",
            bundle.areas.iter().map(|a| a.id.as_str()).collect(),
        ),
        (
            "area_contests",
            bundle.area_contests.iter().map(|l| l.id.as_str()).collect(),
        ),
    ];

    let mut seen: HashMap<&str, &str> = HashMap::new();
    for (kind, ids) in &groups {
        for id in ids {
            if let Some(previous) = seen.insert(id, kind) {
                report.push(
                    Problem::error(
                        Code::DuplicateId,
                        *kind,
                        format!("id {id} is also used by {previous}"),
                    )
                    .id("bundle.duplicate-id")
                    .detail("id", id)
                    .detail("kind", kind)
                    .detail("previous", previous),
                );
            }
        }
    }
}

/// Whether a string is shaped like a hyphenated UUID.
///
/// Deliberately a shape check rather than `Uuid::parse_str`, which also
/// accepts the simple, braced and URN forms.
fn looks_like_uuid(value: &str) -> bool {
    let groups: Vec<&str> = value.split('-').collect();
    groups.len() == 5
        && [8usize, 4, 4, 4, 12]
            .iter()
            .zip(&groups)
            .all(|(expected, group)| {
                group.len() == *expected
                    && group
                        .chars()
                        .all(|character| character.is_ascii_hexdigit())
            })
}
