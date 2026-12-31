// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Reader-facing scenarios for the finite planning model. The functions never
//! call STEP. Ported from `scripts/e2e/robot/planning/readable_stories.py`;
//! every sentence is the same text.

use anyhow::{anyhow, Result};
use indexmap::IndexMap;

/// A planned row: each factor's level, in the model's factor order.
pub type Row = IndexMap<String, String>;

/// A story: its title and its given, when and then sentences.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Story {
    /// The title.
    pub title: String,
    /// The situation.
    pub given: String,
    /// The action.
    pub when: String,
    /// The expected outcome.
    pub then: String,
}

type Parts = (String, String, String, String);
type Teller = fn(&Levels) -> Result<Parts>;

/// Every battery that has a story, in the model's order.
const STORIES: &[(&str, Teller)] = &[
    ("authoring", authoring),
    ("layout", layout),
    ("marks", marks),
    ("ranks", ranks),
    ("whole-ballot", whole_ballot),
    ("slates", slates),
    ("write-ins", write_ins),
    ("review", review),
    ("envelope", envelope),
    ("channel", channel),
    ("revotes", revotes),
    ("weights", weights),
    ("sheets", sheets),
    ("system", system),
    ("codec-guards", codec_guards),
    ("early-voting", early_voting),
    ("anonymity", anonymity),
    ("weight-guards", weight_guards),
    ("candidate-types", candidate_types),
    ("delegation", delegation),
];

/// The batteries that have a story, in the model's order.
pub fn batteries() -> Vec<&'static str> {
    STORIES.iter().map(|(name, _)| *name).collect()
}

/// The story of one row of a battery.
///
/// # Errors
/// When the battery has no story or the row lacks a level its story reads.
pub fn describe(battery: &str, factors: &Row) -> Result<Story> {
    let (_, teller) = STORIES
        .iter()
        .find(|(name, _)| *name == battery)
        .ok_or_else(|| anyhow!("no story for battery {battery:?}"))?;
    let (title, given, when, then) = teller(&Levels(factors))?;
    Ok(Story {
        title,
        given,
        when,
        then,
    })
}

/// A row's levels, read by factor name (Python's `r["name"]`).
struct Levels<'a>(&'a Row);

impl Levels<'_> {
    fn get(&self, name: &str) -> Result<&str> {
        self.0
            .get(name)
            .map(String::as_str)
            .ok_or_else(|| anyhow!("KeyError: {name:?}"))
    }

    fn is(&self, name: &str, level: &str) -> Result<bool> {
        Ok(self.get(name)? == level)
    }
}

/// `table[key]` of a Python dict literal.
fn pick<T: Copy>(table: &[(&str, T)], key: &str) -> Result<T> {
    table
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, value)| *value)
        .ok_or_else(|| anyhow!("KeyError: {key:?}"))
}

fn parts(title: impl Into<String>, given: String, when: String, then: String) -> Result<Parts> {
    Ok((title.into(), given, when, then))
}

/// Python's `text.split(".")[0]`.
fn first_sentence(text: &str) -> String {
    text.split('.').next().unwrap_or_default().to_string()
}

/// Python's `text[0].upper() + text[1:]`.
fn upper_first(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// Python's `str.capitalize()`.
fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first
            .to_uppercase()
            .chain(chars.as_str().to_lowercase().chars())
            .collect()
    })
}

/// The reader's words for a level.
pub fn words(value: &str) -> String {
    const NAMES: &[(&str, &str)] = &[
        ("allowed-with-msg", "allow and display a message"),
        ("allowed-with-msg-and-alert", "allow after a warning"),
        (
            "not-allowed-with-msg-and-alert",
            "refuse advancement and show a warning",
        ),
        (
            "not-allowed-with-msg-and-disable",
            "disable the extra choice",
        ),
        ("warn-only-in-review", "warn on review"),
        (
            "warn-invalid-implicit-and-explicit",
            "warn about implicit and explicit invalid votes",
        ),
        (
            "allowed-with-exclusive-explicit",
            "make the invalid mark exclusive",
        ),
        (
            "not-allowed-warn-and-dialog",
            "require a correction after a warning",
        ),
        ("allowed-warn-and-dialog", "warn and let the voter continue"),
        ("two-votable", "two contests open to votes"),
        ("one-votable", "one contest open to votes"),
        (
            "one-votable-one-acclaimed",
            "one open contest and one acclaimed contest",
        ),
        ("omitted", "default"),
        ("at-capacity", "last-fitting-name"),
        ("one-over-capacity", "first-name-too-long"),
    ];
    pick(NAMES, value).map_or_else(
        |_| value.replace(['-', '_'], " ").to_lowercase(),
        str::to_string,
    )
}

