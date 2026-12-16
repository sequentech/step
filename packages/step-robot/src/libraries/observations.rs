// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! How the browser lane names what it saw, so cases can compare literal text.
//! Ported from `scripts/e2e/robot/battery/portal/observations.py`; none of it
//! touches a page.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Map, Value as Json};

use super::py::{self, assertion, repr, repr_list, repr_str};
use crate::library::Failure;

static HEX_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[0-9a-f]{16,}\b").expect("regex"));
static COUNT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+)\s+of\s+(\d+)").expect("regex"));

/// The address parts that carry authentication.
pub const SECRET_MARKERS: [&str; 5] = ["code=", "state=", "token", "session_state", "password"];

/// `ORDINALS`: the option index of a rank's position menu.
pub fn ordinal(name: &str) -> Result<usize, Failure> {
    match name {
        "first" => Ok(1),
        "second" => Ok(2),
        "third" => Ok(3),
        other => Err(py::key_error(other)),
    }
}

/// `urllib.parse.urlsplit`: scheme (lower case), netloc, path, query, fragment.
pub fn urlsplit(url: &str) -> (String, String, String, String, String) {
    let mut rest = url;
    let mut scheme = String::new();
    if let Some(colon) = rest.find(':') {
        let candidate = &rest[..colon];
        let valid = candidate
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic())
            && candidate
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        if valid {
            scheme = candidate.to_ascii_lowercase();
            rest = &rest[colon + 1..];
        }
    }
    let mut netloc = String::new();
    if let Some(after) = rest.strip_prefix("//") {
        let end = after.find(['/', '?', '#']).unwrap_or(after.len());
        netloc = after[..end].to_string();
        rest = &after[end..];
    }
    let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    (
        scheme,
        netloc,
        path.to_string(),
        query.to_string(),
        fragment.to_string(),
    )
}

/// Why a screenshot of this page must not be taken, or `None` when it may.
///
/// Never on a Keycloak page, never with a password field on screen, never while
/// the address carries OAuth parameters. The reason never repeats the URL.
pub fn capture_refusal(
    url: &str,
    keycloak_url: &str,
    password_fields: usize,
) -> Option<&'static str> {
    let (scheme, netloc, path, query, fragment) = urlsplit(url);
    let (_, keycloak, ..) = urlsplit(keycloak_url);
    if !keycloak.is_empty() && netloc == keycloak {
        return Some("the page is served by Keycloak");
    }
    if path.contains("/realms/") || path.contains("/protocol/openid-connect") {
        return Some("the page is a Keycloak realm page");
    }
    if password_fields > 0 {
        return Some("a password field is on the page");
    }
    let address = format!("{query}{fragment}").to_lowercase();
    if SECRET_MARKERS.iter().any(|marker| address.contains(marker)) {
        return Some("the address carries authentication parameters");
    }
    if scheme != "http" && scheme != "https" {
        return Some("the page is not a portal page");
    }
    None
}

fn short_char(c: char) -> bool {
    c.is_ascii_digit() || (c.is_ascii_uppercase() && !matches!(c, 'I' | 'L' | 'O' | 'U'))
}

fn bounded(c: char) -> bool {
    c.is_ascii_digit() || c.is_ascii_uppercase() || c == '-'
}

fn short_at(chars: &[char], start: usize) -> bool {
    chars.len() >= start + 9
        && chars[start..start + 4].iter().all(|c| short_char(*c))
        && chars[start + 4] == '-'
        && chars[start + 5..start + 9].iter().all(|c| short_char(*c))
}

/// `SHORT_ID.findall(text)`: the ballot box's short IDs, Crockford base32 in two
/// groups of four, not inside a longer run of letters, digits or dashes.
fn short_ids(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        if short_at(&chars, index)
            && (index == 0 || !bounded(chars[index - 1]))
            && chars.get(index + 9).is_none_or(|next| !bounded(*next))
        {
            found.push(chars[index..index + 9].iter().collect());
            index += 9;
        } else {
            index += 1;
        }
    }
    found
}

