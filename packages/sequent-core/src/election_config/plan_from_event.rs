// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Reading an election event exported from the Admin Portal back as a plan.
//!
//! **The inverse of what `build` writes, and deliberately written against the
//! emitter rather than against a description of the format.** A plan becomes an
//! importable document by going `Blueprint` → `to_workbook` → `build`, through
//! handlebars templates, across forty-odd fields. Anything here that guessed at
//! the shape would be a second opinion about what those templates emit, and the
//! way that fails is an election that imports cleanly and then behaves in a way
//! nobody chose. So the test that matters is a round trip — compile a plan, read
//! it back, compare — and it lives in `architect_tests` beside the emitter.
//!
//! **What an export cannot carry, and why that is not a defect.** Trustees,
//! contacts, the key-ceremony policy, voter messages, the census and the logo's
//! bytes are the *architect's* own material: they are not part of an election
//! event as the platform stores one, and they travel in a delivery's auxiliary
//! files. An export read here comes back as a plan with those parts empty, and
//! `validate_plan` then says so in the wizard's own words. That is the honest
//! outcome — the alternative is inventing a returning officer.
//!
//! An election event *archive* carries more than the JSON does — a voter CSV, the
//! images, the support-material files — and `open` reads those and hands them in.
//! The JSON alone is one file and yields one plan.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::architect::{
    Blueprint, IvrPhase, PlannedArea, PlannedCandidate, PlannedContest,
    PlannedElection, PlannedIvr, PlannedVoter, Translated, BLUEPRINT_VERSION,
};
use super::build::{
    IVR_CONFIG_COLUMN, IVR_I18N_COLUMN, IVR_PHONE_COLUMN, IVR_PROMPTS_COLUMN,
};
use super::plan_from_workbook::ReadPlan;
use super::policy::{Behaviour, Overrides};
use super::problem::{Code, Problem, Report};
use super::validate::ALLOW_EARLY_VOTING;
use crate::types::ceremonies::CeremoniesPolicy;
use crate::util::version::VERSION_KEY;

/// Where a value was, for a problem that has to name it.
const AT: &str = "plan";