fn authoring(r: &Levels) -> Result<Parts> {
    // One public operation per scope keeps the four stories reviewable.
    const CHANGES: &[(&str, (&str, &str, &str))] = &[
        (
            "event",
            (
                "skip the election chooser for one eligible election",
                "the voter goes straight to the one eligible election",
                "the voter still sees the chooser",
            ),
        ),
        (
            "election",
            (
                "require the security confirmation on the start screen",
                "Start stays disabled until the voter confirms",
                "Start is available without the confirmation",
            ),
        ),
        (
            "contest",
            (
                "forbid leaving Mayor blank",
                "the voter must select a candidate before leaving Mayor",
                "the voter can leave Mayor blank",
            ),
        ),
        (
            "candidate",
            (
                "disable candidate Ada",
                "Ada is absent from the voter\u{2019}s choices",
                "Ada remains available to choose",
            ),
        ),
    ];
    let actor = if r.is("actor", "editor")? {
        "An editor"
    } else {
        "A view-only administrator"
    };
    let entry = if r.is("entry", "admin-form")? {
        "the admin form"
    } else {
        "an election fixture import"
    };
    let (change, changed, original) = pick(CHANGES, r.get("scope")?)?;
    let publication = if r.is("publication", "first-publication")? {
        "An authorized publisher publishes the first ballot."
    } else {
        "An authorized publisher republishes after the attempt."
    };
    let given = format!("{actor} has a draft with one eligible election. The chooser is visible, Start is enabled, Mayor permits an empty vote, and Ada can be selected.");
    let when = format!("The administrator tries to {change} through {entry}. {publication}");
    let expected = if r.is("actor", "editor")? {
        format!("The saved setting survives reload and {changed}.")
    } else {
        format!("The original setting survives reload and {original}.")
    };
    parts(format!("{actor} tries to {change}"), given, when, expected)
}

fn layout(r: &Levels) -> Result<Parts> {
    let given = format!(
        "A {} contest uses {} order on a {} screen.",
        words(r.get("algorithm")?),
        words(r.get("order")?),
        r.get("viewport")?
    );
    let layout_name = if r.is("layout", "omitted")? {
        "the default layout".to_string()
    } else {
        words(r.get("layout")?)
    };
    let when = format!(
        "The voter chooses Ada with the {} using {layout_name}.",
        r.get("input")?
    );
    let mut expected = "The review and the opened challenge both identify Ada.".to_string();
    if r.is("layout", "paper-grid")? {
        let visible = if r.is("algorithm", "instant-runoff")? {
            "a list"
        } else {
            "a paper grid"
        };
        expected = format!("The voter sees {visible}. {expected}");
    }
    parts(
        "Can the voter find Ada and keep that choice on review?",
        given,
        when,
        expected,
    )
}

fn marks(r: &Levels) -> Result<Parts> {
    const GESTURES: &[(&str, (&str, &str))] = &[
        (
            "one-ordinary",
            (
                "chooses Ada",
                "The selection contains Ada alone and falls below the two-choice minimum.",
            ),
        ),
        (
            "two-ordinary",
            (
                "chooses Ada and Bo",
                "Review shows Ada and Bo with a valid two-choice selection.",
            ),
        ),
        (
            "leave-empty",
            (
                "leaves the contest empty",
                "The selection contains no candidate. No candidate receives a mark.",
            ),
        ),
        (
            "attempt-four",
            (
                "chooses Ada, Bo and Cy, then tries to add Di",
                "Di becomes the fourth selected candidate, above the maximum of three.",
            ),
        ),
        (
            "mark-invalid-then-ordinary",
            (
                "marks the contest invalid, then tries to select Ada",
                "Ada is selected alongside the explicit-invalid mark.",
            ),
        ),
    ];
    let gesture_name = r.get("gesture")?;
    let (gesture, expected) = pick(GESTURES, gesture_name)?;
    let mut expected = expected.to_string();
    if gesture_name == "attempt-four" && r.is("over", "not-allowed-with-msg-and-disable")? {
        expected = "The fourth choice stays unmarked. Ada, Bo and Cy remain selected.".into();
    }
    if gesture_name == "attempt-four" && r.is("over", "not-allowed-with-msg-and-alert")? {
        expected =
            "Di can be marked, but the voter must remove an extra choice before advancing.".into();
    }
    if gesture_name == "mark-invalid-then-ordinary"
        && r.is("invalid", "allowed-with-exclusive-explicit")?
    {
        expected = "Selecting Ada clears the explicit-invalid mark.".into();
    }
    if gesture_name == "one-ordinary" {
        let invalid = r.get("invalid")?;
        expected = if invalid == "not-allowed" {
            "Ada is selected but the voter must correct the below-minimum selection before continuing."
        } else if matches!(invalid, "warn" | "warn-invalid-implicit-and-explicit") {
            "A below-minimum warning appears. The voter can proceed after the warning."
        } else {
            "Ada remains selected and the below-minimum selection is an implicit ballot error."
        }
        .into();
    }
    if gesture_name == "two-ordinary" {
        expected = "Ada and Bo satisfy the minimum of two and remain selected.".into();
        if r.is("under", "warn-and-alert")? {
            expected += " The voter sees the under-maximum warning before review.";
        }
        if r.is("under", "warn-and-confirm-in-review")? {
            expected += " The voter must confirm the unfilled choice on review.";
        }
    }
    if gesture_name == "leave-empty" && r.is("blank", "not-allowed")? {
        expected = "The voter cannot advance with the empty contest.".into();
    }
    let given = format!(
        "The contest requests two to three choices. Blank policy is {}, undervote is {}, overvote is {} and invalid vote is {}.",
        words(r.get("blank")?),
        words(r.get("under")?),
        words(r.get("over")?),
        words(r.get("invalid")?)
    );
    parts(
        format!("The voter {gesture}"),
        given,
        format!("The voter {gesture}."),
        expected,
    )
}