/// The ballot ID inside "Your Ballot ID: <id>" or a bare receipt value: the long
/// ballot hash (lower case) or, with signed receipts, the ballot box's short ID
/// (upper case).
///
/// # Errors
/// When the text holds no ID or more than one.
pub fn ballot_id(text: &str) -> Result<String, Failure> {
    let lower = text.to_lowercase();
    let mut found: Vec<String> = HEX_ID
        .find_iter(&lower)
        .map(|m| m.as_str().to_string())
        .collect();
    found.extend(short_ids(&text.to_uppercase()));
    if found.len() != 1 {
        return Err(assertion(format!(
            "Expected one ballot ID in {}, found {}",
            repr_str(text),
            found.len()
        )));
    }
    Ok(found.remove(0))
}

/// "ballot box" for the ballot box's short ID, "ballot hash" otherwise.
pub fn ballot_id_kind(ballot: &str) -> &'static str {
    let chars: Vec<char> = ballot.chars().collect();
    if chars.len() == 9 && short_at(&chars, 0) {
        "ballot box"
    } else {
        "ballot hash"
    }
}

/// Where the review offers the audit button.
pub fn audit_placement(in_action_row: bool, in_help_dialog: bool) -> &'static str {
    match (in_action_row, in_help_dialog) {
        (true, true) => "both",
        (true, false) => "action-row",
        (false, true) => "help-dialog",
        (false, false) => "absent",
    }
}

/// One line of the unfilled positions dialog, e.g. "Council seats 1 of 2".
///
/// # Errors
/// When the count text holds no "n of m".
pub fn unfilled_entry(name: &str, count_text: &str) -> Result<String, Failure> {
    let found = COUNT
        .captures(count_text)
        .ok_or_else(|| assertion(format!("No 'n of m' count in {}", repr_str(count_text))))?;
    Ok(format!("{} {} of {}", name.trim(), &found[1], &found[2]))
}

/// The first thing the voter met after pressing Cast.
///
/// # Errors
/// `KeyError` for an unknown kind.
pub fn cast_dialog(kind: &str, entries: &[String]) -> Result<String, Failure> {
    match kind {
        "unfilled" => Ok(format!("unfilled positions: {}", entries.join("; "))),
        "confirm" => Ok("the cast confirmation".into()),
        "none" => Ok("none".into()),
        other => Err(py::key_error(other)),
    }
}

/// `names.get(cid, cid)`.
pub fn name_of(names: &BTreeMap<String, Json>, id: &str) -> Json {
    names.get(id).cloned().unwrap_or_else(|| json!(id))
}

fn text_of(value: &Json) -> String {
    py::str(value)
}

const FLAGS: [(&str, &str); 3] = [
    ("blank", "is_blank_ballot"),
    ("explicitly invalid", "is_explicit_invalid"),
    ("declined", "is_decline_to_vote"),
];

fn flags(contest: &Json) -> Result<Vec<String>, Failure> {
    let mut found = Vec::new();
    for (label, key) in FLAGS {
        if !super::settings::is_falsy(py::at(contest, key)?) {
            found.push(label.to_string());
        }
    }
    Ok(found)
}

fn ids(value: &Json) -> Vec<String> {
    value
        .as_array()
        .map(|items| items.iter().map(text_of).collect())
        .unwrap_or_default()
}

fn texts(value: &Json) -> Vec<String> {
    ids(value)
}

/// Sorts texts as Python sorts strings, by code point.
fn sorted(mut items: Vec<String>) -> Vec<String> {
    items.sort();
    items
}

/// Readable meaning of the decoded contests, with candidates by English name.
///
/// # Errors
/// When a decoded contest lacks a part.
pub fn decoded_meaning(contests: &Json, names: &BTreeMap<String, Json>) -> Result<Json, Failure> {
    let mut lines = Vec::new();
    for contest in py::list(contests)? {
        let selected = sorted(
            ids(py::at(contest, "selected_candidate_ids")?)
                .iter()
                .map(|id| text_of(&name_of(names, id)))
                .collect(),
        );
        let mut ranks = Map::new();
        if let Some(map) = py::at(contest, "ranks")?.as_object() {
            for (id, rank) in map {
                ranks.insert(text_of(&name_of(names, id)), rank.clone());
            }
        }
        lines.push(json!({
            "selected": selected,
            "ranks": ranks,
            "flags": flags(contest)?,
            "errors": py::at(contest, "invalid_errors")?.clone(),
        }));
    }
    Ok(Json::Array(lines))
}

