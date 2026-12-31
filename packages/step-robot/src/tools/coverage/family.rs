// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! A family file: five real factors, every feasible pair in rows, matched
//! controls and four corners, each row's case in the lane of its layer.

use std::collections::BTreeSet;
use std::path::Path;

use indexmap::IndexMap;
use serde_json::{json, Map, Value as Json};

use super::{dumps, get, py_str, relative, repr, truthy, Gate, RunScope, Verdicts};

/// Where a family row's case checks it.
pub const FAMILY_LAYERS: [&str; 3] = ["core", "service", "portal"];
const FAMILY_LAYERS_REPR: &str = "('core', 'service', 'portal')";

/// The lists of a family whose items may name the one product they hold for.
const FAMILY_LISTS: [&str; 5] = [
    "rows",
    "open_rules",
    "matched_controls",
    "four_corners",
    "refusals",
];

fn family_lane(layer: &str) -> &'static str {
    match layer {
        "core" => "lane-core",
        "service" => "lane-stack",
        _ => "lane-browser",
    }
}

/// `item.get(key, default)`: a present key wins even when its value is null.
fn get_or<'a>(item: &'a Json, key: &str, default: Option<&'a Json>) -> Option<&'a Json> {
    match item.as_object().and_then(|map| map.get(key)) {
        Some(value) => Some(value),
        None => default,
    }
}

/// `{k: json.dumps(v) for k, v in given.items()}`.
fn dumped(given: Option<&Json>) -> IndexMap<String, String> {
    given
        .and_then(Json::as_object)
        .map(|map| map.iter().map(|(k, v)| (k.clone(), dumps(v))).collect())
        .unwrap_or_default()
}

fn key_set(given: Option<&Json>) -> BTreeSet<String> {
    given
        .and_then(Json::as_object)
        .map(|map| map.keys().cloned().collect())
        .unwrap_or_default()
}

fn list(item: Option<&Json>) -> Vec<&Json> {
    item.filter(|value| truthy(value))
        .and_then(Json::as_array)
        .map(|items| items.iter().collect())
        .unwrap_or_default()
}

/// The key a dict keyed by a JSON value uses, as `json.dumps` writes it.
fn json_key(identifier: &Json) -> String {
    match identifier {
        Json::String(text) => text.clone(),
        Json::Null => "null".into(),
        Json::Bool(flag) => flag.to_string(),
        other => dumps(other),
    }
}

fn identity(identifier: &Json) -> String {
    dumps(identifier)
}