fn ranks(r: &Levels) -> Result<Parts> {
    let duplicates = if r.get("duplicates")?.starts_with("allowed") {
        "The voter can continue past the warning."
    } else {
        "The voter must correct the ranking before continuing."
    };
    let gaps = if r.get("gaps")?.starts_with("allowed") {
        "The voter can continue past the warning."
    } else {
        "The voter must correct the gap before continuing."
    };
    let full_tie = if r.is("tie_breaking", "external-procedure")? {
        "The tally waits for an external winner decision. After the administrator chooses B from the tied set, the rerun should record B in the round and give B first position in the published results. Compare the two outputs."
    } else {
        "The lottery records a winner from A and B. The stored winning position must belong to that same candidate."
    };
    let actions: Vec<(&str, (&str, String))> = vec![
        (
            "strict-transfer",
            (
                "four voters rank A first, three B, and two C then B",
                "C is eliminated and B wins the next round five to four.".into(),
            ),
        ),
        (
            "exhausted-ranking",
            (
                "four rank A, three B and two rank only C",
                "Two ballots exhaust after C leaves and A beats B four to three.".into(),
            ),
        ),
        (
            "attempt-equal-ranks",
            (
                "the voter tries to give Ada and Bo the same rank",
                format!("The duplicate-rank warning appears. {duplicates}"),
            ),
        ),
        (
            "attempt-gap",
            (
                "the voter tries to leave the second rank empty between two choices",
                format!("The gap warning appears. {gaps}"),
            ),
        ),
        (
            "partial-elimination-tie",
            (
                "four voters rank A alone, two B alone and two C alone",
                "B and C tie for last in the first round and both leave. A wins with four active votes. No external or random tie decision is recorded.".into(),
            ),
        ),
        (
            "full-tie",
            ("two voters rank A alone and two B alone", full_tie.into()),
        ),
    ];
    let ballots = r.get("ballots")?;
    let (action, expected) = actions
        .into_iter()
        .find(|(name, _)| *name == ballots)
        .map(|(_, value)| value)
        .ok_or_else(|| anyhow!("KeyError: {ballots:?}"))?;
    let given = format!(
        "A one-seat ranked contest uses {} for ties, {} for duplicate ranks and {} for gaps.",
        words(r.get("tie_breaking")?),
        words(r.get("duplicates")?),
        words(r.get("gaps")?)
    );
    parts(
        first_sentence(&expected),
        given,
        format!("{}.", upper_first(action)),
        expected,
    )
}