fn listed(items: &[String]) -> String {
    if items.is_empty() {
        "none".into()
    } else {
        items.join(", ")
    }
}

fn rank_key(rank: &Json) -> f64 {
    rank.as_f64().unwrap_or(f64::MAX)
}

/// One decoded contest of the audit tool as the literal texts the ballot cases
/// expect: `selected`, `ranks`, `flags`, `errors`, `alerts`, `write_ins`.
/// `names` maps the contest's stored candidate ids to English names; ranks
/// count from 1.
///
/// # Errors
/// When the decoded contest lacks a part.
pub fn decoded_reading(
    contest: &Json,
    names: &BTreeMap<String, Json>,
) -> Result<Map<String, Json>, Failure> {
    let mut named: Vec<(String, String)> = Vec::new();
    for id in ids(py::at(contest, "selected_candidate_ids")?) {
        let name = text_of(&name_of(names, &id));
        match named.iter_mut().find(|(known, _)| *known == id) {
            Some(entry) => entry.1 = name,
            None => named.push((id, name)),
        }
    }
    let mut ranked: Vec<(String, Json)> = py::at(contest, "ranks")?
        .as_object()
        .map(|map| {
            map.iter()
                .map(|(id, rank)| (id.clone(), rank.clone()))
                .collect()
        })
        .unwrap_or_default();
    ranked.sort_by(|(left_id, left), (right_id, right)| {
        rank_key(left).total_cmp(&rank_key(right)).then_with(|| {
            text_of(&name_of(names, left_id)).cmp(&text_of(&name_of(names, right_id)))
        })
    });
    let ranks: Vec<String> = ranked
        .iter()
        .map(|(id, rank)| {
            let shown = rank
                .as_i64()
                .map_or_else(|| repr(rank), |rank| (rank + 1).to_string());
            format!("{} {shown}", text_of(&name_of(names, id)))
        })
        .collect();
    let selected = sorted(named.into_iter().map(|(_, name)| name).collect()).join(", ");
    let write_ins: Vec<String> = py::at(contest, "write_ins")?
        .as_object()
        .map(|map| {
            map.iter()
                .map(|(id, text)| format!("{}: {}", text_of(&name_of(names, id)), text_of(text)))
                .collect()
        })
        .unwrap_or_default();
    let mut reading = Map::new();
    reading.insert(
        "selected".into(),
        json!(if selected.is_empty() {
            "nobody".to_string()
        } else {
            selected
        }),
    );
    reading.insert("ranks".into(), json!(listed(&ranks)));
    reading.insert("flags".into(), json!(listed(&flags(contest)?)));
    reading.insert(
        "errors".into(),
        json!(listed(&sorted(texts(py::at(contest, "invalid_errors")?)))),
    );
    reading.insert(
        "alerts".into(),
        json!(listed(&sorted(texts(py::at(contest, "invalid_alerts")?)))),
    );
    reading.insert("write_ins".into(), json!(listed(&sorted(write_ins))));
    Ok(reading)
}

/// P8: the stories quote the OVCS portal's English texts; another product's
/// portal words the same message its own way.
const RELEASE_TEXTS: [(&str, &str); 2] = [
    // votingScreen.nonVotedDialog.title (voting-portal translations/en.ts:72 on 10.1, :279 on OVCS)
    ("Your vote is invalid or blank", "Invalid or blank vote"),
    // errors.explicit.alert (ui-core translations/en.ts:137 on 10.1; voting-portal en.ts:631 on OVCS)
    (
        "This selection will be counted as an invalid vote",
        "Selection marked will be considered invalid vote.",
    ),
];

/// `text`, quoted as the OVCS portal words it, as the product `name` words it.
pub fn portal_text_for(text: &str, name: &str) -> String {
    let mut text = text.to_string();
    if name == "release-10.1" {
        for (ovcs, own) in RELEASE_TEXTS {
            text = text.replace(ovcs, own);
        }
    }
    text
}

/// `text`, quoted as the OVCS portal words it, as the product under test words it.
///
/// # Errors
/// When no product is named.
pub fn portal_text(text: &str) -> Result<String, Failure> {
    Ok(portal_text_for(text, &super::product::product()?))
}

