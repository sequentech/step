// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! coverage.md, written from the report as coverage.py's `markdown` writes it.

use serde_json::Value as Json;

use super::{py_str, EVIDENCE_CLASSES, INACCESSIBLE_REASONS, ROW_CLASSES, ROW_STATES, VERDICTS};

fn s(value: &Json) -> String {
    py_str(value)
}

fn items(value: &Json) -> Vec<&Json> {
    value
        .as_array()
        .map(|items| items.iter().collect())
        .unwrap_or_default()
}

fn pairs(value: &Json) -> Vec<(&String, &Json)> {
    value
        .as_object()
        .map(|map| map.iter().collect())
        .unwrap_or_default()
}

fn count(counts: &Json, key: &str) -> String {
    counts.get(key).map_or_else(|| "0".to_string(), s)
}

fn separator(n: usize) -> String {
    format!("{}|", "| --- ".repeat(n))
}

/// The per-row table of both credits: the gate's central output.
fn state_lines(report: &Json) -> Vec<String> {
    let counts = &report["states"];
    let totals = pairs(&report["credit_totals"]);
    let mut lines: Vec<String> = vec![
        "## Row states".into(),
        String::new(),
        "Each row and finite level has two credits. Storage: a named passing case writes the value and reads it back, or shows that setting it changes nothing (ignored path). Behaviour: a named passing case observes its effect, or an `unreachable` record proves there is none (reason, file:line and, for `no-behaviour-reader`, the reader search). A row passes when its behaviour is covered, or when a storage contract stands beside proven-absent behaviour; a storage case never counts as behaviour. Every other state fails strict mode.".into(),
        String::new(),
        format!("| {} |", totals.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(" | ")),
        separator(totals.len()),
        format!("| {} |", totals.iter().map(|(_, v)| s(v)).collect::<Vec<_>>().join(" | ")),
        String::new(),
        format!("| {} |", ROW_STATES.join(" | ")),
        separator(ROW_STATES.len()),
        format!(
            "| {} |",
            ROW_STATES.iter().map(|name| count(counts, name)).collect::<Vec<_>>().join(" | ")
        ),
        String::new(),
        "| Row | State | Storage | Behaviour | Levels (storage / behaviour) | Binding | Cases (lane, observation, credit, verdict) and unsupported reason |".into(),
        "| --- | --- | --- | --- | --- | --- | --- |".into(),
    ];
    for record in items(&report["row_states"]) {
        let levels: Vec<String> = pairs(&record["value_credits"])
            .into_iter()
            .map(|(v, c)| format!("`{v}` {} / {}", s(&c["storage"]), s(&c["behaviour"])))
            .collect();
        let levels = if levels.is_empty() {
            "—".to_string()
        } else {
            levels.join(", ")
        };
        let bindings: Vec<String> = items(&record["bindings"])
            .into_iter()
            .map(|b| {
                let b = s(b);
                format!(
                    "`{}`",
                    b.rsplit_once('/').map_or(b.as_str(), |(_, last)| last)
                )
            })
            .collect();
        let binding = format!(
            "{}{}",
            if record["binding_changed"].as_bool().unwrap_or(false) {
                "moved: "
            } else {
                ""
            },
            if bindings.is_empty() {
                "—".to_string()
            } else {
                bindings.join(", ")
            }
        );
        let mut detail = items(&record["cases"])
            .into_iter()
            .map(|c| {
                let value = s(&c["value"]);
                let value_shown = if super::truthy(&c["value"]) {
                    format!(" = {value}")
                } else {
                    String::new()
                };
                let lane = if super::truthy(&c["lane"]) {
                    s(&c["lane"])
                } else {
                    "no lane".to_string()
                };
                format!(
                    "{}{value_shown} ({lane}, {}, {}, {})",
                    s(&c["case"]),
                    s(&c["observation"]),
                    s(&c["credit"]),
                    s(&c["verdict"])
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        if let Some(reason) = record.get("reason").filter(|r| super::truthy(r)) {
            detail = format!(
                "{}unsupported: {}",
                if detail.is_empty() {
                    String::new()
                } else {
                    format!("{detail}; ")
                },
                s(reason)
            );
        }
        let detail = if detail.is_empty() {
            "—".to_string()
        } else {
            detail
        };
        lines.push(format!(
            "| `{}.{}` | {} | {} | {} | {levels} | {binding} | {} |",
            s(&record["scope"]),
            s(&record["field"]),
            s(&record["state"]),
            s(&record["storage"]),
            s(&record["behaviour"]),
            detail.replace('|', "/")
        ));
    }
    lines.push(String::new());
    lines
}

fn only_lines(title: &str, intro: &str, levels: &Json) -> Vec<String> {
    let mut lines = vec![
        format!("## {title}"),
        String::new(),
        intro.to_string(),
        String::new(),
    ];
    let listed = items(levels);
    if listed.is_empty() {
        lines.extend(["None.".to_string(), String::new()]);
        return lines;
    }
    lines.extend(["| Row | Level | Cases |".to_string(), separator(3)]);
    for item in listed {
        let cases: Vec<String> = items(&item["cases"])
            .into_iter()
            .map(|c| format!("{} ({})", s(&c["case"]), s(&c["suite"])))
            .collect();
        lines.push(format!(
            "| `{}` | `{}` | {} |",
            s(&item["row"]),
            s(&item["level"]),
            cases.join("; ").replace('|', "/")
        ));
    }
    lines.push(String::new());
    lines
}

/// The credit split: levels per kind of case, then the admin-only and storage-only levels.
fn split_lines(report: &Json) -> Vec<String> {
    let split = &report["credit_split"];
    let counts = pairs(&split["levels"]);
    let mut lines = vec![
        "## Credit split".into(),
        String::new(),
        "Each finite level by the strongest kind of case the evidence names for it, whatever the verdict: runtime (a portal, service, tally or core-library case observes it), refused, unreachable (a record proves no behaviour), admin-only (only the admin form observes it), storage-only (only a read-back), missing. The split never changes a row state.".into(),
        String::new(),
        format!("| {} |", counts.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(" | ")),
        separator(counts.len()),
        format!("| {} |", counts.iter().map(|(_, v)| s(v)).collect::<Vec<_>>().join(" | ")),
        String::new(),
    ];
    lines.extend(only_lines(
        "Covered only through the admin form",
        "Levels whose only cases save them in the admin form; no portal, service, tally or core-library case observes what they change.",
        &split["admin_only"],
    ));
    lines.extend(only_lines(
        "Covered only by storage read-back",
        "Levels whose only cases write them and read them back; nothing observes what they change, and no record proves there is nothing to observe.",
        &split["storage_only"],
    ));
    lines
}

/// The variant check: problems, then each enum and the state of each variant.
fn variant_lines(report: &Json) -> Vec<String> {
    if report["enum_variants"].is_null() {
        return Vec::new();
    }
    let mut lines = vec![
        "## Rust enum variants".into(),
        String::new(),
        "Each row of finite levels against the serialized variants of its Rust enum (`coverage/rust-enums/<product>.json`, mapped through the struct field or `coverage/enum-map.json`). A variant without a level needs an unreachable record; a level that names no variant is an error. Either fails every mode.".into(),
        String::new(),
    ];
    let problems = items(&report["enum_variant_problems"]);
    if problems.is_empty() {
        lines.extend(["Every variant is documented or recorded as unreachable, and every level names a variant.".to_string(), String::new()]);
    } else {
        for problem in problems {
            lines.push(format!("- {}", s(problem)));
        }
        lines.push(String::new());
    }
    lines.extend([
        "| Enum | Rows | Variants (state) |".to_string(),
        separator(3),
    ]);
    for item in items(&report["enum_variants"]["enums"]) {
        let rows: Vec<String> = items(&item["rows"])
            .into_iter()
            .map(|r| format!("`{}`", s(r)))
            .collect();
        let variants: Vec<String> = items(&item["variants"])
            .into_iter()
            .map(|v| {
                let documented = if v["documented"].as_bool().unwrap_or(false) {
                    ""
                } else {
                    ", undocumented"
                };
                format!("`{}` {}{documented}", s(&v["variant"]), s(&v["state"]))
            })
            .collect();
        lines.push(format!(
            "| `{}` | {} | {} |",
            s(&item["enum"]),
            rows.join(", "),
            variants.join(", ")
        ));
    }
    lines.push(String::new());
    lines
}

/// coverage.md.
pub fn markdown(report: &Json) -> String {
    let index = &report["index"];
    let expected = &index["expected"];
    let totals = pairs(&report["totals"]);
    let outputs: Vec<String> = pairs(&report["outputs"])
        .into_iter()
        .map(|(p, n)| format!("`{p}` ({})", s(n)))
        .collect();
    let mut lines: Vec<String> = vec![
        "# Configuration battery coverage".into(),
        String::new(),
        format!(
            "Denominator: **{}** {} rows in {} scopes, with **{}** finite domains and **{}** levels, read at run time from `{}` (pinned {} / {} / {} / {}; {} rows of the other branch only excluded). Evidence entries never form a denominator.",
            s(&report["denominator"]),
            s(&index["branch"]),
            s(&index["release_scopes"]),
            s(&index["finite_domains"]),
            s(&index["release_levels"]),
            s(&index["path"]),
            s(&expected["rows"]),
            s(&expected["scopes"]),
            s(&expected["domains"]),
            s(&expected["levels"]),
            s(&index["excluded_release_only_rows"]),
        ),
        String::new(),
    ];
    lines.extend(state_lines(report));
    lines.extend(split_lines(report));
    lines.extend(variant_lines(report));
    lines.extend([
        format!(
            "Run scope: **{}**. Cases outside it are NOT RUN in their own column.",
            s(&report["scope"])
        ),
        String::new(),
        format!(
            "Robot outputs (executed tests): {}.",
            if outputs.is_empty() {
                "none".to_string()
            } else {
                outputs.join(", ")
            }
        ),
        String::new(),
        format!("| {} |", totals.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(" | ")),
        separator(totals.len()),
        format!("| {} |", totals.iter().map(|(_, v)| s(v)).collect::<Vec<_>>().join(" | ")),
        String::new(),
        "A row is verified only by a passing observed or read-back case; unreachable rows are counted apart and never verified.".into(),
        String::new(),
        "## Rows by class".into(),
        String::new(),
        format!("| {} |", ROW_CLASSES.join(" | ")),
        separator(ROW_CLASSES.len()),
        format!(
            "| {} |",
            ROW_CLASSES
                .iter()
                .map(|c| count(&report["rows_by_class"], c))
                .collect::<Vec<_>>()
                .join(" | ")
        ),
        String::new(),
        "## Strongest evidence".into(),
        String::new(),
        "Each row and each finite level is counted once, by its strongest entry: behaviour observed, admin authoring only, a refused invalid value only (by the import or by the core library), or a read-back only. Declared counts every entry; passing counts only entries whose case passed in this run.".into(),
        String::new(),
        format!("| | {} |", EVIDENCE_CLASSES.join(" | ")),
        separator(EVIDENCE_CLASSES.len() + 1),
    ]);
    for unit in ["rows", "values"] {
        for kind in ["declared", "verified"] {
            let counts = &report[format!("{unit}_by_evidence").as_str()][kind];
            let label = if unit == "rows" {
                "Rows"
            } else {
                "Finite levels"
            };
            lines.push(format!(
                "| {label}, {kind} | {} |",
                EVIDENCE_CLASSES
                    .iter()
                    .map(|c| count(counts, c))
                    .collect::<Vec<_>>()
                    .join(" | ")
            ));
        }
    }
    let account = &report["integration"];
    lines.extend([
        String::new(),
        "## Integration account".into(),
        String::new(),
        format!(
            "Only cases of the stack and browser lanes count here; a lane-core pass never does, and a row's kind never excuses it. The only exception is an `unreachable` entry with a reason ({}) and a file:line rationale or a named external system.",
            INACCESSIBLE_REASONS.join(", ")
        ),
        String::new(),
        format!(
            "Raw, before any exception: rows with stack or browser evidence {}/{} declared, {}/{} passing; finite levels {}/{} declared, {}/{} passing.",
            s(&account["rows_with_integration"]["declared"]),
            s(&account["rows"]),
            s(&account["rows_with_integration"]["verified"]),
            s(&account["rows"]),
            s(&account["values_with_integration"]["declared"]),
            s(&account["values"]),
            s(&account["values_with_integration"]["verified"]),
            s(&account["values"]),
        ),
        String::new(),
        "| | Rows, all lanes | Rows, stack and browser | Finite levels, all lanes (native) | Finite levels, stack and browser (integration) |".into(),
        separator(5),
    ]);
    for kind in ["declared", "verified"] {
        for c in EVIDENCE_CLASSES {
            lines.push(format!(
                "| {c}, {kind} | {} | {} | {} | {} |",
                s(&report["rows_by_evidence"][kind][c]),
                s(&account["rows_by_evidence"][kind][c]),
                s(&report["values_by_evidence"][kind][c]),
                s(&account["values_by_evidence"][kind][c]),
            ));
        }
    }
    for kind in ["declared", "verified"] {
        let gaps = &account["gaps"][kind];
        let (rows, values) = (items(&gaps["rows"]), items(&gaps["values"]));
        lines.extend([
            String::new(),
            format!(
                "Integration gaps, {kind}: {} rows, {} finite levels",
                rows.len(),
                values.len()
            ),
            String::new(),
        ]);
        lines.extend(rows.into_iter().map(|name| format!("- `{}`", s(name))));
        lines.extend(
            values
                .into_iter()
                .map(|item| format!("- `{}` = {}", s(&item[0]), s(&item[1]))),
        );
    }
    let inaccessible = &account["inaccessible"];
    let (rows, values) = (items(&inaccessible["rows"]), items(&inaccessible["values"]));
    lines.extend([
        String::new(),
        format!(
            "Inaccessible on the stack and in the portals: {} rows, {} further finite levels",
            rows.len(),
            values.len()
        ),
        String::new(),
    ]);
    lines.extend(
        rows.into_iter()
            .map(|item| format!("- `{}`: {}", s(&item[0]), s(&item[1]))),
    );
    lines.extend(
        values
            .into_iter()
            .map(|item| format!("- `{}` = {}: {}", s(&item[0]), s(&item[1]), s(&item[2]))),
    );
    lines.extend([
        String::new(),
        "## Evidence entries by declared state and verdict".into(),
        String::new(),
    ]);
    let mut columns: Vec<&str> = VERDICTS.to_vec();
    columns.extend(["outside run scope", "no case"]);
    lines.push(format!("| State | {} |", columns.join(" | ")));
    lines.push(separator(columns.len() + 1));
    for (state, counts) in pairs(&report["entries_by_state_and_verdict"]) {
        lines.push(format!(
            "| {state} | {} |",
            columns
                .iter()
                .map(|c| count(counts, c))
                .collect::<Vec<_>>()
                .join(" | ")
        ));
    }
    lines.extend([
        String::new(),
        "## Evidence entries by layer and verdict".into(),
        String::new(),
        format!("| Layer | {} |", columns.join(" | ")),
        separator(columns.len() + 1),
    ]);
    for (layer, counts) in pairs(&report["entries_by_layer_and_verdict"]) {
        lines.push(format!(
            "| {layer} | {} |",
            columns
                .iter()
                .map(|c| count(counts, c))
                .collect::<Vec<_>>()
                .join(" | ")
        ));
    }
    lines.extend([
        String::new(),
        "## Scopes".into(),
        String::new(),
        format!("| Scope | Rows | {} |", ROW_CLASSES.join(" | ")),
        separator(ROW_CLASSES.len() + 2),
    ]);
    for (scope, counts) in pairs(&report["scopes"]) {
        let mut cells = vec![count(counts, "rows")];
        cells.extend(ROW_CLASSES.iter().map(|c| count(counts, c)));
        lines.push(format!("| `{scope}` | {} |", cells.join(" | ")));
    }
    let defects = items(&report["known_defects"]);
    if !defects.is_empty() {
        lines.extend([
            String::new(),
            "## Known functional defects (failing, not coverage)".into(),
            String::new(),
        ]);
        lines.extend(defects.into_iter().map(|d| {
            format!(
                "- `{}.{}` = {}: {} ({})",
                s(&d["scope"]),
                s(&d["field"]),
                s(&d["value"]),
                s(&d["case"]),
                s(&d["suite"])
            )
        }));
    }
    lines.extend([
        String::new(),
        "## Fields".into(),
        String::new(),
        "| Scope | Field | Row class | Value | Layer | State | Verdict | Robot case or rationale |"
            .into(),
        "| --- | --- | --- | --- | --- | --- | --- | --- |".into(),
    ]);
    for row in items(&report["rows"]) {
        let head = format!(
            "| `{}` | `{}` | {} ({}) ",
            s(&row["scope"]),
            s(&row["field"]),
            s(&row["class"]),
            s(&row["evidence"]["verified"])
        );
        let entries = items(&row["entries"]);
        if entries.is_empty() {
            lines.push(format!("{head}| | | | | |"));
        }
        for entry in entries {
            let case = &entry["case_result"];
            let verdict = if case.is_null() {
                String::new()
            } else if case["in_scope"].as_bool().unwrap_or(false) {
                s(&case["verdict"])
            } else {
                "NOT RUN (outside run scope)".into()
            };
            let detail = if entry["state"] == "unreachable" {
                s(&entry["rationale"])
            } else {
                entry.get("case").map_or_else(String::new, s)
            };
            lines.push(format!(
                "{head}| {} | {} | {} | {verdict} | {detail} |",
                s(&entry["value"]),
                s(&entry["layer"]),
                s(&entry["state"])
            ));
        }
        for (value, class) in pairs(&row["value_classes"]) {
            let class = s(class);
            if class != "verified" && class != "unreachable" {
                lines.push(format!("{head}| {value} | | | {class} | declared value |"));
            }
        }
    }
    for family in items(&report["families"]) {
        let name = family
            .get("name")
            .filter(|n| super::truthy(n))
            .unwrap_or(&family["family"]);
        lines.extend([
            String::new(),
            format!("## Family {}", s(name)),
            String::new(),
            "A pair listed with rows only co-occurs there; matched controls and four corners carry the effect evidence.".into(),
            String::new(),
        ]);
        if let Some(layered) = family.get("by_layer").filter(|l| super::truthy(l)) {
            lines.push("| Layer | Rows | Rows passing | Pairs | Pairs passing |".into());
            lines.push("| --- | --- | --- | --- | --- |".into());
            for (name, rows) in pairs(&layered["rows"]) {
                lines.push(format!(
                    "| {name} | {} | {} | {} | {} |",
                    s(rows),
                    s(&layered["rows_passing"][name.as_str()]),
                    s(&layered["pairs"][name.as_str()]),
                    s(&layered["pairs_passing"][name.as_str()])
                ));
            }
            lines.extend([
                String::new(),
                format!(
                    "{} feasible pairs; {} only in open rules and {} infeasible, never counted as coverage; {} open rules.",
                    s(&layered["feasible_pairs"]),
                    s(&layered["pairs_only_in_open_rules"]),
                    s(&layered["infeasible_pairs"]),
                    s(&layered["open_rules"])
                ),
                String::new(),
            ]);
        }
        for (row, verdict) in pairs(family.get("rows").unwrap_or(&Json::Null)) {
            lines.push(format!("- Row {row}: {}", s(verdict)));
        }
        for pair in items(family.get("pairs").unwrap_or(&Json::Null)) {
            let rows = items(&pair["rows"]);
            let open = items(&pair["open_rules"]);
            let place = if !rows.is_empty() {
                rows.iter().map(|r| s(r)).collect::<Vec<_>>().join(", ")
            } else if !open.is_empty() {
                format!(
                    "present, open rule ({})",
                    open.iter().map(|r| s(r)).collect::<Vec<_>>().join(", ")
                )
            } else if pair["infeasible"].as_bool().unwrap_or(false) {
                "infeasible".into()
            } else {
                "absent".into()
            };
            lines.push(format!(
                "- Pair {}={} with {}={}: {place}",
                s(&pair["factors"][0]),
                s(&pair["levels"][0]),
                s(&pair["factors"][1]),
                s(&pair["levels"][1])
            ));
        }
        for refusal in items(family.get("refusals").unwrap_or(&Json::Null)) {
            lines.push(format!(
                "- Refusal: {}: {}",
                refusal.get("case").map_or_else(|| "None".into(), s),
                s(&refusal["verdict"])
            ));
        }
        let open = items(family.get("open_rules").unwrap_or(&Json::Null));
        if !open.is_empty() {
            lines.extend([
                String::new(),
                "Needs a product decision (open rules: recorded behaviour, never coverage):".into(),
                String::new(),
            ]);
            lines.extend(open.into_iter().map(|r| {
                format!(
                    "- {}: {} (case {}: {})",
                    s(&r["id"]),
                    s(&r["question"]),
                    super::repr(&r["case"]),
                    s(&r["verdict"])
                )
            }));
        }
    }
    let problems = items(&report["problems"]);
    lines.extend([
        String::new(),
        format!("## Structural problems ({})", problems.len()),
        String::new(),
    ]);
    if problems.is_empty() {
        lines.push("None.".into());
    }
    lines.extend(problems.into_iter().map(|p| format!("- {}", s(p))));
    let failures = items(&report["failures"]);
    lines.extend([
        String::new(),
        format!("## Not verified in this run's scope ({})", failures.len()),
        String::new(),
    ]);
    if failures.is_empty() {
        lines.push("None.".into());
    }
    lines.extend(failures.into_iter().map(|f| format!("- {}", s(f))));
    lines.join("\n") + "\n"
}