fn whole_ballot(r: &Levels) -> Result<Parts> {
    const CONTESTS: &[(&str, &str)] = &[
        ("two-votable", "both contests accept votes"),
        (
            "one-votable-one-acclaimed",
            "only Mayor accepts votes and Council is acclaimed",
        ),
        ("all-acclaimed", "both contests are acclaimed"),
    ];
    let given = format!(
        "In Mayor and Council, {}. Encryption is {}. Election-wide decline is {} and whole-ballot blanks are {}.",
        pick(CONTESTS, r.get("contest_set")?)?,
        words(r.get("contest_encryption")?),
        r.get("decline_to_vote_policy")?,
        r.get("blank_ballots_policy")?
    );
    let packed = r.is("contest_encryption", "multiple-contests")?;
    let decline = if packed && r.is("decline_to_vote_policy", "enabled")? {
        "The voter can decline and the tally records one decline per votable contest."
    } else {
        "The election-wide decline action is unavailable."
    };
    let blank = if packed && r.is("blank_ballots_policy", "enabled")? {
        "The packed ballot carries the whole-blank flag."
    } else {
        "No whole-blank flag is set. Each empty contest keeps its contest-level blank meaning."
    };
    let actions: &[(&str, (&str, &str))] = &[
        (
            "look-for-decline",
            ("looks for the option to decline the election", decline),
        ),
        ("leave-all-empty", ("leaves all votable contests empty", blank)),
        (
            "mark-one-contest-explicit-blank",
            (
                "marks Mayor explicitly blank",
                "Mayor retains the explicit blank candidate. Council receives no explicit blank choice.",
            ),
        ),
        (
            "mark-one-contest-explicit-invalid",
            (
                "marks Mayor invalid",
                "Mayor is explicitly invalid and Council receives no invalid mark. The election decline remains clear.",
            ),
        ),
        (
            "ordinary-selection",
            (
                "selects Ada for Mayor",
                "Mayor records Ada once and the election decline and whole-blank flags are clear.",
            ),
        ),
    ];
    let (mut action, mut expected) = pick(actions, r.get("gesture")?)?;
    if r.is("contest_set", "all-acclaimed")? {
        action = "opens the election and looks for the voting action";
        expected =
            "Both contests are acknowledged as acclaimed. Finishing produces zero cast ballots.";
    }
    parts(
        first_sentence(expected),
        given,
        format!("The voter {action}."),
        expected.into(),
    )
}

fn slates(r: &Levels) -> Result<Parts> {
    const ACTIONS: &[(&str, (&str, &str))] = &[
        (
            "select-first",
            (
                "selects the first slate",
                "Ada and Bo are selected for their respective contests.",
            ),
        ),
        (
            "replace-with-second",
            (
                "selects the first slate and then the second",
                "Cy and Di replace Ada and Bo in their respective contests.",
            ),
        ),
        (
            "edit-one-member",
            (
                "selects the first slate and changes the Mayor choice from Ada to Cy",
                "Review shows Cy for Mayor and Bo for Council.",
            ),
        ),
        (
            "clear-selection",
            (
                "selects the first slate and clears its choices",
                "Neither Ada nor Bo remains selected.",
            ),
        ),
    ];
    let (action, expected) = pick(ACTIONS, r.get("gesture")?)?;
    let given = format!(
        "The slates pair Ada with Bo and Cy with Di. The {} view uses {} order and {} mobile lists.",
        r.get("viewport")?,
        words(r.get("order")?),
        r.get("mobile_candidate_lists")?
    );
    parts(
        expected.trim_end_matches('.'),
        given,
        format!("The voter {action}."),
        expected.into(),
    )
}

fn write_ins(r: &Levels) -> Result<Parts> {
    let standard = !r.is("base32_writeins", "false")?;
    let alphabet = if standard {
        "the restricted alphabet"
    } else {
        "UTF-8 text"
    };
    let name = if r.is("text_class", "alphabet-member")? {
        "A"
    } else {
        "\u{e9}"
    };
    let given = format!(
        "A single-contest ballot has a write-in slot. Write-ins are {} and the style uses {alphabet}.",
        if r.is("allow_writeins", "true")? {
            "enabled"
        } else {
            "disabled"
        }
    );
    let when = format!(
        "The voter tries a name made of {name}, using the {} fixture.",
        words(r.get("length")?)
    );
    let expected = if r.is("allow_writeins", "false")? {
        "The voter cannot enter a write-in name.".to_string()
    } else if standard && name == "\u{e9}" {
        "The restricted alphabet cannot encode the submitted name as entered.".to_string()
    } else if r.is("length", "one-over-capacity")? {
        "The submitted name exceeds capacity and cannot round-trip as entered.".to_string()
    } else {
        format!("The opened challenge recovers the fixture's {name} text in the write-in slot.")
    };
    parts(
        "Can the voter submit this write-in name?",
        given,
        when,
        expected,
    )
}