/// What pressing Next led to: the review, or a validation dialog the voter may
/// or may not pass.
pub fn next_outcome(dialog_title: Option<&str>, can_continue: bool) -> String {
    match dialog_title {
        None => "the review".into(),
        Some(title) if can_continue => format!("a warning \"{title}\" the voter may continue past"),
        Some(title) => format!("a refusal \"{title}\""),
    }
}

/// Every wanted name is a candidate on the screen, and the marked ones are
/// exactly those. Names are compared as written: a selection never passes by
/// marking nothing.
///
/// # Errors
/// When a wanted name is missing or the marks differ.
pub fn require_marked(
    names: &[String],
    checked: &[String],
    wanted: &[String],
) -> Result<(), Failure> {
    let mut missing: Vec<String> = wanted
        .iter()
        .filter(|name| !names.contains(name))
        .cloned()
        .collect();
    missing.sort();
    missing.dedup();
    if !missing.is_empty() {
        return Err(assertion(format!(
            "No candidate named {} on the voting screen, which lists {}",
            repr_list(&missing),
            repr_list(names)
        )));
    }
    let (checked, wanted) = (sorted(checked.to_vec()), sorted(wanted.to_vec()));
    if checked != wanted {
        return Err(assertion(format!(
            "The voting screen has {} marked, expected {}",
            repr_list(&checked),
            repr_list(&wanted)
        )));
    }
    Ok(())
}

/// Python's `repr` of a tuple of values: a one-element tuple keeps its comma.
pub fn tuple_repr(values: &[Json]) -> String {
    let inner: Vec<String> = values.iter().map(repr).collect();
    if inner.len() == 1 {
        format!("({},)", inner[0])
    } else {
        format!("({})", inner.join(", "))
    }
}