/// Read an exported election event as a plan.
///
/// Errors come back as `Err(Report)` and warnings ride in [`ReadPlan::report`] —
/// the same split [`super::plan_from_workbook::plan_from_workbook`] and
/// [`super::build::build`] make, so every door into the wizard treats a bad
/// document the same way.
pub fn plan_from_event(document: &Value) -> Result<ReadPlan, Report> {
    let mut report = Report::default();

    let Some(event) = document.get("election_event").and_then(Value::as_object)
    else {
        let mut refused = Report::default();
        refused.push(Problem::error(
            Code::InvalidValue,
            AT,
            "this JSON has no `election_event`, so it is not an election event \
             export. If you meant to open a plan, open the .json the wizard \
             downloaded; if you meant an export, take the one whose name starts \
             `export_election_event`.",
        ));
        return Err(refused);
    };

    if let Some(realm) = document.get("keycloak_event_realm") {
        if let Err(problem) = super::scanovate::validate_authoring(realm) {
            report.push(problem);
            return Err(report);
        }
        if let Some(notice) = super::scanovate::credential_notice(realm) {
            report.push(notice);
        }
    }

    let presentation = object(event, "presentation");

    // The event's own presentation *is* the plan's defaults: `build` renders the
    // event row from `plan.defaults`, so reading them straight back is the
    // inverse rather than an interpretation.
    let defaults = behaviour_from(&presentation);

    let language = languages(&presentation);

    let mut plan = Blueprint {
        version: BLUEPRINT_VERSION,
        external_id: text(event, "external_id"),
        name: translated(&presentation, "name"),
        description: translated(&presentation, "description"),
        languages: language.offered.clone(),
        default_language: language.default.clone(),
        elections_order: string_or(&presentation, "elections_order", "custom"),
        show_cast_vote_logs: string_or(
            &presentation,
            "show_cast_vote_logs",
            "show-logs-tab",
        ),
        // `Option`, because a plan distinguishes "the client chose no" from "the
        // client never said" — and a profile can hide the control entirely. An
        // export always states them, so they always come back as `Some`.
        show_user_profile: presentation
            .get("show_user_profile")
            .and_then(Value::as_bool),
        skip_election_list: presentation
            .get("skip_election_list")
            .and_then(Value::as_bool),
        language_detection_policy: presentation
            .get("language_conf")
            .and_then(Value::as_object)
            .map(|conf| string_or(conf, "language_detection_policy", ""))
            .filter(|value| !value.is_empty()),
        logo_url: presentation
            .get("logo_url")
            .and_then(Value::as_str)
            .filter(|url| !url.is_empty())
            .map(str::to_string),
        materials_activated: presentation
            .get("materials")
            .and_then(Value::as_object)
            .and_then(|materials| materials.get("activated"))
            .and_then(Value::as_bool),
        materials_title: translated(&presentation, "materialsTitle"),
        materials_subtitle: translated(&presentation, "materialsSubtitle"),
        i18n: wording(&presentation),
        // A string rather than an enum: the platform owns the value space, and
        // this repository knows only `RSA256` of it — an enum here would refuse
        // the `WBRAID` events it exists to carry.
        encryption_protocol: Some(text(event, "encryption_protocol"))
            .filter(|protocol| !protocol.is_empty()),
        annotations: annotations(event, EVENT_ANNOTATIONS_READ),
        ivr_prompt: ivr_prompt(event),
        base_export: base_export(document, event),
        // The telephone channel's configuration, back out of the annotations.
        //
        // Each is a JSON string, so each is parsed rather than deserialised in
        // place. A malformed one becomes `None` for that part instead of failing
        // the whole import: an event whose IVR config somebody hand-edited into
        // invalid JSON should still open in the wizard, with the part that did
        // not parse plainly missing, rather than refuse to load at all.
        ivr: ivr_from_annotations(event),

        // Parsed through the enum rather than kept as a string, so a value the
        // platform stopped offering is the event's own default here instead of a
        // word that reaches a ballot.
        ceremony_policy: presentation
            .get("ceremonies_policy")
            .and_then(Value::as_str)
            .and_then(|value| {
                serde_json::from_value(Value::String(value.to_string())).ok()
            })
            .unwrap_or(CeremoniesPolicy::default()),
        voting_channels: serde_json::from_value(
            event.get("voting_channels").cloned().unwrap_or(Value::Null),
        )
        .unwrap_or_default(),
        defaults,
        ..Blueprint::default()
    };

    // The signing configuration, field by field as the export states it: a
    // present `signing_rules` (an empty one included) or `signing_checks` is
    // the event's own and is kept; an absent one stays absent. A configuration
    // that does not read is refused here, as the importer would refuse it.
    match super::signing_sheet::PlannedSigning::from_export(document) {
        Ok(signing) => {
            if let Some(problem) = signing.receiver_notice("signing_rules") {
                report.push(problem);
            }
            plan.signing = signing;
        }
        Err(problem) => report.push(problem),
    }

    // The event's identity mode, stated on the plan's own event row. The base
    // export says it too, but a plan saved as a workbook and opened again has
    // no base export, and would then build as a new, pseudonymous event.
    // Identity is immutable, and an event that names none predates the
    // setting: the platform reads that absence as voter-id.
    let mode = presentation
        .get("ballot_identity")
        .filter(|mode| match mode {
            Value::Null => false,
            Value::String(text) => !text.trim().is_empty(),
            _ => true,
        })
        .cloned()
        .unwrap_or_else(|| {
            serde_json::json!(
                crate::types::vote_privacy::BallotIdentity::VoterId
            )
        });
    plan.columns
        .entry("presentation.ballot_identity".to_string())
        .or_insert(mode);

    // The event's screen-capture deterrents, stated on its row so they win
    // over the template's default, which is for new configurations. An event
    // that names none predates the setting, and the platform reads that
    // absence as disabled.
    let screen_capture = presentation
        .get("screen_capture_policy")
        .filter(|policy| match policy {
            Value::Null => false,
            Value::String(text) => !text.trim().is_empty(),
            _ => true,
        })
        .cloned()
        .unwrap_or_else(|| {
            serde_json::json!(crate::ballot::ScreenCapturePolicy::Disabled)
        });
    plan.columns
        .entry("presentation.screen_capture_policy".to_string())
        .or_insert(screen_capture);

    if plan.external_id.is_empty() {
        // **Derived rather than left blank.** An export without one is ordinary —
        // the platform keys events by UUID and does not always write the external
        // identifier — and a plan with no identifier is refused by
        // `validate_plan`, so leaving it empty handed somebody a plan that could
        // not be built and a warning that told them to go and invent a slug. The
        // wizard already derives one from the name for a plan started from
        // nothing; this is the same rule at the other door.
        //
        // Said out loud, because it is a value this plan now carries that the
        // file did not: a rebuild will use it, and it decides every generated id.
        plan.external_id =
            super::build::slugify(plan.name.get("en").unwrap_or_default());
        report.push(Problem::warning(
            Code::MissingField,
            AT,
            format!(
                "the export names no identifier for the event, so one was \
                 derived from its name: `{}`. Change it if the event already \
                 has an identifier elsewhere.",
                plan.external_id
            ),
        ));
    }
    if plan.name.is_empty() {
        report.push(Problem::warning(
            Code::MissingField,
            "name",
            "the export carries no name for the event in any language.",
        ));
    }

    let (areas, area_names) = areas(document, &mut report);
    plan.areas = areas;
    plan.elections = elections(
        document,
        &area_names,
        &plan.defaults,
        &language,
        &mut report,
    );

    // The stored top-level configuration is authoritative. The legacy annotation
    // and the realm's public projection cannot restore operational bindings.
    if let Some(config) = document.get(super::messaging_config::PARAMETER) {
        let elections = plan
            .elections
            .iter()
            .map(|election| {
                (election.external_id.clone(), election.external_id.clone())
            })
            .collect::<Vec<_>>();
        let config =
            super::messaging_config::normalize(config, document, &elections)
                .map_err(Report::from_problem)?;
        let sheet = super::sheet::Sheet::from_grid(
            "Parameters",
            &[
                vec![
                    super::paths::Cell::text("key"),
                    super::paths::Cell::text("value"),
                ],
                vec![
                    super::paths::Cell::text(
                        super::messaging_config::PARAMETER,
                    ),
                    super::paths::Cell::text(config.to_string()),
                ],
            ],
        )
        .map_err(Report::from_problem)?;
        plan.platform.push(sheet);
    }

    // Said once, plainly, rather than left for somebody to discover on the
    // Contacts screen. An export is an election event; these are the architect's
    // own material and no export has ever carried them.
    report.push(Problem::warning(
        Code::MissingField,
        AT,
        "an election event export carries no trustees, contacts, voter messages \
         or ceremony dates — those are the wizard's own and travel in a delivery \
         rather than in an export. The screens for them are empty and the checks \
         below will say so.",
    ));

    Ok(ReadPlan {
        // The bare document carries no census — that is what tells it apart from
        // the archive, and `fill_from_archive` is the door that has one.
        sources: crate::election_config::sources::Sources::default(),
        plan,
        report,
    })
}

/// Read a flat bag of platform keys as the three groups a `Behaviour` has.
///
/// **The nesting is the whole point of this function.** The export writes every
/// rule flat, in one `presentation` object; `Behaviour` groups them as
/// `{policies, tally, layout}` with no `#[serde(flatten)]`. Handing the flat
/// object straight to `serde_json::from_value::<Behaviour>` therefore succeeds and
/// returns *every field at its struct default* — no error, no missing key, just
/// silently the wrong answer. That version passed a round trip over a plan whose
/// contests overrode nothing, because both sides were defaults, and failed the
/// moment a contest disagreed with its event. Hence
/// `an_exported_event_reads_back_as_the_plan_that_made_it` runs over a plan with
/// overrides in it.
///
/// The same bag is handed to all three groups on purpose: each picks out the keys
/// it knows and ignores the rest, so a rule added to the platform arrives here
/// without a second list of rule names to keep in step.
///
/// **Each key is tried on its own.** An Admin Portal export writes
/// `presentation.columns: null`, which `Layout` refuses — and one refused key used
/// to fail the whole document, so `unwrap_or_default` turned every rule of the
/// contest into the default. A key a group refuses is now left out and the rest
/// still count.
fn behaviour_from(flat: &Map<String, Value>) -> Behaviour {
    let policies = policies_by_field(flat);
    serde_json::from_value(Value::Object(
        [
            ("policies", accepted("policies", &policies)),
            ("tally", accepted("tally", flat)),
            ("layout", accepted("layout", flat)),
        ]
        .into_iter()
        .map(|(group, keys)| (group.to_string(), Value::Object(keys)))
        .collect(),
    ))
    .unwrap_or_default()
}