fn review(r: &Levels) -> Result<Parts> {
    let count = r.get("eligible_elections")?;
    let given = format!(
        "The voter has {count} eligible elections. Skipping the chooser is {}. Security confirmation is {} and cast confirmation is {}.",
        r.get("skip_election_list")?,
        r.get("security_confirmation")?,
        r.get("cast_confirm")?
    );
    let chooser = if count == "one" && r.is("skip_election_list", "true")? {
        "The chooser is bypassed."
    } else {
        "The chooser is shown."
    };
    let security = if r.is("security_confirmation", "mandatory")? {
        "Start is disabled until the voter checks the security confirmation."
    } else {
        "Start is available without a security confirmation."
    };
    if r.is("action", "cast")? {
        let confirm = if r.is("cast_confirm", "true")? {
            "A cast confirmation dialog appears and the voter confirms it."
        } else {
            "Submission proceeds without a cast confirmation dialog."
        };
        return parts(
            "Can this voter finish the cast?",
            given,
            "The voter selects Ada, completes the required confirmations and submits once.".into(),
            format!("{chooser} {security} {confirm} The history contains one accepted ballot."),
        );
    }
    const ACCESS: &[(&str, &str)] = &[
        ("show", "An audit action is visible on review."),
        ("not-show", "The review offers no voter audit action."),
        (
            "show-in-help",
            "The voter can open the audit action through Help.",
        ),
    ];
    let audit = r.get("audit_button")?;
    parts(
        "Where can this voter challenge the ballot?",
        given,
        format!(
            "The voter reaches review with audit access set to {}.",
            words(audit)
        ),
        format!("{chooser} {security} {}", pick(ACCESS, audit)?),
    )
}

fn envelope(r: &Levels) -> Result<Parts> {
    let single = r.is("contest_encryption", "single-contest")?;
    let count = if r.is("contest_set", "two-votable")? {
        2
    } else {
        1
    };
    let output = if single {
        format!(
            "{count} ciphertext{}, one per votable contest",
            if count > 1 { "s" } else { "" }
        )
    } else {
        "one packed ciphertext".to_string()
    };
    let given = format!(
        "The style has {}, {} encryption, {} and {} for write-in text. The packed-mode fixture is {}.",
        words(r.get("contest_set")?),
        words(r.get("contest_encryption")?),
        words(r.get("signing")?),
        words(r.get("write_in")?),
        words(r.get("packed_capacity")?)
    );
    const SIGNING: &[(&str, &str)] = &[
        (
            "no-signature",
            "The voter signature and its public key are absent.",
        ),
        (
            "with-signature",
            "The envelope carries the voter public key and a verifiable voter signature.",
        ),
        (
            "with-credential",
            "The voter signature verifies and the envelope carries the credential from the configured issuer.",
        ),
    ];
    let signing = pick(SIGNING, r.get("signing")?)?;
    parts(
        "Can the voter verify the ballot created on review?",
        given,
        "The voter challenges a disposable ballot with the fixture's choices.".into(),
        format!("The opening verifies against {output}. The decoded IDs and write-in content match the fixture. {signing}"),
    )
}

fn channel(r: &Levels) -> Result<Parts> {
    const CLIENTS: &[(&str, &str)] = &[
        ("ONLINE", "an online voter"),
        ("KIOSK", "a kiosk voter"),
        ("TELEPHONE", "a telephone voter"),
        (
            "EARLY_VOTING",
            "an online voter in an early-voting area before ordinary voting starts",
        ),
    ];
    let name = r.get("channel")?;
    let client = pick(CLIENTS, name)?;
    let accepted = r.is("channel_enabled", "enabled")?
        && r.is("window", "OPEN")?
        && r.is("area_assignment", "assigned")?
        && r.is("publication", "published")?;
    let mut result = if accepted {
        "One cast is accepted and appears in the voter's history.".to_string()
    } else {
        "The attempt produces no accepted cast.".to_string()
    };
    if accepted && r.0.get("box_receipts").map(String::as_str) == Some("signed-by-ballot-box") {
        if name == "TELEPHONE" {
            result +=
                " Telephone voting is exempt from the ballot-box signed receipt prerequisite.";
        } else {
            result += " The ballot box receives the ballot at review and its signed receipt accompanies the cast.";
        }
    }
    let given = format!(
        "The {} channel is {} and {}, outside any grace interval. The election is {} and the voter is {}.",
        words(name),
        r.get("channel_enabled")?,
        words(r.get("window")?),
        r.get("publication")?,
        r.get("area_assignment")?
    );
    let title = if accepted {
        format!("A voter can cast through {}", words(name))
    } else {
        format!("This {} attempt yields no accepted cast", words(name))
    };
    parts(
        title,
        given,
        format!("{} tries to vote for Ada.", capitalize(client)),
        result,
    )
}