/// `check_family` of coverage.py.
pub fn check_family(gate: &Gate, path: &Path, verdicts: &Verdicts, scope: &RunScope) -> Json {
    let place = relative(path);
    let mut errors: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let family: Json = match crate::libraries::py::json_loads(&text) {
        Ok(family) => family,
        Err(error) => {
            let message = error
                .message
                .strip_prefix("JSONDecodeError: ")
                .unwrap_or(&error.message)
                .to_string();
            return json!({"family": place, "errors": [format!("{place}: not JSON ({message})")], "failures": []});
        }
    };
    let factors = list(get(&family, "factors"));
    let names: Vec<Json> = factors
        .iter()
        .map(|factor| get(factor, "name").cloned().unwrap_or(Json::Null))
        .collect();
    let name_keys: Vec<String> = names.iter().map(json_key).collect();
    let distinct: BTreeSet<String> = names.iter().map(identity).collect();
    if factors.len() != 5 || distinct.len() != 5 {
        errors.push(format!(
            "{place}: a family needs exactly five distinct factors"
        ));
    }
    let mut levels: IndexMap<String, (Json, Vec<String>)> = IndexMap::new();
    for (factor, name) in factors.iter().zip(&names) {
        let dumped_levels = list(get(factor, "levels")).into_iter().map(dumps).collect();
        levels.insert(json_key(name), (name.clone(), dumped_levels));
    }
    for (name, values) in levels.values() {
        if values.len() < 2 {
            errors.push(format!(
                "{place}: factor {} needs at least two levels",
                py_str(name)
            ));
        }
    }
    if !get(&family, "fixed_intention").is_some_and(truthy) {
        errors.push(format!("{place}: missing fixed_intention"));
    }
    let suite = get(&family, "suite").cloned();
    for key in FAMILY_LISTS {
        for item in list(get(&family, key)) {
            errors.extend(Gate::unknown_product(item, &format!("{place}: {key}")));
        }
    }
    let mine = |key: &str| -> Vec<Json> {
        list(get(&family, key))
            .into_iter()
            .filter(|item| gate.for_this_product(item))
            .cloned()
            .collect()
    };
    let (family_rows, family_open, controls, corners, family_refusals) = (
        mine("rows"),
        mine("open_rules"),
        mine("matched_controls"),
        mine("four_corners"),
        mine("refusals"),
    );
    let mut rows: IndexMap<String, (Json, Json)> = IndexMap::new();
    for row in &family_rows {
        let identifier = get(row, "id").cloned().unwrap_or(Json::Null);
        if rows.contains_key(&identity(&identifier)) {
            errors.push(format!(
                "{place}: two rows have the id {}",
                py_str(&identifier)
            ));
        }
        rows.insert(identity(&identifier), (identifier, row.clone()));
    }
    let name_set: BTreeSet<String> = name_keys.iter().cloned().collect();
    let mut settings: IndexMap<String, IndexMap<String, String>> = IndexMap::new();
    let mut row_verdicts: IndexMap<String, (Json, String)> = IndexMap::new();
    let require = |errors: &mut Vec<String>,
                   failures: &mut Vec<String>,
                   kind: &str,
                   identifier: &Json,
                   case_suite: Option<&Json>,
                   case: Option<&Json>|
     -> String {
        let result = gate.case_of(case_suite, case, verdicts, scope);
        match result {
            None => {
                errors.push(format!(
                    "{place}: {kind} {} names no existing case",
                    py_str(identifier)
                ));
                "MISSING".into()
            }
            Some(found) if found.verdict == "MISSING" => {
                errors.push(format!(
                    "{place}: {kind} {} names no existing case",
                    py_str(identifier)
                ));
                "MISSING".into()
            }
            Some(found) => {
                if found.in_scope && found.verdict != "PASS" {
                    failures.push(format!(
                        "{place}: {kind} {} ({}) is {}",
                        py_str(identifier),
                        case.map_or_else(|| "None".to_string(), py_str),
                        found.verdict
                    ));
                }
                if found.in_scope {
                    found.verdict
                } else {
                    "NOT RUN (outside run scope)".into()
                }
            }
        }
    };
    for (key, (identifier, row)) in &rows {
        let given = get(row, "settings").filter(|value| truthy(value));
        let shown = py_str(identifier);
        if key_set(given) != name_set {
            errors.push(format!("{place}: row {shown} must set every factor"));
        }
        let set = dumped(given);
        for (name, value) in &set {
            if let Some((_, declared)) = levels.get(name) {
                if !declared.contains(value) {
                    errors.push(format!(
                        "{place}: row {shown} uses undeclared level {value} of {name}"
                    ));
                }
            }
        }
        settings.insert(key.clone(), set);
        if !get(row, "expected").is_some_and(truthy) {
            errors.push(format!(
                "{place}: row {shown} has no literal expected outcome"
            ));
        }
        let state = get(row, "state");
        if !state.and_then(Json::as_str).is_some_and(|state| {
            ["configured", "read back", "observed", "unreachable"].contains(&state)
        }) {
            errors.push(format!(
                "{place}: row {shown} has state {}",
                state.map_or_else(|| "None".into(), repr)
            ));
        }
        let case_suite = get_or(row, "suite", suite.as_ref());
        let verdict = require(
            &mut errors,
            &mut failures,
            "row",
            identifier,
            case_suite,
            get(row, "case"),
        );
        row_verdicts.insert(key.clone(), (identifier.clone(), verdict));
        match row.as_object().and_then(|map| map.get("layer")) {
            None => errors.push(format!(
                "{place}: row {shown} has no layer, one of {FAMILY_LAYERS_REPR}"
            )),
            Some(layer) if !layer.as_str().is_some_and(|l| FAMILY_LAYERS.contains(&l)) => errors
                .push(format!(
                    "{place}: row {shown} has layer {}, not one of {FAMILY_LAYERS_REPR}",
                    repr(layer)
                )),
            Some(layer) => {
                let layer = layer.as_str().unwrap_or_default();
                let lane = family_lane(layer);
                if let Some(case) = gate.case_of(case_suite, get(row, "case"), verdicts, scope) {
                    if case.verdict != "MISSING" && !case.tags.iter().any(|tag| tag == lane) {
                        let mut tags: Vec<String> = case
                            .tags
                            .iter()
                            .filter(|tag| tag.starts_with("lane-"))
                            .cloned()
                            .collect();
                        tags.sort();
                        if tags.is_empty() {
                            tags.push("no lane tag".into());
                        }
                        errors.push(format!(
                            "{place}: row {shown} has layer {}, but its case carries {}, not {lane}",
                            crate::libraries::py::repr_str(layer),
                            tags.join(", ")
                        ));
                    }
                }
            }
        }
    }
    let mut open_settings: IndexMap<String, IndexMap<String, String>> = IndexMap::new();
    let mut open_ids: IndexMap<String, Json> = IndexMap::new();
    let mut open_rules: Vec<Json> = Vec::new();
    for row in &family_open {
        let identifier = get(row, "id").cloned().unwrap_or(Json::Null);
        let key = identity(&identifier);
        let shown = py_str(&identifier);
        let given = get(row, "settings").filter(|value| truthy(value));
        if rows.contains_key(&key) || open_settings.contains_key(&key) {
            errors.push(format!("{place}: open rule {shown} repeats a row id"));
        }
        if key_set(given) != name_set {
            errors.push(format!("{place}: open rule {shown} must set every factor"));
        }
        open_settings.insert(key.clone(), dumped(given));
        open_ids.insert(key, identifier.clone());
        let case = gate.case_of(
            get_or(row, "suite", suite.as_ref()),
            get(row, "case"),
            verdicts,
            scope,
        );
        if case.as_ref().is_none_or(|case| case.verdict == "MISSING") {
            errors.push(format!("{place}: open rule {shown} names no existing case"));
        }
        let verdict = match &case {
            None => "MISSING".to_string(),
            Some(case) if case.in_scope => case.verdict.clone(),
            Some(_) => "NOT RUN (outside run scope)".to_string(),
        };
        let question = [get(row, "question"), get(row, "expected")]
            .into_iter()
            .flatten()
            .find(|value| truthy(value))
            .cloned()
            .unwrap_or_else(|| json!(""));
        open_rules.push(json!({
            "id": identifier,
            "case": get(row, "case").cloned().unwrap_or(Json::Null),
            "question": question,
            "verdict": verdict,
        }));
    }
    let infeasible: Vec<IndexMap<String, String>> = list(get(&family, "infeasible_pairs"))
        .into_iter()
        .filter(|item| get(item, "reason").is_some_and(truthy))
        .map(|item| dumped(get(item, "factors")))
        .collect();
    let mut pairs: Vec<(Json, Vec<String>, Vec<String>, bool)> = Vec::new();
    for (i, first) in names.iter().enumerate() {
        for second in &names[i + 1..] {
            let (first_key, second_key) = (json_key(first), json_key(second));
            let first_levels = levels
                .get(&first_key)
                .map(|l| l.1.clone())
                .unwrap_or_default();
            let second_levels = levels
                .get(&second_key)
                .map(|l| l.1.clone())
                .unwrap_or_default();
            for a in &first_levels {
                for b in &second_levels {
                    let matches = |s: &IndexMap<String, String>| {
                        s.get(&first_key) == Some(a) && s.get(&second_key) == Some(b)
                    };
                    let mut present: Vec<String> = settings
                        .iter()
                        .filter(|(_, s)| matches(s))
                        .map(|(key, _)| key.clone())
                        .collect();
                    let id_of = |key: &String| py_str(&rows[key].0);
                    present.sort_by(|x, y| {
                        let (x, y) = (id_of(x), id_of(y));
                        (x.chars().count(), x).cmp(&(y.chars().count(), y))
                    });
                    let mut wanted = IndexMap::new();
                    wanted.insert(first_key.clone(), a.clone());
                    wanted.insert(second_key.clone(), b.clone());
                    let excused = infeasible.iter().any(|item| {
                        item.len() == wanted.len()
                            && wanted.iter().all(|(k, v)| item.get(k) == Some(v))
                    });
                    let mut undecided: Vec<String> = open_settings
                        .iter()
                        .filter(|(_, s)| matches(s))
                        .map(|(key, _)| py_str(&open_ids[key]))
                        .collect();
                    undecided.sort();
                    if present.is_empty() && !excused && undecided.is_empty() {
                        errors.push(format!(
                            "{place}: pair {}={a}, {}={b} is in no row",
                            py_str(first),
                            py_str(second)
                        ));
                    }
                    let present_ids = present.iter().map(|key| rows[key].0.clone()).collect();
                    pairs.push((
                        json!({
                            "factors": [first, second],
                            "levels": [a, b],
                            "rows": Json::Array(present_ids),
                            "open_rules": undecided.clone(),
                            "infeasible": excused,
                        }),
                        present,
                        undecided,
                        excused,
                    ));
                }
            }
        }
    }
    for control in &controls {
        let row_key = get(control, "row")
            .map(identity)
            .unwrap_or_else(|| "null".into());
        let partner_key = get(control, "partner")
            .map(identity)
            .unwrap_or_else(|| "null".into());
        let shown = |key: &str| get(control, key).map_or_else(|| "None".to_string(), py_str);
        if open_settings.contains_key(&row_key) || open_settings.contains_key(&partner_key) {
            errors.push(format!(
                "{place}: matched control {} uses an open-rule row",
                shown("row")
            ));
            continue;
        }
        let (Some(one), Some(two)) = (settings.get(&row_key), settings.get(&partner_key)) else {
            errors.push(format!(
                "{place}: matched control {} names unknown rows",
                repr(control)
            ));
            continue;
        };
        let mut different: Vec<String> = name_keys
            .iter()
            .filter(|k| one.get(*k) != two.get(*k))
            .cloned()
            .collect();
        different.sort();
        let factor = get(control, "factor");
        if !(different.len() == 1 && factor.and_then(Json::as_str) == Some(different[0].as_str())) {
            errors.push(format!(
                "{place}: rows {} and {} differ in {}",
                shown("row"),
                shown("partner"),
                crate::libraries::py::repr_list(&different)
            ));
        }
        if !get(control, "must_differ").is_some_and(truthy)
            || !get(control, "must_equal").is_some_and(truthy)
        {
            errors.push(format!(
                "{place}: matched control {} needs must_differ and must_equal",
                shown("row")
            ));
        }
    }
    if corners.is_empty() {
        errors.push(format!("{place}: no four-corner interaction"));
    }
    for corner in &corners {
        let pair = list(get(corner, "factors"));
        let ids = list(get(corner, "rows"));
        let chosen: Vec<Option<&IndexMap<String, String>>> =
            ids.iter().map(|id| settings.get(&identity(id))).collect();
        if pair.len() != 2 || ids.len() != 4 || chosen.iter().any(Option::is_none) {
            errors.push(format!(
                "{place}: four-corner {} needs two factors and four known rows",
                repr(corner)
            ));
            continue;
        }
        let pair_keys: Vec<String> = pair.iter().map(|p| json_key(p)).collect();
        let others: BTreeSet<Vec<(String, String)>> = chosen
            .iter()
            .flatten()
            .map(|s| {
                let mut rest: Vec<(String, String)> = s
                    .iter()
                    .filter(|(k, _)| !pair_keys.contains(k))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                rest.sort();
                rest
            })
            .collect();
        let cells: BTreeSet<(Option<String>, Option<String>)> = chosen
            .iter()
            .flatten()
            .map(|s| (s.get(&pair_keys[0]).cloned(), s.get(&pair_keys[1]).cloned()))
            .collect();
        if others.len() != 1 || cells.len() != 4 {
            errors.push(format!(
                "{place}: four-corner on {} must vary only those two factors over four cells",
                repr(&Json::Array(pair.into_iter().cloned().collect()))
            ));
        }
    }
    let layer_of = |key: &String| -> Option<String> {
        get(&rows[key].1, "layer")
            .and_then(Json::as_str)
            .map(str::to_string)
    };
    let count = |test: &dyn Fn(&str) -> usize| -> Map<String, Json> {
        FAMILY_LAYERS
            .iter()
            .map(|name| ((*name).to_string(), json!(test(name))))
            .collect()
    };
    let passing = |key: &String| row_verdicts.get(key).is_some_and(|(_, v)| v == "PASS");
    let by_layer = json!({
        "rows": count(&|name| rows.keys().filter(|k| layer_of(k).as_deref() == Some(name)).count()),
        "rows_passing": count(&|name| rows.keys().filter(|k| layer_of(k).as_deref() == Some(name) && passing(k)).count()),
        "pairs": count(&|name| pairs.iter().filter(|p| p.1.iter().any(|k| layer_of(k).as_deref() == Some(name))).count()),
        "pairs_passing": count(&|name| pairs.iter().filter(|p| p.1.iter().any(|k| layer_of(k).as_deref() == Some(name) && passing(k))).count()),
        "feasible_pairs": pairs.iter().filter(|p| !p.3).count(),
        "pairs_only_in_open_rules": pairs.iter().filter(|p| p.1.is_empty() && !p.2.is_empty()).count(),
        "infeasible_pairs": pairs.iter().filter(|p| p.3 && p.1.is_empty()).count(),
        "open_rules": open_rules.len(),
    });
    let mut refusals = Vec::new();
    for refusal in &family_refusals {
        let case = get(refusal, "case").cloned().unwrap_or(Json::Null);
        let verdict = require(
            &mut errors,
            &mut failures,
            "refusal",
            &case,
            get_or(refusal, "suite", suite.as_ref()),
            get(refusal, "case"),
        );
        let mut item = refusal.as_object().cloned().unwrap_or_default();
        item.insert("verdict".into(), json!(verdict));
        refusals.push(Json::Object(item));
    }
    let row_map: Map<String, Json> = row_verdicts
        .values()
        .map(|(identifier, verdict)| (json_key(identifier), json!(verdict)))
        .collect();
    json!({
        "family": place,
        "name": get(&family, "name").cloned().unwrap_or(Json::Null),
        "factors": names,
        "errors": errors,
        "failures": failures,
        "rows": row_map,
        "pairs": pairs.into_iter().map(|p| p.0).collect::<Vec<_>>(),
        "refusals": refusals,
        "open_rules": open_rules,
        "by_layer": by_layer,
    })
}