/// Python's `repr` of a list of tuples.
pub fn tuples_repr(rows: &[Vec<Json>]) -> String {
    format!(
        "[{}]",
        rows.iter()
            .map(|row| tuple_repr(row))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ballot_ids_are_read_as_the_portal_shows_them() {
        let hash = "a3f1c2d4e5f60718293a4b5c6d7e8f90";
        assert_eq!(
            ballot_id(&format!("Your Ballot ID: {hash}")).ok(),
            Some(hash.into())
        );
        assert_eq!(ballot_id(&hash.to_uppercase()).ok(), Some(hash.into()));
        assert_eq!(
            ballot_id("Ballot ID: 7k2m-9pq4").ok(),
            Some("7K2M-9PQ4".into())
        );
        assert!(ballot_id("Ballot ID: 7K2M-9PQ4X").is_err());
        assert!(ballot_id("ILOU-ILOU").is_err());
        let error = ballot_id("no id here").expect_err("no id");
        assert_eq!(
            error.message,
            "Expected one ballot ID in 'no id here', found 0"
        );
        assert!(ballot_id(&format!("{hash} 7K2M-9PQ4")).is_err());
        assert_eq!(ballot_id_kind("7K2M-9PQ4"), "ballot box");
        assert_eq!(ballot_id_kind(hash), "ballot hash");
    }

    #[test]
    fn unfilled_entries_and_cast_dialogs_are_named() {
        assert_eq!(
            unfilled_entry(" Council seats ", "1 of 2 selected").ok(),
            Some("Council seats 1 of 2".into())
        );
        assert_eq!(
            unfilled_entry("Council", "nothing")
                .expect_err("no count")
                .message,
            "No 'n of m' count in 'nothing'"
        );
        assert_eq!(
            cast_dialog("unfilled", &["A 0 of 1".into(), "B 1 of 2".into()]).ok(),
            Some("unfilled positions: A 0 of 1; B 1 of 2".into())
        );
        assert_eq!(
            cast_dialog("confirm", &[]).ok(),
            Some("the cast confirmation".into())
        );
        assert_eq!(cast_dialog("none", &[]).ok(), Some("none".into()));
        assert_eq!(audit_placement(true, false), "action-row");
        assert_eq!(audit_placement(false, false), "absent");
    }

    #[test]
    fn screenshots_are_refused_on_keycloak_and_secret_pages() {
        let keycloak = "http://keycloak:8090";
        assert_eq!(capture_refusal("http://portal/tenant/x", keycloak, 0), None);
        assert_eq!(
            capture_refusal("http://keycloak:8090/x", keycloak, 0),
            Some("the page is served by Keycloak")
        );
        assert_eq!(
            capture_refusal("http://other/realms/x", keycloak, 0),
            Some("the page is a Keycloak realm page")
        );
        assert_eq!(
            capture_refusal("http://portal/x", keycloak, 1),
            Some("a password field is on the page")
        );
        assert_eq!(
            capture_refusal("http://portal/x#state=1", keycloak, 0),
            Some("the address carries authentication parameters")
        );
        assert_eq!(
            capture_refusal("about:blank", keycloak, 0),
            Some("the page is not a portal page")
        );
    }

    fn contest(changes: Json) -> Json {
        let mut decoded = json!({
            "contest_id": "c", "selected_candidate_ids": [], "ranks": {}, "write_ins": {},
            "is_explicit_invalid": false, "is_decline_to_vote": false, "is_blank_ballot": false,
            "invalid_errors": [], "invalid_alerts": [],
        });
        for (key, value) in changes.as_object().expect("changes") {
            decoded[key] = value.clone();
        }
        decoded
    }

    fn names() -> BTreeMap<String, Json> {
        [("a", "Alice"), ("b", "Bob"), ("w", "Write-in")]
            .into_iter()
            .map(|(id, name)| (id.to_string(), json!(name)))
            .collect()
    }

    #[test]
    fn decoded_contests_read_as_the_cases_write_them() {
        let empty = decoded_reading(&contest(json!({})), &names()).expect("reading");
        assert_eq!(
            Json::Object(empty),
            json!({"selected": "nobody", "ranks": "none", "flags": "none",
                   "errors": "none", "alerts": "none", "write_ins": "none"})
        );
        let ranked = decoded_reading(
            &contest(json!({"selected_candidate_ids": ["b", "a"], "ranks": {"b": 0, "a": 0}})),
            &names(),
        )
        .expect("reading");
        assert_eq!(ranked["selected"], json!("Alice, Bob"));
        assert_eq!(ranked["ranks"], json!("Alice 1, Bob 1"));
        let flagged = decoded_reading(
            &contest(json!({
                "selected_candidate_ids": ["w"], "write_ins": {"w": "ZOE PARK"},
                "is_explicit_invalid": true, "is_blank_ballot": true,
                "invalid_errors": ["e2", "e1"], "invalid_alerts": ["a1"],
            })),
            &names(),
        )
        .expect("reading");
        assert_eq!(flagged["flags"], json!("blank, explicitly invalid"));
        assert_eq!(flagged["errors"], json!("e1, e2"));
        assert_eq!(flagged["alerts"], json!("a1"));
        assert_eq!(flagged["write_ins"], json!("Write-in: ZOE PARK"));
        let meaning = decoded_meaning(
            &json!([contest(json!({"selected_candidate_ids": ["b", "x"], "ranks": {"b": 0}, "is_decline_to_vote": true}))]),
            &names(),
        )
        .expect("meaning");
        assert_eq!(
            meaning,
            json!([{"selected": ["Bob", "x"], "ranks": {"Bob": 0}, "flags": ["declined"], "errors": []}])
        );
    }

    #[test]
    fn next_outcomes_and_product_wording() {
        assert_eq!(next_outcome(None, false), "the review");
        assert_eq!(
            next_outcome(Some("Review your ballot"), true),
            "a warning \"Review your ballot\" the voter may continue past"
        );
        assert_eq!(
            next_outcome(Some("Your vote is invalid or blank"), false),
            "a refusal \"Your vote is invalid or blank\""
        );
        let quoted = "a refusal \"Your vote is invalid or blank\"";
        assert_eq!(portal_text_for(quoted, "ovcs"), quoted);
        assert_eq!(
            portal_text_for(quoted, "release-10.1"),
            "a refusal \"Invalid or blank vote\""
        );
    }

    #[test]
    fn marks_must_be_exactly_the_wanted_names() {
        let shown: Vec<String> = ["Alice", "Bob"].map(String::from).to_vec();
        let alice = vec!["Alice".to_string()];
        assert!(require_marked(&shown, &alice, &alice).is_ok());
        assert_eq!(
            require_marked(&shown, &alice, &["Zoe".to_string()])
                .expect_err("missing")
                .message,
            "No candidate named ['Zoe'] on the voting screen, which lists ['Alice', 'Bob']"
        );
        assert_eq!(
            require_marked(&shown, &[], &alice)
                .expect_err("unmarked")
                .message,
            "The voting screen has [] marked, expected ['Alice']"
        );
        assert_eq!(tuple_repr(&[json!("a")]), "('a',)");
        assert_eq!(tuples_repr(&[vec![json!("a"), json!(1)]]), "[('a', 1)]");
    }

    // Ported from PortalText in test_observations.py: each product's English wording
    // of the texts the stories quote from OVCS (P8).

    /// PortalText.test_release_reads_its_own_wording
    #[test]
    fn release_reads_its_own_wording() {
        assert_eq!(
            portal_text_for(
                "a warning \"Your vote is invalid or blank\" the voter may continue past",
                "release-10.1"
            ),
            "a warning \"Invalid or blank vote\" the voter may continue past"
        );
        assert_eq!(
            portal_text_for(
                "This selection will be counted as an invalid vote",
                "release-10.1"
            ),
            "Selection marked will be considered invalid vote."
        );
        assert_eq!(
            portal_text_for("a warning \"Review your ballot\"", "release-10.1"),
            "a warning \"Review your ballot\""
        );
    }

    /// PortalText.test_each_wording_is_in_the_checkouts_translations: on an OVCS
    /// checkout the quoted texts are its English translations; on a release 10.1
    /// checkout the mapped texts are.
    #[test]
    fn each_wording_is_in_the_checkouts_translations() {
        let root = super::super::fixtures::repository_root();
        let checkout = std::fs::read_to_string(root.join("scripts/e2e/product"))
            .expect("scripts/e2e/product")
            .trim()
            .to_string();
        let english: String = [
            "packages/voting-portal/src/translations/en.ts",
            "packages/ui-core/src/translations/en.ts",
        ]
        .iter()
        .map(|path| root.join(path))
        .filter(|path| path.is_file())
        .map(|path| std::fs::read_to_string(path).expect("translations"))
        .collect();
        for (quoted, own) in RELEASE_TEXTS {
            let text = if checkout == "ovcs" { quoted } else { own };
            assert!(english.contains(&format!("\"{text}\"")), "{text}");
        }
    }
}

/// The cases of test_observations.py its consolidated tests above lack.
#[cfg(test)]
mod more {
    use std::ffi::OsStr;

    use super::*;
    use crate::test_support::{in_child, run_with_ctx};

    const KEYCLOAK: &str = "http://keycloak:8090/";
    const PORTAL: &str = "http://localhost:3000/tenant/t/event/e";

    /// Both copies of the capture guard, which must agree.
    fn refusal(url: &str) -> Option<&'static str> {
        let here = capture_refusal(url, KEYCLOAK, 0);
        assert_eq!(
            here,
            crate::browser::session::capture_refusal(url, KEYCLOAK, 0)
        );
        here
    }

    /// From `Dialogs.test_unfilled_entry_with_nothing_selected`.
    #[test]
    fn unfilled_entry_with_nothing_selected() {
        assert_eq!(
            unfilled_entry("Council seats", "0 of 2 selected · No vote for this office").unwrap(),
            "Council seats 0 of 2"
        );
    }

    /// From `Dialogs.test_audit_placement`.
    #[test]
    fn audit_placement_names_each_place() {
        assert_eq!(audit_placement(true, false), "action-row");
        assert_eq!(audit_placement(false, true), "help-dialog");
        assert_eq!(audit_placement(false, false), "absent");
        assert_eq!(audit_placement(true, true), "both");
    }

    /// From `CaptureGuard.test_portal_screens_may_be_captured`.
    #[test]
    fn portal_screens_may_be_captured() {
        assert_eq!(refusal(&format!("{PORTAL}/election-chooser?lang=en")), None);
        assert_eq!(refusal(&format!("{PORTAL}/election/x/audit")), None);
    }

    /// From `CaptureGuard.test_oauth_parameters_in_the_address_are_refused`.
    #[test]
    fn oauth_parameters_in_the_address_are_refused() {
        for suffix in [
            "/login#state=s&code=c",
            "/login?session_state=x",
            "#access_token=t",
        ] {
            assert_eq!(
                refusal(&format!("{PORTAL}{suffix}")),
                Some("the address carries authentication parameters"),
                "{suffix}"
            );
        }
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    /// From `MarkedChoice.test_a_wanted_name_not_on_the_ballot_fails`: names compare as written.
    #[test]
    fn a_wanted_name_not_on_the_ballot_fails() {
        assert!(require_marked(&strings(&["ALICE", "Bob"]), &[], &strings(&["Alice"])).is_err());
    }

    /// From `MarkedChoice.test_a_wrong_or_missing_mark_fails`.
    #[test]
    fn a_wrong_or_missing_mark_fails() {
        let names = strings(&["Alice", "Bob"]);
        require_marked(&names, &strings(&["Alice"]), &strings(&["Alice"])).unwrap();
        for checked in [vec![], strings(&["Bob"]), strings(&["Alice", "Bob"])] {
            assert!(
                require_marked(&names, &checked, &strings(&["Alice"])).is_err(),
                "{checked:?}"
            );
        }
    }

    /// From `PortalText.test_the_product_under_test_is_the_default`, on release 10.1.
    #[test]
    fn release_is_the_default_product_wording() {
        let env = [("STEP_E2E_PRODUCT", OsStr::new("release-10.1"))];
        if !in_child(
            module_path!(),
            "release_is_the_default_product_wording",
            &env,
        ) {
            return;
        }
        assert_eq!(
            portal_text("Your vote is invalid or blank").unwrap(),
            "Invalid or blank vote"
        );
    }

    /// From `PortalText.test_the_product_under_test_is_the_default`, on OVCS.
    #[test]
    fn ovcs_is_the_default_product_wording() {
        let env = [("STEP_E2E_PRODUCT", OsStr::new("ovcs"))];
        if !in_child(module_path!(), "ovcs_is_the_default_product_wording", &env) {
            return;
        }
        assert_eq!(
            portal_text("Your vote is invalid or blank").unwrap(),
            "Your vote is invalid or blank"
        );
    }

    /// From `Tool.test_missing_tool_is_reported`: no tool in the environment, the
    /// bin directory or the checkout.
    #[test]
    fn missing_tool_is_reported() {
        let empty = tempfile::tempdir().unwrap();
        let env = [
            ("STEP_BALLOT_AUDIT_BIN", OsStr::new("")),
            ("STEP_E2E_BIN_DIR", empty.path().as_os_str()),
            ("STEP_E2E_REPO_ROOT", empty.path().as_os_str()),
        ];
        if !in_child(module_path!(), "missing_tool_is_reported", &env) {
            return;
        }
        let failure = super::super::audit_tool::binary().unwrap_err();
        assert!(
            failure
                .message
                .starts_with("The battery_audit_ballot tool is missing"),
            "{}",
            failure.message
        );
    }

    /// From `Tool.test_failed_command_raises_with_the_tool_error`.
    #[test]
    fn failed_command_raises_with_the_tool_error() {
        let directory = tempfile::tempdir().unwrap();
        let tool = directory.path().join("tool");
        let env = [("STEP_BALLOT_AUDIT_BIN", tool.as_os_str())];
        // The parent writes the tool; the child runs it.
        if !crate::test_support::is_child() {
            std::fs::write(
                &tool,
                "#!/bin/sh\nprintf '{\"ok\":false,\"error\":\"Unknown command\"}' > \"$5\"\nexit 1\n",
            )
            .unwrap();
            let mut permissions = std::fs::metadata(&tool).unwrap().permissions();
            std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
            std::fs::set_permissions(&tool, permissions).unwrap();
        }
        if !in_child(
            module_path!(),
            "failed_command_raises_with_the_tool_error",
            &env,
        ) {
            return;
        }
        let work = tempfile::tempdir().unwrap();
        let outcome = run_with_ctx(move |ctx| {
            super::super::audit_tool::run(ctx, "nothing", &serde_json::json!({}), work.path())
                .map(|_| ())
        });
        assert_eq!(outcome.status, crate::output::Status::Fail);
        assert!(
            outcome.message.contains("Unknown command"),
            "{}",
            outcome.message
        );
    }
}