fn revotes(r: &Levels) -> Result<Parts> {
    let choices: Vec<&str> = r.get("attempts")?.split("-then-").collect();
    let allowed = r.get("num_allowed_revotes")?;
    let mut limit = pick(
        &[("omitted", 1), ("0", choices.len()), ("1", 1), ("2", 2)],
        allowed,
    )?;
    let between = r.get("between_attempts")?;
    if between != "unchanged" {
        limit = 1;
    }
    let accepted = &choices[..limit.min(choices.len())];
    let limit_text = pick(
        &[
            ("omitted", "the administrator leaves the cast limit unset"),
            ("0", "the administrator permits unlimited casts"),
            ("1", "the administrator permits one cast"),
            ("2", "the administrator permits two casts"),
        ],
        allowed,
    )?;
    const CHANGES: &[(&str, &str)] = &[
        ("unchanged", "The election stays open in the same area."),
        (
            "reassign-area",
            "The voter is moved to another area after the first cast.",
        ),
        (
            "close-voting",
            "Voting closes after the first cast, with zero grace.",
        ),
    ];
    let steps = choices.join(", then ");
    if between == "reassign-area" {
        return parts(
            "Changing area prevents a second accepted cast",
            format!("One voter is eligible and {limit_text}."),
            format!("The voter tries {steps}. The administrator moves the voter to another area after A."),
            "The history contains only the accepted first cast. Later casts are refused. Record both area tallies for A as a characterization until the intended treatment of reassigned voters is established.".into(),
        );
    }
    let last = accepted
        .last()
        .ok_or_else(|| anyhow!("IndexError: list index out of range"))?;
    parts(
        format!("{last} counts after the voter tries {steps}"),
        format!("One voter is eligible and {limit_text}."),
        format!(
            "The voter tries {steps}, in that order. {}",
            pick(CHANGES, between)?
        ),
        format!(
            "The voter receives {} accepted receipt{}. Only {last} receives this voter's vote in the tally. Turnout is one.",
            accepted.len(),
            if accepted.len() == 1 { "" } else { "s" }
        ),
    )
}

fn weights(r: &Levels) -> Result<Parts> {
    let mode = r.get("weighted_voting")?;
    // A single area gives every voter the same area weight. The paired-area fixture weights North only.
    let present_a = if r.is("turnout", "one-abstention")? {
        5
    } else {
        6
    };
    let single = r.is("geography", "single-area")?;
    let weight_a = if mode == "areas-weighted-voting" && single {
        3
    } else {
        1
    };
    let weight_b = if mode == "disabled-weighted-voting" {
        1
    } else {
        3
    };
    let area = if single {
        "Everyone belongs to one area."
    } else {
        "The A voters live in South and the B voters in North."
    };
    let policy = if mode == "areas-weighted-voting" {
        if single {
            "The only area has weight three."
        } else {
            "North has weight three and South has weight one."
        }
    } else if mode == "voters-weighted-voting" {
        "The five B voters have weight three, everyone else has weight one, and every area has weight one."
    } else {
        "All voter and area weights are one."
    };
    let given = format!("Six voters support A and five support B. {area} {policy}");
    let action = if present_a == 5 {
        "One A supporter abstains."
    } else {
        "All eleven voters turn out."
    };
    parts(
        "Do vote weights change totals while preserving turnout?",
        given,
        format!(
            "{action} The trustees complete the {} tally.",
            words(r.get("tally")?)
        ),
        format!(
            "A receives {}, B receives {}, and the cast history shows {} distinct voters.",
            present_a * weight_a,
            5 * weight_b,
            present_a + 5
        ),
    )
}

fn sheets(r: &Levels) -> Result<Parts> {
    let old = r.is("history", "prior-approved-version")?;
    let status = r.get("latest_status")?;
    let expected = if status == "APPROVED" {
        (3, 1)
    } else if old {
        (1, 2)
    } else {
        (0, 0)
    };
    let history = if old {
        "An earlier approved version contributed A1/B2."
    } else {
        "This is the first version."
    };
    let given = format!(
        "A {} ballot box belongs to North. {history} The latest sheet lists A3/B1.",
        words(r.get("sheet_channel")?)
    );
    let when = format!(
        "The latest version has status {status}. The administrator reads the {} breakdown after the {} tally.",
        r.get("scope")?,
        r.get("tally")?
    );
    parts(
        "Which version of the tally sheet counts?",
        given,
        when,
        format!(
            "This box contributes A{}/B{} exactly once to the selected breakdown.",
            expected.0, expected.1
        ),
    )
}