/// The ballot rules, renamed from the export's keys to `Policies`' fields.
///
/// The export says `over_vote_policy` where `Policies` says `over_vote`. Both
/// names are read off `Policies` itself — its fields and its columns — so this
/// is not a second list of the rules.
fn policies_by_field(flat: &Map<String, Value>) -> Map<String, Value> {
    let defaults = super::policy::Policies::default();
    let Ok(Value::Object(fields)) = serde_json::to_value(defaults) else {
        return Map::new();
    };
    let keys: Vec<&str> = defaults
        .columns()
        .into_iter()
        .map(|(column, _)| column.rsplit('.').next().unwrap_or(column))
        .collect();
    fields
        .keys()
        .filter_map(|field| {
            let key = keys.iter().find(|key| {
                **key == field.as_str() || **key == format!("{field}_policy")
            })?;
            flat.get(*key).map(|value| (field.clone(), value.clone()))
        })
        .collect()
}

/// The keys of `flat` that `group` of a `Behaviour` takes.
///
/// A null is a value nobody stated, so it is dropped rather than tried.
fn accepted(group: &str, flat: &Map<String, Value>) -> Map<String, Value> {
    flat.iter()
        .filter(|(_, value)| !value.is_null())
        .filter(|(key, value)| {
            let mut one = Map::new();
            one.insert((*key).clone(), (*value).clone());
            let mut groups = Map::new();
            groups.insert(group.to_string(), Value::Object(one));
            serde_json::from_value::<Behaviour>(Value::Object(groups)).is_ok()
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// The languages an event offers, and which one it falls back to.
pub(super) struct Languages {
    pub offered: Vec<String>,
    pub default: Option<String>,
}

fn languages(presentation: &Map<String, Value>) -> Languages {
    let conf = presentation
        .get("language_conf")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let offered: Vec<String> = conf
        .get("enabled_language_codes")
        .and_then(Value::as_array)
        .map(|codes| {
            codes
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    Languages {
        // Never empty: a plan with no languages renders an English-only ballot
        // and says so, which is better than a ballot with no language at all.
        offered: if offered.is_empty() {
            vec!["en".to_string()]
        } else {
            offered
        },
        default: conf
            .get("default_language_code")
            .and_then(Value::as_str)
            .filter(|code| !code.is_empty())
            .map(str::to_string),
    }
}

/// The areas, and each one's export `id` → the `external_id` the plan gives it.
///
/// The map goes to [`elections`], so a contest names its areas by the identifier
/// derived here rather than by the export's own, which is usually blank.
fn areas(
    document: &Value,
    report: &mut Report,
) -> (Vec<PlannedArea>, BTreeMap<String, String>) {
    let rows = array(document, "areas");
    let mut named: BTreeMap<String, String> = BTreeMap::new();

    let mut areas: Vec<PlannedArea> = Vec::new();
    // **Derived where the export gives none, and unique.** The platform keys areas
    // by UUID and does not always write the external identifier, so an imported
    // event arrived with every area's identifier blank — `check_areas` refuses
    // that, the Census cannot resolve a voter to an area without it, and since the
    // Areas screen started showing the identifier it is an empty box somebody has
    // to fill in by hand. Same rule as the event's own identifier one screen up.
    //
    // Unique against the ones already taken, because two locals may legitimately
    // share a name and two areas may not share an identifier —
    // `check_unique_identifiers` refuses the build that would make.
    let mut taken: std::collections::BTreeSet<String> = rows
        .iter()
        .filter_map(Value::as_object)
        .map(|row| text(row, "external_id"))
        .filter(|external| !external.is_empty())
        .collect();
    let mut derived = 0usize;
    for (index, row) in rows.iter().enumerate() {
        let Some(row) = row.as_object() else { continue };
        let id = text(row, "id");
        let name = text(row, "name");
        let mut external = text(row, "external_id");
        if external.is_empty() {
            // From the name where there is one, and from the position where there
            // is not — `area-3` says which row it was, which `election-event` (the
            // plan-wide fallback) would not.
            let base = super::build::slugify(&name);
            let base = if name.trim().is_empty() {
                format!("area-{}", index + 1)
            } else {
                base
            };
            external = base.clone();
            let mut suffix = 2;
            while taken.contains(&external) {
                external = format!("{base}-{suffix}");
                suffix += 1;
            }
            taken.insert(external.clone());
            derived += 1;
        }
        named.insert(id, external.clone());
        let presentation = object(row, "presentation");
        areas.push(PlannedArea {
            external_id: external,
            name,
            description: text(row, "description"),
            allow_early_voting: presentation
                .get("allow_early_voting")
                .and_then(Value::as_str)
                == Some(ALLOW_EARLY_VOTING),
            annotations: annotations(row, &[]),
            ..PlannedArea::default()
        });
    }

    // Once, with a count, rather than once per area: an export of ninety locals
    // that names none of them would otherwise be ninety identical warnings.
    if derived > 0 {
        report.push(Problem::warning(
            Code::MissingField,
            "areas",
            format!(
                "the export names no identifier for {derived} of its \
                 {} areas, so one was derived from each area's name.",
                rows.len()
            ),
        ));
    }

    // The parent, resolved from the identifier the export uses to the external id
    // a plan uses — a second pass, because a child can appear before its parent.
    for (area, row) in areas.iter_mut().zip(rows.iter()) {
        let Some(row) = row.as_object() else { continue };
        let parent = row.get("parent_id").and_then(Value::as_str);
        if let Some(parent) = parent {
            match named.get(parent) {
                Some(external) => {
                    area.parent_external_id = Some(external.clone())
                }
                None => report.push(Problem::warning(
                    Code::InvalidValue,
                    "areas",
                    format!(
                        "the area `{}` names a parent the export does not \
                         contain, so it comes back with no parent.",
                        area.external_id
                    ),
                )),
            }
        }
    }

    (areas, named)
}

/// `area_names` is `id` → `external_id` as [`areas`] settled it, so a contest
/// says which areas it serves in the words a plan uses — including an identifier
/// that was derived because the export had none.
fn elections(
    document: &Value,
    area_names: &BTreeMap<String, String>,
    defaults: &Behaviour,
    language: &Languages,
    report: &mut Report,
) -> Vec<PlannedElection> {
    let contests = array(document, "contests");
    let candidates = array(document, "candidates");
    let links = array(document, "area_contests");

    let mut serves: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for link in links.iter().filter_map(Value::as_object) {
        let contest = text(link, "contest_id");
        let area = text(link, "area_id");
        if let Some(external) = area_names.get(&area) {
            serves.entry(contest).or_default().push(external.clone());
        }
    }

    array(document, "elections")
        .iter()
        .filter_map(Value::as_object)
        .map(|row| {
            let id = text(row, "id");
            let presentation = object(row, "presentation");

            PlannedElection {
                external_id: text(row, "external_id"),
                name: translated(&presentation, "name"),
                description: translated(&presentation, "description"),
                num_allowed_revotes: row
                    .get("num_allowed_revotes")
                    .and_then(Value::as_i64)
                    .unwrap_or(1),
                spoil_ballot_option: flag(row, "spoil_ballot_option"),
                contests_order: string_or(
                    &presentation,
                    "contests_order",
                    "custom",
                ),
                start_screen_title_policy: string_or(
                    &presentation,
                    "start_screen_title_policy",
                    &PlannedElection::default().start_screen_title_policy,
                ),
                permission_label: text(row, "permission_label"),
                annotations: annotations(row, ENTITY_ANNOTATIONS_READ),
                ivr_prompt: ivr_prompt(row),
                contests: contests_of(
                    &id,
                    &contests,
                    &candidates,
                    &serves,
                    defaults,
                    language,
                    report,
                ),
                ..PlannedElection::default()
            }
        })
        .collect()
}

fn contests_of(
    election: &str,
    contests: &[Value],
    candidates: &[Value],
    serves: &BTreeMap<String, Vec<String>>,
    defaults: &Behaviour,
    language: &Languages,
    report: &mut Report,
) -> Vec<PlannedContest> {
    contests
        .iter()
        .filter_map(Value::as_object)
        .filter(|row| text(row, "election_id") == election)
        .map(|row| {
            let id = text(row, "id");
            let presentation = object(row, "presentation");

            PlannedContest {
                external_id: text(row, "external_id"),
                name: translated(&presentation, "name"),
                description: description_of(row, &presentation),
                max_votes: row
                    .get("max_votes")
                    .and_then(Value::as_i64)
                    .unwrap_or(1),
                winners: row
                    .get("winning_candidates_num")
                    .and_then(Value::as_i64)
                    .unwrap_or(1),
                areas: serves.get(&id).cloned().unwrap_or_default(),
                overrides: overrides_of(row, &presentation, defaults),
                candidates: candidates_of(&id, candidates, language),
                annotations: annotations(row, ENTITY_ANNOTATIONS_READ),
                ivr_prompt: ivr_prompt(row),
                ..PlannedContest::default()
            }
        })
        .collect()
}

/// What a contest says about its own behaviour, over the event's defaults.
///
/// **Computed as a difference rather than read field by field**, and that is the
/// whole reason this is trustworthy. A contest's row carries every rule it ends up
/// with, whether it chose it or inherited it; a plan wants only what it chose. So
/// both are deserialized into a whole `Behaviour`, serialized back to JSON, and
/// compared leaf by leaf — the keys that differ *are* the overrides.
///
/// The alternative is a hand-written list of every policy, which is a second list
/// of the policies, and the way a second list fails is a policy added to the
/// platform and forgotten here — silently inherited instead of overridden.
fn overrides_of(
    row: &Map<String, Value>,
    presentation: &Map<String, Value>,
    defaults: &Behaviour,
) -> Overrides {
    // Everything a contest's behaviour is spelled out of: its presentation, its
    // tally configuration, and the three columns that sit on the row itself.
    let mut whole = presentation.clone();
    if let Some(tally) =
        row.get("tally_configuration").and_then(Value::as_object)
    {
        for (key, value) in tally {
            whole.insert(key.clone(), value.clone());
        }
    }
    for key in [
        "counting_algorithm",
        "voting_type",
        "min_votes",
        "is_encrypted",
    ] {
        if let Some(value) = row.get(key) {
            whole.insert(key.to_string(), value.clone());
        }
    }

    let mine = behaviour_from(&whole);

    let base = serde_json::to_value(defaults).unwrap_or(Value::Null);
    let want = serde_json::to_value(&mine).unwrap_or(Value::Null);

    serde_json::from_value(difference(&base, &want)).unwrap_or_default()
}

/// The leaves of `want` that `base` does not already say, with the same nesting.
fn difference(base: &Value, want: &Value) -> Value {
    match (base, want) {
        (Value::Object(base), Value::Object(want)) => {
            let mut out = Map::new();
            for (key, value) in want {
                let was = base.get(key).unwrap_or(&Value::Null);
                if was == value {
                    continue;
                }
                let deeper = difference(was, value);
                // An object whose every leaf matched contributes nothing; a
                // changed leaf contributes itself.
                match &deeper {
                    Value::Object(inner) if inner.is_empty() => {}
                    _ => {
                        out.insert(key.clone(), deeper);
                    }
                }
            }
            Value::Object(out)
        }
        _ => want.clone(),
    }
}

/// A contest's description, which the format keeps in two places.
///
/// `presentation.i18n.<lang>.description` is what the Admin Portal edits per
/// language, and the flat `description` column is a mirror of the English one.
/// Preferring the translated form and falling back to the column is what
/// `PlannedContest::description`'s own `translated_or_plain` deserializer already
/// does for a plan; this is the same rule on the way in.
fn description_of(
    row: &Map<String, Value>,
    presentation: &Map<String, Value>,
) -> Translated {
    let translated = translated(presentation, "description");
    if !translated.is_empty() {
        return translated;
    }
    let flat = text(row, "description");
    if flat.is_empty() {
        Translated::default()
    } else {
        Translated::new(&flat)
    }
}

fn candidates_of(
    contest: &str,
    candidates: &[Value],
    language: &Languages,
) -> Vec<PlannedCandidate> {
    let _ = language;
    candidates
        .iter()
        .filter_map(Value::as_object)
        .filter(|row| text(row, "contest_id") == contest)
        .map(|row| {
            let presentation = object(row, "presentation");
            PlannedCandidate {
                external_id: text(row, "external_id"),
                name: translated(&presentation, "name"),
                description: description_of(row, &presentation),
                explicit_blank: flag(&presentation, "is_explicit_blank"),
                explicit_invalid: flag(&presentation, "is_explicit_invalid"),
                disabled: flag(&presentation, "is_disabled"),
                annotations: annotations(row, ENTITY_ANNOTATIONS_READ),
                ivr_prompt: ivr_prompt(row),
                // The photograph is deliberately absent here. `image_document_id`
                // on the row names a file that travels *beside* the JSON, as an
                // `export_S3_files/` member of the archive — so only the archive
                // door can fill it in, and it does. A `CandidateImage` invented
                // from an identifier with no bytes behind it would be a ballot
                // with a broken picture on it.
                ..PlannedCandidate::default()
            }
        })
        .collect()
}

// --------------------------------------------------------------- small readers

fn object(row: &Map<String, Value>, key: &str) -> Map<String, Value> {
    row.get(key)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn array(document: &Value, key: &str) -> Vec<Value> {
    document
        .get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn text(row: &Map<String, Value>, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn string_or(row: &Map<String, Value>, key: &str, fallback: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

fn flag(row: &Map<String, Value>, key: &str) -> bool {
    row.get(key).and_then(Value::as_bool).unwrap_or_default()
}

/// One field of `presentation.i18n`, as every language that has it.
///
/// The format nests language *outside* field — `i18n.en.name`, `i18n.es.name` —
/// where a plan nests field outside language, so this transposes rather than
/// copies. A language whose text is blank is left out: `Translated::get` falls
/// back to English, and an empty string would defeat that and put a blank line on
/// a ballot.
fn translated(presentation: &Map<String, Value>, field: &str) -> Translated {
    let mut by_language = BTreeMap::new();
    if let Some(i18n) = presentation.get("i18n").and_then(Value::as_object) {
        for (code, texts) in i18n {
            let Some(text) = texts.get(field).and_then(Value::as_str) else {
                continue;
            };
            if text.is_empty() {
                continue;
            }
            by_language.insert(code.clone(), text.to_string());
        }
    }
    Translated { by_language }
}

/// The annotation key a sheet column writes, without its `annotations.` prefix.
fn annotation_key(column: &str) -> &str {
    column.strip_prefix("annotations.").unwrap_or(column)
}

/// The event annotations a plan has fields for, which it reads and writes again.
const EVENT_ANNOTATIONS_READ: &[&str] = &[
    IVR_CONFIG_COLUMN,
    IVR_PROMPTS_COLUMN,
    IVR_PHONE_COLUMN,
    IVR_I18N_COLUMN,
];

/// The same, for an election, a contest or a candidate.
const ENTITY_ANNOTATIONS_READ: &[&str] = &[IVR_I18N_COLUMN];

/// Every annotation on `row` except the ones the plan reads into fields of its
/// own (`read`, as sheet columns).
///
/// Carried rather than interpreted: an integration such as Miru transmission
/// keys its configuration by annotation, and the plan has no business knowing
/// which. The platform's annotations are `string: string`, so anything else is
/// kept as its JSON text.
fn annotations(
    row: &Map<String, Value>,
    read: &[&str],
) -> BTreeMap<String, String> {
    let Some(found) = row.get("annotations").and_then(Value::as_object) else {
        return BTreeMap::new();
    };
    found
        .iter()
        .filter(|(key, _)| {
            !read
                .iter()
                .any(|column| annotation_key(column) == key.as_str())
        })
        .filter_map(|(key, value)| {
            let text = match value {
                Value::Null => return None,
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            Some((key.clone(), text))
        })
        .collect()
}

/// What a caller hears for this entity, out of its `ivr:i18n` annotation.
///
/// `{lang: {prompt}}`, as a JSON string — the shape `ivr_prompt_cell` writes.
fn ivr_prompt(row: &Map<String, Value>) -> Translated {
    let raw = row
        .get("annotations")
        .and_then(|found| found.get(annotation_key(IVR_I18N_COLUMN)))
        .and_then(Value::as_str)
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
    let mut by_language = BTreeMap::new();
    if let Some(Value::Object(languages)) = raw {
        for (language, said) in languages {
            if let Some(prompt) = said
                .get("prompt")
                .and_then(Value::as_str)
                .filter(|prompt| !prompt.trim().is_empty())
            {
                by_language.insert(language, prompt.to_string());
            }
        }
    }
    Translated { by_language }
}

/// The fields of `presentation.i18n.<lang>` the plan has a field of its own for.
const I18N_FIELDS: &[&str] =
    &["name", "description", "materialsTitle", "materialsSubtitle"];

/// The event's wording overrides, per language: everything in
/// `presentation.i18n.<lang>` that is not one of [`I18N_FIELDS`].
fn wording(
    presentation: &Map<String, Value>,
) -> BTreeMap<String, BTreeMap<String, String>> {
    let Some(i18n) = presentation.get("i18n").and_then(Value::as_object) else {
        return BTreeMap::new();
    };
    i18n.iter()
        .filter_map(|(language, keys)| {
            let keys: BTreeMap<String, String> = keys
                .as_object()?
                .iter()
                .filter(|(key, _)| !I18N_FIELDS.contains(&key.as_str()))
                .filter_map(|(key, value)| {
                    Some((key.clone(), value.as_str()?.to_string()))
                })
                .collect();
            (!keys.is_empty()).then(|| (language.clone(), keys))
        })
        .collect()
}

/// Parts of the event the plan models, so the base export must not carry them:
/// a base is merged *under* the build, and a blank cell is skipped rather than
/// written, so a description the wizard cleared would come back from the base.
const BASE_EVENT_MODELED: &[&str] = &["annotations", "description"];

/// The export's event row and realm, as the build's base export.
///
/// That is the mechanism `build` already has for "an existing export to inherit
/// platform defaults from": the event's presentation rules the plan has no field
/// for — audio instructions, receipts, accessibility settings and whatever the
/// platform adds next — fill in under the template, and the realm is patched
/// rather than replaced, so its custom authentication flows and locales survive.
///
/// The event, not the other entities: `build` takes the first row of each kind
/// as a base for all of them, which would spread one contest's settings over
/// every contest. The event's `id` stays, because `build_realm` swaps it out of
/// the realm's URLs. The export's `version` stays too, so the rebuilt bundle
/// declares the version the target platform exported, not the build default.
fn base_export(document: &Value, event: &Map<String, Value>) -> Option<Value> {
    let mut event = event.clone();
    for field in BASE_EVENT_MODELED {
        event.remove(*field);
    }
    if let Some(Value::Object(presentation)) = event.get_mut("presentation") {
        presentation.remove("i18n");
    }

    let mut base = Map::new();
    if let Some(realm) = document.get("keycloak_event_realm").filter(|realm| {
        realm.as_object().is_some_and(|realm| !realm.is_empty())
    }) {
        // The source already controls which credentials are included. Preserve
        // supplied settings; never fetch, unmask or invent a credential here.
        base.insert("keycloak_event_realm".to_string(), realm.clone());
    }
    if !event.is_empty() {
        base.insert("election_event".to_string(), Value::Object(event));
    }
    if let Some(version) = document
        .get(VERSION_KEY)
        .and_then(Value::as_str)
        .filter(|version| !version.is_empty())
    {
        base.insert(VERSION_KEY.to_string(), Value::from(version));
    }
    (!base.is_empty()).then_some(Value::Object(base))
}

#[cfg(test)]
#[path = "plan_from_event_tests.rs"]
mod plan_from_event_tests;

/// Everything an election event *archive* carries beside its JSON.
///
/// The bare document is one file and describes one election. The archive around it
/// also holds the census, the candidates' photographs and the support-material
/// files — so a plan read from the archive can be complete where a plan read from
/// the JSON alone cannot, and this is what makes the difference between the two
/// doors worth telling apart.
#[derive(Debug, Default)]
pub struct Beside {
    /// `export_voters-<id>.csv`, verbatim.
    pub voters: Option<String>,
    /// Every `images/…` and `export_S3_files/…` entry, by its entry name.
    pub files: Vec<(String, Vec<u8>)>,
}

/// Fill in what travelled beside the document.
///
/// Separate from [`plan_from_event`] on purpose: reading a zip needs a zip reader,
/// and the mapping itself needs neither that nor a spreadsheet. Keeping them apart
/// is what lets `plan_from_event` compile under `election_config_templates` alone.
pub fn fill_from_archive(
    plan: &mut Blueprint,
    document: &Value,
    beside: &Beside,
    report: &mut Report,
) -> crate::election_config::sources::Sources {
    let mut sources = crate::election_config::sources::Sources::default();
    if let Some(csv) = beside.voters.as_deref() {
        check_census_against_profile(document, csv, report);
        // Beside the plan, not in it: a plan has had nowhere to put a census
        // since version 4, and this door is the one that always brought one.
        let mut people = voters_from_csv(csv, plan, report);
        normalize_election_restrictions(&mut people, document, report);
        if !people.is_empty() {
            sources.census = Some(std::sync::Arc::new(
                crate::election_config::sources::VecCensus::new(people),
            ));
        }
    }
    images_into(plan, document, beside, report);
    materials_into(plan, document, beside, report);
    sources
}

/// Older import archives store election UUIDs where current censuses use
/// external IDs. Resolve only through the accompanying document, never by UUID
/// shape. Unknown values remain intact so later validation fails closed.
fn normalize_election_restrictions(
    people: &mut [PlannedVoter],
    document: &Value,
    report: &mut Report,
) {
    let mut targets: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let elections = array(document, "elections");
    for election in &elections {
        let Some(external) =
            election.get("external_id").and_then(Value::as_str)
        else {
            continue;
        };
        if external.trim().is_empty() {
            continue;
        }
        // Canonical keys participate too: a UUID that is another election's
        // external ID cannot safely be interpreted in either namespace.
        targets.entry(external).or_default().push(external);
        if let Some(id) = election.get("id").and_then(Value::as_str) {
            if !id.is_empty() && id != external {
                targets.entry(id).or_default().push(external);
            }
        }
    }
    for (row, person) in people.iter_mut().enumerate() {
        let Some(raw) = person.extra.get_mut("authorized-election-ids") else {
            continue;
        };
        let canonical = match super::sheet::voter_restriction_text(raw) {
            Ok(value) => value,
            Err(message) => {
                report.push(Problem::error(
                    Code::InvalidValue,
                    format!("voters[{row}].authorized-election-ids"),
                    message,
                ));
                continue;
            }
        };
        let mut normalized = Vec::new();
        for key in canonical.split(super::paths::MULTI_VALUE_SEPARATOR) {
            if key.is_empty() {
                continue;
            }
            match targets.get(key).map(Vec::as_slice) {
                Some([external]) => normalized.push(*external),
                Some(_) => {
                    report.push(Problem::error(
                        Code::DuplicateId,
                        format!("voters[{row}].authorized-election-ids"),
                        format!("election restriction '{key}' is ambiguous in this archive"),
                    ));
                    normalized.push(key);
                }
                None => normalized.push(key),
            }
        }
        *raw = normalized.join(super::emit::MULTI_VALUE_SEPARATOR);
    }
}

/// The census's columns against the realm's user profile.
///
/// **The one cross-check worth making, and only here.** Two artifacts arrived
/// together in one archive, so they can be compared against each other — which is
/// different from a plan carrying a note about what its census *ought* to contain.
/// There is nothing to keep in step, because both sides are files somebody handed
/// over.
///
/// A census column Keycloak has never heard of reaches nobody: the platform drops
/// an attribute its user profile does not declare, with no error and nothing in a
/// log. So an export whose realm does not declare a column its own voters CSV
/// carries is worth one sentence, said where somebody can still ask for a better
/// export.
///
/// A warning, never an error. The wizard's own build declares what the census
/// carries — `build_realm::declare_census_attributes` — so this is a statement
/// about the file that was opened, not about the election that will be built from
/// it.
fn check_census_against_profile(
    document: &Value,
    csv: &str,
    report: &mut Report,
) {
    let Some(declared) = declared_attributes(document) else {
        return;
    };
    let Ok(reader) = super::census_csv::CensusCsv::new(csv) else {
        // Unreadable is `voters_into`'s to report, a line below this one.
        return;
    };

    let missing: Vec<&String> = reader
        .header()
        .columns
        .iter()
        .filter(|column| {
            !super::sources::OWNED.contains(&column.as_str())
                && !declared.iter().any(|name| name == *column)
        })
        .collect();

    if missing.is_empty() {
        return;
    }

    report.push(
        Problem::warning(
            Code::MissingField,
            "voters",
            format!(
                "this export's census has {} that its own realm does not declare \
                 as a user attribute, so the platform it came from was dropping \
                 {}: {}",
                if missing.len() == 1 { "a column" } else { "columns" },
                if missing.len() == 1 { "it" } else { "them" },
                missing
                    .iter()
                    .map(|name| name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )
        .id("census.column-not-declared"),
    );
}

/// The user-profile attribute names an export's realm declares.
///
/// The profile travels as a stringified JSON blob inside a Keycloak component, so
/// it has to be parsed rather than read. `None` when the export carries no realm at
/// all, which is ordinary — there is then nothing to compare against.
fn declared_attributes(document: &Value) -> Option<Vec<String>> {
    let raw = document
        .get("keycloak_event_realm")?
        .get("components")?
        .get("org.keycloak.userprofile.UserProfileProvider")?
        .as_array()?
        .first()?
        .get("config")?
        .get("kc.user.profile.config")?;
    let text = match raw {
        Value::String(text) => text.clone(),
        Value::Array(items) => items.first()?.as_str()?.to_string(),
        _ => return None,
    };
    let profile: Value = serde_json::from_str(&text).ok()?;
    Some(
        profile
            .get("attributes")?
            .as_array()?
            .iter()
            .filter_map(|attribute| {
                attribute.get("name")?.as_str().map(str::to_string)
            })
            .collect(),
    )
}

/// The census, out of the export's own CSV.
fn voters_from_csv(
    csv: &str,
    plan: &Blueprint,
    report: &mut Report,
) -> Vec<PlannedVoter> {
    // Read through the same reader the census screen uses for a dropped file, so
    // an import and a paste disagree about nothing — quoting, blank lines, a
    // trailing newline, a BOM.
    let mut reader = match super::census_csv::CensusCsv::new(csv) {
        Ok(reader) => reader,
        Err(error) => {
            report.push(Problem::warning(
                Code::InvalidValue,
                "voters",
                format!(
                    "the voter list inside this export could not be read, so the \
                     census is empty: {error}"
                ),
            ));
            return Vec::new();
        }
    };

    let columns: Vec<String> = reader.header().columns.clone();
    let at = |name: &str| columns.iter().position(|column| column == name);
    let (username, email) = (at("username"), at("email"));
    if username.is_none() {
        report.push(Problem::warning(
            Code::MissingField,
            "voters",
            "the voter list inside this export has no `username` column, so \
             there is no way to tell one voter from another and the census is \
             empty.",
        ));
        return Vec::new();
    }

    // Columns the wizard has its own field for. Everything else rides in `extra`,
    // which is how a client keeps a reporting breakout column without a code
    // change — the same rule the workbook door follows.
    let known = [
        "username",
        "email",
        "first_name",
        "last_name",
        "area_name",
        "id",
    ];

    // **A password this plan generated is not a password this plan was given.**
    //
    // The build writes a `password` column into the census it exports, and that
    // export is what comes back through this door. Read as an ordinary
    // passthrough column it would land in `extra`, the reopened census would carry
    // it, and `check_passwords` would then refuse the very rebuild this feature
    // exists for: *"this census already carries a `password` column"*. Reported by
    // the wizard as a delivery that could not be re-imported.
    //
    // So a column the recipe would have written is dropped on the way in and
    // derived again on the way out — the same rule `census_csv::DERIVED` follows
    // for the `id` the platform fills in. A password a client
    // *typed* is untouched, because a plan with no recipe drops nothing.
    let ours = plan.passwords.as_ref().is_some_and(|recipe| recipe.ready());

    // The export's CSV names a voter's area by its *name*, because that is the
    // column the platform's own importer reads. A plan keys it by `external_id`
    // (version 3), so this resolves one to the other through the areas the
    // document just gave us. A name nothing matches is kept rather than dropped —
    // `check_census` reports it against the row, which is more use than a voter
    // who silently belongs nowhere.
    let by_name: BTreeMap<String, String> = plan
        .areas
        .iter()
        .map(|area| (area.name.clone(), area.external_id.clone()))
        .collect();

    let pick = |row: &[String], index: Option<usize>| -> String {
        index
            .and_then(|at| row.get(at))
            .cloned()
            .unwrap_or_default()
    };

    let mut people: Vec<super::architect::PlannedVoter> = Vec::new();
    loop {
        let batch = match reader.next_batch(BATCH) {
            Ok(batch) if batch.is_empty() => break,
            Ok(batch) => batch,
            Err(error) => {
                report.push(Problem::warning(
                    Code::InvalidValue,
                    "voters",
                    format!(
                        "the voter list stopped being readable after {} rows: \
                         {error}",
                        people.len()
                    ),
                ));
                break;
            }
        };

        for row in batch {
            let mut extra = BTreeMap::new();
            for (index, column) in columns.iter().enumerate() {
                if known.contains(&column.as_str()) {
                    continue;
                }
                if ours && column == super::password::COLUMN {
                    continue;
                }
                let Some(value) = row.get(index) else {
                    continue;
                };
                if value.is_empty() {
                    continue;
                }
                extra.insert(column.clone(), value.clone());
            }

            let named = pick(&row, at("area_name"));
            people.push(super::architect::PlannedVoter {
                username: pick(&row, username),
                email: pick(&row, email),
                first_name: pick(&row, at("first_name")),
                last_name: pick(&row, at("last_name")),
                area_external_id: by_name.get(&named).cloned().unwrap_or(named),
                extra,
            });
        }
    }

    people
}

/// How many census rows to read at a time. The reader's own unit of work.
const BATCH: usize = 5_000;

/// A candidate's photograph, matched to the entry that carries its bytes.
///
/// **Matched by the identifier the row names, unanchored.** The platform's own
/// exporter prefixes an image entry with twelve characters of tempfile name —
/// `enGgihs9azd5document_…` — so an entry name is only guaranteed to *contain*
/// `document_<id>_`, never to start with it. That is the same rule the importer's
/// `extract_document_uuid` follows, and anchoring here would silently drop every
/// photograph from a real export while passing against one this crate wrote.
fn images_into(
    plan: &mut Blueprint,
    document: &Value,
    beside: &Beside,
    report: &mut Report,
) {
    let wanted: BTreeMap<String, String> = array(document, "candidates")
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|row| {
            let id = row.get("image_document_id").and_then(Value::as_str)?;
            Some((text(row, "external_id"), id.to_string()))
        })
        .collect();
    if wanted.is_empty() {
        return;
    }

    let mut missing = Vec::new();
    for election in &mut plan.elections {
        for contest in &mut election.contests {
            for candidate in &mut contest.candidates {
                let Some(id) = wanted.get(&candidate.external_id) else {
                    continue;
                };
                match found(&beside.files, "images/", id) {
                    Some((name, bytes)) => {
                        candidate.image =
                            Some(super::architect::CandidateImage {
                                file_name: name,
                                bytes,
                            })
                    }
                    None => missing.push(candidate.external_id.clone()),
                }
            }
        }
    }

    if !missing.is_empty() {
        report.push(Problem::warning(
            Code::MissingField,
            "elections",
            format!(
                "this export names a photograph for {} but the archive does not \
                 contain it, so those candidates have none: {}",
                if missing.len() == 1 {
                    "a candidate".to_string()
                } else {
                    format!("{} candidates", missing.len())
                },
                missing.join(", ")
            ),
        ));
    }
}

/// The voter-facing help documents, and the files behind them.
fn materials_into(
    plan: &mut Blueprint,
    document: &Value,
    beside: &Beside,
    report: &mut Report,
) {
    let mut missing = Vec::new();
    for row in array(document, "support_materials")
        .iter()
        .filter_map(Value::as_object)
    {
        let id = text(row, "document_id");
        let presentation = object(row, "presentation");
        let file = found(&beside.files, "export_S3_files/", &id);

        if file.is_none() {
            missing.push(text(row, "external_id"));
        }

        let (file_name, bytes) = file.unwrap_or_default();
        plan.materials.push(super::architect::PlannedMaterial {
            external_id: text(row, "external_id"),
            title: translated(&presentation, "title"),
            kind: text(row, "kind"),
            file_name,
            bytes,
            is_hidden: flag(row, "is_hidden"),
        });
    }

    if !missing.is_empty() {
        report.push(Problem::warning(
            Code::MissingField,
            "materials",
            format!(
                "this export lists support material the archive does not \
                 contain, so those rows have no file behind them: {}",
                missing.join(", ")
            ),
        ));
    }
}

/// The entry under `folder` whose name carries `document_<id>_`, and its bytes.
///
/// Returns the file's own name — everything after `document_<id>_` — rather than
/// the entry name, so a plan rebuilt from this produces the same entry rather than
/// one with a tempfile prefix baked into it.
fn found(
    files: &[(String, Vec<u8>)],
    folder: &str,
    id: &str,
) -> Option<(String, Vec<u8>)> {
    let marker = format!("document_{id}_");
    files.iter().find_map(|(name, bytes)| {
        if !name.starts_with(folder) {
            return None;
        }
        let at = name.find(&marker)?;
        Some((name[at + marker.len()..].to_string(), bytes.clone()))
    })
}

/// The telephone channel's configuration, read back out of the event.
///
/// The three annotations the platform keeps it in are JSON *strings*, so each is
/// parsed rather than deserialised in place. A part that will not parse is
/// dropped rather than failing the import: somebody who hand-edited the IVR
/// config into invalid JSON should still be able to open the event in the wizard
/// and see what is missing, which is the opposite of what refusing the whole file
/// would tell them.
///
/// `None` when the event carries none of the three, so a web-only event read back
/// is byte-identical to one that never had an IVR section.
fn ivr_from_annotations(event: &Map<String, Value>) -> Option<PlannedIvr> {
    let annotations = event.get("annotations").and_then(Value::as_object)?;

    let text = |key: &str| {
        annotations
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|found| !found.is_empty())
    };

    let phone_number = text("ivr:phone-number").unwrap_or_default().to_string();

    // Parsed once and read three ways: `ivr:config` is one document, and
    // parsing it per field would drop the whole thing on a typo in any of them.
    let config = text("ivr:config")
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .unwrap_or(Value::Null);

    let flow = config
        .get("flow")
        .cloned()
        .and_then(|flow| serde_json::from_value::<Vec<IvrPhase>>(flow).ok())
        .unwrap_or_default();

    let retry_limits = config
        .get("retry_limits")
        .cloned()
        .and_then(|limits| {
            serde_json::from_value::<BTreeMap<String, u32>>(limits).ok()
        })
        .unwrap_or_default();

    let assistance_phone = config
        .get("assistance_phone")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();

    let prompts = text("ivr:prompts")
        .and_then(|raw| {
            serde_json::from_str::<BTreeMap<String, BTreeMap<String, String>>>(
                raw,
            )
            .ok()
        })
        .unwrap_or_default();

    if phone_number.is_empty()
        && flow.is_empty()
        && prompts.is_empty()
        && retry_limits.is_empty()
        && assistance_phone.is_empty()
    {
        return None;
    }

    Some(PlannedIvr {
        phone_number,
        flow,
        prompts,
        retry_limits,
        assistance_phone,
    })
}