fn system(r: &Levels) -> Result<Parts> {
    let ranked = r.is("algorithm", "instant-runoff")?;
    let weighted = r.is("weight", "area-weighted")?;
    let children = r.is("geography", "parent-and-two-children")?;
    let sheets_included = r.is("paper_sheet", "approved")?;
    let area = if children {
        "North and South are sibling areas."
    } else {
        "Everyone votes in one area."
    };
    let mut weights_given = if children {
        "North has weight three and South has weight one."
    } else {
        "The sole area has weight three."
    };
    if !weighted {
        weights_given = "Every area has weight one.";
    }
    let given = format!(
        "A two-contest election uses {} encryption. {area} {weights_given}",
        words(r.get("contest_encryption")?)
    );
    let mut when = format!(
        "After the {} ceremony the voters use the {} portal.",
        words(r.get("ceremony")?),
        r.get("browser_client")?
    );
    let mut expected: String;
    if ranked {
        when += " Four voters rank A alone, three B alone, and two C then B. In the two-area case only the C-first voters belong to North.";
        expected = if weighted && children {
            "A starts with four, B with three and C with six. B leaves and three votes exhaust. C wins six to four."
        } else if weighted {
            "C leaves and its votes transfer to B. The weighted result is B fifteen, A twelve."
        } else {
            "C leaves and both C ballots transfer to B. B wins five to four."
        }
        .into();
    } else if sheets_included {
        when += " The electronic groups cast A2/B1 and A0/B2. The approved sheets add A1/B2 and A3/B0, combined into one sheet in the one-area case.";
        expected = "The combined result is A6/B5.".into();
        if weighted {
            expected = if children {
                "The North and South breakdowns are A7/B5 and A3/B2. The parent receives A10/B7."
            } else {
                "Weighting the electronic ballots and adding the approved sheet gives A10/B11."
            }
            .into();
        }
    } else {
        when += " Six voters choose A and five choose B. In the two-area case the B voters are in North.";
        expected = if weighted {
            if children {
                "A receives 6 and B 15, with turnout eleven."
            } else {
                "Six A and five B voters produce A18/B15 at weight three. Turnout is eleven."
            }
        } else {
            "A receives 6 and B 5, with turnout eleven."
        }
        .into();
    }
    // Council is a separate one-seat plurality contest on every style. All electronic voters choose X.
    let mut council = if ranked && weighted {
        if children {
            13
        } else {
            27
        }
    } else if ranked {
        9
    } else {
        11
    };
    if !ranked && weighted {
        council = if children { 21 } else { 33 };
    }
    if sheets_included {
        // These paper sheets report only the first contest. The Council breakdown is purely electronic.
        council = if weighted {
            if children {
                11
            } else {
                15
            }
        } else {
            5
        };
    }
    when += " Every electronic voter also selects X for Council. The sheets apply only to the first contest.";
    expected += &format!(" Council records X with {council}.");
    parts(
        "Does the full election produce the hand-counted result?",
        given,
        when,
        expected,
    )
}

fn codec_guards(r: &Levels) -> Result<Parts> {
    const MIXES: &[(&str, &str)] = &[
        ("plurality-only", "two plurality contests"),
        (
            "plurality-and-irv",
            "one plurality contest and one ranked contest",
        ),
        ("irv-only", "two ranked contests"),
    ];
    let mix = r.get("contest_mix")?;
    let given = format!(
        "A ballot with {} uses {} encryption.",
        pick(MIXES, mix)?,
        words(r.get("encoding")?)
    );
    let when = if r.is("consumer", "browser-wasm")? {
        "The voter prepares a ballot using the real browser encoder."
    } else {
        "The Rust encoder prepares the fixture's valid choices."
    };
    let refused = mix != "plurality-only" && r.is("encoding", "multiple-contests")?;
    if refused {
        return parts(
            "A ranked contest cannot enter a packed ballot",
            given,
            when.into(),
            "Encoding reports that the packed format supports only plurality-at-large. No cast ballot is produced.".into(),
        );
    }
    parts(
        "Both eligible contests survive encoding",
        given,
        when.into(),
        "Both contests recover their original choices when the challenge is opened.".into(),
    )
}

fn early_voting(r: &Levels) -> Result<Parts> {
    let early = r.is("area_early", "allowed")?
        && r.is("early_status", "OPEN")?
        && r.is("online_status", "NOT_STARTED")?;
    let ordinary = r.is("online_status", "OPEN")?;
    let outcome = if early {
        "The cast is accepted as early voting."
    } else if ordinary {
        "The cast is accepted as ordinary online voting."
    } else {
        "The voter receives no accepted cast."
    };
    parts(
        "Which voting period admits the online voter?",
        format!(
            "The area is {} for early voting. Early voting is {} and ordinary online voting is {}.",
            words(r.get("area_early")?),
            words(r.get("early_status")?),
            words(r.get("online_status")?)
        ),
        "An assigned voter uses the online portal and submits one ballot.".into(),
        outcome.into(),
    )
}

/// Python's `int(text)` for the model's small counts.
fn int(text: &str) -> Result<i64> {
    text.trim()
        .parse()
        .map_err(|_| anyhow!("ValueError: invalid literal for int() with base 10: {text:?}"))
}

fn anonymity(r: &Levels) -> Result<Parts> {
    let cohort = r.get("cohort")?;
    let size = int(cohort)?;
    let policy = r.get("policy")?;
    let given = format!(
        "An occupied batch contains {size} people, with {} weights. The small-batch policy is {policy}.",
        words(r.get("weight")?)
    );
    let outcome = if size >= 5 {
        "The cohort meets the five-person threshold and the tally proceeds."
    } else if policy == "refuse" {
        "The tally is refused because the occupied cohort has fewer than five people."
    } else {
        "A small-batch warning is recorded and the tally proceeds."
    };
    parts(
        "Can the tally run with this many people in the batch?",
        given,
        "The trustees start the tally.".into(),
        outcome.into(),
    )
}

fn weight_guards(r: &Levels) -> Result<Parts> {
    const CHANGES: &[(&str, &str)] = &[
        ("control", "all safeguards remain satisfied"),
        ("delegation", "delegated voting is enabled"),
        (
            "included-decoded-ballots",
            "decoded ballots are included in the results",
        ),
        ("approved-sheet", "the election has an approved tally sheet"),
        ("area-weight-three", "a published area has weight three"),
        (
            "ranked-contest",
            "the published election contains a votable ranked contest",
        ),
    ];
    let change = r.get("change")?;
    let outcome = if change == "control" {
        "The tally can start and produce a result."
    } else {
        "Tally creation is refused for this combination, and this request produces no results."
    };
    parts(
        "Can the administrator combine this setting with individual voter weights?",
        format!(
            "Voters have individual weights and {}.",
            pick(CHANGES, change)?
        ),
        format!(
            "The administrator requests a tally through {}.",
            words(r.get("entry")?)
        ),
        outcome.into(),
    )
}

fn candidate_types(r: &Levels) -> Result<Parts> {
    let restricted = r.is("type_limit", "one")?;
    let same = r.is("selections", "Ada-and-Bo")?;
    let mut given = "Mayor allows two selections overall. Ada and Bo share one candidate type and Cy belongs to another. ".to_string();
    given += if restricted {
        "The type shared by Ada and Bo permits only one selection."
    } else {
        "There is no separate type limit."
    };
    let encoding = r.get("encoding")?;
    let action = format!(
        "The voter chooses {} using {} encryption.",
        r.get("selections")?.replace('-', " "),
        words(encoding)
    );
    let expected = if restricted && same {
        if encoding == "single-contest" {
            "Record the browser's warning. The per-contest decoder flags the type limit and the accepted reference ballot is implicitly invalid."
        } else {
            "Compare the browser's validation with packed decoding and the tally. Record any disagreement with the one-per-type rule as a characterization."
        }
    } else {
        "Both selected IDs are retained and the type rule contributes no error."
    };
    parts(
        "Does the candidate-type limit agree across the portal and the tally?",
        given,
        action,
        expected.into(),
    )
}

fn delegation(r: &Levels) -> Result<Parts> {
    let count = int(r.get("delegators")?)?;
    let enabled = r.is("delegation", "on")?;
    let own = r.is("own_ballot", "one-for-Ada")?;
    let given = format!(
        "Delegation is {}. The representative has {count} assigned delegators and every person and area has weight one.",
        r.get("delegation")?
    );
    let action = format!(
        "The representative casts for Bo. {}",
        if own {
            "One assigned delegator also casts for Ada."
        } else {
            "No assigned delegator casts a separate ballot."
        }
    );
    let expected = if enabled && own {
        format!("Record two accepted cast histories and one vote for Ada. On OVCS Bo receives {count}. Compare the release represented total with its eligibility query and record any discrepancy separately.")
    } else {
        format!(
            "Bo receives {} and Ada receives {}. There are {} accepted cast histories.",
            if enabled { count + 1 } else { 1 },
            i64::from(own),
            1 + i64::from(own)
        )
    };
    parts(
        "How many votes does the representative's ballot carry?",
        given,
        action,
        expected,
    )
}
